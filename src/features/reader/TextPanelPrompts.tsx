import { useEffect, useRef, useState } from "react";
import type { CommandError } from "../../lib/bookTypes";

/** An action that would drop unsaved changes, held until the reader confirms it. */
export type DiscardAction =
  | { kind: "close" }
  | { kind: "edit" }
  | { kind: "page"; page: number }
  | { kind: "leave"; leave: () => void };

/** Holds actions that would drop unsaved changes. */
export interface DiscardGuard {
  /** Whether a held action is waiting for an answer. */
  asking: boolean;
  /** Run the action now, or hold it while there are unsaved changes. */
  request: (action: DiscardAction) => void;
  /** Drop the changes and run the held action. */
  confirm: () => void;
  /** Forget the held action and keep the changes. */
  dismiss: () => void;
}

/**
 * Asks before an action drops unsaved text changes.
 *
 * @param unsavedPage - The page with unsaved changes, or null when there are none.
 * @param saves - How many drafts were saved. A save answers the question, so a held close or
 * leave then goes ahead.
 * @param spread - The spread on show. Page and edit actions lapse when the book turns, because
 * they were aimed at the pages shown before.
 * @param perform - Runs an action, dropping any changes.
 * @returns The guard state and handlers.
 */
export function useDiscardGuard(
  unsavedPage: number | null,
  saves: number,
  spread: number,
  perform: (action: DiscardAction) => void,
): DiscardGuard {
  const [held, setHeld] = useState<{ action: DiscardAction; spread: number; saves: number } | null>(
    null,
  );
  const [ready, setReady] = useState<DiscardAction | null>(null);
  const latest = useRef(perform);
  useEffect(() => {
    latest.current = perform;
  });
  useEffect(() => {
    if (ready !== null) latest.current(ready);
  }, [ready]);
  const lapsed =
    held !== null &&
    held.spread !== spread &&
    (held.action.kind === "page" || held.action.kind === "edit");
  if (held !== null && (unsavedPage === null || lapsed)) {
    setHeld(null);
    // Only a save goes ahead. Typing the original text back also ends the question, but must not
    // close anything under the reader's hands.
    const leaving = held.action.kind === "close" || held.action.kind === "leave";
    if (leaving && saves !== held.saves) setReady(held.action);
  }
  return {
    asking: held !== null && !lapsed && unsavedPage !== null,
    request: (action) => {
      if (unsavedPage === null) perform(action);
      else setHeld({ action, spread, saves });
    },
    confirm: () => {
      if (held === null) return;
      setHeld(null);
      perform(held.action);
    },
    dismiss: () => setHeld(null),
  };
}

/** Asks whether to drop a page's unsaved changes. Focus starts on the safe choice. */
export function DiscardPrompt({
  page,
  disabled,
  onDiscard,
  onKeep,
}: Readonly<{ page: number; disabled: boolean; onDiscard: () => void; onKeep: () => void }>) {
  const keepRef = useRef<HTMLButtonElement>(null);
  const previousRef = useRef<Element | null>(null);
  useEffect(() => {
    // Kept in a ref so a repeated effect run does not record the button focused below.
    previousRef.current ??= document.activeElement;
    const previous = previousRef.current;
    keepRef.current?.focus({ preventScroll: true });
    return () => {
      if (previous instanceof HTMLElement && document.activeElement === document.body) {
        previous.focus({ preventScroll: true });
      }
    };
  }, []);
  return (
    <div
      className="reader__repair reader__discard"
      role="alertdialog"
      aria-labelledby="reader-discard-question"
    >
      <p id="reader-discard-question">
        Discard your unsaved changes to page {page + 1}?
      </p>
      <div className="reader__text-error-actions">
        <button ref={keepRef} type="button" className="reader__text-action" onClick={onKeep}>
          Keep editing
        </button>
        <button
          type="button"
          className="reader__text-action"
          disabled={disabled}
          onClick={onDiscard}
        >
          Discard changes
        </button>
      </div>
    </div>
  );
}

/** The last mutation error, with recovery actions after a conflict. */
export function MutationNotice({
  error,
  conflict,
  editing,
  onReload,
  onDiscard,
}: Readonly<{
  error: CommandError | null;
  conflict: boolean;
  editing: boolean;
  onReload: () => void;
  onDiscard: () => void;
}>) {
  if (error === null) {
    return null;
  }
  return (
    <div className="reader__text-error" role="alert">
      <p>{error.message}</p>
      {conflict && (
        <div className="reader__text-error-actions">
          <button type="button" className="reader__text-action" onClick={onReload}>
            Reload text
          </button>
          {editing && (
            <button type="button" className="reader__text-action" onClick={onDiscard}>
              Discard changes
            </button>
          )}
        </div>
      )}
    </div>
  );
}

/** Asks before a damaged page file is repaired. */
export function RepairPrompt({
  disabled,
  onConfirm,
  onCancel,
}: Readonly<{ disabled: boolean; onConfirm: () => void; onCancel: () => void }>) {
  return (
    <fieldset className="reader__repair">
      <legend className="reader__kicker">Confirm repair</legend>
      <p className="reader__text-muted">
        Repair this page file? The raw file is copied to ocr/repair-backups/ first. This does not
        run OCR.
      </p>
      <div className="reader__text-error-actions">
        <button
          type="button"
          className="reader__text-action"
          disabled={disabled}
          onClick={onConfirm}
        >
          Confirm repair
        </button>
        <button type="button" className="reader__text-action" onClick={onCancel}>
          Cancel
        </button>
      </div>
    </fieldset>
  );
}
