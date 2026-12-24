// policy:file-size allow=700 reason=text panel orchestration, reading panes, and mutation controls share one panel
import { useEffect, useRef, useState } from "react";
import type {
  CommandError,
  OcrPageStatus,
  TextHistoryEntry,
  TextView,
} from "../../lib/bookTypes";
import {
  isOcrBusy,
  panelBusyText,
  reviewedStatus,
  type OcrView,
} from "../../lib/ocrStatus";
import type { PaneDock, TextSettings } from "../../lib/settings";
import { validateEditor } from "../../lib/textEditor";
import { pagesOfSpread } from "./engine";
import type { PaneMode } from "./paneLayout";
import { PaneDockControl } from "./PaneDockControl";
import { TextEditor } from "./TextEditor";
import {
  ComputedBoxes,
  PageTabs,
  TextReadingBody,
  ViewSwitch,
} from "./TextReading";
import { CloseIcon, usePanelFocus } from "./TextPanelChrome";
import { usePageText } from "./usePageText";
import { useTextActions, type TextActionsHandle } from "./useTextActions";

type Props = {
  /** Whether the panel is open. */
  open: boolean;
  /** The open book's canonical root. */
  root: string;
  /** The spread currently on screen. */
  spread: number;
  /** The book's page count. */
  pageCount: number;
  /** The OCR view from the reader, or null before its first query. */
  ocr: OcrView | null;
  /** Persisted per-package text settings. */
  settings: TextSettings;
  /** Update and persist a subset of the text settings. */
  onSettingsChange: (patch: Partial<Omit<TextSettings, "open">>) => void;
  /** Close the panel. */
  onClose: () => void;
  /** Whether the pane takes layout space or overlays the stage. */
  mode?: PaneMode;
  /** Which edge the pane is docked to. */
  dock?: PaneDock;
  /** Change the pane's dock edge. */
  onDockChange?: (dock: PaneDock) => void;
  /** Optional ref that receives the panel's close handler (cancels edits, then closes). */
  closeRef?: { current: (() => void) | null };
};

function MutationNotice({
  error,
  conflict,
  editing,
  onReload,
  onDiscard,
}: Readonly<{
  error: CommandError | null;
  conflict: boolean;
  editing: boolean;
  onReload: () => void;
  onDiscard: () => void;
}>) {
  if (error === null) {
    return null;
  }
  return (
    <div className="reader__text-error" role="alert">
      <p>{error.message}</p>
      {conflict && (
        <div className="reader__text-error-actions">
          <button type="button" className="reader__text-action" onClick={onReload}>
            Reload text
          </button>
          {editing && (
            <button type="button" className="reader__text-action" onClick={onDiscard}>
              Discard changes
            </button>
          )}
        </div>
      )}
    </div>
  );
}

function RepairPrompt({
  disabled,
  onConfirm,
  onCancel,
}: Readonly<{ disabled: boolean; onConfirm: () => void; onCancel: () => void }>) {
  return (
    <fieldset className="reader__repair">
      <legend className="reader__kicker">Confirm repair</legend>
      <p className="reader__text-muted">
        Repair this page file? The raw file is copied to ocr/repair-backups/ first. This does not
        run OCR.
      </p>
      <div className="reader__text-error-actions">
        <button
          type="button"
          className="reader__text-action"
          disabled={disabled}
          onClick={onConfirm}
        >
          Confirm repair
        </button>
        <button type="button" className="reader__text-action" onClick={onCancel}>
          Cancel
        </button>
      </div>
    </fieldset>
  );
}

function ReadingActions({
  view,
  locked,
  actions,
  repairConfirm,
  onRepair,
  onCancelRepair,
  onConfirmRepair,
}: Readonly<{
  view: TextView;
  locked: boolean;
  actions: TextActionsHandle;
  repairConfirm: boolean;
  onRepair: () => void;
  onCancelRepair: () => void;
  onConfirmRepair: () => void;
}>) {
  const invalid = view.invalidReason !== null;
  return (
    <>
      <div className="reader__actions">
        <button
          type="button"
          className="reader__text-action"
          disabled={locked || invalid}
          onClick={actions.startEdit}
        >
          Edit
        </button>
        {invalid && (
          <button
            type="button"
            className="reader__text-action"
            disabled={locked}
            onClick={onRepair}
          >
            Repair page file
          </button>
        )}
      </div>
      {repairConfirm && invalid && (
        <RepairPrompt
          disabled={locked}
          onConfirm={onConfirmRepair}
          onCancel={onCancelRepair}
        />
      )}
    </>
  );
}

function ReadingHistory({
  view,
  disabled,
  actions,
}: Readonly<{
  view: TextView;
  disabled: boolean;
  actions: TextActionsHandle;
}>) {
  const history = view.curator?.history ?? [];
  return (
    <HistoryList
      history={history}
      disabled={disabled}
      onRestore={(index) => void actions.restore(index)}
    />
  );
}

function ReadingPane({
  active,
  error,
  loading,
  view,
  busy,
  pageStatus,
  settings,
  onSettingsChange,
  actions,
  refresh,
  repairConfirm,
  onRepair,
  onCancelRepair,
  onConfirmRepair,
}: Readonly<{
  active: boolean;
  error: CommandError | null;
  loading: boolean;
  view: TextView | null;
  busy: boolean;
  pageStatus: OcrPageStatus | undefined;
  settings: TextSettings;
  onSettingsChange: (patch: Partial<Omit<TextSettings, "open">>) => void;
  actions: TextActionsHandle;
  refresh: () => void;
  repairConfirm: boolean;
  onRepair: () => void;
  onCancelRepair: () => void;
  onConfirmRepair: () => void;
}>) {
  const locked = busy || actions.pending;
  return (
    <>
      {error !== null && (
        <div className="reader__text-error" role="alert">
          <p>Could not read this page: {error.message}</p>
          <button type="button" className="reader__text-action" onClick={refresh}>
            Try again
          </button>
        </div>
      )}
      {view === null && error === null && loading && active && (
        <p className="reader__panel-empty" role="status">
          Reading page text…
        </p>
      )}
      {view !== null && (
        <>
          <ReadingActions
            view={view}
            locked={locked}
            actions={actions}
            repairConfirm={repairConfirm}
            onRepair={onRepair}
            onCancelRepair={onCancelRepair}
            onConfirmRepair={onConfirmRepair}
          />
          <TextReadingBody
            view={view}
            pageStatus={pageStatus}
            busy={busy}
            settings={settings}
            onSettingsChange={onSettingsChange}
          />
          <ComputedBoxes view={view} />
          <ReadingHistory view={view} disabled={locked} actions={actions} />
        </>
      )}
    </>
  );
}

function HistoryList({
  history,
  disabled,
  onRestore,
}: Readonly<{
  history: TextHistoryEntry[];
  disabled: boolean;
  onRestore: (index: number) => void;
}>) {
  if (history.length === 0) {
    return null;
  }
  return (
    <section className="reader__history" aria-label="History">
      <h3 className="reader__kicker">History</h3>
      <ul className="reader__history-list">
        {history.map((entry, index) => (
          <li key={`${entry.updatedAt}-${index}`} className="reader__history-item">
            <p className="reader__text-muted">
              Revision {index + 1} · {entry.updatedAt}
              {entry.reviewed === true ? ` · ${reviewedStatus(true)}` : ""}
            </p>
            {entry.note && <p className="reader__text-muted">{entry.note}</p>}
            <p className="reader__history-text">{entry.text || "(no text)"}</p>
            <button
              type="button"
              className="reader__text-action"
              aria-label={`Restore revision ${index + 1}`}
              disabled={disabled}
              onClick={() => onRestore(index)}
            >
              Restore
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}

function draftValidationError(draft: TextActionsHandle["draft"]): string | null {
  return draft === null
    ? null
    : validateEditor(draft.lines, draft.baseCounts);
}

function activePageFor(
  pages: number[],
  selection: { spread: number; page: number } | null,
  spread: number,
): number | null {
  if (selection !== null && selection.spread === spread && pages.includes(selection.page)) {
    return selection.page;
  }
  return pages[0] ?? null;
}

function isPageSkipped(
  view: TextView | null,
  pageStatus: OcrPageStatus | undefined,
): boolean {
  const marker = view?.curator?.skipped;
  if (marker !== null && marker !== undefined) {
    return marker;
  }
  return pageStatus?.status === "skipped";
}

function EditToolbar({
  actions,
  locked,
  validationError,
}: Readonly<{
  actions: TextActionsHandle;
  locked: boolean;
  validationError: string | null;
}>) {
  return (
    <div className="reader__actions">
      <button
        type="button"
        className="reader__text-action"
        disabled={locked || validationError !== null}
        onClick={() => void actions.save()}
      >
        Save
      </button>
      <button
        type="button"
        className="reader__text-action"
        disabled={locked || actions.dirty}
        onClick={() => void actions.importFile()}
      >
        Import text…
      </button>
      <button
        type="button"
        className="reader__text-action"
        disabled={actions.pending}
        onClick={actions.cancelEdit}
      >
        Cancel
      </button>
      {actions.pending && (
        <output className="reader__text-muted">Working…</output>
      )}
    </div>
  );
}

function ReviewControls({
  view,
  skipped,
  blocked,
  actions,
}: Readonly<{
  view: TextView | null;
  skipped: boolean;
  blocked: boolean;
  actions: TextActionsHandle;
}>) {
  const reviewed = view?.curator?.reviewed === true;
  const reviewedAt = view?.curator?.reviewedAt;
  return (
    <div className="reader__review">
      <p className="reader__text-muted">
        {reviewedStatus(reviewed)}
        {reviewedAt ? ` · ${reviewedAt}` : ""}
        {" · "}
        {skipped ? "Do not OCR" : "OCR allowed"}
      </p>
      <div className="reader__actions">
        <button
          type="button"
          className="reader__text-action"
          disabled={blocked}
          onClick={() => void actions.toggleReviewed()}
        >
          {reviewed ? "Clear reviewed" : "Mark reviewed"}
        </button>
        <button
          type="button"
          className="reader__text-action"
          disabled={blocked}
          onClick={() => void actions.toggleSkipped()}
        >
          {skipped ? "Allow OCR" : "Do not OCR this page"}
        </button>
      </div>
      <p className="reader__text-muted">Skipping never clears existing text.</p>
    </div>
  );
}

function EditingPane({
  view,
  busy,
  skipped,
  actions,
  validationError,
}: Readonly<{
  view: TextView | null;
  busy: boolean;
  skipped: boolean;
  actions: TextActionsHandle;
  validationError: string | null;
}>) {
  const draft = actions.draft;
  if (draft === null) {
    return null;
  }
  const locked = busy || actions.pending;
  const blocked = locked || actions.dirty;
  const stale =
    view !== null &&
    (draft.baseRevision !== view.baseRevision ||
      (draft.sourceBase === "ocr" && draft.baseOcrRevision !== view.ocrRevision));
  const history = view?.curator?.history ?? [];
  return (
    <>
      <EditToolbar actions={actions} locked={locked} validationError={validationError} />
      {stale && (
        <output className="reader__text-busy">
          This page changed elsewhere. Saving will ask you to reload.
        </output>
      )}
      <ReviewControls
        view={view}
        skipped={skipped}
        blocked={blocked}
        actions={actions}
      />
      <TextEditor
        draft={draft}
        locked={locked}
        validationError={validationError}
        onChange={actions.changeLines}
      />
      <HistoryList
        history={history}
        disabled={blocked}
        onRestore={(index) => void actions.restore(index)}
      />
    </>
  );
}

function PanelContent({
  pages,
  activePage,
  editing,
  tabId,
  viewMode,
  onViewMode,
  active,
  error,
  loading,
  view,
  busy,
  pageStatus,
  skipped,
  settings,
  onSettingsChange,
  actions,
  refresh,
  repairConfirm,
  onSelectPage,
  onRepair,
  onCancelRepair,
  onConfirmRepair,
  validationError,
  busyText,
}: Readonly<{
  pages: number[];
  activePage: number | null;
  editing: boolean;
  tabId: string | undefined;
  viewMode: TextSettings["view"];
  onViewMode: (view: TextSettings["view"]) => void;
  active: boolean;
  error: CommandError | null;
  loading: boolean;
  view: TextView | null;
  busy: boolean;
  pageStatus: OcrPageStatus | undefined;
  skipped: boolean;
  settings: TextSettings;
  onSettingsChange: (patch: Partial<Omit<TextSettings, "open">>) => void;
  actions: TextActionsHandle;
  refresh: () => void;
  repairConfirm: boolean;
  onSelectPage: (page: number) => void;
  onRepair: () => void;
  onCancelRepair: () => void;
  onConfirmRepair: () => void;
  validationError: string | null;
  busyText: string | null;
}>) {
  if (pages.length === 0) {
    return <p className="reader__panel-empty">This book has no pages.</p>;
  }
  return (
    <>
      {busyText !== null && (
        <output className="reader__text-busy">{busyText}</output>
      )}
      <PageTabs pages={pages} active={activePage} onSelect={onSelectPage} />
      {!editing && <ViewSwitch view={viewMode} onChange={onViewMode} />}
      <div
        id="reader-text-page"
        role="tabpanel"
        aria-labelledby={tabId}
        className="reader__text-page"
      >
        <MutationNotice
          error={actions.error}
          conflict={actions.conflict}
          editing={editing}
          onReload={actions.reload}
          onDiscard={actions.cancelEdit}
        />
        {editing ? (
          <EditingPane
            view={view}
            busy={busy}
            skipped={skipped}
            actions={actions}
            validationError={validationError}
          />
        ) : (
          <ReadingPane
            active={active}
            error={error}
            loading={loading}
            view={view}
            busy={busy}
            pageStatus={pageStatus}
            settings={settings}
            onSettingsChange={onSettingsChange}
            actions={actions}
            refresh={refresh}
            repairConfirm={repairConfirm}
            onRepair={onRepair}
            onCancelRepair={onCancelRepair}
            onConfirmRepair={onConfirmRepair}
          />
        )}
      </div>
    </>
  );
}


/**
 * The text panel beside the book: read-only views with confidence highlighting, plus explicit
 * editing, import, history, reviewed, skip, and repair actions.
 */
export function TextPanel({
  open,
  root,
  spread,
  pageCount,
  ocr,
  settings,
  onSettingsChange,
  onClose,
  mode = "in-flow",
  dock = "right",
  onDockChange,
  closeRef: closeHandlerRef,
}: Readonly<Props>) {
  const panelRef = useRef<HTMLElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  usePanelFocus(open, panelRef, closeRef);
  const pages = pagesOfSpread(spread, pageCount);
  const [selection, setSelection] = useState<{ spread: number; page: number } | null>(null);
  const [confirmRepairPage, setConfirmRepairPage] = useState<number | null>(null);
  const activePage = activePageFor(pages, selection, spread);
  const active = open && activePage !== null;
  const pageText = usePageText(root, activePage, active);
  const busy = isOcrBusy(ocr);
  const pageStatus =
    activePage === null ? undefined : ocr?.pages[String(activePage)];
  const actions = useTextActions({
    root,
    page: activePage,
    view: pageText.view,
    busy,
    skipped: isPageSkipped(pageText.view, pageStatus),
    refresh: pageText.refresh,
    replace: pageText.replace,
  });
  const validationError = draftValidationError(actions.draft);
  const selectPage = (page: number) => {
    // Selecting the tab that is already active changes nothing: Home on the first tab or a
    // second click must not drop an unsaved draft through cancelEdit.
    if (page === activePage) return;
    if (actions.editing) actions.cancelEdit();
    setConfirmRepairPage(null);
    setSelection({ spread, page });
  };
  const close = () => {
    actions.cancelEdit();
    onClose();
  };
  useEffect(() => {
    if (!closeHandlerRef) return;
    closeHandlerRef.current = close;
    return () => {
      if (closeHandlerRef.current === close) closeHandlerRef.current = null;
    };
  });
  const tabId = activePage === null ? undefined : `reader-text-tab-${activePage}`;

  return (
    <aside
      id="reader-text"
      ref={panelRef}
      className="reader__panel reader__panel--text"
      aria-label="Text"
      data-open={open}
      data-mode={mode}
      inert={!open}
    >
      <div className="reader__panel-head">
        <h2 className="reader__kicker">Text</h2>
        {onDockChange && (
          <PaneDockControl pane="Text" dock={dock} onChange={onDockChange} />
        )}
        <button
          ref={closeRef}
          type="button"
          className="reader__button"
          aria-label="Close text"
          onClick={close}
        >
          <CloseIcon />
        </button>
      </div>
      <div className="reader__text-panel">
        <PanelContent
          pages={pages}
          activePage={activePage}
          editing={actions.editing}
          tabId={tabId}
          viewMode={settings.view}
          onViewMode={(next) => onSettingsChange({ view: next })}
          active={active}
          error={pageText.error}
          loading={pageText.loading}
          view={pageText.view}
          busy={busy}
          pageStatus={pageStatus}
          skipped={isPageSkipped(pageText.view, pageStatus)}
          settings={settings}
          onSettingsChange={onSettingsChange}
          actions={actions}
          refresh={pageText.refresh}
          repairConfirm={activePage !== null && confirmRepairPage === activePage}
          onSelectPage={selectPage}
          onRepair={() => activePage !== null && setConfirmRepairPage(activePage)}
          onCancelRepair={() => setConfirmRepairPage(null)}
          onConfirmRepair={() => {
            void actions.repair().then(() => setConfirmRepairPage(null));
          }}
          validationError={validationError}
          busyText={panelBusyText(ocr)}
        />
      </div>
    </aside>
  );
}
