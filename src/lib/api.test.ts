import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
const convertFileSrc = vi.hoisted(() => vi.fn());
const listen = vi.hoisted(() => vi.fn());
const open = vi.hoisted(() => vi.fn());

vi.mock("@tauri-apps/api/core", () => ({ invoke, convertFileSrc }));
vi.mock("@tauri-apps/api/event", () => ({ listen }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open }));

import {
  closeBook,
  createBook,
  inspectFolder,
  lastBook,
  libraryInfo,
  setLibraryRoot,
  newImportId,
  onIngestProgress,
  latestSaveSeq,
  onProgressSaved,
  runOcr,
  cancelOcr,
  ocrStatus,
  onOcrProgress,
  onOcrState,
  openBook,
  pageUrl,
  pickFolder,
  readText,
  textLayer,
  searchText,
  bookTextRevision,
  onTextChanged,
  saveProgress,
  saveText,
  importText,
  pickTextFile,
  restoreText,
  setTextReviewed,
  setTextSkipped,
  repairTextPage,
  newTextChangeId,
} from "./api";

const BOOK = { id: "b", title: "B", root: "/r", lastReadPage: 0, saveSeq: 0, pages: [] };
const CMD_ERR = { kind: "ChecksumMismatch", message: "damaged" };

beforeEach(() => {
  vi.resetAllMocks();
});

describe("commands", () => {
  it("inspectFolder sends { path }", async () => {
    const info = { kind: "book", id: "b", title: "B", pages: 2 };
    invoke.mockResolvedValue(info);
    await expect(inspectFolder("/x")).resolves.toBe(info);
    expect(invoke).toHaveBeenCalledWith("inspect_folder", { path: "/x" });
  });

  it("createBook sends folder, title, id, rights, attribution, importId and nothing else", async () => {
    invoke.mockResolvedValue(BOOK);
    const args = {
      folder: "/f",
      title: "T",
      id: "t",
      rights: "R",
      attribution: "A",
      importId: "i1",
    };
    await expect(createBook({ ...args, extra: 1 } as typeof args)).resolves.toBe(BOOK);
    expect(invoke).toHaveBeenCalledWith("create_book", args);
  });

  it("openBook sends { path }", async () => {
    invoke.mockResolvedValue(BOOK);
    await expect(openBook("/p")).resolves.toBe(BOOK);
    expect(invoke).toHaveBeenCalledWith("open_book", { path: "/p" });
  });

  it("saveProgress sends { root, page }", async () => {
    invoke.mockResolvedValue("saved");
    await expect(saveProgress("/r", 4)).resolves.toBe("saved");
    const first = invoke.mock.calls[invoke.mock.calls.length - 1][1] as { seq: number };
    expect(invoke).toHaveBeenCalledWith("save_progress", { root: "/r", page: 4, seq: first.seq });
    await saveProgress("/r", 5);
    const second = invoke.mock.calls[invoke.mock.calls.length - 1][1] as { seq: number };
    expect(second.seq).toBeGreaterThan(first.seq);
  });

  it("latestSaveSeq reports the latest number issued for each book", async () => {
    invoke.mockResolvedValue("saved");
    expect(latestSaveSeq("/never")).toBe(0);
    await saveProgress("/a", 1);
    const a1 = latestSaveSeq("/a");
    await saveProgress("/b", 1);
    expect(latestSaveSeq("/a")).toBe(a1);
    expect(latestSaveSeq("/b")).toBeGreaterThan(a1);
    await saveProgress("/a", 2);
    expect(latestSaveSeq("/a")).toBeGreaterThan(latestSaveSeq("/b"));
  });

  it("numbers saves above a reopened book's own save number", async () => {
    invoke.mockResolvedValue({ ...BOOK, saveSeq: 500 });
    await lastBook();
    invoke.mockResolvedValue("saved");
    await saveProgress("/r", 1);
    const sent = invoke.mock.calls[invoke.mock.calls.length - 1][1] as { seq: number };
    expect(sent.seq).toBe(501);
  });

  it("closeBook sends { root }", async () => {
    invoke.mockResolvedValue(undefined);
    await expect(closeBook("/r")).resolves.toBeUndefined();
    expect(invoke).toHaveBeenCalledWith("close_book", { root: "/r" });
  });

  it("lastBook sends no arguments and may return null", async () => {
    invoke.mockResolvedValue(null);
    await expect(lastBook()).resolves.toBeNull();
    expect(invoke).toHaveBeenCalledWith("last_book", undefined);
  });

  it("libraryInfo sends no arguments and returns the status", async () => {
    const info = { status: "ready", root: "/books", message: "", bookCount: 2 };
    invoke.mockResolvedValue(info);
    await expect(libraryInfo()).resolves.toBe(info);
    expect(invoke).toHaveBeenCalledWith("library_info", undefined);
  });

  it("setLibraryRoot sends { folder } and returns the new root", async () => {
    invoke.mockResolvedValue({ root: "/chosen" });
    await expect(setLibraryRoot("/chosen")).resolves.toEqual({ root: "/chosen" });
    expect(invoke).toHaveBeenCalledWith("set_library_root", { folder: "/chosen" });
  });
});

describe("error normalization", () => {
  it("passes a CommandError rejection through", async () => {
    invoke.mockRejectedValue(CMD_ERR);
    await expect(openBook("/p")).rejects.toBe(CMD_ERR);
  });

  it.each([
    ["inspectFolder", () => inspectFolder("/x")],
    [
      "createBook",
      () => createBook({ folder: "", title: "", id: "", rights: "", attribution: "", importId: "" }),
    ],
    ["openBook", () => openBook("/p")],
    ["saveProgress", () => saveProgress("/r", 0)],
    ["lastBook", () => lastBook()],
    ["libraryInfo", () => libraryInfo()],
    ["setLibraryRoot", () => setLibraryRoot("/new")],
  ])("%s turns other rejections into Unknown", async (_name, run) => {
    invoke.mockRejectedValue("ipc failed");
    await expect(run()).rejects.toEqual({ kind: "Unknown", message: "ipc failed" });
  });
});

describe("newImportId", () => {
  it("returns a different id each time", () => {
    const ids = new Set([newImportId(), newImportId(), newImportId()]);
    expect(ids.size).toBe(3);
  });

  it("differs after a module reload, even in the same millisecond", async () => {
    vi.spyOn(Date, "now").mockReturnValue(1_700_000_000_000);
    const first = newImportId();
    vi.resetModules();
    const again = await import("./api");
    expect(again.newImportId()).not.toBe(first);
    vi.restoreAllMocks();
  });
});

describe("onIngestProgress", () => {
  it("listens on ingest-progress, passes this import's ticks, and returns unlisten", async () => {
    const unlisten = vi.fn();
    listen.mockResolvedValue(unlisten);
    const cb = vi.fn();
    await expect(onIngestProgress("i1", cb)).resolves.toBe(unlisten);
    expect(listen.mock.calls[0][0]).toBe("ingest-progress");
    const tick = { importId: "i1", done: 1, total: 5 };
    listen.mock.calls[0][1]({ payload: tick });
    expect(cb).toHaveBeenCalledWith(tick);
  });

  it("ignores ticks that belong to another import", async () => {
    listen.mockResolvedValue(vi.fn());
    const cb = vi.fn();
    await onIngestProgress("i1", cb);
    listen.mock.calls[0][1]({ payload: { importId: "i0", done: 4, total: 5 } });
    expect(cb).not.toHaveBeenCalled();
  });

  it("normalizes a failure to listen", async () => {
    listen.mockRejectedValue(new Error("no"));
    await expect(onIngestProgress("i1", vi.fn())).rejects.toEqual({
      kind: "Unknown",
      message: "Error: no",
    });
  });
});

describe("onProgressSaved", () => {
  it("listens on progress-saved, unwraps the payload, and returns unlisten", async () => {
    const unlisten = vi.fn();
    listen.mockResolvedValue(unlisten);
    const cb = vi.fn();
    await expect(onProgressSaved(cb)).resolves.toBe(unlisten);
    expect(listen.mock.calls[0][0]).toBe("progress-saved");
    listen.mock.calls[0][1]({ payload: { root: "/r", seq: 7 } });
    expect(cb).toHaveBeenCalledWith({ root: "/r", seq: 7 });
  });

  it("normalizes a failure to listen", async () => {
    listen.mockRejectedValue("no bridge");
    await expect(onProgressSaved(vi.fn())).rejects.toEqual({
      kind: "Unknown",
      message: "no bridge",
    });
  });
});

describe("pickFolder", () => {
  it("asks for a single directory and returns the path", async () => {
    open.mockResolvedValue("/chosen");
    await expect(pickFolder()).resolves.toBe("/chosen");
    expect(open).toHaveBeenCalledWith({ directory: true, multiple: false });
  });

  it("passes a default path when given", async () => {
    open.mockResolvedValue("/chosen");
    await expect(pickFolder("/books")).resolves.toBe("/chosen");
    expect(open).toHaveBeenCalledWith({
      directory: true,
      multiple: false,
      defaultPath: "/books",
    });
  });

  it("returns null when cancelled", async () => {
    open.mockResolvedValue(null);
    await expect(pickFolder()).resolves.toBeNull();
  });

  it("normalizes a dialog failure", async () => {
    open.mockRejectedValue("denied");
    await expect(pickFolder()).rejects.toEqual({ kind: "Unknown", message: "denied" });
  });
});

describe("pageUrl", () => {
  it("delegates to convertFileSrc", () => {
    convertFileSrc.mockReturnValue("asset://localhost/x");
    expect(pageUrl("/x")).toBe("asset://localhost/x");
    expect(convertFileSrc).toHaveBeenCalledWith("/x");
  });
});


describe("ocr commands", () => {
  it("runOcr sends root and force", async () => {
    invoke.mockResolvedValue({});
    await runOcr("/r", true);
    expect(invoke).toHaveBeenCalledWith("run_ocr", { root: "/r", force: true });
  });

  it("cancelOcr sends root", async () => {
    invoke.mockResolvedValue({});
    await cancelOcr("/r");
    expect(invoke).toHaveBeenCalledWith("cancel_ocr", { root: "/r" });
  });

  it("ocrStatus sends root", async () => {
    invoke.mockResolvedValue({});
    await ocrStatus("/r");
    expect(invoke).toHaveBeenCalledWith("ocr_status", { root: "/r" });
  });
});

describe("ocr listeners", () => {
  it("forwards progress and returns unlisten", async () => {
    const unlisten = vi.fn();
    listen.mockResolvedValue(unlisten);
    const cb = vi.fn();
    await expect(onOcrProgress(cb)).resolves.toBe(unlisten);
    expect(listen.mock.calls[0][0]).toBe("ocr-progress");
    const tick = { root: "/r", seq: 2, done: 1, failed: 0, total: 5 };
    listen.mock.calls[0][1]({ payload: tick });
    expect(cb).toHaveBeenCalledWith(tick);
  });

  it("forwards state events and returns unlisten", async () => {
    const unlisten = vi.fn();
    listen.mockResolvedValue(unlisten);
    const cb = vi.fn();
    await expect(onOcrState(cb)).resolves.toBe(unlisten);
    expect(listen.mock.calls[0][0]).toBe("ocr-state");
    const event = { root: "/r", seq: 3, state: "finished" };
    listen.mock.calls[0][1]({ payload: event });
    expect(cb).toHaveBeenCalledWith(event);
  });
});

describe("text commands and events", () => {
  it("readText sends { root, page }", async () => {
    const view = { root: "/r", page: 3 };
    invoke.mockResolvedValue(view);
    await expect(readText("/r", 3)).resolves.toBe(view);
    expect(invoke).toHaveBeenCalledWith("read_text", { root: "/r", page: 3 });
  });

  it("textLayer, searchText, and bookTextRevision send their arguments", async () => {
    const layer = { page: 0, pageRevision: "page:0", source: null, text: null, lines: [] };
    invoke.mockResolvedValue(layer);
    await expect(textLayer("/r", 0)).resolves.toBe(layer);
    expect(invoke).toHaveBeenCalledWith("text_layer", { root: "/r", page: 0 });

    const response = {
      query: "q",
      total: 0,
      truncated: false,
      indexTruncated: false,
      indexedPages: 0,
      textPages: 0,
      unreadablePages: 0,
      bookTextRevision: "rev",
      hits: [],
    };
    invoke.mockResolvedValue(response);
    await expect(searchText("/r", "q")).resolves.toBe(response);
    expect(invoke).toHaveBeenCalledWith("search_text", { root: "/r", query: "q" });

    invoke.mockResolvedValue("rev");
    await expect(bookTextRevision("/r")).resolves.toBe("rev");
    expect(invoke).toHaveBeenCalledWith("book_text_revision", { root: "/r" });
  });

  it("onTextChanged listens on text-changed, unwraps the payload, and returns unlisten", async () => {
    const unlisten = vi.fn();
    listen.mockResolvedValue(unlisten);
    const cb = vi.fn();
    await expect(onTextChanged(cb)).resolves.toBe(unlisten);
    expect(listen.mock.calls[0][0]).toBe("text-changed");
    const event = { root: "/r", page: 1, revision: "rev", pageRevision: "page:1" };
    listen.mock.calls[0][1]({ payload: event });
    expect(cb).toHaveBeenCalledWith(event);
  });
});

describe("text mutations", () => {
  const request = {
    sourceBase: "none" as const,
    baseRevision: "rev",
    ocrRevision: "",
    changeId: "c1",
    lines: [{ words: [{ text: "hello", source: null }] }],
  };

  it("saveText sends root, page, and request", async () => {
    const view = { root: "/r", page: 0 };
    invoke.mockResolvedValue(view);
    await expect(saveText("/r", 0, request)).resolves.toBe(view);
    expect(invoke).toHaveBeenCalledWith("save_text", { root: "/r", page: 0, request });
  });

  it("pickTextFile opens a single .txt picker and returns the path or null", async () => {
    open.mockResolvedValueOnce("/books/a.txt").mockResolvedValueOnce(null);
    await expect(pickTextFile()).resolves.toBe("/books/a.txt");
    expect(open).toHaveBeenCalledWith({
      multiple: false,
      filters: [{ name: "Text files", extensions: ["txt"] }],
    });
    await expect(pickTextFile()).resolves.toBeNull();
  });

  it("importText sends path, base, change, and null note by default", async () => {
    invoke.mockResolvedValue({});
    await importText("/r", 2, "/a.txt", "rev", "c1");
    expect(invoke).toHaveBeenCalledWith("import_text", {
      root: "/r",
      page: 2,
      path: "/a.txt",
      baseRevision: "rev",
      changeId: "c1",
      note: null,
    });
  });

  it("restore, reviewed, skipped, and repair send their arguments", async () => {
    invoke.mockResolvedValue({});
    const restore = { baseRevision: "rev", changeId: "c1", historyIndex: 1 };
    await restoreText("/r", 0, restore);
    expect(invoke).toHaveBeenCalledWith("restore_text", { root: "/r", page: 0, request: restore });
    const mutation = { baseRevision: "rev", changeId: "c2" };
    await setTextReviewed("/r", 0, true, mutation);
    expect(invoke).toHaveBeenCalledWith("set_text_reviewed", {
      root: "/r",
      page: 0,
      reviewed: true,
      request: mutation,
    });
    await setTextSkipped("/r", 0, false, mutation);
    expect(invoke).toHaveBeenCalledWith("set_text_skipped", {
      root: "/r",
      page: 0,
      skipped: false,
      request: mutation,
    });
    await repairTextPage("/r", 0, "invalid:abc", "r1");
    expect(invoke).toHaveBeenCalledWith("repair_text_page", {
      root: "/r",
      page: 0,
      baseRevision: "invalid:abc",
      changeId: "r1",
    });
  });

  it("newTextChangeId is unique", () => {
    expect(new Set([newTextChangeId(), newTextChangeId(), newTextChangeId()]).size).toBe(3);
  });
});
