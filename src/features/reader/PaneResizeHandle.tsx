import { useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import type { ResizeHandle, ResizeKind } from "./paneResize";
import "./paneResize.css";

const LABELS: Record<ResizeKind, string> = {
  left: "Resize left pane",
  right: "Resize right pane",
  bottom: "Resize bottom pane",
  split: "Resize text and notes",
};

const KEY_STEP = 16;

/** Props for one draggable pane divider. */
export interface PaneResizeHandleProps {
  /** The divider's position, value, and limits. */
  handle: ResizeHandle;
  /** Ask for a new size in CSS pixels. */
  onResize: (size: number) => void;
  /** Go back to the default size. */
  onReset: () => void;
}

/** The size a key asks for, or null when the key does not move this divider. */
function sizeForKey(handle: ResizeHandle, key: string): number | null {
  const [back, forward] =
    handle.axis === "x" ? ["ArrowLeft", "ArrowRight"] : ["ArrowUp", "ArrowDown"];
  if (key === back) return handle.value - handle.direction * KEY_STEP;
  if (key === forward) return handle.value + handle.direction * KEY_STEP;
  if (key === "Home") return handle.min;
  if (key === "End") return handle.max;
  return null;
}

/**
 * A pane divider. Drag it, or focus it and use the arrow keys, Home, and End. A double-click
 * restores the default size.
 */
export function PaneResizeHandle({ handle, onResize, onReset }: Readonly<PaneResizeHandleProps>) {
  const drag = useRef<{ pointer: number; at: number; size: number } | null>(null);
  const [dragging, setDragging] = useState(false);
  const position = (event: PointerEvent) =>
    handle.axis === "x" ? event.clientX : event.clientY;

  const start = (event: PointerEvent<HTMLInputElement>) => {
    if (event.button !== 0 || drag.current !== null) return;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    drag.current = { pointer: event.pointerId, at: position(event), size: handle.value };
    setDragging(true);
  };
  const move = (event: PointerEvent<HTMLInputElement>) => {
    const from = drag.current;
    if (from?.pointer !== event.pointerId) return;
    const delta = position(event) - from.at;
    if (delta !== 0 || handle.value !== from.size) onResize(from.size + handle.direction * delta);
  };
  const stop = (event: PointerEvent<HTMLInputElement>) => {
    if (drag.current?.pointer !== event.pointerId) return;
    drag.current = null;
    setDragging(false);
  };
  const keyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const size = sizeForKey(handle, event.key);
    if (size === null) return;
    // The same keys turn pages from a window listener, so they must stop here.
    event.preventDefault();
    event.stopPropagation();
    onResize(size);
  };

  return (
    <input
      type="range"
      className="reader__resize"
      data-axis={handle.axis}
      data-kind={handle.kind}
      data-dragging={dragging}
      aria-label={LABELS[handle.kind]}
      aria-orientation={handle.axis === "x" ? "horizontal" : "vertical"}
      min={Math.round(handle.min)}
      max={Math.round(handle.max)}
      value={Math.round(handle.value)}
      style={handle.rect}
      // Assistive technology sets the value directly; the pointer uses the drag below instead of
      // the native thumb, which would jump to where it was pressed. A drag takes no focus, so
      // the arrow keys still turn pages after it.
      onChange={(event) => {
        if (drag.current === null) onResize(Number(event.target.value));
      }}
      onMouseDown={(event) => event.preventDefault()}
      onPointerDown={start}
      onPointerMove={move}
      onPointerUp={stop}
      onPointerCancel={stop}
      onLostPointerCapture={stop}
      onDoubleClick={onReset}
      onKeyDown={keyDown}
    />
  );
}
