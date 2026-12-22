import { useCallback, useEffect, useState } from "react";
import {
  loadTextSettings,
  saveTextSettings,
  type TextSettings,
} from "../../lib/settings";

/** The search results, so the reader's Escape order can close them before the panels. */
export interface SearchSurface {
  /** Whether the results are open. */
  open: boolean;
  /** Close the results. */
  close: () => void;
}

/** The reader's side-panel state: notes, the text panel's persisted settings, and search. */
export interface ReaderPanels {
  /** Whether the notes panel is open. */
  notesOpen: boolean;
  /** The text panel's persisted settings. */
  textSettings: TextSettings;
  /** Whether the search results or either side panel is open. */
  anyOpen: boolean;
  /** Close the notes panel. */
  closeNotes: () => void;
  /** Close the text panel. */
  closeText: () => void;
  /** Close one open surface, in order: search results, notes, then the text panel. */
  closePanels: () => void;
  /** Open the text panel and close notes. */
  showText: () => void;
  /** Toggle notes; opening notes closes the text panel. */
  toggleNotes: () => void;
  /** Update and persist text settings. */
  updateTextSettings: (patch: Partial<TextSettings>) => void;
}

/**
 * Keeps the reader's notes and text panel states and persists the text settings per package.
 * It also folds the search results into the Escape order, so one press closes one surface.
 *
 * @param root - The book's canonical root.
 * @param bookId - The book id.
 * @param search - The search results surface.
 * @returns The panel state and actions.
 */
export function useReaderPanels(
  root: string,
  bookId: string,
  search: SearchSurface,
): ReaderPanels {
  const [notesOpen, setNotesOpen] = useState(false);
  const [textSettings, setTextSettings] = useState<TextSettings>(() =>
    loadTextSettings(root, bookId),
  );
  useEffect(() => {
    saveTextSettings(root, bookId, textSettings);
  }, [bookId, root, textSettings]);
  const updateTextSettings = useCallback((patch: Partial<TextSettings>) => {
    setTextSettings((previous) => ({ ...previous, ...patch }));
  }, []);
  const closeNotes = useCallback(() => setNotesOpen(false), []);
  const closeText = useCallback(
    () => updateTextSettings({ open: false }),
    [updateTextSettings],
  );
  const { open: searchOpen, close: closeSearch } = search;
  const closePanels = useCallback(() => {
    if (searchOpen) {
      closeSearch();
    } else if (notesOpen) {
      setNotesOpen(false);
    } else if (textSettings.open) {
      updateTextSettings({ open: false });
    }
  }, [closeSearch, notesOpen, searchOpen, textSettings.open, updateTextSettings]);
  const showText = useCallback(() => {
    setNotesOpen(false);
    updateTextSettings({ open: true });
  }, [updateTextSettings]);
  const toggleNotes = useCallback(() => {
    setNotesOpen((open) => !open);
    updateTextSettings({ open: false });
  }, [updateTextSettings]);
  return {
    notesOpen,
    textSettings,
    anyOpen: searchOpen || notesOpen || textSettings.open,
    closeNotes,
    closeText,
    closePanels,
    showText,
    toggleNotes,
    updateTextSettings,
  };
}
