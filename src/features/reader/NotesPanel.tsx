import { useEffect, useRef } from "react";
import type { PaneDock } from "../../lib/settings";
import type { PaneMode } from "./paneLayout";
import { PaneDockControl } from "./PaneDockControl";

type Props = {
  open: boolean;
  onClose: () => void;
  /** Whether the pane takes layout space or overlays the stage. */
  mode?: PaneMode;
  /** Which edge the pane is docked to. */
  dock?: PaneDock;
  /** Change the pane's dock edge. */
  onDockChange?: (dock: PaneDock) => void;
};

/** The notes panel: an empty shell until hotspots arrive in M6. Closed, it is inert. Escape closes it from the reader's key handler. */
export function NotesPanel({
  open,
  onClose,
  mode = "in-flow",
  dock = "right",
  onDockChange,
}: Readonly<Props>) {
  const panelRef = useRef<HTMLElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const wasOpen = useRef(open);

  // Opening moves focus into the panel. Closing returns it to the Notes toggle if it was inside,
  // because an inert panel would otherwise drop it on the body. A pane that slides in is still
  // off screen at this point, so focus must not scroll the reader to it.
  useEffect(() => {
    if (open === wasOpen.current) return;
    wasOpen.current = open;
    if (open) closeRef.current?.focus({ preventScroll: true });
    else if (panelRef.current?.contains(document.activeElement) || document.activeElement === document.body) {
      document.querySelector<HTMLElement>("#reader-notes-trigger")?.focus({ preventScroll: true });
    }
  }, [open]);

  return (
    <aside
      id="reader-notes"
      ref={panelRef}
      className="reader__panel"
      aria-label="Notes"
      data-open={open}
      data-mode={mode}
      inert={!open}
    >
      <div className="reader__panel-head">
        <h2 className="reader__kicker">Notes</h2>
        {onDockChange && (
          <PaneDockControl pane="Notes" dock={dock} onChange={onDockChange} />
        )}
        <button ref={closeRef} type="button" className="reader__button" aria-label="Close notes" onClick={onClose}>
          <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false" className="reader__icon">
            <path d="M6 6l12 12M18 6L6 18" />
          </svg>
        </button>
      </div>
      <p className="reader__panel-empty">This book has no notes yet.</p>
    </aside>
  );
}
