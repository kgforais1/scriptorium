// Decode allowance for a page scan. A scan larger than ZOOM_ALLOWANCE times the largest
// page texture the budget and the GPU allow is scaled down to that box. A scan that already
// fits stays at its saved size. The saved file is not rewritten. The current window height
// is left out, so a small window does not throw away pixels a larger window would use.

import { textureWidth } from "./compose";
import { textureHeight } from "./texSize";

/** Later zoom the decode keeps pixels for. The owner confirmed 4. */
export const ZOOM_ALLOWANCE = 4;

/** A pixel size. */
export type DecodeTarget = { width: number; height: number };

/**
 * The allowance box for a page-box aspect and a GPU limit. `allowance` defaults to
 * `ZOOM_ALLOWANCE` so a test can change the factor without editing the constant.
 */
export function allowanceBox(boxAspect: number, maxTex: number, allowance: number = ZOOM_ALLOWANCE): DecodeTarget {
  const texH = textureHeight({ boxAspect, maxTex, devicePixelHeight: Number.POSITIVE_INFINITY });
  const texW = textureWidth(texH, boxAspect);
  return { width: allowance * texW, height: allowance * texH };
}

/**
 * The size a scan of `srcW` by `srcH` decodes to. The result keeps the source aspect, is never
 * larger than the source, and is never cropped. `boxAspect` is the page box, height over width.
 */
export function decodeSize(
  srcW: number,
  srcH: number,
  boxAspect: number,
  maxTex: number,
  allowance: number = ZOOM_ALLOWANCE,
): DecodeTarget {
  const box = allowanceBox(boxAspect, maxTex, allowance);
  if (srcW <= box.width && srcH <= box.height) return { width: srcW, height: srcH };
  const scale = Math.min(box.width / srcW, box.height / srcH);
  let width = Math.max(1, Math.round(srcW * scale));
  let height = Math.max(1, Math.round(srcH * scale));
  if (width > box.width) {
    width = box.width;
    height = Math.max(1, Math.round((width * srcH) / srcW));
  }
  if (height > box.height) {
    height = box.height;
    width = Math.max(1, Math.round((height * srcW) / srcH));
  }
  return { width: Math.min(width, srcW), height: Math.min(height, srcH) };
}
