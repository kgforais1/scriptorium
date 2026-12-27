// Capped decode shared by the main thread and the worker. The header size chooses the
// resize target. A missing header, a rejected resize, or a webview that ignores the resize
// falls back to the bitmap's own size and one scale. The saved file is not rewritten.

import { decodeSize } from "./decodeSize";
import { readImageHeader, type HeaderSize } from "./imageHeader";

/** Limits the allowance needs. Page 1 omits the box aspect until its own size is known. */
export type DecodeLimits = { maxTex: number; boxAspect?: number };

/** `createImageBitmap`, including the resize options the cap may pass. */
export type BitmapDecode = (blob: Blob, options?: ImageBitmapOptions) => Promise<ImageBitmap>;

/**
 * Decodes `blob` at the allowance size when the header can be read. The returned bitmap is
 * closed by the caller. An abort closes it here and rethrows.
 */
export async function decodeCapped(
  blob: Blob,
  limits: DecodeLimits,
  signal: AbortSignal,
  createBitmap: BitmapDecode = (source, options) => createImageBitmap(source, options),
): Promise<ImageBitmap> {
  const header = await readImageHeader(blob);
  signal.throwIfAborted();
  const bitmap = await decodeBitmap(blob, header, limits, signal, createBitmap);
  return finishDecode(bitmap, header, limits, signal);
}

async function decodeBitmap(
  blob: Blob,
  header: HeaderSize | null,
  limits: DecodeLimits,
  signal: AbortSignal,
  createBitmap: BitmapDecode,
): Promise<ImageBitmap> {
  const target = headerTarget(header, limits);
  if (!header || !target || (target.width === header.width && target.height === header.height)) {
    return createBitmap(blob);
  }
  try {
    return await createBitmap(blob, { resizeWidth: target.width, resizeHeight: target.height, resizeQuality: "high" });
  } catch (err) {
    // An abort is not a resize rejection. Retrying would decode the scan again.
    if (signal.aborted) throw err;
    // A webview can reject the resize. Decode the scan and scale it below.
    return createBitmap(blob);
  }
}

function headerTarget(header: HeaderSize | null, limits: DecodeLimits): { width: number; height: number } | null {
  if (!header) return null;
  const boxAspect = limits.boxAspect ?? header.height / header.width;
  return decodeSize(header.width, header.height, boxAspect, limits.maxTex);
}

async function finishDecode(
  bitmap: ImageBitmap,
  header: HeaderSize | null,
  limits: DecodeLimits,
  signal: AbortSignal,
): Promise<ImageBitmap> {
  if (signal.aborted) {
    bitmap.close();
    signal.throwIfAborted();
  }
  const boxAspect = limits.boxAspect ?? (header ? header.height / header.width : bitmap.height / bitmap.width);
  const target = decodeSize(bitmap.width, bitmap.height, boxAspect, limits.maxTex);
  if (bitmap.width <= target.width && bitmap.height <= target.height) return bitmap;
  const scaled = await scaleBitmap(bitmap, target.width, target.height);
  if (!scaled) {
    // The page can still open with the full bitmap, unless the decode was aborted.
    if (signal.aborted) {
      bitmap.close();
      signal.throwIfAborted();
    }
    return bitmap;
  }
  bitmap.close();
  if (signal.aborted) {
    scaled.close();
    signal.throwIfAborted();
  }
  return scaled;
}

/** Draws `bitmap` at one scale. Returns null when the smaller bitmap cannot be allocated. */
async function scaleBitmap(bitmap: ImageBitmap, width: number, height: number): Promise<ImageBitmap | null> {
  try {
    const canvas = drawingCanvas(width, height);
    if (!canvas) return null;
    canvas.ctx.imageSmoothingQuality = "high";
    canvas.ctx.drawImage(bitmap, 0, 0, width, height);
    return await canvas.bitmap();
  } catch {
    return null;
  }
}

function drawingCanvas(width: number, height: number): {
  ctx: Pick<CanvasRenderingContext2D, "drawImage" | "imageSmoothingQuality">;
  bitmap(): Promise<ImageBitmap>;
} | null {
  if (typeof OffscreenCanvas === "function") {
    const canvas = new OffscreenCanvas(width, height);
    const ctx = canvas.getContext("2d");
    if (!ctx) return null;
    return { ctx, bitmap: async () => canvas.transferToImageBitmap() };
  }
  if (typeof document === "undefined") return null;
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;
  return { ctx, bitmap: () => createImageBitmap(canvas) };
}
