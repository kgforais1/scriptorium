//! Per-package reader text settings, stored in localStorage keyed by root and book id.

/** The edge a reader pane can dock to. */
export type PaneDock = "bottom" | "left" | "right";

/** One reader pane's persisted open state and dock edge. */
export interface PaneLayout {
  /** Whether the pane is open. */
  open: boolean;
  /** Which reader edge the pane docks to. */
  dock: PaneDock;
}

/** Per-package pane layout for the notes and text panes. */
export interface ReaderLayoutSettings {
  /** The notes pane layout. */
  notes: PaneLayout;
  /** The text pane layout. */
  text: PaneLayout;
}

/** The two text views in the panel. */
export type TextViewMode = "published" | "ocr";

/** One package's persisted text-panel state. */
export interface TextSettings {
  /** Whether the text panel is open. Legacy field read only for migration. */
  open: boolean;
  /** Whether the hidden text overlay accepts selection and copying. Off by default. */
  selectText: boolean;
  /** Whether uncertain OCR words are highlighted. Off by default. */
  highlight: boolean;
  /** Words with `conf` below this value are flagged. */
  threshold: number;
  /** The panel's active view. */
  view: TextViewMode;
}

/** The calibrated starting confidence threshold. */
export const DEFAULT_THRESHOLD = 0.9313;

/** Defaults for a package that has no saved settings. */
export const DEFAULT_TEXT_SETTINGS: Readonly<TextSettings> = {
  open: false,
  selectText: false,
  highlight: false,
  threshold: DEFAULT_THRESHOLD,
  view: "published",
};

/** Defaults for one pane's layout. */
export const DEFAULT_PANE_LAYOUT: Readonly<PaneLayout> = {
  open: false,
  dock: "right",
};

/** Defaults for a package that has no saved pane layout. */
export const DEFAULT_READER_LAYOUT_SETTINGS: Readonly<ReaderLayoutSettings> = {
  notes: { ...DEFAULT_PANE_LAYOUT },
  text: { ...DEFAULT_PANE_LAYOUT },
};

type Readable = Pick<Storage, "getItem">;
type Writable = Pick<Storage, "setItem"> &
  Partial<Pick<Storage, "getItem">>;

function browserStorage(): Storage | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

function clampThreshold(value: unknown): number {
  if (typeof value !== "number" || !Number.isFinite(value)) {
    return DEFAULT_THRESHOLD;
  }
  return Math.min(1, Math.max(0, value));
}

/**
 * The storage-safe form of a canonical package root.
 *
 * Only a Windows root (a drive letter, then a separator, or a UNC `\\server\share` prefix)
 * has its backslashes read as path separators. On POSIX a backslash is an ordinary file-name
 * character, so `/tmp/A\B` and `/tmp/A/B` are different packages and must keep different keys.
 */
function canonicalRoot(root: string): string {
  const isWindows = /^[A-Za-z]:[\\/]/.test(root) || root.startsWith("\\\\");
  let canonical = isWindows ? root.split("\\").join("/") : root;
  while (canonical.endsWith("/")) {
    canonical = canonical.slice(0, -1);
  }
  return canonical;
}

function keyFor(prefix: string, root: string, bookId: string): string {
  return `${prefix}:${encodeURIComponent(canonicalRoot(root))}:${encodeURIComponent(bookId)}`;
}

function sanitize(value: unknown): TextSettings {
  if (typeof value !== "object" || value === null) {
    return { ...DEFAULT_TEXT_SETTINGS };
  }
  const raw = value as Record<string, unknown>;
  return {
    open: typeof raw.open === "boolean" ? raw.open : DEFAULT_TEXT_SETTINGS.open,
    selectText:
      typeof raw.selectText === "boolean"
        ? raw.selectText
        : DEFAULT_TEXT_SETTINGS.selectText,
    highlight:
      typeof raw.highlight === "boolean"
        ? raw.highlight
        : DEFAULT_TEXT_SETTINGS.highlight,
    threshold: clampThreshold(raw.threshold),
    view: raw.view === "ocr" ? "ocr" : "published",
  };
}

function sanitizeDock(value: unknown): PaneDock {
  return value === "left" || value === "bottom" ? value : "right";
}

function sanitizePaneLayout(value: unknown): PaneLayout {
  if (typeof value !== "object" || value === null) {
    return { ...DEFAULT_PANE_LAYOUT };
  }
  const raw = value as Record<string, unknown>;
  return {
    open: typeof raw.open === "boolean" ? raw.open : DEFAULT_PANE_LAYOUT.open,
    dock: sanitizeDock(raw.dock),
  };
}

function sanitizeLayout(value: unknown): ReaderLayoutSettings {
  if (typeof value !== "object" || value === null) {
    return {
      notes: { ...DEFAULT_PANE_LAYOUT },
      text: { ...DEFAULT_PANE_LAYOUT },
    };
  }
  const raw = value as Record<string, unknown>;
  return {
    notes: sanitizePaneLayout(raw.notes),
    text: sanitizePaneLayout(raw.text),
  };
}

function readTextSettingsFromStore(store: Readable, root: string, bookId: string): TextSettings {
  try {
    const raw = store.getItem(keyFor("scriptorium.text", root, bookId));
    return raw === null ? { ...DEFAULT_TEXT_SETTINGS } : sanitize(JSON.parse(raw));
  } catch {
    return { ...DEFAULT_TEXT_SETTINGS };
  }
}

function writeLayout(
  store: Writable,
  root: string,
  bookId: string,
  settings: ReaderLayoutSettings,
): void {
  try {
    store.setItem(keyFor("scriptorium.layout", root, bookId), JSON.stringify(settings));
  } catch {
    // A full or blocked storage must not stop the reader.
  }
}

/**
 * The localStorage key for one package's text settings.
 *
 * @param root - The book's canonical `BookView.root`.
 * @param bookId - The book id.
 * @returns The storage key, with both parts URI-encoded.
 */
export function textSettingsKey(root: string, bookId: string): string {
  return keyFor("scriptorium.text", root, bookId);
}

/**
 * The localStorage key for one package's pane layout.
 *
 * @param root - The book's canonical `BookView.root`.
 * @param bookId - The book id.
 * @returns The storage key, with both parts URI-encoded.
 */
export function layoutSettingsKey(root: string, bookId: string): string {
  return keyFor("scriptorium.layout", root, bookId);
}

/**
 * Reads a package's text settings, falling back to defaults for missing or invalid data.
 *
 * @param root - The book's canonical `BookView.root`.
 * @param bookId - The book id.
 * @param storage - Optional storage override; defaults to `localStorage`.
 * @returns The sanitized settings.
 */
export function loadTextSettings(
  root: string,
  bookId: string,
  storage?: Readable,
): TextSettings {
  const store = storage ?? browserStorage();
  if (store === null) {
    return { ...DEFAULT_TEXT_SETTINGS };
  }
  return readTextSettingsFromStore(store, root, bookId);
}

/**
 * Reads a package's pane layout, falling back to defaults for missing or invalid data.
 *
 * When the layout key is missing, migrates a legacy `TextSettings.open === true` into the
 * text pane's layout and persists the migrated layout immediately.
 *
 * @param root - The book's canonical `BookView.root`.
 * @param bookId - The book id.
 * @param storage - Optional storage override; defaults to `localStorage`.
 * @returns The sanitized layout.
 */
export function loadReaderLayoutSettings(
  root: string,
  bookId: string,
  storage?: Writable,
): ReaderLayoutSettings {
  const store = storage ?? browserStorage();
  if (store === null) {
    return sanitizeLayout(null);
  }
  try {
    const raw = store.getItem?.(layoutSettingsKey(root, bookId)) ?? null;
    if (raw !== null) {
      return sanitizeLayout(JSON.parse(raw));
    }
  } catch {
    return sanitizeLayout(null);
  }
  const legacy = readTextSettingsFromStore(
    { getItem: (key) => store.getItem?.(key) ?? null },
    root,
    bookId,
  );
  const layout: ReaderLayoutSettings = {
    notes: { ...DEFAULT_PANE_LAYOUT },
    text: { open: legacy.open, dock: DEFAULT_PANE_LAYOUT.dock },
  };
  writeLayout(store, root, bookId, layout);
  return layout;
}

/**
 * Saves a package's pane layout. Storage errors are ignored so reading still works.
 *
 * @param root - The book's canonical `BookView.root`.
 * @param bookId - The book id.
 * @param settings - The layout to persist.
 * @param storage - Optional storage override; defaults to `localStorage`.
 */
export function saveReaderLayoutSettings(
  root: string,
  bookId: string,
  settings: ReaderLayoutSettings,
  storage?: Writable,
): void {
  const store = storage ?? browserStorage();
  if (store === null) {
    return;
  }
  writeLayout(store, root, bookId, settings);
}

/**
 * Saves a package's text settings. Storage errors are ignored so reading still works.
 *
 * Once a layout value exists for the package, the layout owns the text pane's open state:
 * this save persists only the text settings (`selectText`, `highlight`, `threshold`, `view`)
 * and leaves any legacy stored `open` value untouched (or omitted when none was stored).
 *
 * @param root - The book's canonical `BookView.root`.
 * @param bookId - The book id.
 * @param settings - The settings to persist.
 * @param storage - Optional storage override; defaults to `localStorage`.
 */
export function saveTextSettings(
  root: string,
  bookId: string,
  settings: TextSettings,
  storage?: Writable,
): void {
  const store = storage ?? browserStorage();
  if (store === null) {
    return;
  }
  try {
    const layoutRaw = store.getItem?.(layoutSettingsKey(root, bookId)) ?? null;
    if (layoutRaw === null) {
      store.setItem(keyFor("scriptorium.text", root, bookId), JSON.stringify(settings));
      return;
    }
    let legacyOpen: boolean | undefined;
    const textRaw = store.getItem?.(keyFor("scriptorium.text", root, bookId)) ?? null;
    if (textRaw !== null) {
      try {
        const parsed = JSON.parse(textRaw) as Record<string, unknown> | null;
        if (typeof parsed?.open === "boolean") {
          legacyOpen = parsed.open;
        }
      } catch {
        // A corrupt legacy value is ignored; the layout still owns the open state.
      }
    }
    const payload: Partial<TextSettings> = {
      selectText: settings.selectText,
      highlight: settings.highlight,
      threshold: settings.threshold,
      view: settings.view,
    };
    if (legacyOpen !== undefined) {
      payload.open = legacyOpen;
    }
    store.setItem(keyFor("scriptorium.text", root, bookId), JSON.stringify(payload));
  } catch {
    // A full or blocked storage must not stop the reader.
  }
}
