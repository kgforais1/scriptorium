import { afterEach, describe, expect, it, vi } from "vitest";
import { decodeCapped } from "./decodeCap";
import { decodeSize } from "./decodeSize";

afterEach(() => vi.unstubAllGlobals());

const GPU = 16384;

function blobOf(bytes: Uint8Array): Blob {
  return new Blob([bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer]);
}

function jpeg(width: number, height: number, orientation?: number): Uint8Array {
  const parts: number[] = [0xff, 0xd8];
  if (orientation !== undefined) {
    const tiff = [
      0x49, 0x49, 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, 0x01, 0x00,
      0x12, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, orientation, 0x00, 0x00, 0x00,
      0x00, 0x00, 0x00, 0x00,
    ];
    const payload = [0x45, 0x78, 0x69, 0x66, 0x00, 0x00, ...tiff];
    const len = payload.length + 2;
    parts.push(0xff, 0xe1, (len >> 8) & 0xff, len & 0xff, ...payload);
  }
  parts.push(
    0xff, 0xc0, 0x00, 0x0b, 0x08,
    (height >> 8) & 0xff, height & 0xff, (width >> 8) & 0xff, width & 0xff,
    0x01, 0x01, 0x11, 0x00, 0xff, 0xda, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3f, 0x00,
  );
  return Uint8Array.from(parts);
}

function png(width: number, height: number, orientation: number): Blob {
  const bytes = new Uint8Array(8 + 25 + 12 + orientationTiff(orientation).length + 12);
  bytes.set([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  writeChunk(bytes, 8, "IHDR", ihdr(width, height));
  writeChunk(bytes, 33, "eXIf", orientationTiff(orientation));
  writeChunk(bytes, 33 + 12 + orientationTiff(orientation).length, "IEND", new Uint8Array());
  return new Blob([bytes]);
}

function webp(width: number, height: number, orientation: number): Blob {
  const exif = orientationTiff(orientation);
  const payload = 4 + 8 + 10 + 8 + exif.length + (exif.length & 1);
  const bytes = new Uint8Array(8 + payload);
  bytes.set([0x52, 0x49, 0x46, 0x46], 0);
  const size = payload;
  bytes[4] = size & 0xff;
  bytes[5] = (size >> 8) & 0xff;
  bytes[8] = 0x57;
  bytes[9] = 0x45;
  bytes[10] = 0x42;
  bytes[11] = 0x50;
  bytes.set([0x56, 0x50, 0x38, 0x58], 12);
  bytes[16] = 10;
  const w = width - 1;
  const h = height - 1;
  bytes[24] = w & 0xff;
  bytes[25] = (w >> 8) & 0xff;
  bytes[27] = h & 0xff;
  bytes[28] = (h >> 8) & 0xff;
  bytes.set([0x45, 0x58, 0x49, 0x46], 30);
  bytes[34] = exif.length;
  bytes.set(exif, 38);
  return new Blob([bytes]);
}

function ihdr(width: number, height: number): Uint8Array {
  const data = new Uint8Array(13);
  data[0] = (width >>> 24) & 0xff;
  data[1] = (width >>> 16) & 0xff;
  data[2] = (width >>> 8) & 0xff;
  data[3] = width & 0xff;
  data[4] = (height >>> 24) & 0xff;
  data[5] = (height >>> 16) & 0xff;
  data[6] = (height >>> 8) & 0xff;
  data[7] = height & 0xff;
  return data;
}

function orientationTiff(orientation: number): Uint8Array {
  return Uint8Array.from([
    0x49, 0x49, 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, 0x01, 0x00,
    0x12, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, orientation, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00,
  ]);
}

function writeChunk(bytes: Uint8Array, start: number, type: string, data: Uint8Array): void {
  bytes[start] = (data.length >>> 24) & 0xff;
  bytes[start + 1] = (data.length >>> 16) & 0xff;
  bytes[start + 2] = (data.length >>> 8) & 0xff;
  bytes[start + 3] = data.length & 0xff;
  for (let i = 0; i < 4; i++) bytes[start + 4 + i] = type.codePointAt(i) ?? 0;
  bytes.set(data, start + 8);
}

function bitmap(width: number, height: number) {
  return { width, height, close: vi.fn() } as unknown as ImageBitmap;
}

function stubScale() {
  vi.stubGlobal("OffscreenCanvas", class {
    width: number;
    height: number;
    constructor(width: number, height: number) {
      this.width = width;
      this.height = height;
    }
    getContext() {
      return { imageSmoothingQuality: "low", drawImage: vi.fn() };
    }
    transferToImageBitmap() {
      return bitmap(this.width, this.height);
    }
  });
}

describe("decodeCapped", () => {
  it("decodes a page under the cap at its saved size", async () => {
    const create = vi.fn(async () => bitmap(100, 140));
    const out = await decodeCapped(blobOf(jpeg(100, 140)), { maxTex: GPU, boxAspect: 1 }, new AbortController().signal, create);
    expect(create).toHaveBeenCalledWith(expect.any(Blob));
    expect(create.mock.calls[0]).toHaveLength(1);
    expect(out).toMatchObject({ width: 100, height: 140 });
  });

  it("asks for the capped size when the page is over the allowance", async () => {
    const target = decodeSize(10000, 14000, 1, GPU);
    const create = vi.fn(async (_blob: Blob, options?: ImageBitmapOptions) => bitmap(options?.resizeWidth ?? 10000, options?.resizeHeight ?? 14000));
    const out = await decodeCapped(blobOf(jpeg(10000, 14000)), { maxTex: GPU, boxAspect: 1 }, new AbortController().signal, create);
    expect(create).toHaveBeenCalledWith(expect.any(Blob), { resizeWidth: target.width, resizeHeight: target.height, resizeQuality: "high" });
    expect(out).toMatchObject({ width: target.width, height: target.height });
  });

  it("scales a bitmap the webview left larger than the target", async () => {
    stubScale();
    const target = decodeSize(10000, 14000, 1, GPU);
    const full = bitmap(10000, 14000);
    const create = vi.fn(async () => full);
    const out = await decodeCapped(blobOf(jpeg(10000, 14000)), { maxTex: GPU, boxAspect: 1 }, new AbortController().signal, create);
    expect(full.close).toHaveBeenCalled();
    expect(out).toMatchObject({ width: target.width, height: target.height });
  });

  it("decodes without resize options when the resize request rejects, then scales", async () => {
    stubScale();
    const target = decodeSize(10000, 14000, 1, GPU);
    const create = vi.fn(async (_blob: Blob, options?: ImageBitmapOptions) => {
      if (options) throw new Error("resize rejected");
      return bitmap(10000, 14000);
    });
    const out = await decodeCapped(blobOf(jpeg(10000, 14000)), { maxTex: GPU, boxAspect: 1 }, new AbortController().signal, create);
    expect(create).toHaveBeenCalledTimes(2);
    expect(out).toMatchObject({ width: target.width, height: target.height });
  });

  it("keeps the full bitmap when the capped bitmap cannot be allocated", async () => {
    const full = bitmap(10000, 14000);
    const create = vi.fn(async () => full);
    const out = await decodeCapped(blobOf(jpeg(10000, 14000)), { maxTex: GPU, boxAspect: 1 }, new AbortController().signal, create);
    expect(out).toBe(full);
    expect(full.close).not.toHaveBeenCalled();
  });

  it("keeps the full bitmap when drawing the capped size throws", async () => {
    vi.stubGlobal("OffscreenCanvas", class {
      width: number;
      height: number;
      constructor(width: number, height: number) {
        this.width = width;
        this.height = height;
      }
      getContext() {
        return {
          imageSmoothingQuality: "low",
          drawImage() {
            throw new Error("allocation failed");
          },
        };
      }
      transferToImageBitmap() {
        throw new Error("unused");
      }
    });
    const full = bitmap(10000, 14000);
    const create = vi.fn(async () => full);
    const out = await decodeCapped(blobOf(jpeg(10000, 14000)), { maxTex: GPU, boxAspect: 1 }, new AbortController().signal, create);
    expect(out).toBe(full);
    expect(full.close).not.toHaveBeenCalled();
  });

  it("fails when the full decode rejects", async () => {
    const create = vi.fn(async () => {
      throw new Error("decode failed");
    });
    await expect(decodeCapped(blobOf(jpeg(100, 140)), { maxTex: GPU, boxAspect: 1 }, new AbortController().signal, create)).rejects.toThrow("decode failed");
  });

  it("closes the bitmap when the decode is aborted", async () => {
    const ac = new AbortController();
    const full = bitmap(100, 140);
    const create = vi.fn(async () => {
      ac.abort();
      return full;
    });
    await expect(decodeCapped(blobOf(jpeg(100, 140)), { maxTex: GPU, boxAspect: 1 }, ac.signal, create)).rejects.toBeTruthy();
    expect(full.close).toHaveBeenCalled();
  });

  it("closes the full bitmap when allocation fails and the decode is aborted", async () => {
    const ac = new AbortController();
    const full = bitmap(10000, 14000);
    const create = vi.fn(async () => {
      ac.abort();
      return full;
    });
    await expect(decodeCapped(blobOf(jpeg(10000, 14000)), { maxTex: GPU, boxAspect: 1 }, ac.signal, create)).rejects.toBeTruthy();
    expect(full.close).toHaveBeenCalled();
  });

  it("closes the full bitmap when scaling throws after the decode is aborted", async () => {
    const ac = new AbortController();
    const reason = new Error("aborted during scale");
    vi.stubGlobal("OffscreenCanvas", class {
      width = 0;
      height = 0;
      constructor() {
        ac.abort(reason);
        throw new Error("allocation failed");
      }
    });
    const full = bitmap(10000, 14000);
    const create = vi.fn(async () => full);
    await expect(decodeCapped(blobOf(jpeg(10000, 14000)), { maxTex: GPU, boxAspect: 1 }, ac.signal, create)).rejects.toBe(reason);
    expect(full.close).toHaveBeenCalledTimes(1);
  });

  it("rejects with the abort reason when a resize rejection follows cancellation", async () => {
    const ac = new AbortController();
    const reason = new Error("aborted during resize");
    const create = vi.fn(async (_blob: Blob, options?: ImageBitmapOptions) => {
      if (!options) throw new Error("unexpected plain decode");
      ac.abort(reason);
      throw new Error("resize rejected");
    });
    await expect(decodeCapped(blobOf(jpeg(10000, 14000)), { maxTex: GPU, boxAspect: 1 }, ac.signal, create)).rejects.toBe(reason);
    expect(create).toHaveBeenCalledTimes(1);
  });

  it("uses the file aspect when the book box is not known yet", async () => {
    const aspect = 8000 / 12000;
    const target = decodeSize(12000, 8000, aspect, GPU);
    const create = vi.fn(async (_blob: Blob, options?: ImageBitmapOptions) => bitmap(options?.resizeWidth ?? 12000, options?.resizeHeight ?? 8000));
    const out = await decodeCapped(blobOf(jpeg(12000, 8000)), { maxTex: GPU }, new AbortController().signal, create);
    expect(create).toHaveBeenCalledWith(expect.any(Blob), { resizeWidth: target.width, resizeHeight: target.height, resizeQuality: "high" });
    expect(out.width / out.height).toBeCloseTo(12000 / 8000, 2);
  });

  it("keeps the file aspect when the recorded size would have been square", async () => {
    const target = decodeSize(10000, 14000, 1, GPU);
    const create = vi.fn(async (_blob: Blob, options?: ImageBitmapOptions) => bitmap(options?.resizeWidth ?? 10000, options?.resizeHeight ?? 14000));
    const out = await decodeCapped(blobOf(jpeg(10000, 14000)), { maxTex: GPU, boxAspect: 1 }, new AbortController().signal, create);
    expect(out.width).toBe(target.width);
    expect(out.height).toBe(target.height);
    expect(out.width).not.toBe(out.height);
  });

  it("does not pass both resize fields for orientation 6, and keeps the unresized aspect", async () => {
    const cases = [
      blobOf(jpeg(10000, 14000, 6)),
      png(10000, 14000, 6),
      webp(10000, 14000, 6),
    ];
    stubScale();
    for (const blob of cases) {
      const create = vi.fn(async () => bitmap(14000, 10000));
      const out = await decodeCapped(blob, { maxTex: GPU, boxAspect: 1 }, new AbortController().signal, create);
      expect(create.mock.calls[0]).toHaveLength(1);
      expect(out.width / out.height).toBeCloseTo(14000 / 10000, 2);
      const capped = decodeSize(14000, 10000, 1, GPU);
      expect(out.width).toBe(capped.width);
      expect(out.height).toBe(capped.height);
    }
  });
});
