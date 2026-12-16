import { useCallback, useEffect, useState } from "react";
import {
  loadTextSettings,
  saveTextSettings,
  type TextSettings,
} from "../../lib/settings";

/** The reader's side-panel state: notes and the text panel's persisted settings. */
export interface ReaderPanels {
  /** Whether the notes panel is open. */
  notesOpen: boolean;
  /** The text panel's persisted settings. */
  textSettings: TextSettings;
  /** Whether either side panel is open. */
  anyOpen: boolean;
  /** Close the notes panel. */
  closeNotes: () => void;
  /** Close the text panel. */
  closeText: () => void;
  /** Close both side panels. */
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
 *
 * @param root - The book's canonical root.
 * @param bookId - The book id.
 * @returns The panel state and actions.
 */
export function useReaderPanels(root: string, bookId: string): ReaderPanels {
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
  const closePanels = useCallback(() => {
    setNotesOpen(false);
    updateTextSettings({ open: false });
  }, [updateTextSettings]);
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
    anyOpen: notesOpen || textSettings.open,
    closeNotes,
    closeText,
    closePanels,
    showText,
    toggleNotes,
    updateTextSettings,
  };
}
