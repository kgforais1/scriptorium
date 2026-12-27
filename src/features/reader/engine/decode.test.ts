import { afterEach, describe, expect, it, vi } from "vitest";
import { composePage, decodePage, decodeRaw } from "./decode";

afterEach(() => vi.unstubAllGlobals());

const src = { url: "asset://x/p0.jpg", width: 100, height: 140 };
const limits = { maxTex: 16384 };

function stubImage(width: number, height: number) {
  const bitmap = { width, height, close: vi.fn() };
  vi.stubGlobal("createImageBitmap", vi.fn(async () => bitmap));
  return bitmap;
}

describe("decodeRaw", () => {
  it("fetches, decodes, and reports the size", async () => {
    const bitmap = stubImage(100, 140);
    vi.stubGlobal("fetch", vi.fn(async () => ({ ok: true, blob: async () => new Blob(["x"]) })));
    const page = await decodeRaw(src, new AbortController().signal, limits);
    expect(page).toEqual({ bitmap, width: 100, height: 140, composed: false });
  });

  it("rejects on a bad status without leaking the path", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => ({ ok: false, status: 404 })));
    const err = await decodeRaw(src, new AbortController().signal, limits).catch((e: Error) => e);
    expect((err as Error).message).toBe("page fetch failed: HTTP 404");
  });

  it("closes the bitmap and rejects when aborted during decode", async () => {
    const ac = new AbortController();
    const bitmap = { width: 1, height: 1, close: vi.fn() };
    vi.stubGlobal("fetch", vi.fn(async () => ({ ok: true, blob: async () => new Blob(["x"]) })));
    vi.stubGlobal("createImageBitmap", vi.fn(async () => {
      ac.abort();
      return bitmap;
    }));
    await expect(decodeRaw(src, ac.signal, limits)).rejects.toBeTruthy();
    expect(bitmap.close).toHaveBeenCalled();
  });

  it("scales a page when the webview ignores the resize options", async () => {
    const scaled = { width: 1, height: 1, close: vi.fn() };
    const full = { width: 10000, height: 14000, close: vi.fn() };
    vi.stubGlobal("fetch", vi.fn(async () => ({ ok: true, blob: async () => new Blob([jpegBytes(10000, 14000).buffer as ArrayBuffer]) })));
    vi.stubGlobal("createImageBitmap", vi.fn(async () => full));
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
    const page = await decodeRaw(src, new AbortController().signal, { maxTex: 16384, boxAspect: 1 });
    expect(full.close).toHaveBeenCalled();
    expect(page.bitmap).toBe(scaled);
  });

  it("keeps the file aspect when the recorded size is square", async () => {
    const recorded = { url: src.url, width: 10000, height: 10000 };
    const create = vi.fn(async (_blob: Blob, options?: ImageBitmapOptions) => ({
      width: options?.resizeWidth ?? 10000,
      height: options?.resizeHeight ?? 14000,
      close: vi.fn(),
    }));
    vi.stubGlobal("fetch", vi.fn(async () => ({ ok: true, blob: async () => new Blob([jpegBytes(10000, 14000).buffer as ArrayBuffer]) })));
    vi.stubGlobal("createImageBitmap", create);
    const page = await decodeRaw(recorded, new AbortController().signal, { maxTex: 16384, boxAspect: 1 });
    expect(page.width).not.toBe(page.height);
    expect(page.width / page.height).toBeCloseTo(10000 / 14000, 2);
  });

  it("decodes without resize options when the resize request rejects", async () => {
    const scaled = { width: 1, height: 1, close: vi.fn() };
    const full = { width: 10000, height: 14000, close: vi.fn() };
    const create = vi.fn(async (_blob: Blob, options?: ImageBitmapOptions) => {
      if (options) throw new Error("resize rejected");
      return full;
    });
    vi.stubGlobal("fetch", vi.fn(async () => ({ ok: true, blob: async () => new Blob([jpegBytes(10000, 14000).buffer as ArrayBuffer]) })));
    vi.stubGlobal("createImageBitmap", create);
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
    const page = await decodeRaw(src, new AbortController().signal, { maxTex: 16384, boxAspect: 1 });
    expect(create).toHaveBeenCalledTimes(2);
    expect(page.bitmap).toBe(scaled);
  });
});

function jpegBytes(width: number, height: number): Uint8Array {
  return Uint8Array.from([
    0xff, 0xd8, 0xff, 0xc0, 0x00, 0x0b, 0x08,
    (height >> 8) & 0xff, height & 0xff, (width >> 8) & 0xff, width & 0xff,
    0x01, 0x01, 0x11, 0x00, 0xff, 0xda, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3f, 0x00,
  ]);
}

function stubCanvas() {
  const ctx = { fillStyle: "", fillRect: vi.fn(), drawImage: vi.fn(), imageSmoothingQuality: "" };
  const canvas = { width: 0, height: 0, getContext: () => ctx };
  vi.stubGlobal("document", { createElement: () => canvas });
  return { ctx, canvas };
}

describe("decodePage", () => {
  it("is the main-thread decoder: it returns the raw scan for the compose target", async () => {
    const bitmap = stubImage(100, 140);
    vi.stubGlobal("fetch", vi.fn(async () => ({ ok: true, blob: async () => new Blob(["x"]) })));
    const page = await decodePage(src, { boxAspect: 1.4, texH: 512, maxTex: 16384, paper: [1, 1, 1] }, new AbortController().signal);
    expect(page).toEqual({ bitmap, width: 100, height: 140, composed: false });
  });
});

describe("composePage", () => {
  it("makes a 4 px paper square when there is no page", () => {
    const { ctx, canvas } = stubCanvas();
    composePage(null, 1.4, 2048, [1, 0.5, 0]);
    expect([canvas.width, canvas.height]).toEqual([4, 4]);
    expect(ctx.fillStyle).toBe("rgb(255,128,0)");
    expect(ctx.drawImage).not.toHaveBeenCalled();
  });

  it("clamps out-of-range paper channels", () => {
    const { ctx } = stubCanvas();
    composePage(null, 1.4, 4, [2, -1, 0.2]);
    expect(ctx.fillStyle).toBe("rgb(255,0,51)");
  });

  it("letterboxes the scan inside a page box at texture size", () => {
    const { ctx, canvas } = stubCanvas();
    const bitmap = { close: vi.fn() } as unknown as ImageBitmap;
    // A wide scan (200 x 100) in a 1.0-aspect box is centred with bands above and below.
    composePage({ bitmap, width: 200, height: 100, composed: false }, 1, 1000, [1, 1, 1]);
    expect([canvas.width, canvas.height]).toEqual([1000, 1000]);
    expect(ctx.drawImage).toHaveBeenCalledWith(bitmap, 0, 250, 1000, 500);
  });
});
