import { vi } from "vitest";

/** OffscreenCanvas stub that records the scaled size and returns `scaled`. */
export function stubScaleCanvas(scaled: { width: number; height: number }) {
  vi.stubGlobal("OffscreenCanvas", class {
    width: number;
    height: number;
    constructor(width: number, height: number) {
      this.width = width;
      this.height = height;
      scaled.width = width;
      scaled.height = height;
    }
    getContext() {
      return { imageSmoothingQuality: "low", drawImage: vi.fn() };
    }
    transferToImageBitmap() {
      return scaled;
    }
  });
}

/** Minimal baseline JPEG bytes with the given stored size. */
export function jpegBytes(width: number, height: number): Uint8Array<ArrayBuffer> {
  return Uint8Array.from([
    0xff, 0xd8, 0xff, 0xc0, 0x00, 0x0b, 0x08,
    (height >> 8) & 0xff, height & 0xff, (width >> 8) & 0xff, width & 0xff,
    0x01, 0x01, 0x11, 0x00, 0xff, 0xda, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3f, 0x00,
  ]);
}
