import type { CSSProperties, ReactNode } from "react";
import type { PaneDock, PaneSizes } from "../../lib/settings";
import {
  computePaneLayout,
  type PaneLayoutState,
  type PaneMode,
  type PaneRect,
} from "./paneLayout";
import { PaneResizeHandle } from "./PaneResizeHandle";
import { computeResizeHandles, resetSize, resizePanes } from "./paneResize";

/** Props passed to a pane renderer so it can mark its dock and rendering mode. */
export interface PaneRenderProps {
  /** Which edge the pane is docked to. */
  dock: PaneDock;
  /** Whether the pane takes layout space or overlays the stage. */
  mode: PaneMode;
}

/** Props for the reader body: dock slots around the reading stage. */
export interface ReaderPaneAreaProps {
  /** Notes pane state. */
  notes: PaneLayoutState;
  /** Text pane state. */
  text: PaneLayoutState;
  /** Viewport width in CSS pixels. */
  viewportWidth: number;
  /** Viewport height in CSS pixels. */
  viewportHeight: number;
  /** Reserved bottom inset for the fixed bar, in CSS pixels. */
  barReserve: number;
  /** Sizes the reader chose; anything unset uses the defaults. */
  sizes?: PaneSizes;
  /** Store new pane sizes. Without it the panes cannot be resized. */
  onSizesChange?: (sizes: PaneSizes) => void;
  /** The reading stage (canvas, text layer, status). */
  stage: ReactNode;
  /** Renders the text pane for its dock slot. */
  renderText: (props: PaneRenderProps) => ReactNode;
  /** Renders the notes pane for its dock slot. */
  renderNotes: (props: PaneRenderProps) => ReactNode;
}

function hostStyle(rect: PaneRect): CSSProperties {
  return {
    left: `${rect.left}px`,
    top: `${rect.top}px`,
    width: `${rect.width}px`,
    height: `${rect.height}px`,
  };
}

/**
 * The reader body: the reading stage plus absolutely placed pane hosts. Pane hosts stay in a
 * stable order (text then notes) so changing a dock never remounts a pane; pane rectangles split
 * a shared edge slot Text above Notes. Overlay hosts use the same edge slots and safe areas and
 * never cover an in-flow dock on another edge.
 */
export function ReaderPaneArea({
  notes,
  text,
  viewportWidth,
  viewportHeight,
  barReserve,
  sizes,
  onSizesChange,
  stage,
  renderText,
  renderNotes,
}: Readonly<ReaderPaneAreaProps>) {
  const input = { notes, text, viewportWidth, viewportHeight, barReserve, sizes };
  const model = computePaneLayout(input);
  const style = {
    "--reader-bar-reserve": `${model.barReserve}px`,
    "--reader-left-width": `${model.trackLeft}px`,
    "--reader-right-width": `${model.trackRight}px`,
    "--reader-bottom-track": `${model.trackBottom}px`,
    "--reader-bottom-height": `${model.bottom.height}px`,
  } as CSSProperties;
  const textInfo = { dock: model.text.dock, mode: model.text.mode };
  const notesInfo = { dock: model.notes.dock, mode: model.notes.mode };
  return (
    <div className="reader__body" style={style}>
      <div className="reader__stage">{stage}</div>
      <div
        className={`reader__pane-host reader__pane-host--${model.text.dock}`}
        data-pane="text"
        data-mode={model.text.mode}
        style={hostStyle(model.text.rect)}
      >
        {renderText(textInfo)}
      </div>
      <div
        className={`reader__pane-host reader__pane-host--${model.notes.dock}`}
        data-pane="notes"
        data-mode={model.notes.mode}
        style={hostStyle(model.notes.rect)}
      >
        {renderNotes(notesInfo)}
      </div>
      {onSizesChange &&
        computeResizeHandles(input, model).map((handle) => (
          <PaneResizeHandle
            key={handle.kind}
            handle={handle}
            onResize={(size) => onSizesChange(resizePanes(input, model, handle, size))}
            onReset={() => onSizesChange(resetSize(input, handle.kind))}
          />
        ))}
    </div>
  );
}
