import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import type {
  BookView,
  CreateBookArgs,
  FolderInfo,
  IngestProgress,
  LibraryInfo,
  OcrProgress,
  OcrStateEvent,
  OcrStatus,
  ProgressSaved,
  SaveOutcome,
  SearchResponse,
  SetLibraryRootResult,
  TextChangedEvent,
  TextLayerPageView,
  TextMutationRequest,
  TextRestoreRequest,
  TextSaveRequest,
  TextView,
} from "./bookTypes";
import { toCommandError } from "./errors";

/** Runs a command and turns any rejection into a `CommandError`. */
async function guarded<T>(work: () => Promise<T>): Promise<T> {
  try {
    return await work();
  } catch (err) {
    throw toCommandError(err);
  }
}

function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  return guarded(() => invoke<T>(cmd, args));
}

/**
 * Says what a folder holds: a Scriptorium book, or scans that could become one.
 *
 * @param path - Absolute path of the folder.
 * @returns The folder info. Rejects with a `CommandError`.
 */
export function inspectFolder(path: string): Promise<FolderInfo> {
  return call<FolderInfo>("inspect_folder", { path });
}

/**
 * Builds a book from a folder of scans and opens it.
 *
 * @param args - The source folder, the book's id, title, rights, and attribution, and the
 * import id that tags this import's progress ticks (see `newImportId`).
 * @returns The open book. Rejects with a `CommandError`.
 */
export function createBook(args: CreateBookArgs): Promise<BookView> {
  const { folder, title, id, rights, attribution, importId } = args;
  return call<BookView>("create_book", {
    folder,
    title,
    id,
    rights,
    attribution,
    importId,
  }).then(seeded);
}

/**
 * Opens a book package in place.
 *
 * @param path - Absolute path of the package folder.
 * @returns The open book. Rejects with a `CommandError`.
 */
export function openBook(path: string): Promise<BookView> {
  return call<BookView>("open_book", { path }).then(seeded);
}

// Numbers every save in this run. Rust ignores a save numbered below one it already has, so a
// slow older save can never overwrite a newer page, even across two views of one book.
let saveSeq = 0;
// The latest number issued per book root, so a background write can be compared with it.
const issuedSeq = new Map<string, number>();

/** Numbers later saves above the book's own, so a reloaded webview is never "stale". */
function seeded(book: BookView): BookView {
  saveSeq = Math.max(saveSeq, book.saveSeq);
  return book;
}

/**
 * Records the page the reader is on.
 *
 * @param root - The `root` of the open `BookView`.
 * @param page - The zero-based page.
 * @returns `"saved"` when the page reached `meta.json`, `"pending"` while it is held for a
 * later write. Rejects with a `CommandError` when a write fails, or with kind "SaveHeld" when
 * the page is held after an earlier failure.
 */
export function saveProgress(root: string, page: number): Promise<SaveOutcome> {
  saveSeq += 1;
  issuedSeq.set(root, saveSeq);
  return call<SaveOutcome>("save_progress", { root, page, seq: saveSeq });
}

/**
 * The number of the latest `saveProgress` call for a book. Read it right after a call to get
 * that call's number. Compare it with `ProgressSaved.seq` to tell whether a background write
 * covers every save issued so far.
 *
 * @param root - The `root` of the open `BookView`.
 * @returns The latest save number issued for `root`, or 0 when none was issued.
 */
export function latestSaveSeq(root: string): number {
  return issuedSeq.get(root) ?? 0;
}

/**
 * Writes the book's held page now, as the reader closes it.
 *
 * @param root - The `root` of the open `BookView`.
 * @returns Nothing. Rejects with a `CommandError` when the write fails.
 */
export function closeBook(root: string): Promise<void> {
  return call<void>("close_book", { root });
}

/**
 * Reopens the book that was open last time.
 *
 * @returns The book, or null when there is none or it no longer loads.
 */
export function lastBook(): Promise<BookView | null> {
  return call<BookView | null>("last_book").then((book) => (book ? seeded(book) : null));
}

let importCount = 0;
// Fixed per module load, so a reload that restarts the counter inside the same millisecond still
// gets different ids.
const loadNonce = crypto.randomUUID().slice(0, 8);

/**
 * Makes an id for one import, to pass to `createBook` and `onIngestProgress`. Ids differ
 * within a run and across reloads of the webview.
 *
 * @returns A fresh id.
 */
export function newImportId(): string {
  importCount += 1;
  return `${Date.now().toString(36)}-${loadNonce}-${importCount}`;
}

/**
 * Listens for the progress of one import while `createBook` runs. Ticks of other imports are
 * ignored.
 *
 * @param importId - The id passed to `createBook`.
 * @param cb - Called with each progress tick of that import.
 * @returns A function that stops listening.
 */
export function onIngestProgress(
  importId: string,
  cb: (progress: IngestProgress) => void,
): Promise<() => void> {
  return guarded(() =>
    listen<IngestProgress>("ingest-progress", (event) => {
      if (event.payload.importId === importId) {
        cb(event.payload);
      }
    }),
  );
}

/**
 * Listens for background saves of the reading position. Rust emits one when a held page
 * reaches `meta.json` without another page turn.
 *
 * @param cb - Called with the `root` of the book that was saved and the `seq` that was written.
 * @returns A function that stops listening.
 */
export function onProgressSaved(cb: (saved: ProgressSaved) => void): Promise<() => void> {
  return guarded(() =>
    listen<ProgressSaved>("progress-saved", (event) => {
      cb(event.payload);
    }),
  );
}

/**
 * Reads the current library folder status and book count.
 *
 * @returns The resolved library info. Rejects with a `CommandError`.
 */
export function libraryInfo(): Promise<LibraryInfo> {
  return call<LibraryInfo>("library_info");
}

/**
 * Points the library folder at `folder` for new imports. Existing books stay where they are.
 *
 * @param folder - Absolute path of the chosen folder.
 * @returns The canonical folder now used for new imports. Rejects with a `CommandError`.
 */
export function setLibraryRoot(folder: string): Promise<SetLibraryRootResult> {
  return call<SetLibraryRootResult>("set_library_root", { folder });
}

/**
 * Shows the system folder picker.
 *
 * @param defaultPath - Optional folder to show the picker at.
 * @returns The chosen folder, or null when the user cancels.
 */
export function pickFolder(defaultPath?: string): Promise<string | null> {
  return guarded(() =>
    open({
      directory: true,
      multiple: false,
      ...(defaultPath === undefined ? {} : { defaultPath }),
    }),
  );
}

/**
 * Turns a page path from a `BookView` into a URL an `<img>` can load.
 *
 * @param path - `PageView.path`.
 * @returns The asset-protocol URL.
 */
export function pageUrl(path: string): string {
  return convertFileSrc(path);
}


/**
 * Starts OCR for an open book, or joins/upgrades its running job.
 *
 * @param root - The `root` of the open `BookView`.
 * @param force - Re-run every non-skipped page instead of only unfinished pages.
 * @returns The book's OCR snapshot. Rejects with a `CommandError`.
 */
export function runOcr(root: string, force: boolean): Promise<OcrStatus> {
  return call<OcrStatus>("run_ocr", { root, force });
}

/**
 * Asks the book's OCR job to stop. With no local job this changes nothing.
 *
 * @param root - The `root` of the open `BookView`.
 * @returns The book's OCR snapshot. Rejects with a `CommandError`.
 */
export function cancelOcr(root: string): Promise<OcrStatus> {
  return call<OcrStatus>("cancel_ocr", { root });
}

/**
 * Reads a book's OCR state without starting a job.
 *
 * @param root - The `root` of the open `BookView`.
 * @returns The book's OCR snapshot. Rejects with a `CommandError`.
 */
export function ocrStatus(root: string): Promise<OcrStatus> {
  return call<OcrStatus>("ocr_status", { root });
}

/**
 * Listens for throttled OCR progress.
 *
 * @param cb - Called with every progress event.
 * @returns A function that stops listening.
 */
export function onOcrProgress(cb: (progress: OcrProgress) => void): Promise<() => void> {
  return guarded(() =>
    listen<OcrProgress>("ocr-progress", (event) => {
      cb(event.payload);
    }),
  );
}

/**
 * Listens for OCR lifecycle changes.
 *
 * @param cb - Called with every state event.
 * @returns A function that stops listening.
 */
export function onOcrState(cb: (state: OcrStateEvent) => void): Promise<() => void> {
  return guarded(() =>
    listen<OcrStateEvent>("ocr-state", (event) => {
      cb(event.payload);
    }),
  );
}

/**
 * Reads one page's text state for the text panel.
 *
 * @param root - The `root` of the open `BookView`.
 * @param page - The zero-based page index.
 * @returns The page's text, layers, and revisions. Rejects with a command error.
 */
export function readText(root: string, page: number): Promise<TextView> {
  return call<TextView>("read_text", { root, page });
}

/**
 * Reads one page's published text layer for the hidden, selectable overlay.
 *
 * @param root - The `root` of the open `BookView`.
 * @param page - The zero-based page index.
 * @returns The page's published source, text, lines, and revision token. Rejects with a
 * command error only for book-level failures; unreadable pages carry `invalidReason` instead.
 */
export function textLayer(root: string, page: number): Promise<TextLayerPageView> {
  return call<TextLayerPageView>("text_layer", { root, page });
}

/**
 * Searches one book's published text.
 *
 * @param root - The `root` of the open `BookView`.
 * @param query - The raw query; Rust normalizes it before matching.
 * @returns The hits and the coverage counters. Rejects with a command error, whose
 * `kind` is `queryTooLong` for an over-long query.
 */
export function searchText(root: string, query: string): Promise<SearchResponse> {
  return call<SearchResponse>("search_text", { root, query });
}

/**
 * Reads the book's opaque text revision, for polling while search results are open.
 *
 * @param root - The `root` of the open `BookView`.
 * @returns The revision string; it changes when any indexed text changes.
 */
export function bookTextRevision(root: string): Promise<string> {
  return call<string>("book_text_revision", { root });
}

/**
 * Listens for same-instance text changes.
 *
 * @param cb - Called with each `text-changed` payload.
 * @returns A function that stops listening.
 */
export function onTextChanged(
  cb: (event: TextChangedEvent) => void,
): Promise<() => void> {
  return guarded(() =>
    listen<TextChangedEvent>("text-changed", (event) => {
      cb(event.payload);
    }),
  );
}

let textChangeCount = 0;

/**
 * Makes a fresh idempotency id for one text mutation.
 *
 * @returns A unique change id.
 */
export function newTextChangeId(): string {
  textChangeCount += 1;
  return `text-${Date.now().toString(36)}-${loadNonce}-${textChangeCount}`;
}

/**
 * Saves edited curator text.
 *
 * @param root - The `root` of the open `BookView`.
 * @param page - The zero-based page index.
 * @param request - The save request with the base revision, change id, and lines.
 * @returns The updated page text. Rejects with a text command error.
 */
export function saveText(
  root: string,
  page: number,
  request: TextSaveRequest,
): Promise<TextView> {
  return call<TextView>("save_text", { root, page, request });
}

/**
 * Opens the text-file picker for Import text.
 *
 * @returns The chosen path, or null when cancelled.
 */
export function pickTextFile(): Promise<string | null> {
  return guarded(() =>
    open({
      multiple: false,
      filters: [{ name: "Text files", extensions: ["txt"] }],
    }),
  );
}

/**
 * Imports a UTF-8 text file as a new curator transcription.
 *
 * @param root - The `root` of the open `BookView`.
 * @param page - The zero-based page index.
 * @param path - The chosen `.txt` path.
 * @param baseRevision - The revision the panel loaded.
 * @param changeId - Idempotency id.
 * @param note - Optional extra note; the filename is always included.
 * @returns The updated page text. Rejects with a text command error.
 */
export function importText(
  root: string,
  page: number,
  path: string,
  baseRevision: string,
  changeId: string,
  note: string | null = null,
): Promise<TextView> {
  return call<TextView>("import_text", {
    root,
    page,
    path,
    baseRevision,
    changeId,
    note,
  });
}

/**
 * Restores a history revision.
 *
 * @param root - The `root` of the open `BookView`.
 * @param page - The zero-based page index.
 * @param request - The restore request.
 * @returns The updated page text. Rejects with a text command error.
 */
export function restoreText(
  root: string,
  page: number,
  request: TextRestoreRequest,
): Promise<TextView> {
  return call<TextView>("restore_text", { root, page, request });
}

/**
 * Sets or clears the reviewed mark.
 *
 * @param root - The `root` of the open `BookView`.
 * @param page - The zero-based page index.
 * @param reviewed - The new reviewed state.
 * @param request - The base revision and change id.
 * @returns The updated page text. Rejects with a text command error.
 */
export function setTextReviewed(
  root: string,
  page: number,
  reviewed: boolean,
  request: TextMutationRequest,
): Promise<TextView> {
  return call<TextView>("set_text_reviewed", {
    root,
    page,
    reviewed,
    request,
  });
}

/**
 * Sets or clears the do-not-OCR marker.
 *
 * @param root - The `root` of the open `BookView`.
 * @param page - The zero-based page index.
 * @param skipped - The new skip state.
 * @param request - The base revision and change id.
 * @returns The updated page text. Rejects with a text command error.
 */
export function setTextSkipped(
  root: string,
  page: number,
  skipped: boolean,
  request: TextMutationRequest,
): Promise<TextView> {
  return call<TextView>("set_text_skipped", {
    root,
    page,
    skipped,
    request,
  });
}

/**
 * Repairs an invalid page file.
 *
 * @param root - The `root` of the open `BookView`.
 * @param page - The zero-based page index.
 * @param baseRevision - The `invalid:<hash>` token the panel loaded.
 * @param changeId - Idempotency id.
 * @returns The repaired page text. Rejects with a text command error.
 */
export function repairTextPage(
  root: string,
  page: number,
  baseRevision: string,
  changeId: string,
): Promise<TextView> {
  return call<TextView>("repair_text_page", {
    root,
    page,
    baseRevision,
    changeId,
  });
}
