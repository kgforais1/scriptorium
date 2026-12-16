// @vitest-environment jsdom
import { StrictMode, act, useEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OcrStatus } from "../../lib/bookTypes";

const api = vi.hoisted(() => ({
  runOcr: vi.fn(),
  cancelOcr: vi.fn(),
  ocrStatus: vi.fn(),
  onOcrProgress: vi.fn(),
  onOcrState: vi.fn(),
  onTextChanged: vi.fn(),
}));
vi.mock("../../lib/api", () => api);

import { useOcrStatus, type OcrStatusHandle } from "./useOcrStatus";

function status(overrides: Partial<OcrStatus> = {}): OcrStatus {
  return {
    root: "/r",
    seq: 1,
    state: "idle",
    reason: null,
    pages: {},
    summary: { pages: 1, done: 0, failed: 0, pending: 1, skipped: 0, withText: 0 },
    ...overrides,
  };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

let container: HTMLDivElement;
let root: Root;
const latest: { value: OcrStatusHandle | null } = { value: null };

function Probe() {
  const handle = useOcrStatus("/r");
  useEffect(() => {
    latest.value = handle;
  }, [handle]);
  return null;
}

function mount() {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  act(() => root.render(<Probe />));
}

function mountStrict() {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  act(() =>
    root.render(
      <StrictMode>
        <Probe />
      </StrictMode>,
    ),
  );
}

async function flush() {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
}

beforeEach(() => {
  api.runOcr.mockReset();
  api.cancelOcr.mockReset();
  api.ocrStatus.mockReset();
  api.onOcrProgress.mockReset();
  api.onOcrState.mockReset();
  api.onTextChanged.mockReset();
  api.onTextChanged.mockResolvedValue(vi.fn());
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
  vi.useRealTimers();
});

describe("useOcrStatus", () => {
  it("subscribes to both events before querying", async () => {
    const progress = deferred<() => void>();
    const state = deferred<() => void>();
    const query = deferred<OcrStatus>();
    api.onOcrProgress.mockReturnValue(progress.promise);
    api.onOcrState.mockReturnValue(state.promise);
    api.ocrStatus.mockReturnValue(query.promise);
    mount();
    await flush();
    expect(api.ocrStatus).not.toHaveBeenCalled();

    progress.resolve(vi.fn());
    await flush();
    expect(api.ocrStatus).not.toHaveBeenCalled();

    state.resolve(vi.fn());
    await flush();
    expect(api.ocrStatus).toHaveBeenCalledWith("/r");

    query.resolve(status());
    await flush();
    expect(latest.value?.view?.state).toBe("idle");
  });

  it("replays an event that arrived during the query by seq", async () => {
    const query = deferred<OcrStatus>();
    api.onOcrProgress.mockResolvedValue(vi.fn());
    api.onOcrState.mockResolvedValue(vi.fn());
    api.ocrStatus.mockReturnValue(query.promise);
    mount();
    await flush();

    const onState = api.onOcrState.mock.calls[0][0] as (event: unknown) => void;
    onState({ root: "/r", seq: 2, state: "finished" });
    query.resolve(status({ seq: 1, state: "idle" }));
    await flush();
    expect(latest.value?.view?.state).toBe("finished");
    expect(latest.value?.view?.seq).toBe(2);
  });

  it("replays buffered events by seq under StrictMode", async () => {
    const query = deferred<OcrStatus>();
    api.onOcrProgress.mockResolvedValue(vi.fn());
    api.onOcrState.mockResolvedValue(vi.fn());
    api.ocrStatus.mockReturnValue(query.promise);
    mountStrict();
    await flush();
    const progressCalls = api.onOcrProgress.mock.calls;
    const stateCalls = api.onOcrState.mock.calls;
    const onProgress = progressCalls[progressCalls.length - 1]?.[0] as (
      event: unknown,
    ) => void;
    const onState = stateCalls[stateCalls.length - 1]?.[0] as (event: unknown) => void;
    onState({ root: "/r", seq: 5, state: "finished" });
    onProgress({ root: "/r", seq: 4, done: 2, failed: 0, total: 4 });
    query.resolve(status({ seq: 1, state: "idle" }));
    await flush();
    expect(latest.value?.view?.state).toBe("finished");
    expect(latest.value?.view?.done).toBe(2);
  });

  it("stops a listener that succeeds after the other fails", async () => {
    const late = deferred<() => void>();
    const lateStop = vi.fn();
    api.onOcrProgress.mockRejectedValue(new Error("no bridge"));
    api.onOcrState.mockReturnValue(late.promise);
    mount();
    await flush();
    expect(latest.value?.error?.message).toContain("no bridge");
    expect(api.ocrStatus).not.toHaveBeenCalled();
    late.resolve(lateStop);
    await flush();
    expect(lateStop).toHaveBeenCalled();
  });

  it("keeps polling after a listener failure", async () => {
    vi.useFakeTimers();
    api.onOcrProgress.mockRejectedValue(new Error("no bridge"));
    api.onOcrState.mockResolvedValue(vi.fn());
    api.ocrStatus
      .mockResolvedValueOnce(status({ seq: 1, state: "running" }))
      .mockResolvedValueOnce(status({ seq: 2, state: "finished" }));
    mount();
    await flush();
    expect(latest.value?.error?.message).toContain("no bridge");

    await act(async () => {
      vi.advanceTimersByTime(5000);
    });
    await flush();
    expect(latest.value?.view?.state).toBe("running");
    expect(latest.value?.error).toBeNull();

    await act(async () => {
      vi.advanceTimersByTime(5000);
    });
    await flush();
    expect(latest.value?.view?.state).toBe("finished");
    expect(api.ocrStatus).toHaveBeenCalledTimes(2);
  });

  it("does not poll before both listeners and the query finish", async () => {
    vi.useFakeTimers();
    const progress = deferred<() => void>();
    const state = deferred<() => void>();
    const query = deferred<OcrStatus>();
    api.onOcrProgress.mockReturnValue(progress.promise);
    api.onOcrState.mockReturnValue(state.promise);
    api.ocrStatus.mockReturnValue(query.promise);
    mount();
    await flush();
    await act(async () => {
      vi.advanceTimersByTime(10000);
    });
    expect(api.ocrStatus).not.toHaveBeenCalled();
    progress.resolve(vi.fn());
    state.resolve(vi.fn());
    await flush();
    expect(api.ocrStatus).toHaveBeenCalledTimes(1);
  });

  it("polls only while idle, finished, or busy", async () => {
    vi.useFakeTimers();
    api.onOcrProgress.mockResolvedValue(vi.fn());
    api.onOcrState.mockResolvedValue(vi.fn());
    api.ocrStatus
      .mockResolvedValueOnce(status({ seq: 1, state: "idle" }))
      .mockResolvedValueOnce(status({ seq: 2, state: "busy" }))
      .mockResolvedValueOnce(status({ seq: 3, state: "running" }));
    mount();
    await flush();
    expect(latest.value?.view?.state).toBe("idle");

    await act(async () => {
      vi.advanceTimersByTime(5000);
    });
    await flush();
    expect(latest.value?.view?.state).toBe("busy");
    expect(api.ocrStatus).toHaveBeenCalledTimes(2);

    await act(async () => {
      vi.advanceTimersByTime(5000);
    });
    await flush();
    expect(latest.value?.view?.state).toBe("running");
    expect(api.ocrStatus).toHaveBeenCalledTimes(3);

    await act(async () => {
      vi.advanceTimersByTime(5000);
    });
    await flush();
    expect(api.ocrStatus).toHaveBeenCalledTimes(3);
  });

  it("cleans up listeners and the interval", async () => {
    vi.useFakeTimers();
    const stopProgress = vi.fn();
    const stopState = vi.fn();
    api.onOcrProgress.mockResolvedValue(stopProgress);
    api.onOcrState.mockResolvedValue(stopState);
    api.ocrStatus.mockResolvedValue(status());
    mount();
    await flush();
    act(() => root.unmount());
    expect(stopProgress).toHaveBeenCalled();
    expect(stopState).toHaveBeenCalled();
    const calls = api.ocrStatus.mock.calls.length;
    await act(async () => {
      vi.advanceTimersByTime(10000);
    });
    expect(api.ocrStatus).toHaveBeenCalledTimes(calls);
  });

  it("wires rerun, stop, and resume to their commands", async () => {
    api.onOcrProgress.mockResolvedValue(vi.fn());
    api.onOcrState.mockResolvedValue(vi.fn());
    api.ocrStatus.mockResolvedValue(
      status({
        state: "unavailable",
        reason: "fixed",
        summary: { pages: 2, done: 0, failed: 0, pending: 2, skipped: 0, withText: 0 },
      }),
    );
    api.runOcr.mockResolvedValue(status({ state: "running" }));
    api.cancelOcr.mockResolvedValue(status({ state: "cancelling" }));
    mount();
    await flush();

    latest.value?.resume();
    await flush();
    expect(api.runOcr).toHaveBeenLastCalledWith("/r", false);

    latest.value?.rerun();
    await flush();
    expect(api.runOcr).toHaveBeenLastCalledWith("/r", true);

    latest.value?.stop();
    await flush();
    expect(api.cancelOcr).toHaveBeenCalledWith("/r");
  });

  it("replays events buffered after an initial query failure", async () => {
    vi.useFakeTimers();
    api.onOcrProgress.mockResolvedValue(vi.fn());
    api.onOcrState.mockResolvedValue(vi.fn());
    api.ocrStatus
      .mockRejectedValueOnce(new Error("offline"))
      .mockResolvedValueOnce(status({ seq: 1, state: "idle" }));
    mount();
    await flush();
    expect(latest.value?.error?.message).toContain("offline");
    expect(latest.value?.view).toBeNull();

    const onState = api.onOcrState.mock.calls[0][0] as (event: unknown) => void;
    onState({ root: "/r", seq: 2, state: "running" });
    await flush();
    expect(latest.value?.view).toBeNull();

    await act(async () => {
      vi.advanceTimersByTime(5000);
    });
    await flush();
    expect(latest.value?.view?.state).toBe("running");
    expect(latest.value?.view?.seq).toBe(2);
    expect(latest.value?.error).toBeNull();
  });

  it("surfaces a query failure for the header", async () => {
    api.onOcrProgress.mockResolvedValue(vi.fn());
    api.onOcrState.mockResolvedValue(vi.fn());
    api.ocrStatus.mockRejectedValue(new Error("offline"));
    mount();
    await flush();
    expect(latest.value?.error?.message).toContain("offline");
  });
});

describe("useOcrStatus text changes", () => {
  it("refreshes the OCR status when the same instance reports a text change", async () => {
    api.onOcrProgress.mockResolvedValue(vi.fn());
    api.onOcrState.mockResolvedValue(vi.fn());
    api.onTextChanged.mockResolvedValue(vi.fn());
    api.ocrStatus
      .mockResolvedValueOnce(status({ state: "finished" }))
      .mockResolvedValueOnce(
        status({
          seq: 2,
          state: "finished",
          summary: { pages: 1, done: 1, failed: 0, pending: 0, skipped: 0, withText: 1 },
        }),
      );
    mount();
    await flush();
    expect(latest.value?.view?.skipped).toBe(0);
    const onChange = api.onTextChanged.mock.calls[0][0] as (event: {
      root: string;
    }) => void;
    await act(async () => {
      onChange({ root: "/r" });
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(api.ocrStatus).toHaveBeenCalledTimes(2);
  });
});
