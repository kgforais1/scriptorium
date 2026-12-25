// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { NotesPanel } from "./NotesPanel";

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

describe("NotesPanel", () => {
  it("takes focus without scrolling, because a sliding pane is still off screen", () => {
    act(() => root.render(<NotesPanel open={false} onClose={() => undefined} mode="overlay" />));
    const close = container.querySelector<HTMLButtonElement>('button[aria-label="Close notes"]')!;
    const focus = vi.spyOn(close, "focus");
    act(() => root.render(<NotesPanel open onClose={() => undefined} mode="overlay" />));
    expect(focus).toHaveBeenCalledWith({ preventScroll: true });
  });

  it("focuses the close button on open and returns focus to the Notes trigger on close", () => {
    const trigger = document.createElement("button");
    trigger.id = "reader-notes-trigger";
    document.body.append(trigger);
    trigger.focus();
    act(() => root.render(<NotesPanel open={false} onClose={() => undefined} />));
    expect(container.querySelector("aside")?.dataset.open).toBe("false");
    expect(container.querySelector("aside")?.hasAttribute("inert")).toBe(true);
    act(() => root.render(<NotesPanel open onClose={() => undefined} mode="overlay" />));
    const close = container.querySelector<HTMLButtonElement>('button[aria-label="Close notes"]');
    expect(document.activeElement).toBe(close);
    expect(container.querySelector("aside")?.dataset.mode).toBe("overlay");
    act(() => close?.focus());
    act(() => root.render(<NotesPanel open={false} onClose={() => undefined} />));
    expect(document.activeElement).toBe(trigger);
    trigger.remove();
  });

  it("renders the dock control and reports changes", () => {
    const onDockChange = vi.fn();
    act(() =>
      root.render(
        <NotesPanel open onClose={() => undefined} dock="bottom" onDockChange={onDockChange} />,
      ),
    );
    const left = container.querySelector<HTMLButtonElement>(
      'button[aria-label="Dock left"]',
    );
    expect(
      container
        .querySelector<HTMLButtonElement>('button[aria-label="Dock bottom"]')
        ?.getAttribute("aria-pressed"),
    ).toBe("true");
    act(() => left?.click());
    expect(onDockChange).toHaveBeenCalledWith("left");
  });
});
