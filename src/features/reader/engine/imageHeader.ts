// Bounded header reader for the display formats the reader decodes: JPEG, PNG, and WebP.
// It returns the stored pixel size when orientation is missing or is 1 through 4. It returns
// null when the sides would swap, the header cannot be read, or the walk hits the byte cap
// before orientation is known. It does not decode pixels, and it does not use the recorded
// page size.

/** Bytes the header walk may read. A longer file is not scanned past this cap. */
export const HEADER_BYTE_CAP = 1024 * 1024;

/** Stored size the decode may use. Orientations that swap the sides are not returned. */
export type HeaderSize = { width: number; height: number };

/**
 * Reads the stored size from a JPEG, PNG, or WebP blob. Returns null when the decode must
 * fall back to the bitmap's own size.
 */
export async function readImageHeader(blob: Blob): Promise<HeaderSize | null> {
  const bytes = new Uint8Array(await blob.slice(0, HEADER_BYTE_CAP).arrayBuffer());
  const capped = blob.size > HEADER_BYTE_CAP;
  return parseImageHeader(bytes, capped);
}

/** Parses a header already limited to `HEADER_BYTE_CAP`. `capped` is true when the blob was longer. */
export function parseImageHeader(bytes: Uint8Array, capped: boolean): HeaderSize | null {
  if (isJpeg(bytes)) return jpegHeader(bytes, capped);
  if (isPng(bytes)) return pngHeader(bytes, capped);
  if (isWebp(bytes)) return webpHeader(bytes, capped);
  return null;
}

function isJpeg(bytes: Uint8Array): boolean {
  return bytes.length >= 2 && bytes[0] === 0xff && bytes[1] === 0xd8;
}

function isPng(bytes: Uint8Array): boolean {
  const sig = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
  return bytes.length >= 8 && sig.every((b, i) => bytes[i] === b);
}

function isWebp(bytes: Uint8Array): boolean {
  return bytes.length >= 12 && ascii(bytes, 0, 4) === "RIFF" && ascii(bytes, 8, 4) === "WEBP";
}

function jpegHeader(bytes: Uint8Array, capped: boolean): HeaderSize | null {
  let pos = 2;
  let size: HeaderSize | null = null;
  let orientation: number | null = null;
  while (pos + 1 < bytes.length) {
    const step = jpegStep(bytes, pos, orientation);
    if (step.kind === "bad") return null;
    // A capped slice can end inside a later segment. A short file cannot.
    if (step.kind === "short") return capped ? unfinished(size, orientation) : null;
    if (step.kind === "end") return finish(size, orientation ?? 1);
    if (step.size) size = step.size;
    if (step.orientation !== undefined) orientation = step.orientation;
    pos = step.pos;
  }
  return capped ? unfinished(size, orientation) : null;
}

type JpegStep =
  | { kind: "bad" }
  | { kind: "short" }
  | { kind: "end" }
  | { kind: "next"; pos: number; size?: HeaderSize; orientation?: number };

function jpegStep(bytes: Uint8Array, start: number, orientation: number | null): JpegStep {
  const markerAt = jpegMarker(bytes, start);
  if (typeof markerAt !== "object") return { kind: markerAt };
  if (markerAt.marker === 0xd9 || markerAt.marker === 0xda) return { kind: "end" };
  if (markerAt.marker === 0x01 || (markerAt.marker >= 0xd0 && markerAt.marker <= 0xd8)) {
    return { kind: "next", pos: markerAt.pos };
  }
  return jpegSegment(bytes, markerAt.pos, markerAt.marker, orientation);
}

function jpegMarker(bytes: Uint8Array, start: number): { marker: number; pos: number } | "bad" | "short" {
  let pos = start;
  if (bytes[pos] !== 0xff) return "bad";
  while (pos < bytes.length && bytes[pos] === 0xff) pos++;
  if (pos >= bytes.length) return "short";
  return { marker: bytes[pos], pos: pos + 1 };
}

function jpegSegment(bytes: Uint8Array, pos: number, marker: number, orientation: number | null): JpegStep {
  if (pos + 1 >= bytes.length) return { kind: "short" };
  const length = (bytes[pos] << 8) | bytes[pos + 1];
  if (length < 2 || pos + length > bytes.length) return { kind: "short" };
  const next: JpegStep = { kind: "next", pos: pos + length };
  const payload = pos + 2;
  const payloadLen = length - 2;
  if (marker === 0xe1 && orientation === null) {
    const read = exifOrientation(bytes, payload, payloadLen, true);
    if (read === "bad") return { kind: "bad" };
    if (read !== "absent") next.orientation = read;
  }
  if (!isSof(marker)) return next;
  const size = sofSize(bytes, payload, payloadLen);
  if (!size) return { kind: "bad" };
  next.size = size;
  return next;
}

function sofSize(bytes: Uint8Array, payload: number, payloadLen: number): HeaderSize | null {
  if (payloadLen < 5) return null;
  const height = (bytes[payload + 1] << 8) | bytes[payload + 2];
  const width = (bytes[payload + 3] << 8) | bytes[payload + 4];
  return checkedSize(width, height);
}

function pngHeader(bytes: Uint8Array, capped: boolean): HeaderSize | null {
  let pos = 8;
  const walk: PngWalk = { size: null, orientation: null, sawIhdr: false };
  while (pos + 8 <= bytes.length) {
    const step = pngStep(bytes, pos, walk);
    if (step === "bad") return null;
    // A capped slice can end inside a later chunk. A short file cannot.
    if (step === "short") return capped ? unfinished(walk.size, walk.orientation) : null;
    if (step === "end") return finish(walk.size, walk.orientation ?? 1);
    pos = step;
  }
  return capped ? unfinished(walk.size, walk.orientation) : null;
}

type PngWalk = { size: HeaderSize | null; orientation: number | null; sawIhdr: boolean };

/** Reads one PNG chunk. Returns the next offset, or why the walk must stop. */
function pngStep(bytes: Uint8Array, pos: number, walk: PngWalk): "bad" | "short" | "end" | number {
  const length = readU32(bytes, pos);
  const type = ascii(bytes, pos + 4, 4);
  const data = pos + 8;
  if (data + length + 4 > bytes.length) return "short";
  if (!applyPngChunk(bytes, type, data, length, walk)) return "bad";
  if (type === "IEND") return "end";
  return data + length + 4;
}

/** Records IHDR size and the first eXIf orientation. Returns false when the chunk is unusable. */
function applyPngChunk(
  bytes: Uint8Array,
  type: string,
  data: number,
  length: number,
  walk: PngWalk,
): boolean {
  if (!walk.sawIhdr) return readPngIhdr(bytes, type, data, length, walk);
  if (type !== "eXIf" || walk.orientation !== null) return true;
  const read = exifOrientation(bytes, data, length, false);
  if (read === "bad") return false;
  if (read !== "absent") walk.orientation = read;
  return true;
}

function readPngIhdr(
  bytes: Uint8Array,
  type: string,
  data: number,
  length: number,
  walk: PngWalk,
): boolean {
  if (type !== "IHDR" || length < 8) return false;
  const size = checkedSize(readU32(bytes, data), readU32(bytes, data + 4));
  if (!size) return false;
  walk.size = size;
  walk.sawIhdr = true;
  return true;
}

function webpHeader(bytes: Uint8Array, capped: boolean): HeaderSize | null {
  const walked = walkWebp(bytes);
  if (walked === null) return null;
  if (walked.short) return capped ? unfinished(walked.size, walked.orientation) : null;
  return webpEnd(walked, bytes.length, capped);
}

type WebpWalk = { size: HeaderSize | null; orientation: number | null; pos: number; short: boolean };

/** Walks WebP chunks until the header ends, a chunk is cut short, or a chunk is bad. */
function walkWebp(bytes: Uint8Array): WebpWalk | null {
  let pos = 12;
  let size: HeaderSize | null = null;
  let orientation: number | null = null;
  while (pos + 8 <= bytes.length) {
    const step = webpStep(bytes, pos, size, orientation);
    if (step === "bad") return null;
    if (step === "short") return { size, orientation, pos, short: true };
    if (step.size) size = step.size;
    if (step.orientation !== undefined) orientation = step.orientation;
    pos = step.pos;
  }
  return { size, orientation, pos, short: false };
}

function webpEnd(walked: WebpWalk, length: number, capped: boolean): HeaderSize | null {
  if (!walked.size) return null;
  if (!capped && walked.pos >= length) return finish(walked.size, walked.orientation ?? 1);
  return capped ? unfinished(walked.size, walked.orientation) : null;
}

function webpStep(
  bytes: Uint8Array,
  pos: number,
  size: HeaderSize | null,
  orientation: number | null,
): "bad" | "short" | { pos: number; size?: HeaderSize; orientation?: number } {
  const type = ascii(bytes, pos, 4);
  const length = readU32le(bytes, pos + 4);
  const data = pos + 8;
  if (data + length > bytes.length) return "short";
  const next = { pos: data + length + (length & 1) } as { pos: number; size?: HeaderSize; orientation?: number };
  const found = webpSize(type, bytes, data, length);
  if (found === "bad") return "bad";
  if (found && !size) next.size = found;
  if (type === "EXIF" && orientation === null) {
    const read = exifOrientation(bytes, data, length, false);
    if (read === "bad") return "bad";
    if (read !== "absent") next.orientation = read;
  }
  return next;
}

function webpSize(type: string, bytes: Uint8Array, data: number, length: number): HeaderSize | "bad" | null {
  if (type === "VP8 ") return vp8Size(bytes, data, length) ?? "bad";
  if (type === "VP8L") return vp8lSize(bytes, data, length) ?? "bad";
  if (type === "VP8X") return vp8xSize(bytes, data, length) ?? "bad";
  return null;
}

function vp8Size(bytes: Uint8Array, data: number, length: number): HeaderSize | null {
  if (length < 10) return null;
  if (bytes[data + 3] !== 0x9d || bytes[data + 4] !== 0x01 || bytes[data + 5] !== 0x2a) return null;
  const width = (bytes[data + 6] | (bytes[data + 7] << 8)) & 0x3fff;
  const height = (bytes[data + 8] | (bytes[data + 9] << 8)) & 0x3fff;
  return checkedSize(width, height);
}

function vp8lSize(bytes: Uint8Array, data: number, length: number): HeaderSize | null {
  if (length < 5 || bytes[data] !== 0x2f) return null;
  const bits = bytes[data + 1] | (bytes[data + 2] << 8) | (bytes[data + 3] << 16) | (bytes[data + 4] << 24);
  const width = (bits & 0x3fff) + 1;
  const height = ((bits >> 14) & 0x3fff) + 1;
  return checkedSize(width, height);
}

function vp8xSize(bytes: Uint8Array, data: number, length: number): HeaderSize | null {
  if (length < 10) return null;
  const width = 1 + (bytes[data + 4] | (bytes[data + 5] << 8) | (bytes[data + 6] << 16));
  const height = 1 + (bytes[data + 7] | (bytes[data + 8] << 8) | (bytes[data + 9] << 16));
  return checkedSize(width, height);
}

function exifOrientation(bytes: Uint8Array, start: number, length: number, jpegApp1: boolean): number | "absent" | "bad" {
  const block = tiffBlock(bytes, start, length, jpegApp1);
  if (block === "absent" || block === "bad") return block;
  return orientationTag(bytes, block.tiff, block.tiffLen, block.le);
}

function tiffBlock(
  bytes: Uint8Array,
  start: number,
  length: number,
  jpegApp1: boolean,
): { tiff: number; tiffLen: number; le: boolean } | "absent" | "bad" {
  let tiff = start;
  let tiffLen = length;
  if (hasExifPrefix(bytes, start, length)) {
    tiff = start + 6;
    tiffLen = length - 6;
  } else if (jpegApp1) {
    return "absent";
  }
  if (tiffLen < 8) return "bad";
  const le = bytes[tiff] === 0x49 && bytes[tiff + 1] === 0x49;
  const be = bytes[tiff] === 0x4d && bytes[tiff + 1] === 0x4d;
  if (!le && !be) return "bad";
  const magic = le ? u16(bytes, tiff + 2, le) : u16(bytes, tiff + 2, false);
  if (magic !== 42) return "bad";
  return { tiff, tiffLen, le };
}

function hasExifPrefix(bytes: Uint8Array, start: number, length: number): boolean {
  return length >= 6 && ascii(bytes, start, 4) === "Exif" && bytes[start + 4] === 0 && bytes[start + 5] === 0;
}

function orientationTag(bytes: Uint8Array, tiff: number, tiffLen: number, le: boolean): number | "absent" | "bad" {
  const ifd = le ? readU32le(bytes, tiff + 4) : readU32(bytes, tiff + 4);
  if (ifd + 2 > tiffLen) return "bad";
  const count = u16(bytes, tiff + ifd, le);
  for (let i = 0; i < count; i++) {
    const entry = tiff + ifd + 2 + i * 12;
    if (entry + 12 > tiff + tiffLen) return "bad";
    if (u16(bytes, entry, le) !== 0x0112) continue;
    const componentCount = le ? readU32le(bytes, entry + 4) : readU32(bytes, entry + 4);
    if (u16(bytes, entry + 2, le) !== 3 || componentCount !== 1) return "bad";
    return u16(bytes, entry + 8, le);
  }
  return "absent";
}

function u16(bytes: Uint8Array, start: number, le: boolean): number {
  return le ? bytes[start] | (bytes[start + 1] << 8) : (bytes[start] << 8) | bytes[start + 1];
}

function finish(size: HeaderSize | null, orientation: number): HeaderSize | null {
  if (!size) return null;
  if (orientation < 1 || orientation > 8) return null;
  if (orientation >= 5) return null;
  return size;
}

/** A capped walk that stops early. Unknown orientation cannot be treated as upright. */
function unfinished(size: HeaderSize | null, orientation: number | null): HeaderSize | null {
  if (orientation === null) return null;
  return finish(size, orientation);
}

function checkedSize(width: number, height: number): HeaderSize | null {
  if (!Number.isInteger(width) || !Number.isInteger(height) || width < 1 || height < 1) return null;
  return { width, height };
}

function isSof(marker: number): boolean {
  return marker >= 0xc0 && marker <= 0xcf && marker !== 0xc4 && marker !== 0xc8 && marker !== 0xcc;
}

function ascii(bytes: Uint8Array, start: number, length: number): string {
  let out = "";
  for (let i = 0; i < length; i++) out += String.fromCodePoint(bytes[start + i] ?? 0);
  return out;
}

function readU32(bytes: Uint8Array, start: number): number {
  return ((bytes[start] << 24) | (bytes[start + 1] << 16) | (bytes[start + 2] << 8) | bytes[start + 3]) >>> 0;
}

function readU32le(bytes: Uint8Array, start: number): number {
  return (bytes[start] | (bytes[start + 1] << 8) | (bytes[start + 2] << 16) | (bytes[start + 3] << 24)) >>> 0;
}
