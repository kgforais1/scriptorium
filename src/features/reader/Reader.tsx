import { useCallback, useEffect, useRef, useState } from "react";
import lamplitRaw from "../../../design/skins/lamplit/scene.json";
import type { BookView } from "../../lib/bookTypes";
import { parseScene, pagesOfSpread, spreadCount, spreadOfPage, type EngineChange, type Scene } from "./engine";
import { canvasLabel, pageIndicator, pageLabel, pageRange } from "./labels";
import { NotesPanel } from "./NotesPanel";
import { barReserveFor } from "./paneLayout";
import { ReaderBar } from "./ReaderBar";
import { ReaderHeader } from "./ReaderHeader";
import { ReaderPaneArea } from "./ReaderPaneArea";
import { ReaderStatus } from "./ReaderStatus";
import { TextLayer } from "./TextLayer";
import { TextPanel } from "./TextPanel";
import { useBookSession } from "./useBookSession";
import { useEngine } from "./useEngine";
import { useGeometryFrame } from "./useGeometryFrame";
import { useOcrStatus } from "./useOcrStatus";
import { usePageNotes } from "./usePageNotes";
import { useEscape, usePageKeys } from "./useReaderKeys";
import { useReducedMotion } from "./useReducedMotion";
import { useReaderPanels } from "./useReaderPanels";
import { useSearch } from "./useSearch";
import "./reader.css";

type Props = {
  book: BookView;
  /** Called once the book is closed and its last page is saved. */
  onClose: () => void;
  /** The scene to draw. Defaults to the lamplit scene. */
  scene?: Scene;
};

/** The spread the engine has settled on, or the opening one before the first change. */
function settledSpread(change: EngineChange | null, opened: number): number {
  return change?.spread ?? opened;
}

/** The spread on show, including a scrubber hold while a jump runs. */
function shownSpread(scrub: number | null, settled: number): number {
  return scrub ?? settled;
}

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
  const session = useBookSession(book.root, openedSpread, onClose);
  const { save } = session;
  const notes = usePageNotes(pageCount, openedSpread, change);
  const { spreadChanged } = notes;
  const ocr = useOcrStatus(book.root);
  const geometry = useGeometryFrame();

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
    onGeometry: geometry.onGeometry,
  });

  // A hit activated while the engine still decodes is replayed once it is ready, not lost.
  const pendingJump = useRef<number | null>(null);
  const jumpToPage = useCallback(
    (page: number) => {
      const controller = controllerRef.current;
      if (controller) {
        controller.goTo(spreadOfPage(page));
      } else {
        pendingJump.current = page;
      }
    },
    [controllerRef],
  );
  useEffect(() => {
    if (status !== "ready" || pendingJump.current === null) return;
    const page = pendingJump.current;
    pendingJump.current = null;
    controllerRef.current?.goTo(spreadOfPage(page));
  }, [controllerRef, status]);
  const search = useSearch(book.root, jumpToPage);
  const textCloseRef = useRef<(() => void) | null>(null);
  const leaveRef = useRef<((leave: () => void) => void) | null>(null);
  const closeBook = () => {
    const leave = () => void session.close();
    if (leaveRef.current) leaveRef.current(leave);
    else leave();
  };
  const requestCloseText = useCallback(() => {
    if (!textCloseRef.current) return false;
    textCloseRef.current();
    return true;
  }, []);
  const {
    notesOpen,
    notesDock,
    textOpen,
    textDock,
    textSettings,
    anyOpen,
    closeNotes,
    hideText,
    closePanels,
    showText,
    toggleNotes,
    setNotesDock,
    setTextDock,
    paneSizes,
    setPaneSizes,
    updateTextSettings,
  } = useReaderPanels(book.root, book.id, search, requestCloseText);

  const [viewport, setViewport] = useState(() => ({
    width: typeof window === "undefined" ? 1024 : window.innerWidth,
    height: typeof window === "undefined" ? 768 : window.innerHeight,
  }));
  useEffect(() => {
    const onResize = () =>
      setViewport({ width: window.innerWidth, height: window.innerHeight });
    onResize();
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);
  const [barHeight, setBarHeight] = useState(0);

  const spreads = change?.spreads ?? spreadCount(pageCount);
  const settled = settledSpread(change, openedSpread);
  const shown = shownSpread(scrub, settled);
  const ready = status === "ready" && change !== null;
  const turning = change?.turning ?? false;
  const labelForPage = useCallback(
    (page: number) => pageLabel(book.pages[page]?.pageLabel, page),
    [book.pages],
  );

  usePageKeys(controllerRef, spreads);
  useEscape(anyOpen, closePanels);

  const indicator = pageIndicator(shown, pageCount);

  return (
    <div
      className="reader"
      data-turning={turning}
      data-scrubbing={scrub !== null}
      data-notes={notesOpen}
      data-text={textOpen}
    >
      <ReaderPaneArea
        notes={{ open: notesOpen, dock: notesDock }}
        text={{ open: textOpen, dock: textDock }}
        viewportWidth={viewport.width}
        viewportHeight={viewport.height}
        barReserve={barReserveFor(barHeight)}
        sizes={paneSizes}
        onSizesChange={setPaneSizes}
        stage={
          <>
            {pageCount > 0 && status !== "error" && (
              <canvas
                ref={canvasRef}
                className="reader__canvas"
                data-ready={ready}
                tabIndex={0}
                aria-label={canvasLabel(settled, pageCount)}
              />
            )}
            <TextLayer
              book={book}
              canvasRef={canvasRef}
              geometry={geometry}
              pages={pagesOfSpread(settled, pageCount)}
              ready={ready}
              turning={turning}
              selectText={textSettings.selectText}
              marks={search.marks}
            />
            <ReaderStatus
              empty={pageCount === 0}
              loading={status === "loading"}
              error={status === "error" ? error : null}
            />
          </>
        }
        renderText={({ mode, dock }) => (
          <TextPanel
            open={textOpen}
            root={book.root}
            spread={shown}
            pageCount={pageCount}
            ocr={ocr.view}
            settings={textSettings}
            onSettingsChange={updateTextSettings}
            onClose={hideText}
            mode={mode}
            dock={dock}
            onDockChange={setTextDock}
            closeRef={textCloseRef}
            leaveRef={leaveRef}
          />
        )}
        renderNotes={({ mode, dock }) => (
          <NotesPanel
            open={notesOpen}
            onClose={closeNotes}
            mode={mode}
            dock={dock}
            onDockChange={setNotesDock}
          />
        )}
      />
      <ReaderHeader
        title={book.title}
        indicator={indicator}
        search={search}
        labelForPage={labelForPage}
        pageCount={pageCount}
        closing={session.closing}
        onClose={closeBook}
        ocr={ocr.view}
        ocrError={ocr.error}
        selectText={textSettings.selectText}
        onToggleSelectText={() =>
          updateTextSettings({ selectText: !textSettings.selectText })
        }
        onShowText={showText}
        onRerun={ocr.rerun}
        onStop={ocr.stop}
        onResume={ocr.resume}
      />
      <ReaderBar
        onBarHeight={setBarHeight}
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
    </div>
  );
}
