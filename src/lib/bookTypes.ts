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

/** What `library_info` reports about the remembered library folder. */
export interface LibraryInfo {
  /** Current resolution status. */
  status: "ready" | "unavailable" | "configError" | "stateNotRegular";
  /** The remembered folder for ready and unavailable, or null for configError/stateNotRegular. */
  root: string | null;
  /**
   * Empty when ready without a warning; a first-run save warning when ready, or the
   * unavailable or configuration reason otherwise.
   */
  message: string;
  /** Book packages in a ready folder. */
  bookCount: number;
}

/** Result of a successful `set_library_root` switch. */
export interface SetLibraryRootResult {
  /** The canonical folder now used for new imports. */
  root: string;
  /** Present when the switch committed but syncing the state directory failed. */
  warning?: string;
}

/** One page of an open book. */
export interface PageView {
  /** Canonical absolute path of the display image. Pass it to `pageUrl`. */
  path: string;
  width: number;
  height: number;
  /** The printed page label from `meta.json`, or null when the book has none. */
  pageLabel: string | null;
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

/** One OCR word as stored, with its normalised box and confidence. */
export interface OcrWordView {
  /** The word text. */
  text: string;
  /** `[x, y, w, h]` normalised 0–1. */
  bbox: [number, number, number, number];
  /** Confidence from 0 to 1, as the engine wrote it. */
  conf: number;
}

/** One OCR line as stored. */
export interface OcrLineView {
  /** `[x, y, w, h]` normalised 0–1. */
  bbox: [number, number, number, number];
  /** The line's words. */
  words: OcrWordView[];
}

/** The raw OCR layer in a page file. */
export interface OcrLayerView {
  /** The engine id that wrote the layer. */
  engine: string;
  /** When the layer was written, RFC 3339. */
  generatedAt: string;
  /** The run that wrote the layer. */
  runId: string;
  /** The page checksum the layer was written for. */
  imageSha256: string;
  /** The OCR text. */
  text: string;
  /** The OCR lines and words. */
  lines: OcrLineView[];
}

/** One word in the curator layer. */
export interface TextWordView {
  /** The word text. */
  text: string;
  /** Its box, or null for a word with no source box. */
  bbox: [number, number, number, number] | null;
}

/** One line in the curator layer. */
export interface TextLineView {
  /** The line text. */
  text: string;
  /** The line's box, or null. */
  bbox: [number, number, number, number] | null;
  /** The line's words. */
  words: TextWordView[];
}

/** One previous curator revision in history. */
export interface TextHistoryEntry {
  /** The previous text. */
  text: string;
  /** The previous lines. */
  lines: TextLineView[];
  /** When the previous layer was written, RFC 3339. */
  updatedAt: string;
  /** Optional note for the revision. */
  note?: string;
  /** Whether the previous text was reviewed. */
  reviewed?: boolean;
  /** When the previous text was reviewed. */
  reviewedAt?: string;
}

/** The receipt for an explicit repair of an invalid page file. */
export interface TextRepairReceipt {
  /** The backup path relative to the package. */
  backup: string;
  /** When the repair ran, RFC 3339. */
  at: string;
  /** Layers or text fields salvaged from the invalid file. */
  salvaged?: string[];
}

/** The curator layer as the text panel sees it. */
export interface TextLayerView {
  /** The curator text, if any. */
  text: string | null;
  /** The curator lines with boxes. */
  lines: TextLineView[];
  /** Whether the current text was reviewed. */
  reviewed: boolean;
  /** When it was reviewed, RFC 3339. */
  reviewedAt: string | null;
  /** The skip marker: true skipped, false explicitly unskipped, null no marker. */
  skipped: boolean | null;
  /** Whether the layer came from the open legacy shape. */
  legacy: boolean;
  /** The last mutation's idempotency id. */
  lastChangeId: string | null;
  /** The repair receipt, when the page was repaired. */
  repair: TextRepairReceipt | null;
  /** Previous new-shape revisions, oldest first. */
  history: TextHistoryEntry[];
}

/** A page's text state for the panel. */
export interface TextView {
  /** The simplified package root, like `BookView.root`. */
  root: string;
  /** The zero-based page index. */
  page: number;
  /** Full page-file revision for external-change polling. */
  pageRevision: string;
  /** Curator revision used as the base for mutations, or `invalid:<hash>` for repair. */
  baseRevision: string;
  /** The published text. */
  publishedText: string | null;
  /** The curator layer view. */
  curator: TextLayerView | null;
  /** The raw OCR layer with words and confidence, when present. */
  ocr: OcrLayerView | null;
  /** The OCR layer revision a `sourceBase: "ocr"` draft was loaded against. */
  ocrRevision: string;
  /** The PDF text layer, when present. */
  pdfText: string | null;
  /** Why the page file is invalid, when it is. */
  invalidReason: string | null;
}

/** Payload of the same-instance `text-changed` event. */
export interface TextChangedEvent {
  /** The simplified package root. */
  root: string;
  /** The page index. */
  page: number;
  /** The new curator revision (the next base). */
  revision: string;
  /** The full page-file revision. */
  pageRevision: string;
}

/** A source key `[line, word]` in the editor's declared base layer. */
export type TextSourceKey = [number, number];

/** One word in a save request. */
export interface TextSaveWord {
  /** The word text, non-empty and without whitespace. */
  text: string;
  /** Source keys in the base layer, or null for a new word. */
  source: TextSourceKey[] | null;
}

/** One line in a save request; empty words is a paragraph break. */
export interface TextSaveLine {
  /** The line's words. */
  words: TextSaveWord[];
}

/** Where a save request's source keys point. */
export type TextSourceBase = "curator" | "ocr" | "none";

/** A save request for curator text. */
export interface TextSaveRequest {
  /** The base layer the source keys refer to. */
  sourceBase: TextSourceBase;
  /** The revision the editor loaded. */
  baseRevision: string;
  /** The OCR layer revision the editor loaded, for `sourceBase: "ocr"`. */
  ocrRevision: string;
  /** Idempotency id for this save. */
  changeId: string;
  /** The edited lines. */
  lines: TextSaveLine[];
  /** Optional history note. */
  note?: string;
}

/** A metadata mutation request. */
export interface TextMutationRequest {
  /** The revision the editor loaded. */
  baseRevision: string;
  /** Idempotency id for this mutation. */
  changeId: string;
}

/** A history restore request. */
export interface TextRestoreRequest extends TextMutationRequest {
  /** The history index to restore. */
  historyIndex: number;
  /** Optional note stored for the state before restoring. */
  note?: string;
}

/** The richer error the text commands may return. */
export interface TextCommandError extends CommandError {
  /** Current revision on a conflict. */
  revision?: string;
  /** Current curator layer on a conflict. */
  curator?: unknown;
  /** Current OCR status on a busy result. */
  status?: OcrStatus;
}

/** Which layer published a page's text. */
export type PublishedSource = "curator" | "ocr" | "pdf";

/** Why the page file could not be read for the hidden text layer. */
export type TextLayerInvalidReason = "tooLarge" | "io" | "invalid";

/** One word of a page's published layer, with its box when one is usable. */
export interface PublishedWord {
  /** The word text. */
  text: string;
  /** `[x, y, w, h]` normalised 0–1, or null when the source has no usable box. */
  bbox: [number, number, number, number] | null;
}

/** One line of a page's published layer. */
export interface PublishedLine {
  /** The line's original position in the winning layer. */
  index: number;
  /** `[x, y, w, h]` normalised 0–1, or null. */
  bbox: [number, number, number, number] | null;
  /** The line's words. */
  words: PublishedWord[];
}

/**
 * One page's published layer for the hidden text overlay, from `text_layer`.
 *
 * `pageRevision` is `page:<sha256>` on a successful read, `""` when the page file is missing, or
 * `error:<reason>`. `text` is null exactly when `source` is. Lines can carry words even when
 * `text` is empty (a curator layer may legally be empty text with lines).
 */
export interface TextLayerPageView {
  /** The zero-based page index. */
  page: number;
  /** The fresh-read token: `page:<sha256>`, `""`, or `error:<reason>`. */
  pageRevision: string;
  /** Which layer won, mirroring the published text; null when none did. */
  source: PublishedSource | null;
  /**
   * The winning layer's text, or a bounded join of its words when too many lines were
   * dropped to position; null exactly when `source` is.
   */
  text: string | null;
  /** The winning layer's lines with normalised boxes. */
  lines: PublishedLine[];
  /** Why the page file could not be read; absent when it was missing or readable. */
  invalidReason?: TextLayerInvalidReason;
}

/** One line's worth of a search hit, with inclusive word indices. */
export interface SearchMark {
  /** The line's original index in the published layer. */
  line: number;
  /** The first matched word in the line, inclusive. */
  wordStart: number;
  /** The last matched word in the line, inclusive. */
  wordEnd: number;
}

/** One match of a search query. */
export interface SearchHit {
  /** The zero-based page index. */
  page: number;
  /** The layer the text came from. */
  source: PublishedSource;
  /** `page:<sha256>` of the page file the hit was indexed from. */
  pageRevision: string;
  /** Context before the match. */
  before: string;
  /** The matched span, in the original casing and glyphs when possible. */
  matched: string;
  /** Context after the match. */
  after: string;
  /** One mark per line the match touches. */
  marks: SearchMark[];
}

/** The result of one `search_text` call. */
export interface SearchResponse {
  /** The raw submitted query, echoed back. */
  query: string;
  /** Every stable match, including those past the hit cap. */
  total: number;
  /** Whether the hits were capped at 500. */
  truncated: boolean;
  /** Whether the read cap or the book budget left later pages unindexed. */
  indexTruncated: boolean;
  /** Pages fully processed in order before the boundary. */
  indexedPages: number;
  /** Pages that contributed words. */
  textPages: number;
  /** Pages whose file was invalid or whose read failed. */
  unreadablePages: number;
  /** The text revision the results were computed against. */
  bookTextRevision: string;
  /** The hits, in reading order. */
  hits: SearchHit[];
}
