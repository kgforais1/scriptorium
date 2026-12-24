import { useCallback, useEffect, useMemo, useState } from "react";
import {
  loadReaderLayoutSettings,
  loadTextSettings,
  saveReaderLayoutSettings,
  saveTextSettings,
  type PaneDock,
  type PaneSizes,
  type ReaderLayoutSettings,
  type TextSettings,
} from "../../lib/settings";

/** The search results, so the reader's Escape order can close them before the panels. */
export interface SearchSurface {
  /** Whether the results are open. */
  open: boolean;
  /** Close the results. */
  close: () => void;
}

/** The reader's pane state: notes and text open flags/docks, text settings, and search. */
export interface ReaderPanels {
  /** Whether the notes panel is open. */
  notesOpen: boolean;
  /** The notes pane's dock edge. */
  notesDock: PaneDock;
  /** Whether the text panel is open. */
  textOpen: boolean;
  /** The text pane's dock edge. */
  textDock: PaneDock;
  /** The text panel's persisted settings (its `open` mirrors the layout for compatibility). */
  textSettings: TextSettings;
  /** Whether the search results or either side panel is open. */
  anyOpen: boolean;
  /** Close the notes panel. */
  closeNotes: () => void;
  /** Close the text panel without cancelling an edit draft (the raw layout close). */
  hideText: () => void;
  /** Close the text panel: call `requestCloseText` when wired; fall back to the raw layout close. */
  closeText: () => void;
  /** Close one open surface, in order: search results, notes, then the text panel. */
  closePanels: () => void;
  /** Open the text panel without closing notes. */
  showText: () => void;
  /** Toggle notes without closing the text panel. */
  toggleNotes: () => void;
  /** Choose the notes pane's dock edge. */
  setNotesDock: (dock: PaneDock) => void;
  /** Choose the text pane's dock edge. */
  setTextDock: (dock: PaneDock) => void;
  /** The pane sizes the reader chose. */
  paneSizes: PaneSizes | undefined;
  /** Replace and persist the pane sizes. */
  setPaneSizes: (sizes: PaneSizes) => void;
  /** Update and persist text settings (layout owns the open flag). */
  updateTextSettings: (patch: Partial<Omit<TextSettings, "open">>) => void;
}

const dockPatch = (layout: ReaderLayoutSettings, pane: "notes" | "text", dock: PaneDock) =>
  layout[pane].dock === dock
    ? layout
    : { ...layout, [pane]: { ...layout[pane], dock } };

const openPatch = (
  layout: ReaderLayoutSettings,
  pane: "notes" | "text",
  open: boolean,
) =>
  layout[pane].open === open
    ? layout
    : { ...layout, [pane]: { ...layout[pane], open } };

/**
 * Keeps the reader's notes and text pane states and persists the pane layout and text settings
 * per package. It also folds the search results into the Escape order, so one press closes one
 * surface.
 *
 * @param root - The book's canonical root.
 * @param bookId - The book id.
 * @param search - The search results surface.
 * @param requestCloseText - Optional close handler for the text panel (cancels edits). It
 * returns true when it handled the close; otherwise closing falls back to the layout close.
 * @returns The panel state and actions.
 */
export function useReaderPanels(
  root: string,
  bookId: string,
  search: SearchSurface,
  requestCloseText?: () => boolean,
): ReaderPanels {
  const [layout, setLayout] = useState<ReaderLayoutSettings>(() =>
    loadReaderLayoutSettings(root, bookId),
  );
  const [textFields, setTextFields] = useState<TextSettings>(() =>
    loadTextSettings(root, bookId),
  );
  useEffect(() => {
    saveReaderLayoutSettings(root, bookId, layout);
  }, [bookId, root, layout]);
  const textSettings = useMemo<TextSettings>(
    () => ({ ...textFields, open: layout.text.open }),
    [layout.text.open, textFields],
  );
  useEffect(() => {
    saveTextSettings(root, bookId, textSettings);
  }, [bookId, root, textSettings]);
  const updateTextSettings = useCallback(
    (patch: Partial<Omit<TextSettings, "open">>) => {
      setTextFields((previous) => ({ ...previous, ...patch }));
    },
    [],
  );
  const closeNotes = useCallback(() => {
    setLayout((previous) => openPatch(previous, "notes", false));
  }, []);
  const hideText = useCallback(() => {
    setLayout((previous) => openPatch(previous, "text", false));
  }, []);
  const closeText = useCallback(() => {
    const handled = requestCloseText?.() ?? false;
    if (!handled) hideText();
  }, [hideText, requestCloseText]);
  const showText = useCallback(() => {
    setLayout((previous) => openPatch(previous, "text", true));
  }, []);
  const toggleNotes = useCallback(() => {
    setLayout((previous) => openPatch(previous, "notes", !previous.notes.open));
  }, []);
  const setNotesDock = useCallback((dock: PaneDock) => {
    setLayout((previous) => dockPatch(previous, "notes", dock));
  }, []);
  const setTextDock = useCallback((dock: PaneDock) => {
    setLayout((previous) => dockPatch(previous, "text", dock));
  }, []);
  const setPaneSizes = useCallback((sizes: PaneSizes) => {
    setLayout((previous) => ({ ...previous, sizes }));
  }, []);
  const { open: searchOpen, close: closeSearch } = search;
  const closePanels = useCallback(() => {
    if (searchOpen) {
      closeSearch();
    } else if (layout.notes.open) {
      setLayout((previous) => openPatch(previous, "notes", false));
    } else if (layout.text.open) {
      closeText();
    }
  }, [closeSearch, closeText, layout.notes.open, layout.text.open, searchOpen]);
  return {
    notesOpen: layout.notes.open,
    notesDock: layout.notes.dock,
    textOpen: layout.text.open,
    textDock: layout.text.dock,
    textSettings,
    anyOpen: searchOpen || layout.notes.open || layout.text.open,
    closeNotes,
    hideText,
    closeText,
    closePanels,
    showText,
    toggleNotes,
    setNotesDock,
    setTextDock,
    paneSizes: layout.sizes,
    setPaneSizes,
    updateTextSettings,
  };
}
