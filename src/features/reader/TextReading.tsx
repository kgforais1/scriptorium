import { Fragment, useRef, type KeyboardEvent } from "react";
import type {
  OcrLayerView,
  OcrPageStatus,
  OcrWordView,
  TextView,
} from "../../lib/bookTypes";
import { reviewedStatus, skipStatus } from "../../lib/ocrStatus";
import type { TextSettings, TextViewMode } from "../../lib/settings";
import { formatThreshold, highlightSummary, isWordFlagged } from "../../lib/textHighlight";

/** The tab list for the current spread's pages. */
export function PageTabs({
  pages,
  active,
  onSelect,
}: Readonly<{
  pages: number[];
  active: number | null;
  onSelect: (page: number) => void;
}>) {
  const refs = useRef<Array<HTMLButtonElement | null>>([]);
  const onKey = (event: KeyboardEvent<HTMLButtonElement>, index: number) => {
    if (
      event.key !== "ArrowLeft" &&
      event.key !== "ArrowRight" &&
      event.key !== "Home" &&
      event.key !== "End"
    ) {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    if (pages.length === 0) return;
    let next = index;
    if (event.key === "ArrowLeft") next = (index - 1 + pages.length) % pages.length;
    if (event.key === "ArrowRight") next = (index + 1) % pages.length;
    if (event.key === "Home") next = 0;
    if (event.key === "End") next = pages.length - 1;
    onSelect(pages[next]);
    refs.current[next]?.focus();
  };
  return (
    <div className="reader__text-tabs" role="tablist" aria-label="Pages in this spread">
      {pages.map((page, index) => (
        <button
          key={page}
          ref={(node) => {
            refs.current[index] = node;
          }}
          type="button"
          role="tab"
          id={`reader-text-tab-${page}`}
          aria-selected={active === page}
          aria-controls="reader-text-page"
          tabIndex={active === page ? 0 : -1}
          className="reader__text-tab"
          onClick={() => onSelect(page)}
          onKeyDown={(event) => onKey(event, index)}
        >
          Page {page + 1}
        </button>
      ))}
    </div>
  );
}

/** The Published / Original OCR view switch. */
export function ViewSwitch({
  view,
  onChange,
}: Readonly<{ view: TextViewMode; onChange: (view: TextViewMode) => void }>) {
  return (
    <fieldset className="reader__text-switch" aria-label="Text view">
      <button
        type="button"
        className="reader__text-switch-button"
        aria-pressed={view === "published"}
        onClick={() => onChange("published")}
      >
        Published
      </button>
      <button
        type="button"
        className="reader__text-switch-button"
        aria-pressed={view === "ocr"}
        onClick={() => onChange("ocr")}
      >
        Original OCR
      </button>
    </fieldset>
  );
}

function HighlightControls({
  layer,
  settings,
  onChange,
}: Readonly<{
  layer: OcrLayerView;
  settings: TextSettings;
  onChange: (patch: Partial<Omit<TextSettings, "open">>) => void;
}>) {
  const summary = highlightSummary(layer, settings.threshold);
  return (
    <div className="reader__text-controls">
      <label className="reader__text-check">
        <input
          type="checkbox"
          checked={settings.highlight}
          onChange={(event) => onChange({ highlight: event.target.checked })}
        />
        <span>Highlight uncertain words</span>
      </label>
      {settings.highlight && (
        <>
          <label className="reader__text-slider">
            <span>Confidence threshold</span>
            <input
              type="range"
              min={0}
              max={1}
              step={0.0001}
              value={settings.threshold}
              aria-label="Confidence threshold"
              onChange={(event) => onChange({ threshold: Number(event.target.value) })}
            />
            <output>{formatThreshold(settings.threshold)}</output>
          </label>
          <output className="reader__text-count">
            {summary.total === 0
              ? "No OCR words to flag."
              : `${summary.flagged} of ${summary.total} words flagged (${summary.percentage.toFixed(1)}%)`}
          </output>
          <p className="reader__text-legend">
            <span className="reader__text-swatch" aria-hidden="true" />
            Tinted and underlined words have confidence below {formatThreshold(settings.threshold)}.
          </p>
        </>
      )}
    </div>
  );
}

function OcrWord({
  word,
  flagged,
}: Readonly<{ word: OcrWordView; flagged: boolean }>) {
  const confidence = `confidence ${word.conf.toFixed(4)}`;
  return (
    <span
      className={
        flagged ? "reader__text-word reader__text-word--flagged" : "reader__text-word"
      }
      data-flagged={flagged ? "true" : undefined}
      title={`${word.text} — ${confidence}${flagged ? " (below threshold)" : ""}`}
      aria-label={
        flagged ? `${word.text}, ${confidence}, below threshold` : `${word.text}, ${confidence}`
      }
    >
      {word.text}
    </span>
  );
}

function OcrBody({
  layer,
  highlight,
  threshold,
}: Readonly<{ layer: OcrLayerView; highlight: boolean; threshold: number }>) {
  if (layer.lines.length === 0) {
    return <div className="reader__text-body">{layer.text || "No OCR words on this page."}</div>;
  }
  return (
    <div className="reader__text-body reader__text-body--ocr" data-source="ocr">
      {layer.lines.map((line) => {
        const lineKey = `${line.bbox.join("-")}:${line.words
          .map((word) => `${word.text}@${word.bbox.join("-")}:${word.conf}`)
          .join("|")}`;
        return (
          <div className="reader__text-line" key={lineKey}>
            {line.words.map((word, wordIndex) => {
              const wordKey = `${word.text}@${word.bbox.join("-")}:${word.conf}`;
              return (
                <Fragment key={wordKey}>
                  {wordIndex > 0 ? " " : null}
                  <OcrWord
                    word={word}
                    flagged={highlight && isWordFlagged(word.conf, threshold)}
                  />
                </Fragment>
              );
            })}
          </div>
        );
      })}
    </div>
  );
}

function publishedSource(view: TextView): "curator" | "ocr" | "pdf" | "none" {
  // The backend publishes the first layer present with a `text` string, so an OCR layer with an
  // empty text still wins over the PDF layer. Presence, not truthiness, identifies the source.
  if (view.curator?.text !== null && view.curator?.text !== undefined) return "curator";
  if (view.ocr !== null) return "ocr";
  if (view.pdfText !== null) return "pdf";
  return "none";
}

function skippedOnPage(
  view: TextView,
  pageStatus: OcrPageStatus | undefined,
): boolean {
  const marker = view.curator?.skipped;
  if (marker !== null && marker !== undefined) {
    return marker;
  }
  return pageStatus?.status === "skipped";
}

function emptyMessage(
  view: TextView,
  pageStatus: OcrPageStatus | undefined,
  busy: boolean,
): string {
  if (pageStatus?.status === "failed") {
    return `Text recognition failed: ${pageStatus.error}`;
  }
  if (skippedOnPage(view, pageStatus)) {
    return "Text recognition is skipped for this page.";
  }
  if (busy) {
    return "Reading text…";
  }
  if (pageStatus?.status === "pending") {
    return "Text has not been recognised for this page yet.";
  }
  if (pageStatus?.status === "done") {
    return "No text was recognised on this page.";
  }
  return "No text on this page.";
}

function SourceNote({
  view,
  pageStatus,
}: Readonly<{ view: TextView; pageStatus: OcrPageStatus | undefined }>) {
  const source = publishedSource(view);
  const skipped = skippedOnPage(view, pageStatus);
  return (
    <div className="reader__text-notes">
      {source === "curator" && <span className="reader__text-chip">Corrected text</span>}
      {source === "ocr" && <span className="reader__text-chip">From the original OCR</span>}
      {source === "pdf" && <span className="reader__text-chip">PDF text (view-only)</span>}
      {view.curator?.legacy && <span className="reader__text-chip">Legacy text</span>}
      {view.curator?.reviewed === true && (
        <span className="reader__text-chip">{reviewedStatus(true)}</span>
      )}
      {skipped && <span className="reader__text-chip">{skipStatus(true)}</span>}
      {view.curator?.repair && (
        <p className="reader__text-muted">
          Repaired; backup saved at <code>{view.curator.repair.backup}</code>.
        </p>
      )}
    </div>
  );
}

function PublishedBody({
  view,
  pageStatus,
  busy,
}: Readonly<{ view: TextView; pageStatus: OcrPageStatus | undefined; busy: boolean }>) {
  const hasText = view.publishedText !== null && view.publishedText !== "";
  return (
    <>
      <SourceNote view={view} pageStatus={pageStatus} />
      {hasText ? (
        <div className="reader__text-body" data-source={publishedSource(view)}>
          {view.publishedText}
        </div>
      ) : (
        <p className="reader__panel-empty">{emptyMessage(view, pageStatus, busy)}</p>
      )}
    </>
  );
}

function missingOcrMessage(
  view: TextView,
  pageStatus: OcrPageStatus | undefined,
  busy: boolean,
): string {
  if (view.pdfText !== null && view.pdfText !== "") {
    return "This page has PDF text only; there is no OCR layer.";
  }
  if (view.curator?.legacy) {
    return "This page has legacy curator text and no OCR layer.";
  }
  return emptyMessage(view, pageStatus, busy);
}

function OcrViewBody({
  view,
  pageStatus,
  busy,
  settings,
  onSettingsChange,
}: Readonly<{
  view: TextView;
  pageStatus: OcrPageStatus | undefined;
  busy: boolean;
  settings: TextSettings;
  onSettingsChange: (patch: Partial<Omit<TextSettings, "open">>) => void;
}>) {
  const layer = view.ocr;
  if (layer === null) {
    return (
      <p className="reader__panel-empty">
        {missingOcrMessage(view, pageStatus, busy)}
      </p>
    );
  }
  return (
    <>
      <HighlightControls layer={layer} settings={settings} onChange={onSettingsChange} />
      <OcrBody layer={layer} highlight={settings.highlight} threshold={settings.threshold} />
    </>
  );
}

/** The read-only page body: text view or original OCR view, with explicit empty/invalid states. */
export function TextReadingBody({
  view,
  pageStatus,
  busy,
  settings,
  onSettingsChange,
}: Readonly<{
  view: TextView;
  pageStatus: OcrPageStatus | undefined;
  busy: boolean;
  settings: TextSettings;
  onSettingsChange: (patch: Partial<Omit<TextSettings, "open">>) => void;
}>) {
  if (view.invalidReason !== null) {
    return (
      <p className="reader__panel-empty">
        This page file is invalid. {view.invalidReason}
      </p>
    );
  }
  if (settings.view === "ocr") {
    return (
      <OcrViewBody
        view={view}
        pageStatus={pageStatus}
        busy={busy}
        settings={settings}
        onSettingsChange={onSettingsChange}
      />
    );
  }
  return <PublishedBody view={view} pageStatus={pageStatus} busy={busy} />;
}

/** The word boxes computed on the last save, when the curator layer has lines. */
export function ComputedBoxes({ view }: Readonly<{ view: TextView }>) {
  const lines = view.curator?.lines ?? [];
  if (lines.length === 0) {
    return null;
  }
  const boxed = lines.flatMap((line) =>
    line.words.filter((word) => word.bbox !== null).map((word) => ({
      text: word.text,
      bbox: word.bbox as [number, number, number, number],
    })),
  );
  return (
    <details className="reader__boxes">
      <summary>Word boxes</summary>
      {boxed.length === 0 ? (
        <p className="reader__text-muted">No word boxes (all null).</p>
      ) : (
        <ul className="reader__box-list">
          {boxed.map((word, index) => (
            <li key={`${word.text}-${index}`}>
              {word.text} — [{word.bbox.map((value) => value.toFixed(3)).join(", ")}]
            </li>
          ))}
        </ul>
      )}
    </details>
  );
}
