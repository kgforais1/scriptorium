import { useEffect, useRef, type RefObject } from "react";

/** The close icon for the text panel's header button. */
export function CloseIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false" className="reader__icon">
      <path d="M6 6l12 12M18 6L6 18" />
    </svg>
  );
}

/**
 * Moves focus into the text panel when it opens and returns it to the Text trigger when closed.
 *
 * Focus never scrolls: a pane that slides in is still off screen when it takes focus.
 *
 * @param open - Whether the panel is open.
 * @param panelRef - The panel element.
 * @param closeRef - The close button.
 */
export function usePanelFocus(
  open: boolean,
  panelRef: RefObject<HTMLElement | null>,
  closeRef: RefObject<HTMLButtonElement | null>,
) {
  const wasOpen = useRef(open);
  useEffect(() => {
    if (open === wasOpen.current) return;
    wasOpen.current = open;
    if (open) {
      closeRef.current?.focus({ preventScroll: true });
      return;
    }
    if (
      panelRef.current?.contains(document.activeElement) ||
      document.activeElement === document.body
    ) {
      document.querySelector<HTMLElement>("#reader-text-trigger")?.focus({ preventScroll: true });
    }
  }, [closeRef, open, panelRef]);
}
