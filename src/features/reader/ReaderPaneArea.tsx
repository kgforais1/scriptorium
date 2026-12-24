import { Fragment, type CSSProperties, type ReactNode } from "react";
import type { PaneDock } from "../../lib/settings";
import {
  computePaneLayout,
  type PaneLayoutState,
  type PaneMode,
} from "./paneLayout";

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
  /** The reading stage (canvas, text layer, status). */
  stage: ReactNode;
  /** Renders the text pane for its dock slot. */
  renderText: (props: PaneRenderProps) => ReactNode;
  /** Renders the notes pane for its dock slot. */
  renderNotes: (props: PaneRenderProps) => ReactNode;
}

/**
 * The reader body: a grid with left/right/bottom dock slots around the reading stage. Panes in
 * the same slot are ordered Text above Notes; overlay slots position themselves over the stage
 * using the same safe-area insets and never cover an in-flow dock on another edge.
 */
export function ReaderPaneArea({
  notes,
  text,
  viewportWidth,
  viewportHeight,
  barReserve,
  stage,
  renderText,
  renderNotes,
}: Readonly<ReaderPaneAreaProps>) {
  const model = computePaneLayout({
    notes,
    text,
    viewportWidth,
    viewportHeight,
    barReserve,
  });
  const style = {
    "--reader-bar-reserve": `${model.barReserve}px`,
    "--reader-left-width": `${model.trackLeft}px`,
    "--reader-right-width": `${model.trackRight}px`,
    "--reader-bottom-track": `${model.trackBottom}px`,
    "--reader-bottom-height": `${model.bottom.height}px`,
    "--reader-side-overlay-bottom": `${model.sideOverlayBottom}px`,
  } as CSSProperties;
  const panesFor = (side: PaneDock, mode: PaneMode) => (
    <>
      {text.dock === side && (
        <Fragment key="text">{renderText({ dock: side, mode })}</Fragment>
      )}
      {notes.dock === side && (
        <Fragment key="notes">{renderNotes({ dock: side, mode })}</Fragment>
      )}
    </>
  );
  return (
    <div className="reader__body" style={style}>
      <div
        className="reader__dock reader__dock--left"
        data-mode={model.left.mode}
        data-active={model.left.active}
        style={{ width: model.left.width }}
      >
        {panesFor("left", model.left.mode)}
      </div>
      <div className="reader__stage">{stage}</div>
      <div
        className="reader__dock reader__dock--right"
        data-mode={model.right.mode}
        data-active={model.right.active}
        style={{ width: model.right.width }}
      >
        {panesFor("right", model.right.mode)}
      </div>
      <div
        className="reader__dock reader__dock--bottom"
        data-mode={model.bottom.mode}
        data-active={model.bottom.active}
        style={{ height: model.bottom.height }}
      >
        {panesFor("bottom", model.bottom.mode)}
      </div>
    </div>
  );
}
