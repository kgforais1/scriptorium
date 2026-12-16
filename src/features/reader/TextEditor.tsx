import type { EditorDraft, EditorLine } from "../../lib/textEditor";
import {
  addLine,
  addWord,
  breakBefore,
  duplicateWord,
  mergeLineWithNext,
  mergeWordWithNext,
  moveWord,
  removeLine,
  removeWord,
  setWordText,
  splitWord,
} from "../../lib/textEditor";

type Props = {
  /** The editor draft. */
  draft: EditorDraft;
  /** Whether the editor is read-only (OCR running or a mutation in flight). */
  locked: boolean;
  /** A validation message for the current lines, or null. */
  validationError: string | null;
  /** Replace the editor lines. */
  onChange: (lines: EditorLine[]) => void;
};

function EditButton({
  label,
  ariaLabel,
  disabled,
  onClick,
}: Readonly<{
  label: string;
  ariaLabel: string;
  disabled: boolean;
  onClick: () => void;
}>) {
  return (
    <button
      type="button"
      className="reader__edit-button"
      aria-label={ariaLabel}
      disabled={disabled}
      onClick={onClick}
    >
      {label}
    </button>
  );
}

function WordItem({
  lines,
  lineIndex,
  wordIndex,
  locked,
  onChange,
}: Readonly<{
  lines: EditorLine[];
  lineIndex: number;
  wordIndex: number;
  locked: boolean;
  onChange: (lines: EditorLine[]) => void;
}>) {
  const line = lines[lineIndex];
  const word = line.words[wordIndex];
  const lineLabel = `line ${lineIndex + 1} word ${wordIndex + 1}`;
  const canLeft = wordIndex > 0;
  const canRight = wordIndex + 1 < line.words.length;
  const canSplit = Array.from(word.text).length >= 2;
  const source =
    word.source === null
      ? "new"
      : word.source.map(([sourceLine, sourceWord]) => `${sourceLine + 1}.${sourceWord + 1}`).join(" + ");
  return (
    <div className="reader__edit-word" data-source={source}>
      <input
        className="reader__edit-input"
        type="text"
        aria-label={`Word ${lineLabel}`}
        value={word.text}
        disabled={locked}
        onChange={(event) =>
          onChange(setWordText(lines, lineIndex, wordIndex, event.target.value))
        }
      />
      <span className="reader__edit-source" title="Source word keys in the base layer">
        {source}
      </span>
      <div className="reader__edit-actions">
        <EditButton
          label="Split"
          ariaLabel={`Split ${lineLabel}`}
          disabled={locked || !canSplit}
          onClick={() => onChange(splitWord(lines, lineIndex, wordIndex))}
        />
        <EditButton
          label="Merge"
          ariaLabel={`Merge ${lineLabel} with next`}
          disabled={locked || !canRight}
          onClick={() => onChange(mergeWordWithNext(lines, lineIndex, wordIndex))}
        />
        <EditButton
          label="Duplicate"
          ariaLabel={`Duplicate ${lineLabel}`}
          disabled={locked}
          onClick={() => onChange(duplicateWord(lines, lineIndex, wordIndex))}
        />
        <EditButton
          label="Remove"
          ariaLabel={`Remove ${lineLabel}`}
          disabled={locked}
          onClick={() => onChange(removeWord(lines, lineIndex, wordIndex))}
        />
        <EditButton
          label="←"
          ariaLabel={`Move ${lineLabel} left`}
          disabled={locked || !canLeft}
          onClick={() => onChange(moveWord(lines, lineIndex, wordIndex, -1))}
        />
        <EditButton
          label="→"
          ariaLabel={`Move ${lineLabel} right`}
          disabled={locked || !canRight}
          onClick={() => onChange(moveWord(lines, lineIndex, wordIndex, 1))}
        />
        <EditButton
          label="Break"
          ariaLabel={`Break line before ${lineLabel}`}
          disabled={locked}
          onClick={() => onChange(breakBefore(lines, lineIndex, wordIndex))}
        />
      </div>
    </div>
  );
}

function LineItem({
  lines,
  lineIndex,
  locked,
  onChange,
}: Readonly<{
  lines: EditorLine[];
  lineIndex: number;
  locked: boolean;
  onChange: (lines: EditorLine[]) => void;
}>) {
  const line = lines[lineIndex];
  const lineNumber = lineIndex + 1;
  const canMerge = lineIndex + 1 < lines.length;
  const canRemove = lines.length > 1;
  return (
    <div className="reader__edit-line" data-empty={line.words.length === 0}>
      {line.words.length === 0 && (
        <p className="reader__text-muted">Paragraph break</p>
      )}
      {line.words.map((word, wordIndex) => (
        <WordItem
          key={word.id}
          lines={lines}
          lineIndex={lineIndex}
          wordIndex={wordIndex}
          locked={locked}
          onChange={onChange}
        />
      ))}
      <div className="reader__edit-line-actions">
        <EditButton
          label="Add word"
          ariaLabel={`Add word to line ${lineNumber}`}
          disabled={locked}
          onClick={() => onChange(addWord(lines, lineIndex))}
        />
        <EditButton
          label="Add paragraph break"
          ariaLabel={`Add paragraph break after line ${lineNumber}`}
          disabled={locked}
          onClick={() => onChange(addLine(lines, lineIndex))}
        />
        <EditButton
          label="Merge next line"
          ariaLabel={`Merge line ${lineNumber} with next`}
          disabled={locked || !canMerge}
          onClick={() => onChange(mergeLineWithNext(lines, lineIndex))}
        />
        <EditButton
          label="Remove line"
          ariaLabel={`Remove line ${lineNumber}`}
          disabled={locked || !canRemove}
          onClick={() => onChange(removeLine(lines, lineIndex))}
        />
      </div>
    </div>
  );
}

function baseDescription(sourceBase: EditorDraft["sourceBase"]): string {
  if (sourceBase === "curator") {
    return "the corrected text";
  }
  if (sourceBase === "ocr") {
    return "the original OCR";
  }
  return "a new transcription";
}

/**
 * The word/line editor for curator text. Every operation keeps source keys on the words
 * so the store can compute boxes deterministically on save.
 */
export function TextEditor({ draft, locked, validationError, onChange }: Readonly<Props>) {
  return (
    <div className="reader__editor">
      <p className="reader__text-muted">
        Editing from {baseDescription(draft.sourceBase)}. Word boxes are computed on save.
      </p>
      {validationError !== null && (
        <p className="reader__text-error" role="alert">
          {validationError}
        </p>
      )}
      {draft.lines.map((line, lineIndex) => (
        <LineItem
          key={line.id}
          lines={draft.lines}
          lineIndex={lineIndex}
          locked={locked}
          onChange={onChange}
        />
      ))}
    </div>
  );
}
