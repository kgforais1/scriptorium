// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { LibraryInfo } from "../../lib/bookTypes";

const api = vi.hoisted(() => ({
  libraryInfo: vi.fn(),
  setLibraryRoot: vi.fn(),
  pickFolder: vi.fn(),
}));
vi.mock("../../lib/api", () => api);

import { errorHeading } from "../../lib/errors";
import { LibrarySettings } from "./LibrarySettings";

const READY: LibraryInfo = { status: "ready", root: "/books", message: "", bookCount: 3 };
const UNAVAILABLE: LibraryInfo = {
  status: "unavailable",
  root: "/missing",
  message: "The library folder /missing is unavailable: not found.",
  bookCount: 0,
};
const CONFIG_ERROR: LibraryInfo = {
  status: "configError",
  root: null,
  message: "The library configuration is invalid: corrupt state.json.",
  bookCount: 0,
};
const STATE_NOT_REGULAR: LibraryInfo = {
  status: "stateNotRegular",
  root: null,
  message:
    "/books/state.json is not a regular file. Move it aside or restore a regular state.json, then retry.",
  bookCount: 0,
};
const FAILURES: [string, LibraryInfo, string][] = [
  ["unavailable", UNAVAILABLE, "LibraryUnavailable"],
  ["configError", CONFIG_ERROR, "LibraryConfig"],
];

let container: HTMLDivElement;
let root: Root;
const onError = vi.fn();

function mount() {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  act(() => root.render(<LibrarySettings onError={onError} />));
}

async function flush() {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
}

function queryButton(label: string): HTMLButtonElement | null {
  const found = [...container.querySelectorAll("button")].find(
    (candidate) => candidate.textContent === label,
  );
  return found instanceof HTMLButtonElement ? found : null;
}

function button(label: string): HTMLButtonElement {
  const found = queryButton(label);
  if (found === null) {
    throw new TypeError(`Button ${label} missing`);
  }
  return found;
}

beforeEach(() => {
  api.libraryInfo.mockReset();
  api.setLibraryRoot.mockReset();
  api.pickFolder.mockReset();
  onError.mockReset();
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
});

describe("LibrarySettings", () => {
  it("shows the ready folder path and a Change button", async () => {
    api.libraryInfo.mockResolvedValue(READY);
    mount();
    await flush();
    expect(container.textContent).toContain("New books are saved in /books");
    expect(queryButton("Change…")).not.toBeNull();
    expect(queryButton("Retry")).toBeNull();
    expect(queryButton("Choose folder")).toBeNull();
    expect(container.querySelector('input[type="checkbox"]')).toBeNull();
    expect(container.textContent).not.toMatch(/move|migrate/i);
  });

  it("shows the first-run persistence warning in the ready state", async () => {
    const warning =
      "Could not save the library folder setting to state.json. New books are saved in /books for this run.";
    api.libraryInfo.mockResolvedValue({ ...READY, message: warning });
    mount();
    await flush();
    expect(container.textContent).toContain("New books are saved in /books");
    expect(container.textContent).toContain(warning);
    expect(container.querySelector("output")?.textContent).toBe(warning);
    expect(queryButton("Change…")).not.toBeNull();
    expect(queryButton("Retry")).toBeNull();
  });

  it.each(FAILURES)(
    "shows the %s heading, message, Retry, and Choose folder",
    async (_name, info, kind) => {
      api.libraryInfo.mockResolvedValue(info);
      mount();
      await flush();
      expect(container.textContent).toContain(errorHeading(kind));
      expect(container.textContent).toContain(info.message);
      expect(queryButton("Retry")).not.toBeNull();
      expect(queryButton("Choose folder")).not.toBeNull();
      expect(queryButton("Change…")).toBeNull();
    },
  );

  it("asks for manual state-file recovery without offering dead actions", async () => {
    api.libraryInfo.mockResolvedValue(STATE_NOT_REGULAR);
    mount();
    await flush();
    expect(container.textContent).toContain(errorHeading("LibraryConfig"));
    expect(container.textContent).toContain(STATE_NOT_REGULAR.message);
    expect(queryButton("Retry")).toBeNull();
    expect(queryButton("Choose folder")).toBeNull();
    expect(queryButton("Change…")).toBeNull();
  });

  it("shows a durability warning returned by a successful switch", async () => {
    api.libraryInfo.mockResolvedValueOnce(READY).mockResolvedValueOnce(READY);
    api.pickFolder.mockResolvedValue("/new");
    api.setLibraryRoot.mockResolvedValue({ root: "/new", warning: "saved but not synced" });
    mount();
    await flush();
    act(() => button("Change…").click());
    await flush();
    act(() => button("Use this folder").click());
    await flush();
    expect(container.querySelector("output")?.textContent).toBe("saved but not synced");
  });

  it("re-fetches on Retry and shows the repaired ready state", async () => {
    api.libraryInfo.mockResolvedValueOnce(CONFIG_ERROR).mockResolvedValueOnce(READY);
    mount();
    await flush();
    expect(api.libraryInfo).toHaveBeenCalledTimes(1);
    act(() => button("Retry").click());
    await flush();
    expect(api.libraryInfo).toHaveBeenCalledTimes(2);
    expect(container.textContent).toContain("New books are saved in /books");
  });

  it("shows Retry and recovers when the initial library info rejects", async () => {
    const failure = { kind: "Internal", message: "could not read library info" };
    api.libraryInfo.mockRejectedValueOnce(failure).mockResolvedValueOnce(READY);
    mount();
    await flush();
    expect(onError).toHaveBeenCalledWith(failure);
    expect(container.textContent).toContain(errorHeading(failure.kind));
    expect(container.textContent).toContain(failure.message);
    expect(container.textContent).not.toContain("Checking library folder…");
    expect(queryButton("Retry")).not.toBeNull();
    expect(queryButton("Choose folder")).not.toBeNull();
    expect(queryButton("Change…")).toBeNull();
    act(() => button("Retry").click());
    await flush();
    expect(api.libraryInfo).toHaveBeenCalledTimes(2);
    expect(container.textContent).toContain("New books are saved in /books");
    expect(queryButton("Retry")).toBeNull();
  });

  it("keeps the confirmed root when the follow-up refresh rejects", async () => {
    const failure = { kind: "Internal", message: "refresh failed" };
    api.libraryInfo.mockResolvedValueOnce(READY).mockRejectedValueOnce(failure);
    api.pickFolder.mockResolvedValue("/new");
    api.setLibraryRoot.mockResolvedValue({ root: "/new" });
    mount();
    await flush();
    act(() => button("Change…").click());
    await flush();
    act(() => button("Use this folder").click());
    await flush();
    expect(api.setLibraryRoot).toHaveBeenCalledWith("/new");
    expect(onError).toHaveBeenCalledWith(failure);
    expect(container.querySelector("dialog")).toBeNull();
    expect(container.textContent).toContain("New books are saved in /new");
    expect(container.textContent).not.toContain("/books");
  });

  it("does nothing when the folder picker is cancelled", async () => {
    api.libraryInfo.mockResolvedValue(READY);
    api.pickFolder.mockResolvedValue(null);
    mount();
    await flush();
    act(() => button("Change…").click());
    await flush();
    expect(api.pickFolder).toHaveBeenCalledWith("/books");
    expect(container.querySelector("dialog")).toBeNull();
    expect(api.setLibraryRoot).not.toHaveBeenCalled();
  });

  it("shows the picked folder and does nothing on cancel", async () => {
    api.libraryInfo.mockResolvedValue(READY);
    api.pickFolder.mockResolvedValue("/new");
    mount();
    await flush();
    act(() => button("Change…").click());
    await flush();
    const dialog = container.querySelector("dialog");
    expect(dialog?.textContent).toContain("/new");
    expect(dialog?.textContent).toContain("Existing books stay where they are.");
    expect(dialog?.querySelector('input[type="checkbox"]')).toBeNull();
    expect(dialog?.textContent).not.toMatch(/move|migrate/i);
    act(() => button("Cancel").click());
    expect(container.querySelector("dialog")).toBeNull();
    expect(api.setLibraryRoot).not.toHaveBeenCalled();
  });

  it("confirms the switch and refreshes the library info", async () => {
    api.libraryInfo
      .mockResolvedValueOnce(READY)
      .mockResolvedValueOnce({ ...READY, root: "/new" });
    api.pickFolder.mockResolvedValue("/new");
    api.setLibraryRoot.mockResolvedValue({ root: "/new" });
    mount();
    await flush();
    act(() => button("Change…").click());
    await flush();
    act(() => button("Use this folder").click());
    await flush();
    expect(api.setLibraryRoot).toHaveBeenCalledTimes(1);
    expect(api.setLibraryRoot).toHaveBeenCalledWith("/new");
    expect(api.libraryInfo).toHaveBeenCalledTimes(2);
    expect(container.querySelector("dialog")).toBeNull();
    expect(container.textContent).toContain("New books are saved in /new");
  });

  it.each(FAILURES)("chooses and confirms a folder from %s", async (_name, info) => {
    api.libraryInfo.mockResolvedValueOnce(info).mockResolvedValueOnce(READY);
    api.pickFolder.mockResolvedValue("/new");
    api.setLibraryRoot.mockResolvedValue({ root: "/new" });
    mount();
    await flush();
    act(() => button("Choose folder").click());
    await flush();
    expect(api.pickFolder).toHaveBeenCalledWith(info.root ?? undefined);
    expect(container.querySelector("dialog")?.textContent).toContain("/new");
    act(() => button("Use this folder").click());
    await flush();
    expect(api.setLibraryRoot).toHaveBeenCalledWith("/new");
    expect(container.textContent).toContain("New books are saved in /books");
  });

  it("disables controls while the switch is in flight", async () => {
    let resolveRoot!: (value: { root: string }) => void;
    const pending = new Promise<{ root: string }>((resolve) => {
      resolveRoot = resolve;
    });
    api.libraryInfo.mockResolvedValue(READY);
    api.pickFolder.mockResolvedValue("/new");
    api.setLibraryRoot.mockReturnValue(pending);
    mount();
    await flush();
    act(() => button("Change…").click());
    await flush();
    act(() => button("Use this folder").click());
    await act(async () => {
      await Promise.resolve();
    });
    expect(container.textContent).toContain("Switching…");
    for (const control of container.querySelectorAll("button")) {
      expect(control.disabled).toBe(true);
    }
    await act(async () => {
      resolveRoot({ root: "/new" });
      await pending;
    });
    await flush();
    for (const control of container.querySelectorAll("button")) {
      expect(control.disabled).toBe(false);
    }
  });

  it("reports switch failures through onError", async () => {
    const failure = { kind: "LibraryUnavailable", message: "The folder is not writable." };
    api.libraryInfo.mockResolvedValue(READY);
    api.pickFolder.mockResolvedValue("/new");
    api.setLibraryRoot.mockRejectedValue(failure);
    mount();
    await flush();
    act(() => button("Change…").click());
    await flush();
    act(() => button("Use this folder").click());
    await flush();
    expect(onError).toHaveBeenCalledWith(failure);
    expect(container.querySelector("dialog")).not.toBeNull();
    expect(button("Use this folder").disabled).toBe(false);
  });

  it("reports picker and retry failures through onError", async () => {
    const pickFailure = { kind: "Unknown", message: "picker failed" };
    const retryFailure = { kind: "Internal", message: "retry failed" };
    api.libraryInfo.mockResolvedValueOnce(UNAVAILABLE).mockRejectedValueOnce(retryFailure);
    api.pickFolder.mockRejectedValue(pickFailure);
    mount();
    await flush();
    act(() => button("Choose folder").click());
    await flush();
    expect(onError).toHaveBeenCalledWith(pickFailure);
    act(() => button("Retry").click());
    await flush();
    expect(onError).toHaveBeenCalledWith(retryFailure);
  });

  it("renders no move or migrate copy or checkbox in the error and confirm views", async () => {
    api.libraryInfo.mockResolvedValue(UNAVAILABLE);
    api.pickFolder.mockResolvedValue("/new");
    mount();
    await flush();
    expect(container.querySelector('input[type="checkbox"]')).toBeNull();
    expect(container.textContent).not.toMatch(/move|migrate/i);
    act(() => button("Choose folder").click());
    await flush();
    expect(container.querySelector('input[type="checkbox"]')).toBeNull();
    expect(container.textContent).not.toMatch(/move|migrate/i);
  });
});
