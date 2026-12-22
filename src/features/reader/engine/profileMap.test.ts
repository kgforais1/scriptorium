import { describe, expect, it } from "vitest";
import { computeCamera } from "./camera";
import { createGeometryBuffer, createProfileBuffer, writeProfileSlot, writeStackSlot } from "./corners";
import { NU, makeBook, restProfile } from "./geometry";
import {
  boxMatrix,
  canvasScale,
  imageBoxToPageBox,
  pageBoxMetrics,
  profilePoint,
} from "./profileMap";

const W = 1000, H = 800;
const book = makeBook(1.4, 12);
const cam = computeCamera(W, H, book, 18);
const target = { VP: cam.VP, w: W, h: H };
const scale = { x: 1, y: 1 };

function buffers() {
  const corners = createGeometryBuffer();
  const profile = createProfileBuffer();
  writeStackSlot(corners, 0, 4, restProfile(book, 8), -1, book, target);
  writeStackSlot(corners, 1, 5, restProfile(book, 14), 1, book, target);
  writeProfileSlot(profile, 0, 4, restProfile(book, 8), -1, book, target);
  writeProfileSlot(profile, 1, 5, restProfile(book, 14), 1, book, target);
  return { corners, profile };
}

/** Projects one profile column straight through the camera, in world space. */
function projected(
  profile: ReturnType<typeof restProfile>,
  index: number,
  top: boolean,
  side: 1 | -1 = 1,
) {
  const { VP } = target;
  const x = side * profile.X[index], y = (top ? 1 : -1) * book.H / 2, z = profile.Z[index];
  const cx = VP[0] * x + VP[4] * y + VP[8] * z + VP[12];
  const cy = VP[1] * x + VP[5] * y + VP[9] * z + VP[13];
  const cw = VP[3] * x + VP[7] * y + VP[11] * z + VP[15] || 1;
  return { x: ((cx / cw) * 0.5 + 0.5) * W, y: (1 - ((cy / cw) * 0.5 + 0.5)) * H };
}

describe("canvasScale", () => {
  it("reads the canvas ratio, so a capped DPR does not leak in", () => {
    // The renderer caps the drawing buffer at 2x even when devicePixelRatio is 3.
    expect(canvasScale(600, 400, 300, 200)).toEqual({ x: 2, y: 2 });
    expect(canvasScale(600, 400, 0, 0)).toEqual({ x: 1, y: 1 });
  });
});

describe("profilePoint", () => {
  const { profile } = buffers();
  const expectPoint = (actual: { x: number; y: number }, expected: { x: number; y: number }) => {
    expect(actual.x).toBeCloseTo(expected.x, 3);
    expect(actual.y).toBeCloseTo(expected.y, 3);
  };

  it("maps U from each page's own reading edge, left page reversed", () => {
    const left = restProfile(book, 8);
    // Left slot: U = 0 is the outer edge (column NU - 1), U = 1 the gutter (column 0).
    expectPoint(profilePoint(profile, 0, 0, 0, scale), projected(left, NU - 1, true, -1));
    expectPoint(profilePoint(profile, 0, 1, 0, scale), projected(left, 0, true, -1));
    expectPoint(profilePoint(profile, 0, 1, 1, scale), projected(left, 0, false, -1));
    // Right slot: U = 0 is the gutter, U = 1 the outer edge.
    const right = restProfile(book, 14);
    expectPoint(profilePoint(profile, 1, 0, 0, scale), projected(right, 0, true));
    expectPoint(profilePoint(profile, 1, 1, 0, scale), projected(right, NU - 1, true));
  });

  it("is exact at a sample column and linear between columns", () => {
    const left = restProfile(book, 8);
    const column = 17;
    const u = column / (NU - 1);
    expectPoint(profilePoint(profile, 0, u, 0, scale), projected(left, NU - 1 - column, true, -1));
    const between = profilePoint(profile, 0, (column + 0.5) / (NU - 1), 0, scale);
    const a = projected(left, NU - 1 - column, true, -1);
    const b = projected(left, NU - 2 - column, true, -1);
    expect(between.x).toBeCloseTo((a.x + b.x) / 2, 3);
    expect(between.y).toBeCloseTo((a.y + b.y) / 2, 3);
  });

  it("holds the page edges for out-of-range U instead of extrapolating", () => {
    for (const slot of [0, 1]) {
      expectPoint(profilePoint(profile, slot, -0.5, 0.5, scale), profilePoint(profile, slot, 0, 0.5, scale));
      expectPoint(profilePoint(profile, slot, 1.5, 0.5, scale), profilePoint(profile, slot, 1, 0.5, scale));
    }
  });

  it("divides by the canvas scale", () => {
    const point = profilePoint(profile, 1, 0.5, 0.5, { x: 2, y: 4 });
    const one = profilePoint(profile, 1, 0.5, 0.5, { x: 1, y: 1 });
    expect(point.x).toBeCloseTo(one.x / 2, 5);
    expect(point.y).toBeCloseTo(one.y / 4, 5);
  });
});

describe("pageBoxMetrics", () => {
  it("takes the mean of opposite projected edges", () => {
    const { corners } = buffers();
    const metric = pageBoxMetrics(corners, 0, scale);
    const o = 1;
    const p = (k: number) => ({ x: corners[o + 2 * k], y: corners[o + 2 * k + 1] });
    const [tl, tr, br, bl] = [p(0), p(1), p(2), p(3)];
    const width = (Math.hypot(tr.x - tl.x, tr.y - tl.y) + Math.hypot(br.x - bl.x, br.y - bl.y)) / 2;
    expect(metric.width).toBeCloseTo(width, 5);
    expect(metric.height).toBeGreaterThan(0);
  });
});

describe("imageBoxToPageBox", () => {
  it("applies a non-zero fit offset on letterboxed pages", () => {
    // A tall scan pillarboxes inside a wider box: f.x > 0.
    const tall = imageBoxToPageBox([0.1, 0.2, 0.3, 0.4], 100, 300, 1.4);
    const tallFit = (1 - 1.4 / 3) / 2;
    expect(tall[0]).toBeGreaterThan(0.1);
    expect(tall[0]).toBeCloseTo(tallFit + 0.1 * (1.4 / 3), 5);
    expect(tall[1]).toBeCloseTo(0.2, 5);
    // A wide scan letterboxes: f.y > 0.
    const wide = imageBoxToPageBox([0.1, 0.2, 0.3, 0.4], 300, 100, 1.4);
    expect(wide[0]).toBeCloseTo(0.1, 5);
    expect(wide[1]).toBeGreaterThan(0.2);
  });
});

describe("boxMatrix", () => {
  it("maps the local box onto the three projected corners", () => {
    const tl = { x: 5, y: 6 }, tr = { x: 15, y: 8 }, bl = { x: 3, y: 26 };
    const [a, b, c, d, e, f] = boxMatrix(10, 20, tl, tr, bl);
    const at = (x: number, y: number) => ({ x: a * x + c * y + e, y: b * x + d * y + f });
    expect(at(0, 0)).toEqual(tl);
    expect(at(10, 0)).toEqual(tr);
    expect(at(0, 20)).toEqual(bl);
  });

  it("avoids a division by zero on a degenerate box", () => {
    const m = boxMatrix(0, 0, { x: 1, y: 2 }, { x: 1, y: 2 }, { x: 1, y: 2 });
    expect(m.every(Number.isFinite)).toBe(true);
  });
});
