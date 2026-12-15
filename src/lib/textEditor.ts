//! Pure word/line editor state for curator corrections, tracking source keys across edits.

import type {
  TextLineView,
  TextSaveLine,
  TextSaveWord,
  TextSourceBase,
  TextSourceKey,
  TextView,
} from "./bookTypes";

/** One editable word. */
export interface EditorWord {
  /** Stable local id. */
  id: string;
  /** The word text. */
  text: string;
  /** Source keys in the declared base layer, or null for a new word. */
  source: TextSourceKey[] | null;
}

/** One editable line; no words is a paragraph break. */
export interface EditorLine {
  /** Stable local id. */
  id: string;
  /** The line's words. */
  words: EditorWord[];
}

/** The base a draft edits against. */
export interface EditorDraft {
  /** Where source keys point. */
  sourceBase: TextSourceBase;
  /** The editable lines. */
  lines: EditorLine[];
  /** The original base layer's word count per line, for source validation. */
  baseCounts: number[];
  /** The curator revision the editor loaded. */
  baseRevision: string;
  /** The OCR layer revision the editor loaded, for `sourceBase: "ocr"`. */
  baseOcrRevision: string;
  /** The pristine save-line signature, to detect changes. */
  initial: string;
}

/**
 * The Unicode `White_Space` set the backend splits and validates on (`char::is_whitespace`).
 * It differs from JavaScript's `\s` in both directions: U+FEFF is whitespace to `\s` but not to
 * the backend, and U+0085 is the other way round. Sharing one class keeps synthesized source
 * indices and word validation aligned with the store.
 */
const WHITESPACE_CLASS =
  "\\t\\n\\v\\f\\r \\u0085\\u00a0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000";
const WHITESPACE = new RegExp(`[${WHITESPACE_CLASS}]`, "u");
const WHITESPACE_RUN = new RegExp(`[${WHITESPACE_CLASS}]+`, "u");

let nextId = 0;

function makeId(prefix: string): string {
  nextId += 1;
  return `${prefix}${nextId}`;
}

function cloneSource(source: TextSourceKey[] | null): TextSourceKey[] | null {
  return source === null ? null : source.map(([line, word]) => [line, word]);
}

function makeLine(words: Array<{ text: string; source: TextSourceKey[] | null }>): EditorLine {
  return {
    id: makeId("l"),
    words: words.map((word) => ({
      id: makeId("w"),
      text: word.text,
      source: cloneSource(word.source),
    })),
  };
}

function emptyLine(): EditorLine {
  return makeLine([]);
}

function linesFromBase(base: TextLineView[]): EditorLine[] {
  return base.map((line, lineIndex) =>
    makeLine(
      line.words.map((word, wordIndex) => ({
        text: word.text,
        source: [[lineIndex, wordIndex]] as TextSourceKey[],
      })),
    ),
  );
}

function synthesisedBase(text: string): TextLineView[] {
  if (text === "") {
    return [];
  }
  return text.split("\n").map((line) => {
    const words = line
      .split(WHITESPACE_RUN)
      .filter((word) => word !== "")
      .map((word) => ({
        text: word,
        bbox: null,
      }));
    return {
      text: words.map((word) => word.text).join(" "),
      bbox: null,
      words,
    };
  });
}

function baseLayer(view: TextView): {
  sourceBase: TextSourceBase;
  lines: TextLineView[];
} {
  const curator = view.curator;
  if (curator !== null && curator.text !== null) {
    const base =
      curator.lines.length > 0
        ? curator.lines
        : synthesisedBase(curator.text);
    return { sourceBase: "curator", lines: base };
  }
  if (view.ocr !== null) {
    const lines: TextLineView[] = view.ocr.lines.map((line) => {
      const words = line.words.map((word) => ({
        text: word.text,
        bbox: word.bbox,
      }));
      return {
        text: words.map((word) => word.text).join(" "),
        bbox: line.bbox,
        words,
      };
    });
    return { sourceBase: "ocr", lines };
  }
  return { sourceBase: "none", lines: [] };
}

/**
 * Converts save lines to their compact signature.
 *
 * @param lines - The editor lines.
 * @returns A JSON signature for change detection and id keys.
 */
export function signatureOf(lines: EditorLine[]): string {
  return JSON.stringify(toSaveLines(lines));
}

/**
 * Builds an editor draft from a page view. The base is curator text/lines when present
 * (legacy text becomes synthesized lines), otherwise the OCR layer, otherwise none.
 *
 * @param view - The page view to edit.
 * @returns The draft, with one empty editable line when there is no base text.
 */
export function editorFromView(view: TextView): EditorDraft {
  const { sourceBase, lines: base } = baseLayer(view);
  const baseCounts = base.map((line) => line.words.length);
  const lines = linesFromBase(base);
  const editable = lines.length === 0 ? [emptyLine()] : lines;
  return {
    sourceBase,
    lines: editable,
    baseCounts,
    baseRevision: view.baseRevision,
    baseOcrRevision: view.ocrRevision,
    initial: signatureOf(editable),
  };
}

/**
 * Converts editor lines into the save request shape.
 *
 * @param lines - The editor lines.
 * @returns Save lines with sorted source keys or null.
 */
export function toSaveLines(lines: EditorLine[]): TextSaveLine[] {
  return lines.map((line) => ({
    words: line.words.map((word): TextSaveWord => ({
      text: word.text,
      source:
        word.source === null
          ? null
          : [...word.source]
              .map(([sourceLine, sourceWord]) => [sourceLine, sourceWord] as TextSourceKey)
              .sort((left, right) => left[0] - right[0] || left[1] - right[1]),
    })),
  }));
}

function validateSourceList(
  source: TextSourceKey[],
  baseCounts: number[],
  groups: Map<string, string>,
): string | null {
  if (source.length === 0) {
    return "A source list cannot be empty.";
  }
  const sorted = [...source].sort(
    (left, right) => left[0] - right[0] || left[1] - right[1],
  );
  for (let index = 0; index < sorted.length; index += 1) {
    const [sourceLine, sourceWord] = sorted[index];
    if (
      index > 0 &&
      sorted[index - 1][0] === sourceLine &&
      sorted[index - 1][1] === sourceWord
    ) {
      return "A source key appears twice in one word.";
    }
    if (sourceLine >= baseCounts.length || sourceWord >= baseCounts[sourceLine]) {
      return `Source key [${sourceLine}, ${sourceWord}] is outside the base layer.`;
    }
  }
  const group = JSON.stringify(sorted);
  for (const key of sorted) {
    const label = `${key[0]}:${key[1]}`;
    const existing = groups.get(label);
    if (existing !== undefined && existing !== group) {
      return "Overlapping source groups. Split or merge whole groups, not part of one.";
    }
    groups.set(label, group);
  }
  return null;
}

function validateWord(
  word: EditorWord,
  baseCounts: number[],
  groups: Map<string, string>,
): string | null {
  if (word.text.length === 0) {
    return "A word cannot be empty.";
  }
  if (WHITESPACE.test(word.text)) {
    return "A word cannot contain spaces.";
  }
  if (word.source === null) {
    return null;
  }
  return validateSourceList(word.source, baseCounts, groups);
}

/**
 * Validates word text and source groups before calling the store.
 *
 * @param lines - The editor lines.
 * @param baseCounts - The base layer's word count per line.
 * @returns An error message, or null when valid.
 */
export function validateEditor(lines: EditorLine[], baseCounts: number[]): string | null {
  const groups = new Map<string, string>();
  for (const line of lines) {
    for (const word of line.words) {
      const problem = validateWord(word, baseCounts, groups);
      if (problem !== null) {
        return problem;
      }
    }
  }
  return null;
}

/**
 * Edits one word's text, keeping its source keys.
 *
 * @param lines - The editor lines.
 * @param lineIndex - The line index.
 * @param wordIndex - The word index.
 * @param text - The new text.
 * @returns The updated lines.
 */
export function setWordText(
  lines: EditorLine[],
  lineIndex: number,
  wordIndex: number,
  text: string,
): EditorLine[] {
  return lines.map((line, currentLine) =>
    currentLine !== lineIndex
      ? line
      : {
          ...line,
          words: line.words.map((word, currentWord) =>
            currentWord === wordIndex ? { ...word, text } : word,
          ),
        },
  );
}

/**
 * Splits a word at its midpoint into two words sharing the same source keys.
 *
 * @param lines - The editor lines.
 * @param lineIndex - The line index.
 * @param wordIndex - The word index.
 * @returns The updated lines.
 */
export function splitWord(
  lines: EditorLine[],
  lineIndex: number,
  wordIndex: number,
): EditorLine[] {
  const word = lines[lineIndex]?.words[wordIndex];
  if (word === undefined) return lines;
  const chars = Array.from(word.text);
  if (chars.length < 2) return lines;
  const middle = Math.ceil(chars.length / 2);
  const first: EditorWord = {
    id: makeId("w"),
    text: chars.slice(0, middle).join(""),
    source: cloneSource(word.source),
  };
  const second: EditorWord = {
    id: makeId("w"),
    text: chars.slice(middle).join(""),
    source: cloneSource(word.source),
  };
  return lines.map((line, currentLine) =>
    currentLine !== lineIndex
      ? line
      : {
          ...line,
          words: [
            ...line.words.slice(0, wordIndex),
            first,
            second,
            ...line.words.slice(wordIndex + 1),
          ],
        },
  );
}

function unionSources(
  left: TextSourceKey[] | null,
  right: TextSourceKey[] | null,
): TextSourceKey[] | null {
  if (left === null && right === null) return null;
  const keys = new Map<string, TextSourceKey>();
  for (const [line, word] of [...(left ?? []), ...(right ?? [])]) {
    keys.set(`${line}:${word}`, [line, word]);
  }
  return [...keys.values()].sort(
    (first, second) => first[0] - second[0] || first[1] - second[1],
  );
}

/**
 * Merges a word with the next word on the same line, taking the union of source keys.
 *
 * @param lines - The editor lines.
 * @param lineIndex - The line index.
 * @param wordIndex - The word index.
 * @returns The updated lines.
 */
export function mergeWordWithNext(
  lines: EditorLine[],
  lineIndex: number,
  wordIndex: number,
): EditorLine[] {
  const line = lines[lineIndex];
  if (line === undefined || wordIndex + 1 >= line.words.length) return lines;
  const first = line.words[wordIndex];
  const second = line.words[wordIndex + 1];
  const merged: EditorWord = {
    id: first.id,
    text: first.text + second.text,
    source: unionSources(first.source, second.source),
  };
  return lines.map((current, index) =>
    index !== lineIndex
      ? current
      : {
          ...current,
          words: [
            ...current.words.slice(0, wordIndex),
            merged,
            ...current.words.slice(wordIndex + 2),
          ],
        },
  );
}

/**
 * Inserts a copy of a word after it as a new word with no source (a duplicate).
 *
 * @param lines - The editor lines.
 * @param lineIndex - The line index.
 * @param wordIndex - The word index.
 * @returns The updated lines.
 */
export function duplicateWord(
  lines: EditorLine[],
  lineIndex: number,
  wordIndex: number,
): EditorLine[] {
  const word = lines[lineIndex]?.words[wordIndex];
  if (word === undefined) return lines;
  const copy: EditorWord = { id: makeId("w"), text: word.text, source: null };
  return lines.map((line, index) =>
    index !== lineIndex
      ? line
      : {
          ...line,
          words: [
            ...line.words.slice(0, wordIndex + 1),
            copy,
            ...line.words.slice(wordIndex + 1),
          ],
        },
  );
}

/**
 * Removes one word.
 *
 * @param lines - The editor lines.
 * @param lineIndex - The line index.
 * @param wordIndex - The word index.
 * @returns The updated lines.
 */
export function removeWord(
  lines: EditorLine[],
  lineIndex: number,
  wordIndex: number,
): EditorLine[] {
  return lines.map((line, index) =>
    index !== lineIndex
      ? line
      : {
          ...line,
          words: line.words.filter((_, current) => current !== wordIndex),
        },
  );
}

/**
 * Moves a word one position left or right within its line.
 *
 * @param lines - The editor lines.
 * @param lineIndex - The line index.
 * @param wordIndex - The word index.
 * @param delta - -1 for left or 1 for right.
 * @returns The updated lines.
 */
export function moveWord(
  lines: EditorLine[],
  lineIndex: number,
  wordIndex: number,
  delta: -1 | 1,
): EditorLine[] {
  const line = lines[lineIndex];
  if (line === undefined) return lines;
  const target = wordIndex + delta;
  if (target < 0 || target >= line.words.length) return lines;
  const words = [...line.words];
  [words[wordIndex], words[target]] = [words[target], words[wordIndex]];
  return lines.map((current, index) =>
    index === lineIndex ? { ...current, words } : current,
  );
}

/**
 * Breaks the line before a word, moving it and later words onto a new line.
 *
 * @param lines - The editor lines.
 * @param lineIndex - The line index.
 * @param wordIndex - The word index.
 * @returns The updated lines.
 */
export function breakBefore(
  lines: EditorLine[],
  lineIndex: number,
  wordIndex: number,
): EditorLine[] {
  const line = lines[lineIndex];
  if (line === undefined || line.words.length === 0) return lines;
  const index = Math.min(Math.max(0, wordIndex), line.words.length - 1);
  const first = { ...line, words: line.words.slice(0, index) };
  const second: EditorLine = { id: makeId("l"), words: line.words.slice(index) };
  return [...lines.slice(0, lineIndex), first, second, ...lines.slice(lineIndex + 1)];
}

/**
 * Appends an empty word to a line.
 *
 * @param lines - The editor lines.
 * @param lineIndex - The line index.
 * @returns The updated lines.
 */
export function addWord(lines: EditorLine[], lineIndex: number): EditorLine[] {
  if (lineIndex < 0 || lineIndex >= lines.length) return lines;
  return lines.map((line, index) =>
    index !== lineIndex
      ? line
      : {
          ...line,
          words: [...line.words, { id: makeId("w"), text: "", source: null }],
        },
  );
}

/**
 * Inserts an empty line (a paragraph break) after a line.
 *
 * @param lines - The editor lines.
 * @param lineIndex - The line index.
 * @returns The updated lines.
 */
export function addLine(lines: EditorLine[], lineIndex: number): EditorLine[] {
  const at = Math.min(Math.max(0, lineIndex + 1), lines.length);
  return [...lines.slice(0, at), emptyLine(), ...lines.slice(at)];
}

/**
 * Merges a line with the next line, keeping every word's source keys.
 *
 * @param lines - The editor lines.
 * @param lineIndex - The line index.
 * @returns The updated lines.
 */
export function mergeLineWithNext(
  lines: EditorLine[],
  lineIndex: number,
): EditorLine[] {
  if (lineIndex < 0 || lineIndex + 1 >= lines.length) return lines;
  const merged: EditorLine = {
    id: lines[lineIndex].id,
    words: [...lines[lineIndex].words, ...lines[lineIndex + 1].words],
  };
  return [
    ...lines.slice(0, lineIndex),
    merged,
    ...lines.slice(lineIndex + 2),
  ];
}

/**
 * Removes one line while keeping at least one editable line.
 *
 * @param lines - The editor lines.
 * @param lineIndex - The line index.
 * @returns The updated lines.
 */
export function removeLine(lines: EditorLine[], lineIndex: number): EditorLine[] {
  if (lines.length <= 1) return lines;
  return lines.filter((_, index) => index !== lineIndex);
}
