//! Measure host-side image decode memory for the Phase 3 feasibility test.
//!
//! Build first, then time the built binary directly so Cargo and rustc memory do not
//! pollute the measured process peak:
//! `cargo build --release --example host_decode_probe --locked`
//! `/usr/bin/time -l target/release/examples/host_decode_probe --format png --path png-row-stream --input tmp/phase3-measure/sources/oversized.png --target 5851x8192`
//! The result JSON reports the actual output size, checksum, and peak live heap.

use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::io::Cursor;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};

use image::codecs::webp::WebPDecoder;
use image::{ColorType as ImageColorType, GenericImageView, ImageDecoder, ImageFormat};
use jpeg_decoder::PixelFormat;
use png::{ColorType as PngColorType, Transformations};
use sha2::{Digest, Sha256};
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::{JpegDecoder, ScanlineReadStatus, ScanlineStatus};

struct CountingAllocator;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

fn record_alloc(size: usize) {
    let current = LIVE.fetch_add(size, Ordering::Relaxed) + size;
    PEAK.fetch_max(current, Ordering::Relaxed);
}

fn record_free(size: usize) {
    LIVE.fetch_sub(size, Ordering::Relaxed);
}

// SAFETY: delegates every allocation operation to the system allocator and only records sizes.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: callers pass a valid layout; this wrapper only delegates.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            record_alloc(layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: callers pass a valid layout; this wrapper only delegates.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            record_alloc(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: ptr and layout come from this allocator's alloc/realloc.
        unsafe { System.dealloc(ptr, layout) };
        record_free(layout.size());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: ptr and layout come from this allocator's alloc/realloc.
        let new_ptr = unsafe { System.realloc(ptr, layout, new_size) };
        if !new_ptr.is_null() {
            if new_size >= layout.size() {
                record_alloc(new_size - layout.size());
            } else {
                record_free(layout.size() - new_size);
            }
        }
        new_ptr
    }
}

const USAGE: &str = "usage: host_decode_probe --format <jpeg|png|webp> --path <full|png-row-stream|jpeg-dct-half|jpeg-zune-scanline|webp-image> --input <path> --target <width>x<height>";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Jpeg,
    Png,
    Webp,
}

impl Format {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "jpeg" | "jpg" => Ok(Self::Jpeg),
            "png" => Ok(Self::Png),
            "webp" => Ok(Self::Webp),
            other => Err(format!("unknown format {other:?}")),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Jpeg => "jpeg",
            Self::Png => "png",
            Self::Webp => "webp",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProbePath {
    Full,
    PngRowStream,
    JpegDctHalf,
    JpegZuneScanline,
    WebpImage,
}

impl ProbePath {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "full" => Ok(Self::Full),
            "png-row-stream" => Ok(Self::PngRowStream),
            "jpeg-dct-half" => Ok(Self::JpegDctHalf),
            "jpeg-zune-scanline" => Ok(Self::JpegZuneScanline),
            "webp-image" => Ok(Self::WebpImage),
            other => Err(format!("unknown probe path {other:?}")),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::PngRowStream => "png-row-stream",
            Self::JpegDctHalf => "jpeg-dct-half",
            Self::JpegZuneScanline => "jpeg-zune-scanline",
            Self::WebpImage => "webp-image",
        }
    }

    fn allowed_for(self, format: Format) -> bool {
        matches!(
            (self, format),
            (Self::Full, _)
                | (Self::PngRowStream, Format::Png)
                | (Self::JpegDctHalf, Format::Jpeg)
                | (Self::JpegZuneScanline, Format::Jpeg)
                | (Self::WebpImage, Format::Webp)
        )
    }
}

struct Args {
    format: Format,
    path: ProbePath,
    input: PathBuf,
    target: (u32, u32),
}

impl Args {
    fn parse() -> Result<Self, String> {
        let mut format = None;
        let mut path = None;
        let mut input = None;
        let mut target = None;
        let mut args = std::env::args().skip(1);
        while let Some(flag) = args.next() {
            let value = args.next().ok_or_else(|| format!("{flag} needs a value"))?;
            match flag.as_str() {
                "--format" => format = Some(Format::parse(&value)?),
                "--path" => path = Some(ProbePath::parse(&value)?),
                "--input" => input = Some(PathBuf::from(value)),
                "--target" => target = Some(parse_target(&value)?),
                _ => return Err(format!("unknown argument {flag}")),
            }
        }
        let checked = Self {
            format: format.ok_or("missing --format")?,
            path: path.ok_or("missing --path")?,
            input: input.ok_or("missing --input")?,
            target: target.ok_or("missing --target")?,
        };
        if !checked.path.allowed_for(checked.format) {
            return Err(format!(
                "path {} is not valid for format {}",
                checked.path.as_str(),
                checked.format.as_str()
            ));
        }
        Ok(checked)
    }
}

fn parse_target(value: &str) -> Result<(u32, u32), String> {
    let (width, height) = value
        .split_once('x')
        .ok_or_else(|| format!("target must be WIDTHxHEIGHT, got {value:?}"))?;
    let width = width
        .parse()
        .map_err(|_| format!("invalid target width {width:?}"))?;
    let height = height
        .parse()
        .map_err(|_| format!("invalid target height {height:?}"))?;
    if width == 0 || height == 0 {
        return Err("target dimensions must be positive".into());
    }
    Ok((width, height))
}

struct Output {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
}

impl Output {
    fn checksum(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(self.width.to_le_bytes());
        hasher.update(self.height.to_le_bytes());
        hasher.update(&self.rgb);
        hex(&hasher.finalize())
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// Clip each source side to the target. Designed for the matching-aspect Phase 3 fixture
/// (10000x14000 -> 5851x8192); mismatched-aspect inputs would not preserve aspect.
fn capped_dims(src_w: u32, src_h: u32, target: (u32, u32)) -> (u32, u32) {
    (src_w.min(target.0), src_h.min(target.1))
}

fn mapped_index(out_pos: u32, out_len: u32, src_len: u32) -> usize {
    ((u64::from(out_pos) * u64::from(src_len)) / u64::from(out_len)) as usize
}

fn write_scaled_row(out: &mut [u8], out_w: u32, out_y: u32, src_row: &[u8], src_w: u32) {
    let row_start = out_y as usize * out_w as usize * 3;
    for ox in 0..out_w {
        let src_x = mapped_index(ox, out_w, src_w);
        let dst = row_start + ox as usize * 3;
        let src = src_x * 3;
        out[dst..dst + 3].copy_from_slice(&src_row[src..src + 3]);
    }
}

struct StreamTarget<'a> {
    out: &'a mut [u8],
    src_w: u32,
    src_h: u32,
    out_w: u32,
    out_h: u32,
    next_out_y: u32,
}

impl<'a> StreamTarget<'a> {
    fn new(out: &'a mut [u8], src_w: u32, src_h: u32, out_w: u32, out_h: u32) -> Self {
        Self {
            out,
            src_w,
            src_h,
            out_w,
            out_h,
            next_out_y: 0,
        }
    }

    fn push_row(&mut self, src_y: usize, src_row: &[u8]) {
        while self.next_out_y < self.out_h {
            let mapped = mapped_index(self.next_out_y, self.out_h, self.src_h);
            if mapped != src_y {
                break;
            }
            write_scaled_row(self.out, self.out_w, self.next_out_y, src_row, self.src_w);
            self.next_out_y += 1;
        }
    }
}

fn downscale_rgb(src: &[u8], src_w: u32, src_h: u32, out_w: u32, out_h: u32) -> Vec<u8> {
    let mut out = vec![0u8; out_w as usize * out_h as usize * 3];
    let row_bytes = src_w as usize * 3;
    for out_y in 0..out_h {
        let src_y = mapped_index(out_y, out_h, src_h);
        let start = src_y * row_bytes;
        write_scaled_row(
            &mut out,
            out_w,
            out_y,
            &src[start..start + row_bytes],
            src_w,
        );
    }
    out
}

fn rgba_to_rgb(pixels: &[u8]) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(pixels.len() / 4 * 3);
    for px in pixels.chunks_exact(4) {
        rgb.extend_from_slice(&px[..3]);
    }
    rgb
}

fn gray_to_rgb(pixels: &[u8]) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(pixels.len() * 3);
    for &gray in pixels {
        rgb.extend_from_slice(&[gray, gray, gray]);
    }
    rgb
}

fn decode_full(input: &[u8], format: Format, target: (u32, u32)) -> Result<Output, String> {
    let expected = match format {
        Format::Jpeg => ImageFormat::Jpeg,
        Format::Png => ImageFormat::Png,
        Format::Webp => ImageFormat::WebP,
    };
    let actual = image::guess_format(input).map_err(|err| format!("identify input: {err}"))?;
    if actual != expected {
        return Err(format!("input is {actual:?}, not {}", format.as_str()));
    }
    let img = image::load_from_memory_with_format(input, expected)
        .map_err(|err| format!("full decode: {err}"))?;
    let (src_w, src_h) = img.dimensions();
    let (out_w, out_h) = capped_dims(src_w, src_h, target);
    let rgb = img.into_rgb8().into_raw();
    let data = if (out_w, out_h) == (src_w, src_h) {
        rgb
    } else {
        downscale_rgb(&rgb, src_w, src_h, out_w, out_h)
    };
    Ok(Output {
        width: out_w,
        height: out_h,
        rgb: data,
    })
}

fn png_row_to_rgb(
    data: &[u8],
    color: PngColorType,
    src_w: u32,
    rgb: &mut Vec<u8>,
) -> Result<(), String> {
    let pixels = src_w as usize;
    let expected = match color {
        PngColorType::Grayscale => pixels,
        PngColorType::GrayscaleAlpha => pixels * 2,
        PngColorType::Rgb => pixels * 3,
        PngColorType::Rgba => pixels * 4,
        PngColorType::Indexed => return Err("indexed PNG was not expanded".into()),
    };
    if data.len() != expected {
        return Err(format!(
            "PNG row has {} bytes, expected {expected}",
            data.len()
        ));
    }
    rgb.clear();
    rgb.reserve(pixels * 3);
    match color {
        PngColorType::Rgb => rgb.extend_from_slice(data),
        PngColorType::Rgba => rgb.extend(data.chunks_exact(4).flat_map(|px| &px[..3])),
        PngColorType::Grayscale => {
            for &gray in data {
                rgb.extend_from_slice(&[gray, gray, gray]);
            }
        }
        PngColorType::GrayscaleAlpha => {
            for px in data.chunks_exact(2) {
                rgb.extend_from_slice(&[px[0], px[0], px[0]]);
            }
        }
        PngColorType::Indexed => {}
    }
    Ok(())
}

fn decode_png_stream(input: &[u8], target: (u32, u32)) -> Result<Output, String> {
    let mut decoder = png::Decoder::new(Cursor::new(input));
    decoder.set_transformations(Transformations::normalize_to_color8());
    let mut reader = decoder
        .read_info()
        .map_err(|err| format!("PNG info: {err}"))?;
    if reader.info().interlaced {
        return Err("interlaced PNG is not supported by the streaming probe".into());
    }
    let (src_w, src_h) = reader.info().size();
    let (color, bit_depth) = reader.output_color_type();
    if bit_depth != png::BitDepth::Eight {
        return Err(format!("PNG output is {bit_depth:?}, expected 8-bit"));
    }
    let (out_w, out_h) = capped_dims(src_w, src_h, target);
    let mut out = vec![0u8; out_w as usize * out_h as usize * 3];
    let mut rgb_row = Vec::new();
    let mut src_y = 0usize;
    let next_out_y = {
        let mut target = StreamTarget::new(&mut out, src_w, src_h, out_w, out_h);
        while let Some(row) = reader.next_row().map_err(|err| format!("PNG row: {err}"))? {
            png_row_to_rgb(row.data(), color, src_w, &mut rgb_row)?;
            target.push_row(src_y, &rgb_row);
            src_y += 1;
        }
        target.next_out_y
    };
    if src_y != src_h as usize || next_out_y != out_h {
        return Err(format!(
            "PNG stream ended at row {src_y}/{src_h}, output row {next_out_y}/{out_h}"
        ));
    }
    Ok(Output {
        width: out_w,
        height: out_h,
        rgb: out,
    })
}

fn decode_jpeg_dct_half(input: &[u8]) -> Result<Output, String> {
    let mut decoder = jpeg_decoder::Decoder::new(Cursor::new(input));
    decoder
        .read_info()
        .map_err(|err| format!("JPEG info: {err}"))?;
    let info = decoder.info().ok_or("JPEG header has no info")?;
    let half_w = (info.width / 2).max(1);
    let half_h = (info.height / 2).max(1);
    let (out_w, out_h) = decoder
        .scale(half_w, half_h)
        .map_err(|err| format!("JPEG half-scale: {err}"))?;
    let format = decoder
        .info()
        .ok_or("JPEG header has no pixel format")?
        .pixel_format;
    let pixels = decoder
        .decode()
        .map_err(|err| format!("JPEG decode: {err}"))?;
    let rgb = match format {
        PixelFormat::RGB24 => pixels,
        PixelFormat::L8 => gray_to_rgb(&pixels),
        other => return Err(format!("unsupported JPEG pixel format {other:?}")),
    };
    let (width, height) = (u32::from(out_w), u32::from(out_h));
    let expected = width as usize * height as usize * 3;
    if rgb.len() != expected {
        return Err(format!(
            "JPEG half-scale returned {} bytes, expected {expected}",
            rgb.len()
        ));
    }
    Ok(Output { width, height, rgb })
}

fn decode_jpeg_zune_scanline(input: &[u8], target: (u32, u32)) -> Result<Output, String> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(input), options);
    let mut session = decoder.scanline_output();
    match session
        .start()
        .map_err(|err| format!("zune JPEG info: {err}"))?
    {
        ScanlineStatus::Ready => {}
        _ => return Err("zune JPEG scanline session did not start".into()),
    }
    let row_bytes = session
        .output_row_bytes()
        .ok_or("zune JPEG has no output row size")?;
    if row_bytes % 3 != 0 {
        return Err(format!(
            "zune JPEG row is {row_bytes} bytes, expected RGB24"
        ));
    }
    let src_w = (row_bytes / 3) as u32;
    let src_h = u32::try_from(
        session
            .output_height()
            .ok_or("zune JPEG has no output height")?,
    )
    .map_err(|_| "zune JPEG height too large")?;
    let (out_w, out_h) = capped_dims(src_w, src_h, target);
    let mut out = vec![0u8; out_w as usize * out_h as usize * 3];
    let mut row = vec![0u8; row_bytes];
    let mut src_y = 0usize;
    let next_out_y = {
        let mut target = StreamTarget::new(&mut out, src_w, src_h, out_w, out_h);
        loop {
            match session
                .read_scanlines(&mut row, row_bytes)
                .map_err(|err| format!("zune JPEG scanline: {err}"))?
            {
                ScanlineReadStatus::RowsProcessed { rows: 0 } => {
                    return Err("zune JPEG scanline made no progress".into());
                }
                ScanlineReadStatus::RowsProcessed { rows } => {
                    for _ in 0..rows {
                        target.push_row(src_y, &row);
                        src_y += 1;
                    }
                }
                ScanlineReadStatus::Complete => break,
                ScanlineReadStatus::NeedMoreInput => {
                    return Err("zune JPEG scanline unexpectedly requested more input".into());
                }
                _ => return Err("zune JPEG returned an unknown scanline status".into()),
            }
        }
        target.next_out_y
    };
    match session
        .finish()
        .map_err(|err| format!("zune JPEG finish: {err}"))?
    {
        ScanlineStatus::Complete => {}
        _ => return Err("zune JPEG scanline session did not complete".into()),
    }
    if src_y != src_h as usize || next_out_y != out_h {
        return Err(format!(
            "zune JPEG stream ended at row {src_y}/{src_h}, output row {next_out_y}/{out_h}"
        ));
    }
    Ok(Output {
        width: out_w,
        height: out_h,
        rgb: out,
    })
}

fn decode_webp_image(input: &[u8], target: (u32, u32)) -> Result<Output, String> {
    let decoder =
        WebPDecoder::new(Cursor::new(input)).map_err(|err| format!("WebP info: {err}"))?;
    let (src_w, src_h) = decoder.dimensions();
    let color = decoder.color_type();
    let total = usize::try_from(decoder.total_bytes()).map_err(|_| "WebP size too large")?;
    let mut pixels = vec![0u8; total];
    decoder
        .read_image(&mut pixels)
        .map_err(|err| format!("WebP decode: {err}"))?;
    let rgb = match color {
        ImageColorType::Rgb8 => pixels,
        ImageColorType::Rgba8 => rgba_to_rgb(&pixels),
        other => return Err(format!("unsupported WebP color type {other:?}")),
    };
    let (out_w, out_h) = capped_dims(src_w, src_h, target);
    let data = if (out_w, out_h) == (src_w, src_h) {
        rgb
    } else {
        downscale_rgb(&rgb, src_w, src_h, out_w, out_h)
    };
    Ok(Output {
        width: out_w,
        height: out_h,
        rgb: data,
    })
}

fn run(args: &Args) -> Result<(), String> {
    let input = std::fs::read(&args.input)
        .map_err(|err| format!("read {}: {err}", args.input.display()))?;
    let output = match args.path {
        ProbePath::Full => decode_full(&input, args.format, args.target)?,
        ProbePath::PngRowStream => decode_png_stream(&input, args.target)?,
        ProbePath::JpegDctHalf => decode_jpeg_dct_half(&input)?,
        ProbePath::JpegZuneScanline => decode_jpeg_zune_scanline(&input, args.target)?,
        ProbePath::WebpImage => decode_webp_image(&input, args.target)?,
    };
    let peak = PEAK.load(Ordering::Relaxed);
    let live = LIVE.load(Ordering::Relaxed);
    let checksum = output.checksum();
    let input_sha256 = sha256_hex(&input);
    let result = serde_json::json!({
        "format": args.format.as_str(),
        "path": args.path.as_str(),
        "input": args.input.to_string_lossy(),
        "inputBytes": input.len(),
        "targetWidth": args.target.0,
        "targetHeight": args.target.1,
        "outputWidth": output.width,
        "outputHeight": output.height,
        "outputBytes": output.rgb.len(),
        "filter": "nearest",
        "checksum": checksum,
        "inputSha256": input_sha256,
        "peakLiveHeapBytes": peak,
        "currentLiveHeapBytes": live,
    });
    println!(
        "{}",
        serde_json::to_string(&result).map_err(|err| format!("JSON: {err}"))?
    );
    black_box(&output.rgb);
    Ok(())
}

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--help") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let args = match Args::parse() {
        Ok(args) => args,
        Err(err) => {
            eprintln!("host_decode_probe: {err}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("host_decode_probe: {err}");
            ExitCode::from(1)
        }
    }
}
