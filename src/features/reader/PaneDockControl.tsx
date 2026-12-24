import type { PaneDock } from "../../lib/settings";

const OPTIONS: Array<{ dock: PaneDock; label: string }> = [
  { dock: "left", label: "Left" },
  { dock: "bottom", label: "Bottom" },
  { dock: "right", label: "Right" },
];

/** Props for the three-button dock control in a panel header. */
export interface PaneDockControlProps {
  /** Pane name, used in the group and button labels ("Text" or "Notes"). */
  pane: string;
  /** The pane's current dock edge. */
  dock: PaneDock;
  /** Choose a new dock edge. */
  onChange: (dock: PaneDock) => void;
}

/**
 * A three-button dock picker for one reader pane: Dock left, Dock bottom, Dock right, with the
 * active edge marked by aria-pressed. Plain buttons consume no Escape key handling.
 */
export function PaneDockControl({ pane, dock, onChange }: Readonly<PaneDockControlProps>) {
  const name = pane.toLowerCase();
  return (
    <fieldset className="reader__dock-control">
      <legend className="reader__sr-only">{pane} pane dock</legend>
      {OPTIONS.map((option) => (
        <button
          key={option.dock}
          type="button"
          className="reader__dock-button"
          aria-pressed={dock === option.dock}
          aria-label={`Dock ${name} ${option.label.toLowerCase()}`}
          onClick={() => onChange(option.dock)}
        >
          {option.label}
        </button>
      ))}
    </fieldset>
  );
}
