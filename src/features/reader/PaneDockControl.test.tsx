// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PaneDockControl } from "./PaneDockControl";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
});

describe("PaneDockControl", () => {
  it("marks the current dock pressed and reports a chosen dock", () => {
    const onChange = vi.fn();
    act(() =>
      root.render(<PaneDockControl pane="Text" dock="left" onChange={onChange} />),
    );
    const group = container.querySelector("fieldset");
    expect(group?.querySelector("legend")?.textContent).toBe("Text pane dock");
    const left = container.querySelector<HTMLButtonElement>(
      'button[aria-label="Dock text left"]',
    );
    const bottom = container.querySelector<HTMLButtonElement>(
      'button[aria-label="Dock text bottom"]',
    );
    const right = container.querySelector<HTMLButtonElement>(
      'button[aria-label="Dock text right"]',
    );
    expect(left?.getAttribute("aria-pressed")).toBe("true");
    expect(bottom?.getAttribute("aria-pressed")).toBe("false");
    expect(right?.getAttribute("aria-pressed")).toBe("false");
    act(() => right?.click());
    expect(onChange).toHaveBeenCalledWith("right");
    act(() => bottom?.click());
    expect(onChange).toHaveBeenCalledWith("bottom");
  });
});
