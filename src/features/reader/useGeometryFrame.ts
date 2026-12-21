import { useCallback, useRef } from "react";
import type { GeometryFrame } from "./engine";

/** The latest published geometry plus a way for overlays to hear about new publishes. */
export interface GeometryFrameHandle {
  /** The newest frame. The engine reuses its buffers, so read it in a publish or copy it. */
  frame: { readonly current: GeometryFrame | null };
  /** Pass to `useEngine`'s `onGeometry`. Stable, so the engine keeps one callback. */
  onGeometry: (frame: GeometryFrame) => void;
  /** Calls `listener` after every publish. Returns an unsubscribe function. */
  subscribe: (listener: () => void) => () => void;
}

/**
 * Keeps the latest engine geometry in a ref and fans publishes out to subscribers. The ref
 * matters: the first publish can land before a component's effects run, and an overlay must
 * still be able to draw from it.
 *
 * @returns The frame ref, the engine callback, and the subscribe function.
 */
export function useGeometryFrame(): GeometryFrameHandle {
  const frame = useRef<GeometryFrame | null>(null);
  const listeners = useRef(new Set<() => void>());
  const onGeometry = useCallback((next: GeometryFrame) => {
    frame.current = next;
    for (const listener of listeners.current) listener();
  }, []);
  const subscribe = useCallback((listener: () => void) => {
    listeners.current.add(listener);
    return () => {
      listeners.current.delete(listener);
    };
  }, []);
  return { frame, onGeometry, subscribe };
}
