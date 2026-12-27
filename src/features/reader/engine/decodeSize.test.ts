import { describe, expect, it } from "vitest";
import { textureWidth } from "./compose";
import { allowanceBox, decodeSize, ZOOM_ALLOWANCE } from "./decodeSize";
import { textureHeight } from "./texSize";

const GPU = 16384;

function box(aspect: number, maxTex = GPU, allowance = ZOOM_ALLOWANCE) {
  return allowanceBox(aspect, maxTex, allowance);
}

describe("decodeSize", () => {
  it("exports the confirmed allowance as the only factor", () => {
    expect(ZOOM_ALLOWANCE).toBe(4);
  });

  it("leaves a scan unchanged when it already fits the allowance", () => {
    const allow = box(1);
    expect(decodeSize(1000, 1400, 1, GPU)).toEqual({ width: 1000, height: 1400 });
    expect(decodeSize(4960, 7016, 1, GPU)).toEqual({ width: 4960, height: 7016 });
    expect(4960).toBeLessThanOrEqual(allow.width);
    expect(7016).toBeLessThanOrEqual(allow.height);
  });

  it("scales the worked table from the allowance constant", () => {
    const square = box(1);
    expect(square).toEqual({ width: ZOOM_ALLOWANCE * 2048, height: ZOOM_ALLOWANCE * 2048 });
    expect(decodeSize(10000, 14000, 1, GPU)).toEqual({ width: 5851, height: square.height });

    const landscapeTexH = textureHeight({ boxAspect: 0.5, maxTex: GPU, devicePixelHeight: Number.POSITIVE_INFINITY });
    const landscape = box(0.5);
    expect(landscapeTexH).toBeLessThan(2048);
    expect(landscape).toEqual({
      width: ZOOM_ALLOWANCE * textureWidth(landscapeTexH, 0.5),
      height: ZOOM_ALLOWANCE * landscapeTexH,
    });
    expect(decodeSize(12000, 8000, 0.5, GPU)).toEqual({ width: 8688, height: landscape.height });
  });

  it("scales both mixed-aspect PDF rows that still meet the import limits", () => {
    const wide = box(0.125);
    expect(decodeSize(2000, 4000, 0.125, GPU)).toEqual({ width: 1448, height: wide.height });
    const tall = box(8);
    expect(decodeSize(2000, 4000, 8, GPU)).toEqual({ width: tall.width, height: 2048 });
  });

  it("keeps a letterboxed page's own aspect when that aspect differs from the box", () => {
    const size = decodeSize(8000, 2000, 1, GPU);
    expect(size.width).toBeLessThanOrEqual(box(1).width);
    expect(size.height).toBeLessThanOrEqual(box(1).height);
    expect(size.width / size.height).toBeCloseTo(4, 2);
    expect(size.width).toBeLessThanOrEqual(8000);
    expect(size.height).toBeLessThanOrEqual(2000);
  });

  it("follows a second allowance value", () => {
    const half = decodeSize(10000, 14000, 1, GPU, 2);
    const full = decodeSize(10000, 14000, 1, GPU, ZOOM_ALLOWANCE);
    expect(half.height).toBe(box(1, GPU, 2).height);
    expect(half.height).toBeLessThan(full.height);
  });

  it("lowers the allowance when the GPU limit lowers the texture", () => {
    const open = decodeSize(10000, 14000, 1, GPU);
    const tight = decodeSize(10000, 14000, 1, 1024);
    expect(box(1, 1024).height).toBe(ZOOM_ALLOWANCE * 1024);
    expect(tight.height).toBe(box(1, 1024).height);
    expect(tight.height).toBeLessThan(open.height);
  });

  it("never returns a size larger than the source", () => {
    const size = decodeSize(10, 20, 1, GPU);
    expect(size.width).toBeLessThanOrEqual(10);
    expect(size.height).toBeLessThanOrEqual(20);
  });
});
