import { describe, expect, it } from "vitest";
import { HEADER_BYTE_CAP, parseImageHeader, readImageHeader } from "./imageHeader";

function jpeg(width: number, height: number, orientation?: number, pad = 0): Uint8Array {
  const parts: number[] = [0xff, 0xd8];
  if (orientation !== undefined) parts.push(...app1(orientation));
  if (pad > 0) {
    const len = pad + 2;
    parts.push(0xff, 0xe2, (len >> 8) & 0xff, len & 0xff);
    for (let i = 0; i < pad; i++) parts.push(0);
  }
  parts.push(
    0xff, 0xc0, 0x00, 0x0b, 0x08, (height >> 8) & 0xff, height & 0xff, (width >> 8) & 0xff, width & 0xff, 0x01, 0x01, 0x11, 0x00,
    0xff, 0xda, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3f, 0x00,
  );
  return Uint8Array.from(parts);
}

function app1(orientation: number): number[] {
  const tiff = [
    0x49, 0x49, 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00,
    0x01, 0x00,
    0x12, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, orientation, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00,
  ];
  const payload = [0x45, 0x78, 0x69, 0x66, 0x00, 0x00, ...tiff];
  const len = payload.length + 2;
  return [0xff, 0xe1, (len >> 8) & 0xff, len & 0xff, ...payload];
}

function png(width: number, height: number, orientation?: number): Uint8Array {
  const ihdr = new Uint8Array(13);
  writeU32(ihdr, 0, width);
  writeU32(ihdr, 4, height);
  const chunks = [chunk("IHDR", ihdr)];
  if (orientation !== undefined) chunks.push(chunk("eXIf", tiff(orientation)));
  chunks.push(chunk("IEND", new Uint8Array()));
  return concat([Uint8Array.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), ...chunks]);
}

function webpVp8(width: number, height: number): Uint8Array {
  const payload = new Uint8Array(10);
  payload[3] = 0x9d;
  payload[4] = 0x01;
  payload[5] = 0x2a;
  payload[6] = width & 0xff;
  payload[7] = (width >> 8) & 0x3f;
  payload[8] = height & 0xff;
  payload[9] = (height >> 8) & 0x3f;
  return riff([["VP8 ", payload]]);
}

function webpVp8l(width: number, height: number): Uint8Array {
  const bits = (width - 1) | ((height - 1) << 14);
  const payload = Uint8Array.from([0x2f, bits & 0xff, (bits >> 8) & 0xff, (bits >> 16) & 0xff, (bits >> 24) & 0xff]);
  return riff([["VP8L", payload]]);
}

function webpVp8x(width: number, height: number, orientation?: number): Uint8Array {
  const payload = new Uint8Array(10);
  const w = width - 1;
  const h = height - 1;
  payload[4] = w & 0xff;
  payload[5] = (w >> 8) & 0xff;
  payload[6] = (w >> 16) & 0xff;
  payload[7] = h & 0xff;
  payload[8] = (h >> 8) & 0xff;
  payload[9] = (h >> 16) & 0xff;
  const chunks: [string, Uint8Array][] = [["VP8X", payload]];
  if (orientation !== undefined) chunks.push(["EXIF", tiff(orientation)]);
  return riff(chunks);
}

function tiff(orientation: number): Uint8Array {
  return Uint8Array.from([
    0x49, 0x49, 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00,
    0x01, 0x00,
    0x12, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, orientation, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00,
  ]);
}

function chunk(type: string, data: Uint8Array): Uint8Array {
  const out = new Uint8Array(12 + data.length);
  writeU32(out, 0, data.length);
  for (let i = 0; i < 4; i++) out[4 + i] = type.codePointAt(i) ?? 0;
  out.set(data, 8);
  return out;
}

function riff(chunks: [string, Uint8Array][]): Uint8Array {
  const body: Uint8Array[] = [];
  for (const [type, data] of chunks) {
    const head = new Uint8Array(8);
    for (let i = 0; i < 4; i++) head[i] = type.codePointAt(i) ?? 0;
    head[4] = data.length & 0xff;
    head[5] = (data.length >> 8) & 0xff;
    head[6] = (data.length >> 16) & 0xff;
    head[7] = (data.length >> 24) & 0xff;
    body.push(head, data);
    if (data.length & 1) body.push(Uint8Array.of(0));
  }
  const payload = concat(body);
  const out = new Uint8Array(12 + payload.length);
  out.set([0x52, 0x49, 0x46, 0x46], 0);
  const size = 4 + payload.length;
  out[4] = size & 0xff;
  out[5] = (size >> 8) & 0xff;
  out[6] = (size >> 16) & 0xff;
  out[7] = (size >> 24) & 0xff;
  out.set([0x57, 0x45, 0x42, 0x50], 8);
  out.set(payload, 12);
  return out;
}

function concat(parts: Uint8Array[]): Uint8Array {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let pos = 0;
  for (const part of parts) {
    out.set(part, pos);
    pos += part.length;
  }
  return out;
}

function writeU32(bytes: Uint8Array, start: number, value: number): void {
  bytes[start] = (value >>> 24) & 0xff;
  bytes[start + 1] = (value >>> 16) & 0xff;
  bytes[start + 2] = (value >>> 8) & 0xff;
  bytes[start + 3] = value & 0xff;
}

describe("parseImageHeader", () => {
  it("reads JPEG, PNG, and WebP sizes when orientation is missing or upright", () => {
    expect(parseImageHeader(jpeg(10000, 14000), false)).toEqual({ width: 10000, height: 14000 });
    expect(parseImageHeader(jpeg(40, 30, 1), false)).toEqual({ width: 40, height: 30 });
    expect(parseImageHeader(jpeg(40, 30, 3), false)).toEqual({ width: 40, height: 30 });
    expect(parseImageHeader(png(80, 60), false)).toEqual({ width: 80, height: 60 });
    expect(parseImageHeader(png(80, 60, 1), false)).toEqual({ width: 80, height: 60 });
    expect(parseImageHeader(webpVp8(32, 24), false)).toEqual({ width: 32, height: 24 });
    expect(parseImageHeader(webpVp8l(18, 12), false)).toEqual({ width: 18, height: 12 });
    expect(parseImageHeader(webpVp8x(50, 40), false)).toEqual({ width: 50, height: 40 });
    expect(parseImageHeader(webpVp8x(50, 40, 4), false)).toEqual({ width: 50, height: 40 });
  });

  it("reads a JPEG size after a large APP segment", () => {
    expect(parseImageHeader(jpeg(120, 90, undefined, 2000), false)).toEqual({ width: 120, height: 90 });
  });

  it("returns null for orientation 5 through 8, a bad tag, and a truncated header", () => {
    expect(parseImageHeader(jpeg(100, 40, 6), false)).toBeNull();
    expect(parseImageHeader(png(100, 40, 6), false)).toBeNull();
    expect(parseImageHeader(webpVp8x(100, 40, 6), false)).toBeNull();
    expect(parseImageHeader(jpeg(100, 40, 9), false)).toBeNull();
    expect(parseImageHeader(jpeg(100, 40).slice(0, 4), false)).toBeNull();
    expect(parseImageHeader(Uint8Array.from([0, 1, 2, 3]), false)).toBeNull();
    const badExif = jpeg(100, 40, 1);
    // The APP1 payload starts after SOI and the marker. Break the TIFF byte order.
    badExif[12] = 0;
    expect(parseImageHeader(badExif, false)).toBeNull();
    // IHDR is intact, then an eXIf chunk claims more bytes than the file holds.
    const truncated = png(100, 40);
    const cut = new Uint8Array(truncated.length + 12);
    cut.set(truncated.subarray(0, truncated.length - 12));
    cut.set([0, 0, 0, 32, 0x65, 0x58, 0x49, 0x66], truncated.length - 12);
    expect(parseImageHeader(cut, false)).toBeNull();
    expect(parseImageHeader(png(100, 40).subarray(0, 33), false)).toBeNull();
    expect(parseImageHeader(jpeg(100, 40).subarray(0, 15), false)).toBeNull();
  });

  it("keeps a known size when a later chunk crosses the byte cap", async () => {
    const pngBytes = png(100, 40, 1);
    const idat = new Uint8Array(HEADER_BYTE_CAP);
    const bigPng = new Uint8Array(pngBytes.length + 12 + idat.length);
    bigPng.set(pngBytes.subarray(0, pngBytes.length - 12));
    const idatAt = pngBytes.length - 12;
    bigPng.set([0, 0, 0, 0, 0x49, 0x44, 0x41, 0x54], idatAt);
    bigPng[idatAt] = (idat.length >>> 24) & 0xff;
    bigPng[idatAt + 1] = (idat.length >>> 16) & 0xff;
    bigPng[idatAt + 2] = (idat.length >>> 8) & 0xff;
    bigPng[idatAt + 3] = idat.length & 0xff;
    bigPng.set(idat, idatAt + 8);
    expect(bigPng.length).toBeGreaterThan(HEADER_BYTE_CAP);
    expect(await readImageHeader(new Blob([bigPng]))).toEqual({ width: 100, height: 40 });

    const jpegHead = jpeg(100, 40, 1);
    const bigJpeg = new Uint8Array(HEADER_BYTE_CAP + 64);
    // Drop the trailing start-of-scan so a later APP segment can cross the cap.
    bigJpeg.set(jpegHead.subarray(0, jpegHead.length - 10));
    let pos = jpegHead.length - 10;
    while (pos + 8 < HEADER_BYTE_CAP) {
      bigJpeg[pos] = 0xff;
      bigJpeg[pos + 1] = 0xe2;
      bigJpeg[pos + 2] = 0x00;
      bigJpeg[pos + 3] = 0x04;
      pos += 6;
    }
    // The next APP segment starts before the cap and its declared length crosses it.
    bigJpeg[pos] = 0xff;
    bigJpeg[pos + 1] = 0xe2;
    bigJpeg[pos + 2] = 0xff;
    bigJpeg[pos + 3] = 0xff;
    expect(await readImageHeader(new Blob([bigJpeg]))).toEqual({ width: 100, height: 40 });

    const webpHead = webpVp8x(50, 40, 1);
    const bigWebp = new Uint8Array(HEADER_BYTE_CAP + 64);
    bigWebp.set(webpHead);
    const chunkAt = webpHead.length;
    bigWebp.set([0x4a, 0x55, 0x4e, 0x4b], chunkAt);
    const payload = HEADER_BYTE_CAP;
    bigWebp[chunkAt + 4] = payload & 0xff;
    bigWebp[chunkAt + 5] = (payload >> 8) & 0xff;
    bigWebp[chunkAt + 6] = (payload >> 16) & 0xff;
    bigWebp[chunkAt + 7] = (payload >> 24) & 0xff;
    expect(bigWebp.length).toBeGreaterThan(HEADER_BYTE_CAP);
    expect(await readImageHeader(new Blob([bigWebp]))).toEqual({ width: 50, height: 40 });
  });

  it("returns null when the byte cap is hit before orientation is known", async () => {
    const big = new Uint8Array(HEADER_BYTE_CAP + 32);
    big[0] = 0xff;
    big[1] = 0xd8;
    let pos = 2;
    // APP segments fill the cap before any start-of-frame or EXIF block.
    while (pos + 6 < HEADER_BYTE_CAP) {
      big[pos] = 0xff;
      big[pos + 1] = 0xe2;
      big[pos + 2] = 0x00;
      big[pos + 3] = 0x04;
      pos += 6;
    }
    big.set(jpeg(10, 10).slice(2), HEADER_BYTE_CAP);
    const blob = new Blob([big]);
    expect(blob.size).toBeGreaterThan(HEADER_BYTE_CAP);
    expect(await readImageHeader(blob)).toBeNull();
  });
});
