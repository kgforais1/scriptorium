// @vitest-environment jsdom
import { act, useEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { TextLayerPageView } from "../../lib/bookTypes";

// React only treats `act` as the test scope when the environment says so.
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const api = vi.hoisted(() => ({
  textLayer: vi.fn(),
  onOcrProgress: vi.fn(),
  onOcrState: vi.fn(),
  onTextChanged: vi.fn(),
}));
vi.mock("../../lib/api", () => api);

import { useTextLayer, type TextLayerHandle } from "./useTextLayer";

function layer(
  page: number,
  revision = `page:${page}`,
  text = `Page ${page}`,
): TextLayerPageView {
  return { page, pageRevision: revision, source: "ocr", text, lines: [] };
}

function flush() {
  return act(async () => {
    for (let i = 0; i < 5; i += 1) {
      await Promise.resolve();
    }
  });
}

let container: HTMLDivElement;
let root: Root;
let handle: TextLayerHandle;

function Harness(props: Readonly<{ page: number }>) {
  const state = useTextLayer("/r", props.page, true);
  useEffect(() => {
    handle = state;
  });
  return <button type="button">{state.view?.text ?? "none"}</button>;
}

function mount(page: number) {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  act(() => root.render(<Harness page={page} />));
}

beforeEach(() => {
  Object.values(api).forEach((fn) => fn.mockReset());
  api.onOcrProgress.mockResolvedValue(vi.fn());
  api.onOcrState.mockResolvedValue(vi.fn());
  api.onTextChanged.mockResolvedValue(vi.fn());
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
  vi.useRealTimers();
});

describe("useTextLayer freshness", () => {
  it("refreshes on a same-instance text event for its own page only", async () => {
    api.textLayer.mockResolvedValueOnce(layer(0, "page:0", "first"));
    mount(0);
    await flush();
    expect(handle.view?.text).toBe("first");

    api.textLayer.mockResolvedValue(layer(0, "page:0b", "edited"));
    const changed = api.onTextChanged.mock.calls[0][0] as (event: unknown) => void;
    act(() =>
      changed({ root: "/r", page: 1, revision: "r", pageRevision: "page:1" }),
    );
    await flush();
    // Another page's event is ignored.
    expect(handle.view?.text).toBe("first");

    act(() =>
      changed({ root: "/r", page: 0, revision: "r", pageRevision: "page:0b" }),
    );
    await flush();
    expect(handle.view?.text).toBe("edited");
  });

  it("reports a background refresh as loading while it runs", async () => {
    api.textLayer.mockResolvedValueOnce(layer(0, "page:1", "A"));
    mount(0);
    await flush();
    expect(handle.loading).toBe(false);

    let settle!: (value: TextLayerPageView) => void;
    api.textLayer.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          settle = resolve;
        }),
    );
    act(() => handle.refresh());
    await flush();
    expect(handle.loading).toBe(true);

    await act(async () => {
      settle(layer(0, "page:2", "B"));
      await Promise.resolve();
    });
    await flush();
    expect(handle.loading).toBe(false);
    expect(handle.view?.text).toBe("B");
  });

  it("keeps the view on an unchanged poll and applies a changed revision", async () => {
    vi.useFakeTimers();
    api.textLayer
      .mockResolvedValueOnce(layer(0, "page:1", "A"))
      .mockResolvedValueOnce(layer(0, "page:1", "A stale"))
      .mockResolvedValue(layer(0, "page:2", "B"));
    mount(0);
    await flush();
    expect(handle.view?.text).toBe("A");

    await act(async () => {
      await vi.advanceTimersByTimeAsync(2000);
    });
    await flush();
    // An unchanged revision keeps the shown view.
    expect(handle.view?.text).toBe("A");

    await act(async () => {
      await vi.advanceTimersByTimeAsync(2000);
    });
    await flush();
    expect(handle.view?.text).toBe("B");
    expect(handle.view?.pageRevision).toBe("page:2");
  });
});
