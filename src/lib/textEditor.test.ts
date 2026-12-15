import { describe, expect, it } from "vitest";
import type { OcrLayerView, TextView } from "./bookTypes";
import {
  addLine,
  addWord,
  breakBefore,
  duplicateWord,
  editorFromView,
  mergeLineWithNext,
  mergeWordWithNext,
  moveWord,
  removeLine,
  removeWord,
  setWordText,
  signatureOf,
  splitWord,
  toSaveLines,
  validateEditor,
} from "./textEditor";

function view(overrides: Partial<TextView> = {}): TextView {
  return {
    root: "/r",
    page: 0,
    pageRevision: "page:1",
    baseRevision: "rev-1",
    ocrRevision: "ocr:token-1",
    publishedText: "One two",
    curator: null,
    ocr: null,
    pdfText: null,
    invalidReason: null,
    ...overrides,
  };
}

function ocrLayer(conf: number[]): OcrLayerView {
  return {
    engine: "e",
    generatedAt: "2026-12-14T00:00:00Z",
    runId: "r",
    imageSha256: "a".repeat(64),
    text: "One two",
    lines: [
      {
        bbox: [0, 0, 1, 1],
        words: conf.map((value, index) => ({
          text: index === 0 ? "One" : "two",
          bbox: [index * 0.5, 0, 0.4, 0.1],
          conf: value,
        })),
      },
    ],
  };
}

describe("editor base", () => {
  it("uses curator lines with [line, word] sources", () => {
    const draft = editorFromView(
      view({
        curator: {
          text: "One two",
          lines: [
            {
              text: "One two",
              bbox: null,
              words: [
                { text: "One", bbox: null },
                { text: "two", bbox: null },
              ],
            },
          ],
          reviewed: false,
          reviewedAt: null,
          skipped: null,
          legacy: false,
          lastChangeId: null,
          repair: null,
          history: [],
        },
      }),
    );
    expect(draft.sourceBase).toBe("curator");
    expect(draft.baseRevision).toBe("rev-1");
    expect(draft.lines[0].words.map((word) => word.source)).toEqual([
      [[0, 0]],
      [[0, 1]],
    ]);
  });

  it("synthesizes lines from legacy or line-less curator text", () => {
    const draft = editorFromView(
      view({
        curator: {
          text: "Old text\n\nNext",
          lines: [],
          reviewed: false,
          reviewedAt: null,
          skipped: null,
          legacy: true,
          lastChangeId: null,
          repair: null,
          history: [],
        },
      }),
    );
    expect(draft.sourceBase).toBe("curator");
    expect(draft.lines.map((line) => line.words.map((word) => word.text))).toEqual([
      ["Old", "text"],
      [],
      ["Next"],
    ]);
    expect(draft.baseCounts).toEqual([2, 0, 1]);
  });

  it("uses the OCR base when there is no curator text", () => {
    const draft = editorFromView(view({ ocr: ocrLayer([0.5, 0.9]), publishedText: "One two" }));
    expect(draft.sourceBase).toBe("ocr");
    expect(draft.lines[0].words[1].source).toEqual([[0, 1]]);
  });

  it("starts with one empty line and sourceBase none for a new transcription", () => {
    const draft = editorFromView(view({ publishedText: "PDF only", pdfText: "PDF only" }));
    expect(draft.sourceBase).toBe("none");
    expect(draft.lines).toHaveLength(1);
    expect(draft.lines[0].words).toEqual([]);
    expect(draft.baseCounts).toEqual([]);
  });
});

describe("word and line edits", () => {
  it("edits a word without losing its source", () => {
    const draft = editorFromView(view({ ocr: ocrLayer([0.5, 0.9]) }));
    const lines = setWordText(draft.lines, 0, 1, "too");
    expect(lines[0].words[1]).toMatchObject({ text: "too", source: [[0, 1]] });
  });

  it("splits a word into proportional pieces that share its source keys", () => {
    const draft = editorFromView(view({ ocr: ocrLayer([0.5, 0.9]) }));
    const lines = splitWord(draft.lines, 0, 1);
    expect(lines[0].words.map((word) => word.text)).toEqual(["One", "tw", "o"]);
    expect(lines[0].words[1].source).toEqual([[0, 1]]);
    expect(lines[0].words[2].source).toEqual([[0, 1]]);
    expect(validateEditor(lines, draft.baseCounts)).toBeNull();
  });

  it("merges adjacent words, taking the source union, and rejects partial overlap", () => {
    const draft = editorFromView(view({ ocr: ocrLayer([0.5, 0.9]) }));
    const merged = mergeWordWithNext(draft.lines, 0, 0);
    expect(merged[0].words).toHaveLength(1);
    expect(merged[0].words[0].text).toBe("Onetwo");
    expect(merged[0].words[0].source).toEqual([[0, 0], [0, 1]]);
    expect(validateEditor(merged, draft.baseCounts)).toBeNull();

    const split = splitWord(draft.lines, 0, 1);
    const partial = mergeWordWithNext(split, 0, 0);
    expect(partial[0].words).toHaveLength(2);
    expect(validateEditor(partial, draft.baseCounts)).toContain("Overlapping source groups");
  });

  it("duplicates as a new word with no source, removes, and reorders", () => {
    const draft = editorFromView(view({ ocr: ocrLayer([0.5, 0.9]) }));
    const dup = duplicateWord(draft.lines, 0, 0);
    expect(dup[0].words.map((word) => word.source)).toEqual([[[0, 0]], null, [[0, 1]]]);
    const moved = moveWord(dup, 0, 2, -1);
    expect(moved[0].words.map((word) => word.text)).toEqual(["One", "two", "One"]);
    expect(moveWord(moved, 0, 0, -1)).toBe(moved);
    const removed = removeWord(moved, 0, 1);
    expect(removed[0].words.map((word) => word.text)).toEqual(["One", "One"]);
  });

  it("adds words and paragraph breaks, breaks before a word, merges and removes lines", () => {
    const draft = editorFromView(view({ ocr: ocrLayer([0.5, 0.9]) }));
    const added = addWord(draft.lines, 0);
    expect(added[0].words[2]).toMatchObject({ text: "", source: null });
    const withLine = addLine(added, 0);
    expect(withLine).toHaveLength(2);
    expect(withLine[1].words).toEqual([]);
    const broken = breakBefore(draft.lines, 0, 1);
    expect(broken.map((line) => line.words.map((word) => word.text))).toEqual([
      ["One"],
      ["two"],
    ]);
    expect(broken[1].words[0].source).toEqual([[0, 1]]);
    const merged = mergeLineWithNext(broken, 0);
    expect(merged).toHaveLength(1);
    expect(merged[0].words.map((word) => word.text)).toEqual(["One", "two"]);
    expect(removeLine(merged, 0)).toBe(merged);
    expect(removeLine(withLine, 0)).toHaveLength(1);
  });
});

describe("validation and signatures", () => {
  it("rejects empty and whitespace words, duplicate keys, and out-of-range keys", () => {
    const draft = editorFromView(view({ ocr: ocrLayer([0.5, 0.9]) }));
    const empty = setWordText(draft.lines, 0, 0, "");
    expect(validateEditor(empty, draft.baseCounts)).toContain("empty");
    const spaced = setWordText(draft.lines, 0, 0, "a b");
    expect(validateEditor(spaced, draft.baseCounts)).toContain("spaces");
    const duplicate = draft.lines.map((line) => ({
      ...line,
      words: line.words.map((word, index) =>
        index === 0 ? { ...word, source: [[0, 0], [0, 0]] as [number, number][] } : word,
      ),
    }));
    expect(validateEditor(duplicate, draft.baseCounts)).toContain("twice");
    const out = draft.lines.map((line) => ({
      ...line,
      words: line.words.map((word, index) =>
        index === 0 ? { ...word, source: [[2, 0]] as [number, number][] } : word,
      ),
    }));
    expect(validateEditor(out, draft.baseCounts)).toContain("outside");
  });

  it("splits and validates on the backend's Unicode whitespace set", () => {
    // U+FEFF is whitespace to JavaScript's \s but not to the backend's char::is_whitespace;
    // U+0085 is the other way round. Synthesized lines must match the store's words.
    const draft = editorFromView(
      view({
        curator: {
          text: "One\uFEFFtwo\nNext\u0085line",
          lines: [],
          reviewed: false,
          reviewedAt: null,
          skipped: null,
          legacy: true,
          lastChangeId: null,
          repair: null,
          history: [],
        },
      }),
    );
    expect(draft.lines.map((line) => line.words.map((word) => word.text))).toEqual([
      ["One\uFEFFtwo"],
      ["Next", "line"],
    ]);
    expect(draft.baseCounts).toEqual([1, 2]);

    const base = editorFromView(view({ ocr: ocrLayer([0.5, 0.9]) }));
    expect(
      validateEditor(setWordText(base.lines, 0, 0, "One\uFEFFtwo"), base.baseCounts),
    ).toBeNull();
    expect(
      validateEditor(setWordText(base.lines, 0, 0, "One\u0085two"), base.baseCounts),
    ).toContain("spaces");
  });

  it("converts save lines with sorted source keys and changes signatures", () => {
    const draft = editorFromView(view({ ocr: ocrLayer([0.5, 0.9]) }));
    const lines = mergeWordWithNext(draft.lines, 0, 0);
    const save = toSaveLines(lines);
    expect(save).toEqual([
      { words: [{ text: "Onetwo", source: [[0, 0], [0, 1]] }] },
    ]);
    expect(signatureOf(lines)).not.toBe(draft.initial);
    expect(signatureOf(draft.lines)).toBe(draft.initial);
  });
});
