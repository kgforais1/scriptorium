//! Per-package reader text settings, stored in localStorage keyed by root and book id.

/** The two text views in the panel. */
export type TextViewMode = "published" | "ocr";

/** One package's persisted text-panel state. */
export interface TextSettings {
  /** Whether the text panel is open. */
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

type Readable = Pick<Storage, "getItem">;
type Writable = Pick<Storage, "setItem">;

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

function keyFor(root: string, bookId: string): string {
  return `scriptorium.text:${encodeURIComponent(canonicalRoot(root))}:${encodeURIComponent(bookId)}`;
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

/**
 * The localStorage key for one package's text settings.
 *
 * @param root - The book's canonical `BookView.root`.
 * @param bookId - The book id.
 * @returns The storage key, with both parts URI-encoded.
 */
export function textSettingsKey(root: string, bookId: string): string {
  return keyFor(root, bookId);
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
  try {
    const raw = store.getItem(keyFor(root, bookId));
    if (raw === null) {
      return { ...DEFAULT_TEXT_SETTINGS };
    }
    return sanitize(JSON.parse(raw));
  } catch {
    return { ...DEFAULT_TEXT_SETTINGS };
  }
}

/**
 * Saves a package's text settings. Storage errors are ignored so reading still works.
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
    store.setItem(keyFor(root, bookId), JSON.stringify(settings));
  } catch {
    // A full or blocked storage must not stop the reader.
  }
}
