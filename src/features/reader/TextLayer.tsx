// The hidden, selectable text layer over the flipbook. Real (transparent) DOM text sits on the
// projected word boxes, so a reader can select and copy a page while the scan stays visible.
// Geometry is applied imperatively from the engine's latest publish, never through React state;
// React only owns the text DOM built from `text_layer`.

import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  type RefObject,
} from "react";
import type { BookView, PublishedLine, TextLayerPageView } from "../../lib/bookTypes";
import { GEOMETRY_STRIDE } from "./engine/corners";
import {
  boxMatrix,
  canvasScale,
  imageBoxToPageBox,
  pageBoxMetrics,
  profilePoint,
  type PageRect,
} from "./engine/profileMap";
import type { GeometryFrameHandle } from "./useGeometryFrame";
import { useTextLayer } from "./useTextLayer";

/** A mark on one line of a page's text layer. Phase 3's search results supply these. */
export interface TextLayerMark {
  /** The zero-based page the mark belongs to. */
  page: number;
  /** The page revision the hit was computed against; stale marks are ignored. */
  pageRevision: string;
  /** The original line index (`PublishedLine.index`). */
  line: number;
  /** The first marked word, inclusive. */
  wordStart: number;
  /** The last marked word, inclusive. */
  wordEnd: number;
}

/** Marks to style on the visible pages: the active hit and every other hit. */
export interface TextLayerMarks {
  /** The hit the reader is on; the strongest style. */
  active?: TextLayerMark[];
  /** Other hits on the visible pages; a fainter style. */
  other?: TextLayerMark[];
}

type Props = {
  book: BookView;
  canvasRef: RefObject<HTMLCanvasElement | null>;
  geometry: GeometryFrameHandle;
  /** The resting pages to cover, in reading order. */
  pages: number[];
  /** Whether the engine has started and the overlay may show. */
  ready: boolean;
  /** Whether a page turn, peek, or fade is in progress; the overlay hides meanwhile. */
  turning: boolean;
  /** Whether text accepts selection and pointer input. */
  selectText: boolean;
  marks?: TextLayerMarks;
};

type MarkKind = "active" | "other";

type Positioned = {
  key: string;
  kind: "word" | "run" | "block" | "fallback";
  text: string;
  region: PageRect;
  mark: MarkKind | null;
  line: number;
  word: number | null;
};

type LineGroup =
  | { kind: "flow"; line: number; items: Positioned[] }
  | { kind: "plain"; line: number; item: Positioned };

type Layout = {
  groups: LineGroup[];
  fallback: Positioned | null;
  /** Every absolutely positioned element, in render order. */
  positioned: Positioned[];
};

/**
 * The hidden text overlay: one container per resting page, kept on the projected page geometry.
 * It is `aria-hidden` and pointer-transparent unless select mode is on, so page turning keeps
 * working; the TextPanel remains the accessible route to the same text.
 */
export function TextLayer({
  book,
  canvasRef,
  geometry,
  pages,
  ready,
  turning,
  selectText,
  marks,
}: Readonly<Props>) {
  const layerRef = useRef<HTMLDivElement>(null);
  // Geometry callbacks read the latest values through refs, updated in a layout effect before
  // paint: a publish can land between renders, and a peek start or end must hide or show the
  // layer without waiting for one. The subscription itself never changes.
  const turningRef = useRef(turning);
  const readyRef = useRef(ready);
  const applyVisibility = useCallback(() => {
    const element = layerRef.current;
    if (!element) return;
    const frame = geometry.frame.current;
    // Slot 2 is the turning leaf's visible face. It is written during a peek too, when
    // `turning` stays false, so both signals are needed; a fade has turning true and slot 2 -1.
    // No frame yet means nothing has been projected, so there is nothing to put text on.
    const leaf = frame ? frame.corners[2 * GEOMETRY_STRIDE] : -1;
    const visible = readyRef.current && !turningRef.current && frame !== null && leaf < 0;
    element.dataset.visible = visible ? "true" : "false";
  }, [geometry]);

  useEffect(() => geometry.subscribe(applyVisibility), [geometry, applyVisibility]);
  // Re-apply on committed turning/status edges: the fade ends after React commits, and the
  // engine may not publish a fresh frame for a deduped change.
  useLayoutEffect(() => {
    turningRef.current = turning;
    readyRef.current = ready;
    applyVisibility();
  }, [applyVisibility, ready, turning]);

  const first = book.pages[0];
  const boxAspect = first ? first.height / first.width : 1;

  return (
    <div
      ref={layerRef}
      className="reader__text-layer"
      data-select={selectText ? "true" : "false"}
      aria-hidden="true"
      style={{ pointerEvents: "none" }}
    >
      {pages.map((page) => {
        const size = book.pages[page];
        if (!size) return null;
        return (
          <TextPage
            key={page}
            root={book.root}
            page={page}
            pageWidth={size.width}
            pageHeight={size.height}
            boxAspect={boxAspect}
            active={ready}
            selectText={selectText}
            marks={marks}
            canvasRef={canvasRef}
            geometry={geometry}
          />
        );
      })}
    </div>
  );
}

type TextPageProps = {
  root: string;
  page: number;
  pageWidth: number;
  pageHeight: number;
  boxAspect: number;
  active: boolean;
  selectText: boolean;
  marks?: TextLayerMarks;
  canvasRef: RefObject<HTMLCanvasElement | null>;
  geometry: GeometryFrameHandle;
};

function TextPage({
  root,
  page,
  pageWidth,
  pageHeight,
  boxAspect,
  active,
  selectText,
  marks,
  canvasRef,
  geometry,
}: Readonly<TextPageProps>) {
  const { view } = useTextLayer(root, page, active);
  const pageRef = useRef<HTMLDivElement>(null);
  const layout = useMemo(
    () =>
      view ? buildLayout(view, pageWidth, pageHeight, boxAspect, marks) : EMPTY_LAYOUT,
    [view, pageWidth, pageHeight, boxAspect, marks],
  );

  const apply = useCallback(() => {
    const frame = geometry.frame.current;
    const canvas = canvasRef.current;
    const host = pageRef.current;
    if (!frame || !canvas || !view || !host) return;
    const scale = canvasScale(
      canvas.width,
      canvas.height,
      canvas.clientWidth,
      canvas.clientHeight,
    );
    const slot = restingSlot(frame.corners, page);
    if (slot < 0) return;
    const box = pageBoxMetrics(frame.corners, slot, scale);
    // The positioned elements are the only ones carrying a key, so one query per apply is
    // enough and the render path never has to hand a ref around.
    const elements = new Map<string, HTMLElement>();
    for (const node of host.querySelectorAll<HTMLElement>("[data-key]")) {
      if (node.dataset.key) elements.set(node.dataset.key, node);
    }
    for (const item of layout.positioned) {
      const element = elements.get(item.key);
      if (!element) continue;
      const [u, v, w, h] = item.region;
      const tl = profilePoint(frame.profile, slot, u, v, scale);
      const tr = profilePoint(frame.profile, slot, u + w, v, scale);
      const bl = profilePoint(frame.profile, slot, u, v + h, scale);
      const width = Math.max(0.5, w * box.width);
      const height = Math.max(0.5, h * box.height);
      const fontSize =
        item.kind === "fallback"
          ? fallbackFontSize(item.text, width, height)
          : Math.max(1, height * 0.8);
      // A dense fallback can need more local height than the page; the affine then scales
      // it back onto the page, so no line is clipped away from selection.
      const boxHeight =
        item.kind === "fallback"
          ? Math.max(height, fallbackHeight(item.text, width, fontSize))
          : height;
      const matrix = boxMatrix(width, boxHeight, tl, tr, bl);
      element.style.width = `${width}px`;
      element.style.height = `${boxHeight}px`;
      element.style.fontSize = `${fontSize}px`;
      element.style.transform = `matrix(${matrix.join(",")})`;
    }
  }, [canvasRef, geometry, layout, page, view]);

  const raf = useRef(0);
  const schedule = useCallback(() => {
    if (raf.current !== 0) return;
    raf.current = requestAnimationFrame(() => {
      raf.current = 0;
      apply();
    });
  }, [apply]);

  useLayoutEffect(() => {
    schedule();
    return () => {
      if (raf.current !== 0) {
        cancelAnimationFrame(raf.current);
        raf.current = 0;
      }
    };
  }, [schedule]);
  useEffect(() => geometry.subscribe(schedule), [geometry, schedule]);

  return (
    <div
      ref={pageRef}
      className="reader__text-layer-page"
      data-page={page}
      style={{
        pointerEvents: "none",
        userSelect: selectText ? "text" : "none",
        WebkitUserSelect: selectText ? "text" : "none",
      }}
    >
      {layout.groups.map((group) =>
        group.kind === "flow" ? (
          <div
            key={`line-${group.line}`}
            className="reader__text-layer-line"
            style={{ pointerEvents: "none" }}
          >
            {group.items.map((item) => (
              <span
                key={item.key}
                data-key={item.key}
                className={
                  item.kind === "word"
                    ? wordClass(item.mark)
                    : "reader__text-layer-run"
                }
                data-kind={item.kind}
                data-line={item.line}
                data-word={item.word ?? undefined}
                style={{ pointerEvents: selectText ? "auto" : "none" }}
              >
                {item.text}
              </span>
            ))}
          </div>
        ) : (
          <div
            key={group.item.key}
            data-key={group.item.key}
            className="reader__text-layer-block"
            data-line={group.line}
            style={{
              pointerEvents: selectText ? "auto" : "none",
              userSelect: selectText ? "text" : "none",
              WebkitUserSelect: selectText ? "text" : "none",
            }}
          >
            {group.item.text === "" ? <br /> : group.item.text}
          </div>
        ),
      )}
      {layout.fallback && (
        <div
          data-key={layout.fallback.key}
          className="reader__text-layer-fallback"
          style={{
            pointerEvents: selectText ? "auto" : "none",
            userSelect: selectText ? "text" : "none",
            WebkitUserSelect: selectText ? "text" : "none",
          }}
        >
          {layout.fallback.text}
        </div>
      )}
    </div>
  );
}

const EMPTY_LAYOUT: Layout = { groups: [], fallback: null, positioned: [] };

function wordClass(mark: MarkKind | null): string {
  if (mark === "active") return "reader__text-layer-word reader__text-layer-word--mark";
  if (mark === "other") return "reader__text-layer-word reader__text-layer-word--mark-other";
  return "reader__text-layer-word";
}

/** The resting slot showing `page`, or -1 while it is not on a resting page. */
function restingSlot(corners: Float32Array, page: number): number {
  for (let slot = 0; slot < 2; slot++) {
    if (corners[slot * GEOMETRY_STRIDE] === page) return slot;
  }
  return -1;
}

// The invisible fallback's glyphs still anchor a mouse drag, so its size follows the text it
// holds instead of the page's height. The text wraps at the element width, so a size that
// fits both axes solves f² ≈ width·height / (chars·0.6), with the longest line as a bound.
function fallbackFontSize(text: string, width: number, height: number): number {
  const longest = text
    .split("\n")
    .reduce((most, line) => Math.max(most, line.length), 1);
  const chars = Math.max(1, text.length);
  const wrapped = Math.sqrt((width * height) / (chars * 0.6));
  return Math.max(3, Math.min(32, height * 0.5, (width * 0.9) / (longest * 0.5), wrapped));
}

// Ranges whose glyphs take about a full em; everything else takes about half. Overestimating
// only grows the local box, which the affine scales back, so it can never clip text.
const WIDE_RANGES: ReadonlyArray<readonly [number, number]> = [
  [0x1100, 0x115f],
  [0x2e80, 0xa4cf],
  [0xac00, 0xd7a3],
  [0xf900, 0xfaff],
  [0xfe30, 0xfe4f],
  [0xff00, 0xff60],
  [0xffe0, 0xffe6],
  [0x20000, 0x3fffd],
];

/** The rough advance of one character, in em. */
function advanceOf(ch: string): number {
  const code = ch.codePointAt(0) ?? 0;
  return WIDE_RANGES.some(([low, high]) => code >= low && code <= high) ? 1 : 0.5;
}

// The height the text needs at this size once wrapped at this width, so a dense page grows
// its local box instead of hiding lines under `overflow: hidden`. Advances follow the glyphs,
// so wide (CJK) text is not estimated at half its real width.
function fallbackHeight(text: string, width: number, fontSize: number): number {
  const perLine = Math.max(1, width / Math.max(1, fontSize * 0.5));
  const lines = text.split("\n").reduce((count, line) => {
    let units = 0;
    for (const ch of line) {
      units += advanceOf(ch) * 2;
    }
    return count + Math.max(1, Math.ceil(units / perLine));
  }, 0);
  return lines * fontSize * 1.2;
}

function lineText(line: PublishedLine): string {
  return line.words.map((word) => word.text).join(" ");
}

/** Consecutive unboxed words between boxed spans, as runs. */
function runsOf(words: PublishedLine["words"]): Array<{ start: number; words: string[] }> {
  const runs: Array<{ start: number; words: string[] }> = [];
  words.forEach((word, index) => {
    if (word.bbox) return;
    const last = runs[runs.length - 1];
    if (last && last.start + last.words.length === index) last.words.push(word.text);
    else runs.push({ start: index, words: [word.text] });
  });
  return runs;
}

/** One band per boxless line, in line order, so plain blocks never stack at one spot. */
function lineBands(lines: PublishedLine[]): Map<number, PageRect> {
  const bands = new Map<number, PageRect>();
  const boxless = lines.filter((line) => line.bbox === null);
  const count = Math.max(1, boxless.length);
  boxless.forEach((line, index) => {
    bands.set(line.index, [0, index / count, 1, 1 / count]);
  });
  return bands;
}

/** The word-level marks that survive this layer's page and revision. */
function markMap(
  view: TextLayerPageView,
  marks: TextLayerMarks | undefined,
): Map<string, MarkKind> {
  const out = new Map<string, MarkKind>();
  if (!marks) return out;
  const lines = new Map(view.lines.map((line) => [line.index, line]));
  const apply = (list: TextLayerMark[] | undefined, kind: MarkKind) => {
    for (const mark of list ?? []) {
      if (mark.page !== view.page || mark.pageRevision !== view.pageRevision) continue;
      const line = lines.get(mark.line);
      if (!line || mark.wordStart > mark.wordEnd || mark.wordEnd >= line.words.length) {
        continue;
      }
      for (let word = mark.wordStart; word <= mark.wordEnd; word++) {
        const key = `${mark.line}:${word}`;
        if (out.get(key) !== "active") out.set(key, kind);
      }
    }
  };
  // Active last, so it wins over an overlapping other hit.
  apply(marks.other, "other");
  apply(marks.active, "active");
  return out;
}

/** The DOM and geometry entries for one positioned line with boxed and unboxed words. */
function flowItems(
  line: PublishedLine,
  region: PageRect,
  pageWidth: number,
  pageHeight: number,
  boxAspect: number,
  marks: Map<string, MarkKind>,
): Positioned[] {
  const runs = runsOf(line.words);
  const runCount = Math.max(1, runs.length);
  // One pass over the runs, so alternating boxed and unboxed words stay linear.
  const runOf = new Map<number, number>();
  runs.forEach((run, runIndex) => {
    for (let word = run.start; word < run.start + run.words.length; word += 1) {
      runOf.set(word, runIndex);
    }
  });
  const items: Positioned[] = [];
  line.words.forEach((word, index) => {
    if (word.bbox) {
      items.push({
        key: `line-${line.index}-word-${index}`,
        kind: "word",
        text: word.text + (index === line.words.length - 1 ? "" : " "),
        region: imageBoxToPageBox(word.bbox, pageWidth, pageHeight, boxAspect),
        mark: marks.get(`${line.index}:${index}`) ?? null,
        line: line.index,
        word: index,
      });
      return;
    }
    const run = runOf.get(index) ?? -1;
    const words = runs[run];
    if (words?.start !== index) return;
    const width = region[2] / runCount;
    const last = words.start + words.words.length - 1;
    items.push({
      key: `line-${line.index}-run-${run}`,
      kind: "run",
      text: words.words.join(" ") + (last === line.words.length - 1 ? "" : " "),
      region: [region[0] + run * width, region[1], width, region[3]],
      mark: null,
      line: line.index,
      word: null,
    });
  });
  return items;
}

/** Builds the overlay DOM model and the list of elements that need projecting. */
function buildLayout(
  view: TextLayerPageView,
  pageWidth: number,
  pageHeight: number,
  boxAspect: number,
  marks: TextLayerMarks | undefined,
): Layout {
  const marked = markMap(view, marks);
  const hasBoxed = view.lines.some((line) => line.words.some((word) => word.bbox));
  if (!hasBoxed) {
    // Nothing can be placed on the page: one transparent block over the whole page quad
    // carries the copy, and the per-line blocks are not also rendered, so nothing repeats.
    const text =
      view.text !== null && view.text !== ""
        ? view.text
        : view.lines.map(lineText).join("\n");
    if (text === "") return EMPTY_LAYOUT;
    const fallback: Positioned = {
      key: "fallback",
      kind: "fallback",
      text,
      region: [0, 0, 1, 1],
      mark: null,
      line: -1,
      word: null,
    };
    return { groups: [], fallback, positioned: [fallback] };
  }
  const bands = lineBands(view.lines);
  const groups: LineGroup[] = [];
  const positioned: Positioned[] = [];
  for (const line of view.lines) {
    const region = line.bbox
      ? imageBoxToPageBox(line.bbox, pageWidth, pageHeight, boxAspect)
      : bands.get(line.index) ?? [0, 0, 1, 1];
    const boxed = line.words.some((word) => word.bbox);
    if (!boxed) {
      const item: Positioned = {
        key: `line-${line.index}`,
        kind: "block",
        text: lineText(line),
        region,
        mark: null,
        line: line.index,
        word: null,
      };
      groups.push({ kind: "plain", line: line.index, item });
      positioned.push(item);
      continue;
    }
    const items = flowItems(line, region, pageWidth, pageHeight, boxAspect, marked);
    groups.push({ kind: "flow", line: line.index, items });
    positioned.push(...items);
  }
  return { groups, fallback: null, positioned };
}
