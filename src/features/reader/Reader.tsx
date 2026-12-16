import { useCallback, useState } from "react";
import lamplitRaw from "../../../design/skins/lamplit/scene.json";
import type { BookView } from "../../lib/bookTypes";
import { parseScene, spreadCount, spreadOfPage, type EngineChange, type Scene } from "./engine";
import { canvasLabel, pageIndicator, pageRange } from "./labels";
import { NotesPanel } from "./NotesPanel";
import { ReaderBar } from "./ReaderBar";
import { ReaderHeader } from "./ReaderHeader";
import { ReaderStatus } from "./ReaderStatus";
import { TextPanel } from "./TextPanel";
import { useBookSession } from "./useBookSession";
import { useEngine } from "./useEngine";
import { useOcrStatus } from "./useOcrStatus";
import { usePageNotes } from "./usePageNotes";
import { useEscape, usePageKeys } from "./useReaderKeys";
import { useReducedMotion } from "./useReducedMotion";
import { useReaderPanels } from "./useReaderPanels";
import "./reader.css";

type Props = {
  book: BookView;
  /** Called once the book is closed and its last page is saved. */
  onClose: () => void;
  /** The scene to draw. Defaults to the lamplit scene. */
  scene?: Scene;
};

/**
 * The reader: the flipbook canvas with its chrome. Give it a `key` per book. It saves the first
 * scan of each spread, shows a failed save in the bottom bar, and closes through **Close book**.
 */
export function Reader({ book, onClose, scene }: Readonly<Props>) {
  const [defaultScene] = useState(() => parseScene(lamplitRaw));
  const pageCount = book.pages.length;
  const openedSpread = spreadOfPage(book.lastReadPage);
  const reduced = useReducedMotion();
  const [change, setChange] = useState<EngineChange | null>(null);
  const [scrub, setScrub] = useState<number | null>(null);
  const {
    notesOpen,
    textSettings,
    anyOpen,
    closeNotes,
    closeText,
    closePanels,
    showText,
    toggleNotes,
    updateTextSettings,
  } = useReaderPanels(book.root, book.id);
  const session = useBookSession(book.root, openedSpread, onClose);
  const { save } = session;
  const notes = usePageNotes(pageCount, openedSpread, change);
  const { spreadChanged } = notes;
  const ocr = useOcrStatus(book.root);

  const onChange = useCallback(
    (next: EngineChange) => {
      setChange(next);
      // The scrubber follows the engine again once the engine settles, wherever it landed.
      if (!next.turning) setScrub(null);
      spreadChanged(next.spread);
      save(next.spread);
    },
    [save, spreadChanged],
  );

  const { canvasRef, controllerRef, status, error } = useEngine({
    book,
    scene: scene ?? defaultScene,
    reduced,
    onChange,
    onPageError: notes.pageFailed,
    onRecover: notes.recovered,
  });

  const spreads = change?.spreads ?? spreadCount(pageCount);
  const shown = scrub ?? change?.spread ?? openedSpread;
  const ready = status === "ready" && change !== null;
  const turning = change?.turning ?? false;

  usePageKeys(controllerRef, spreads);
  useEscape(anyOpen, closePanels);

  const indicator = pageIndicator(shown, pageCount);

  return (
    <div
      className="reader"
      data-turning={turning}
      data-scrubbing={scrub !== null}
      data-notes={notesOpen}
      data-text={textSettings.open}
    >
      {pageCount > 0 && status !== "error" && (
        <canvas
          ref={canvasRef}
          className="reader__canvas"
          data-ready={ready}
          tabIndex={0}
          aria-label={canvasLabel(change?.spread ?? openedSpread, pageCount)}
        />
      )}
      <ReaderStatus empty={pageCount === 0} loading={status === "loading"} error={status === "error" ? error : null} />
      <ReaderHeader
        title={book.title}
        indicator={indicator}
        closing={session.closing}
        onClose={() => void session.close()}
        ocr={ocr.view}
        ocrError={ocr.error}
        onShowText={showText}
        onRerun={ocr.rerun}
        onStop={ocr.stop}
        onResume={ocr.resume}
      />
      <ReaderBar
        spread={shown}
        spreads={spreads}
        rangeLabel={pageRange(shown, pageCount)}
        indicator={indicator}
        enabled={ready}
        notesOpen={notesOpen}
        saveNote={session.saveError}
        pageNote={notes.pageNote}
        onPrev={() => controllerRef.current?.prev()}
        onNext={() => controllerRef.current?.next()}
        onScrub={(s) => {
          // A step back to the settled spread starts no turn, so no change would clear the hold.
          setScrub(!turning && s === change?.spread ? null : s);
          controllerRef.current?.goTo(s);
        }}
        onToggleNotes={toggleNotes}
      />
      <NotesPanel open={notesOpen} onClose={closeNotes} />
      <TextPanel
        open={textSettings.open}
        root={book.root}
        spread={shown}
        pageCount={pageCount}
        ocr={ocr.view}
        settings={textSettings}
        onSettingsChange={updateTextSettings}
        onClose={closeText}
      />
    </div>
  );
}
