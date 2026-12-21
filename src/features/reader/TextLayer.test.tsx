// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { BookView, TextLayerPageView } from "../../lib/bookTypes";

// React only treats `act` as the test scope when the environment says so.
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const api = vi.hoisted(() => ({
  textLayer: vi.fn(),
  onOcrProgress: vi.fn(),
  onOcrState: vi.fn(),
  onTextChanged: vi.fn(),
}));
vi.mock("../../lib/api", () => api);

import { TextLayer, type TextLayerMarks } from "./TextLayer";
import { computeCamera } from "./engine/camera";
import {
  GEOMETRY_STRIDE,
  createGeometryBuffer,
  createProfileBuffer,
  writeProfileSlot,
  writeStackSlot,
  type GeometryFrame,
} from "./engine/corners";
import { makeBook, restProfile } from "./engine/geometry";
import { pageBoxMetrics, profilePoint } from "./engine/profileMap";
import type { GeometryFrameHandle } from "./useGeometryFrame";

const PAGE = { width: 200, height: 300 };
const BUFFER_W = 800, BUFFER_H = 600;
const CSS_W = 400, CSS_H = 300;

function book(pages = [PAGE, PAGE]): BookView {
  return {
    id: "b",
    title: "Book",
    root: "/r",
    lastReadPage: 0,
    saveSeq: 0,
    pages: pages.map((size, index) => ({ path: `/r/${index}.png`, pageLabel: null, ...size })),
  };
}

function frameFor(slots: [number, number], leaf = -1): GeometryFrame {
  const engineBook = makeBook(PAGE.height / PAGE.width, 10);
  const camera = computeCamera(BUFFER_W, BUFFER_H, engineBook, 18);
  const target = { VP: camera.VP, w: BUFFER_W, h: BUFFER_H };
  const left = restProfile(engineBook, 8);
  const right = restProfile(engineBook, 12);
  const corners = createGeometryBuffer();
  const profile = createProfileBuffer();
  writeStackSlot(corners, 0, slots[0], left, -1, engineBook, target);
  writeStackSlot(corners, 1, slots[1], right, 1, engineBook, target);
  writeProfileSlot(profile, 0, slots[0], left, -1, engineBook, target);
  writeProfileSlot(profile, 1, slots[1], right, 1, engineBook, target);
  corners[2 * GEOMETRY_STRIDE] = leaf;
  return { corners, profile };
}

type Handle = GeometryFrameHandle & { publish: (frame: GeometryFrame) => void };

function geometryHandle(): Handle {
  const frame = { current: null as GeometryFrame | null };
  const listeners = new Set<() => void>();
  const publish = (next: GeometryFrame) => {
    frame.current = next;
    for (const listener of listeners) listener();
  };
  return {
    frame,
    publish,
    onGeometry: publish,
    subscribe: (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
}

function canvasRef() {
  const canvas = document.createElement("canvas");
  canvas.width = BUFFER_W;
  canvas.height = BUFFER_H;
  Object.defineProperty(canvas, "clientWidth", { value: CSS_W, configurable: true });
  Object.defineProperty(canvas, "clientHeight", { value: CSS_H, configurable: true });
  return { current: canvas };
}

function view(overrides: Partial<TextLayerPageView> = {}): TextLayerPageView {
  return {
    page: 0,
    pageRevision: "page:0",
    source: "ocr",
    text: "One two",
    lines: [
      {
        index: 0,
        bbox: [0.1, 0.1, 0.8, 0.2],
        words: [
          { text: "One", bbox: [0.1, 0.1, 0.3, 0.2] },
          { text: "two", bbox: [0.5, 0.1, 0.3, 0.2] },
        ],
      },
    ],
    ...overrides,
  };
}

type Overrides = Partial<Parameters<typeof TextLayer>[0]>;

let container: HTMLDivElement;
let root: Root;
let geometry: Handle;
let canvas: ReturnType<typeof canvasRef>;
let frames: FrameRequestCallback[] = [];

function render(overrides: Overrides = {}) {
  act(() =>
    root.render(
      <TextLayer
        book={book()}
        canvasRef={canvas}
        geometry={geometry}
        pages={[0, 1]}
        ready
        turning={false}
        selectText={false}
        {...overrides}
      />,
    ),
  );
}

function mount(overrides: Overrides = {}) {
  geometry = geometryHandle();
  canvas = canvasRef();
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  render(overrides);
}

function flush() {
  return act(async () => {
    for (let i = 0; i < 6; i += 1) {
      await Promise.resolve();
    }
  });
}

function runFrames() {
  act(() => {
    const queued = frames;
    frames = [];
    for (const callback of queued) callback(0);
  });
}

function matrixOf(element: HTMLElement): number[] {
  const match = /^matrix\(([^)]+)\)$/.exec(element.style.transform);
  if (!match) throw new Error(`no matrix on ${element.outerHTML}`);
  return match[1].split(",").map(Number);
}

const layer = () => container.querySelector<HTMLElement>(".reader__text-layer")!;
const words = () => [...container.querySelectorAll<HTMLElement>(".reader__text-layer-word")];
const runs = () => [...container.querySelectorAll<HTMLElement>(".reader__text-layer-run")];
const blocks = () => [...container.querySelectorAll<HTMLElement>(".reader__text-layer-block")];
const fallbacks = () => [...container.querySelectorAll<HTMLElement>(".reader__text-layer-fallback")];

function mockLayers(build: (page: number) => Partial<TextLayerPageView> = () => ({})) {
  api.textLayer.mockImplementation((_root: string, page: number) =>
    Promise.resolve(view({ page, pageRevision: `page:${page}`, ...build(page) })),
  );
}

beforeEach(() => {
  frames = [];
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
    frames.push(callback);
    return frames.length;
  });
  vi.stubGlobal("cancelAnimationFrame", vi.fn());
  Object.values(api).forEach((fn) => fn.mockReset());
  api.onOcrProgress.mockResolvedValue(vi.fn());
  api.onOcrState.mockResolvedValue(vi.fn());
  api.onTextChanged.mockResolvedValue(vi.fn());
  api.textLayer.mockImplementation((_root: string, page: number) =>
    Promise.resolve(view({ page, pageRevision: `page:${page}` })),
  );
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
  vi.unstubAllGlobals();
});

describe("TextLayer visibility", () => {
  it("shows an idle open book from a first publish that landed before mount", async () => {
    mockLayers(() => ({
      lines: [
        {
          index: 0,
          bbox: [0.1, 0.1, 0.8, 0.1],
          words: [{ text: "w", bbox: [0.1, 0.1, 0.2, 0.1] }],
        },
      ],
    }));
    geometry = geometryHandle();
    geometry.publish(frameFor([0, 1]));
    canvas = canvasRef();
    container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    render();

    await flush();
    runFrames();

    expect(layer().dataset.visible).toBe("true");
    expect(words()).toHaveLength(2);
    expect(matrixOf(words()[0]).every(Number.isFinite)).toBe(true);
  });

  it("hides during a turn, a peek, and a fade, and re-shows marks at peek end", async () => {
    const marks: TextLayerMarks = {
      active: [{ page: 0, pageRevision: "page:0", line: 0, wordStart: 0, wordEnd: 0 }],
    };
    mount({ marks });
    await flush();
    geometry.publish(frameFor([0, 1]));
    runFrames();
    expect(layer().dataset.visible).toBe("true");
    expect(words()[0].classList.contains("reader__text-layer-word--mark")).toBe(true);

    // A fade: turning is true while slot 2 is already unused.
    render({ marks, turning: true });
    expect(layer().dataset.visible).toBe("false");

    // A peek: turning stays false, but the leaf's face is written to slot 2.
    render({ marks, turning: false });
    geometry.publish(frameFor([0, 1], 3));
    expect(layer().dataset.visible).toBe("false");

    // Peek end republishes slot 2 as unused; onChange may dedupe, so the publish is the cue.
    geometry.publish(frameFor([0, 1], -1));
    runFrames();
    expect(layer().dataset.visible).toBe("true");
    expect(words()[0].classList.contains("reader__text-layer-word--mark")).toBe(true);
  });
});

describe("TextLayer mapping", () => {
  it("maps both slots through their own profile and the page fit rect", async () => {
    vi.stubGlobal("devicePixelRatio", 3);
    mockLayers((page) => ({
      lines: [
        {
          index: 0,
          bbox: [0, 0, 1, 1],
          words: [{ text: page === 0 ? "L" : "R", bbox: [0, 0, 1, 1] }],
        },
      ],
    }));
    mount({ book: book([PAGE, { width: 300, height: 100 }]) });
    const frame = frameFor([0, 1]);
    geometry.publish(frame);
    await flush();
    runFrames();

    const spans = words();
    expect(spans).toHaveLength(2);
    const scale = { x: BUFFER_W / CSS_W, y: BUFFER_H / CSS_H };
    const leftBox = pageBoxMetrics(frame.corners, 0, scale);
    const rightBox = pageBoxMetrics(frame.corners, 1, scale);
    // Both pages read left-to-right on screen: the left page is not mirrored.
    expect(matrixOf(spans[0])[0]).toBeGreaterThan(0);
    expect(matrixOf(spans[1])[0]).toBeGreaterThan(0);
    // The canvas scale is 2 (the renderer's cap), not devicePixelRatio 3.
    const expected = profilePoint(frame.profile, 0, 0, 0, scale);
    const [a, b, , , e, f] = matrixOf(spans[0]);
    expect(e).toBeCloseTo(expected.x, 3);
    expect(f).toBeCloseTo(expected.y, 3);
    expect(Number.isFinite(a) && Number.isFinite(b)).toBe(true);
    // A full-image word uses the whole page box.
    expect(Number.parseFloat(spans[0].style.width)).toBeCloseTo(leftBox.width, 2);
    // Page 1's scan is wider than the box, so it is letterboxed: its height shrinks.
    expect(Number.parseFloat(spans[1].style.height)).toBeLessThan(rightBox.height);
  });
});

describe("TextLayer DOM model", () => {
  it("keeps boxed words, unboxed runs, and plain lines in original order", async () => {
    mockLayers(() => ({
      text: "A B C D E",
      lines: [
        {
          index: 0,
          bbox: [0.1, 0.1, 0.8, 0.2],
          words: [
            { text: "A", bbox: [0.1, 0.1, 0.1, 0.1] },
            { text: "B", bbox: null },
            { text: "C", bbox: null },
            { text: "D", bbox: [0.6, 0.1, 0.1, 0.1] },
            { text: "E", bbox: null },
          ],
        },
        { index: 1, bbox: null, words: [{ text: "F", bbox: null }] },
        { index: 2, bbox: null, words: [] },
      ],
    }));
    mount({ pages: [0] });
    geometry.publish(frameFor([0, 1]));
    await flush();
    runFrames();

    expect(words().map((span) => [span.dataset.line, span.dataset.word])).toEqual([
      ["0", "0"],
      ["0", "3"],
    ]);
    expect(runs()).toHaveLength(2);
    expect(runs()[0].textContent).toBe("B C ");
    // Two runs partition the line box in order: equal widths, the second further right.
    expect(Number.parseFloat(runs()[0].style.width)).toBeCloseTo(
      Number.parseFloat(runs()[1].style.width),
      3,
    );
    expect(matrixOf(runs()[1])[4]).toBeGreaterThan(matrixOf(runs()[0])[4]);
    expect(blocks().map((block) => block.dataset.line)).toEqual(["1", "2"]);
    expect(blocks()[1].querySelector("br")).not.toBeNull();
    // Boxless lines get distinct page bands, so their blocks do not stack.
    expect(matrixOf(blocks()[0])[5]).not.toBeCloseTo(matrixOf(blocks()[1])[5], 3);
    expect(container.querySelector(".reader__text-layer-page")?.textContent).toBe("A B C D EF");
  });

  it("falls back to one full-page block when no word has a box, and renders nothing for an empty layer", async () => {
    mockLayers(() => ({
      text: "Hello world",
      lines: [
        {
          index: 0,
          bbox: null,
          words: [
            { text: "Hello", bbox: null },
            { text: "world", bbox: null },
          ],
        },
      ],
    }));
    mount({ pages: [0] });
    geometry.publish(frameFor([0, 1]));
    await flush();
    runFrames();

    expect(words()).toHaveLength(0);
    expect(blocks()).toHaveLength(0);
    expect(fallbacks()).toHaveLength(1);
    expect(fallbacks()[0].textContent).toBe("Hello world");
    expect(matrixOf(fallbacks()[0]).every(Number.isFinite)).toBe(true);

    // The page file is rewritten to an empty layer; the same-instance event refreshes it.
    api.textLayer.mockResolvedValue(view({ text: "", lines: [] }));
    const changed = api.onTextChanged.mock.calls[0][0] as (event: unknown) => void;
    act(() =>
      changed({ root: "/r", page: 0, revision: "r", pageRevision: "page:empty" }),
    );
    await flush();
    runFrames();
    expect(fallbacks()).toHaveLength(0);
  });
});

describe("TextLayer fallback fitting", () => {
  it("grows a dense fallback past the page height so no line is clipped", async () => {
    const dense = Array.from(
      { length: 120 },
      (_, index) => `line ${index} ${"word ".repeat(12).trim()}`,
    ).join("\n");
    mockLayers(() => ({
      text: dense,
      lines: [{ index: 0, bbox: null, words: [{ text: "x", bbox: null }] }],
    }));
    mount({ pages: [0] });
    const frame = frameFor([0, 1]);
    geometry.publish(frame);
    await flush();
    runFrames();

    const fallback = fallbacks()[0];
    const pageBox = pageBoxMetrics(frame.corners, 0, {
      x: BUFFER_W / CSS_W,
      y: BUFFER_H / CSS_H,
    });
    expect(Number.parseFloat(fallback.style.height)).toBeGreaterThan(pageBox.height);
    expect(matrixOf(fallback).every(Number.isFinite)).toBe(true);
  });

  it("counts wide glyphs as a full em, so CJK wraps taller than ASCII", async () => {
    const line = (ch: string) => ch.repeat(30);
    mockLayers((page) => ({
      text: Array.from({ length: 60 }, () => line(page === 0 ? "a" : "漢")).join("\n"),
      lines: [{ index: 0, bbox: null, words: [{ text: "x", bbox: null }] }],
    }));
    mount({ pages: [0, 1] });
    geometry.publish(frameFor([0, 1]));
    await flush();
    runFrames();

    const [ascii, cjk] = fallbacks();
    expect(Number.parseFloat(cjk.style.height)).toBeGreaterThan(
      Number.parseFloat(ascii.style.height) * 1.5,
    );
  });
});

describe("TextLayer marks", () => {
  it("styles only marks that match the page revision and in-range words", async () => {
    mockLayers(() => ({
      lines: [
        {
          index: 0,
          bbox: [0.1, 0.1, 0.8, 0.1],
          words: [{ text: "moved", bbox: [0.4, 0.1, 0.2, 0.1] }],
        },
        {
          index: 1,
          bbox: [0.1, 0.3, 0.8, 0.1],
          words: [
            { text: "split", bbox: [0.1, 0.3, 0.2, 0.1] },
            { text: "words", bbox: [0.4, 0.3, 0.2, 0.1] },
          ],
        },
        {
          index: 2,
          bbox: [0.1, 0.5, 0.8, 0.1],
          words: [{ text: "merged", bbox: [0.1, 0.5, 0.4, 0.1] }],
        },
        {
          index: 3,
          bbox: [0.1, 0.7, 0.8, 0.1],
          words: [{ text: "stale", bbox: [0.1, 0.7, 0.2, 0.1] }],
        },
      ],
    }));
    const marks: TextLayerMarks = {
      active: [
        { page: 0, pageRevision: "page:0", line: 0, wordStart: 0, wordEnd: 0 },
        { page: 0, pageRevision: "page:0", line: 1, wordStart: 0, wordEnd: 0 },
        { page: 0, pageRevision: "page:0", line: 99, wordStart: 0, wordEnd: 0 },
        { page: 0, pageRevision: "page:0", line: 0, wordStart: 0, wordEnd: 9 },
      ],
      other: [
        { page: 0, pageRevision: "page:0", line: 0, wordStart: 0, wordEnd: 0 },
        { page: 0, pageRevision: "page:0", line: 1, wordStart: 1, wordEnd: 1 },
        { page: 0, pageRevision: "page:0", line: 2, wordStart: 0, wordEnd: 0 },
        { page: 0, pageRevision: "page:old", line: 3, wordStart: 0, wordEnd: 0 },
      ],
    };
    mount({ pages: [0], marks });
    geometry.publish(frameFor([0, 1]));
    await flush();
    runFrames();

    const byWord = new Map(words().map((span) => [`${span.dataset.line}:${span.dataset.word}`, span]));
    const has = (key: string, name: string) => byWord.get(key)?.classList.contains(name);
    expect(has("0:0", "reader__text-layer-word--mark")).toBe(true);
    expect(has("1:0", "reader__text-layer-word--mark")).toBe(true);
    expect(has("1:1", "reader__text-layer-word--mark-other")).toBe(true);
    expect(has("2:0", "reader__text-layer-word--mark-other")).toBe(true);
    expect(has("3:0", "reader__text-layer-word--mark")).toBe(false);
    expect(has("3:0", "reader__text-layer-word--mark-other")).toBe(false);
  });
});

describe("TextLayer select mode", () => {
  it("scopes pointer input to text while the page and line wrappers stay transparent", async () => {
    mockLayers(() => ({
      lines: [
        {
          index: 0,
          bbox: [0.1, 0.1, 0.8, 0.1],
          words: [
            { text: "One", bbox: [0.1, 0.1, 0.3, 0.1] },
            { text: "two", bbox: null },
          ],
        },
        { index: 1, bbox: null, words: [{ text: "three", bbox: null }] },
      ],
    }));
    mount({ pages: [0] });
    geometry.publish(frameFor([0, 1]));
    await flush();
    runFrames();

    const page = () => container.querySelector<HTMLElement>(".reader__text-layer-page")!;
    const line = () => container.querySelector<HTMLElement>(".reader__text-layer-line")!;
    expect(words()[0].style.pointerEvents).toBe("none");
    expect(page().style.userSelect).toBe("none");

    render({ pages: [0], selectText: true });
    runFrames();
    expect(words()[0].style.pointerEvents).toBe("auto");
    expect(runs()[0].style.pointerEvents).toBe("auto");
    expect(blocks()[0].style.pointerEvents).toBe("auto");
    expect(line().style.pointerEvents).toBe("none");
    expect(page().style.userSelect).toBe("text");
    // Margins outside the page stay canvas: the layer itself never takes pointers.
    expect(layer().style.pointerEvents).toBe("none");
  });
});
