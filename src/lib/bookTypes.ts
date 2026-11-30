// Types that match the JSON the Rust commands send. Keep them in step with
// `src-tauri/src/commands/view.rs`, `library/inspect.rs`, and `library/command_error.rs`.

/** A Scriptorium book package that loaded cleanly. */
export interface BookFolderInfo {
  kind: "book";
  id: string;
  title: string;
  pages: number;
}

/** A folder of scans that can become a book. */
export interface ScansFolderInfo {
  kind: "scans";
  /** The number of supported image and PDF files. */
  files: number;
  /** The number of pages the book would have: all frames of all files. */
  frames: number;
  /** Bytes the import will write. */
  estimatedBytes: number;
  /** An id that passes `isValidBookId` and is free in the library. */
  suggestedId: string;
  /** The folder name. */
  suggestedTitle: string;
}

/** What `inspect_folder` says a picked folder holds. */
export type FolderInfo = BookFolderInfo | ScansFolderInfo;

/** One page of an open book. */
export interface PageView {
  /** Canonical absolute path of the display image. Pass it to `pageUrl`. */
  path: string;
  width: number;
  height: number;
}

/** An open book. */
export interface BookView {
  id: string;
  title: string;
  /** Canonical absolute path of the package. Pass it back to `save_progress`. */
  root: string;
  /** Zero-based page to open on. */
  lastReadPage: number;
  /** The highest save number Rust has for this book. New saves are numbered above it. */
  saveSeq: number;
  pages: PageView[];
}

/** Payload of the `ingest-progress` event. */
export interface IngestProgress {
  /** The `importId` given to `create_book`. Ignore ticks for any other id. */
  importId: string;
  done: number;
  total: number;
}

/**
 * The error every command rejects with. `kind` is a `BookError` variant name, "Internal",
 * or "SaveHeld" (a page held after an earlier failed save).
 */
export interface CommandError {
  kind: string;
  message: string;
}

/** Arguments of the `create_book` command. */
export interface CreateBookArgs {
  folder: string;
  title: string;
  id: string;
  rights: string;
  attribution: string;
  /** This import's own id, echoed in every `ingest-progress` tick. See `newImportId`. */
  importId: string;
}

/** Payload of the `progress-saved` event: a background write put `root`'s page on disk. */
export interface ProgressSaved {
  /** The `root` of the open `BookView`. */
  root: string;
  /**
   * The save sequence number (see `saveProgress`) of the page that was written. Saves numbered
   * above it are newer than the write.
   */
  seq: number;
}

/** What `save_progress` did: wrote the page, or held it for a later write. */
export type SaveOutcome = "saved" | "pending";

/** The OCR job's lifecycle, as `JobState` serializes. */
export type OcrState =
  | "idle"
  | "running"
  | "cancelling"
  | "finished"
  | "unavailable"
  | "busy";

/** A page not run yet, or stale. */
export interface OcrPendingPage {
  /** Discriminator. */
  status: "pending";
}

/** A page whose `ocr` layer is current. */
export interface OcrDonePage {
  /** Discriminator. */
  status: "done";
  /** The page checksum the layer was written for. */
  imageSha256: string;
  /** The run that wrote the layer. */
  runId: string;
}

/** A page whose last attempt failed. */
export interface OcrFailedPage {
  /** Discriminator. */
  status: "failed";
  /** A short reason. */
  error: string;
  /** When it failed, RFC 3339. */
  failedAt: string;
  /** The `runId` on disk when it failed, when there was a layer. */
  afterRunId?: string | null;
}

/** A page the curator said not to OCR. */
export interface OcrSkippedPage {
  /** Discriminator. */
  status: "skipped";
}

/** One page's OCR status in the index. */
export type OcrPageStatus =
  | OcrPendingPage
  | OcrDonePage
  | OcrFailedPage
  | OcrSkippedPage;

/** The book-level rollup of page statuses. */
export interface OcrSummary {
  /** Every page. */
  pages: number;
  /** Pages done. */
  done: number;
  /** Pages failed. */
  failed: number;
  /** Pages pending. */
  pending: number;
  /** Pages skipped. */
  skipped: number;
  /** Pages whose published text is not empty. */
  withText: number;
}

/** One book's OCR snapshot from `ocr_status` or a command. */
export interface OcrStatus {
  /** Canonical package root, simplified like `BookView.root`. */
  root: string;
  /** The book's event counter. */
  seq: number;
  /** The lifecycle state. */
  state: OcrState;
  /** Why OCR is unavailable, or null. */
  reason: string | null;
  /** Page statuses keyed by the zero-based page number as a string. */
  pages: Record<string, OcrPageStatus>;
  /** The rollup. */
  summary: OcrSummary;
}

/** Payload of the throttled `ocr-progress` event. */
export interface OcrProgress {
  /** The book, simplified like `BookView.root`. */
  root: string;
  /** The book's event counter. */
  seq: number;
  /** Pages whose layer is current. */
  done: number;
  /** Pages whose last attempt failed. */
  failed: number;
  /** Every page in the book. */
  total: number;
}

/** Payload of the unthrottled `ocr-state` event. */
export interface OcrStateEvent {
  /** The book, simplified like `BookView.root`. */
  root: string;
  /** The book's event counter. */
  seq: number;
  /** The new state. */
  state: OcrState;
  /** Set only for `unavailable`. */
  reason?: string;
}
