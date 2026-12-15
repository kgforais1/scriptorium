import { useCallback, useEffect, useRef, useState } from "react";
import { newTextChangeId } from "../../lib/api";
import type { CommandError, TextView } from "../../lib/bookTypes";
import { toCommandError } from "../../lib/errors";

/** Shared mutation state for the text panel. */
export interface TextMutationRunner {
  /** Whether a mutation is in flight. */
  pending: boolean;
  /** The last mutation error, or null. */
  error: CommandError | null;
  /** Whether the last error was a stale-revision conflict. */
  conflict: boolean;
  /**
   * Runs one mutation with a stable change id for its action key until it succeeds or the base
   * changes, so a retry is idempotent.
   */
  run: (
    key: string,
    work: (changeId: string) => Promise<TextView>,
  ) => Promise<TextView | null>;
  /** Forget one action's change id (or all) after an edit. */
  forget: (key?: string) => void;
  /** Record an error outside `run` (for example from the file picker). */
  fail: (error: unknown) => void;
  /** Clear the last error and conflict flag. */
  clearError: () => void;
}

/**
 * Tracks pending/error/conflict state and idempotency ids for text mutations.
 *
 * @param baseRevision - The active base revision; changing it clears remembered change ids.
 * @returns The mutation runner.
 */
export function useTextMutations(baseRevision: string | null): TextMutationRunner {
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<CommandError | null>(null);
  const [conflict, setConflict] = useState(false);
  const inFlight = useRef(false);
  const ids = useRef(new Map<string, string>());
  const base = useRef(baseRevision);

  useEffect(() => {
    if (base.current !== baseRevision) {
      base.current = baseRevision;
      ids.current.clear();
    }
  }, [baseRevision]);

  const forget = useCallback((key?: string) => {
    if (key === undefined) {
      ids.current.clear();
    } else {
      ids.current.delete(key);
    }
  }, []);

  const clearError = useCallback(() => {
    setError(null);
    setConflict(false);
  }, []);

  const fail = useCallback((error_: unknown) => {
    const normalized = toCommandError(error_);
    setError(normalized);
    setConflict(normalized.kind === "Conflict");
  }, []);

  const run = useCallback(
    async (
      key: string,
      work: (changeId: string) => Promise<TextView>,
    ): Promise<TextView | null> => {
      if (inFlight.current) {
        return null;
      }
      inFlight.current = true;
      setPending(true);
      let changeId = ids.current.get(key);
      if (changeId === undefined) {
        changeId = newTextChangeId();
        ids.current.set(key, changeId);
      }
      try {
        const next = await work(changeId);
        ids.current.delete(key);
        setError(null);
        setConflict(false);
        return next;
      } catch (error_) {
        const normalized = toCommandError(error_);
        setError(normalized);
        setConflict(normalized.kind === "Conflict");
        return null;
      } finally {
        inFlight.current = false;
        setPending(false);
      }
    },
    [],
  );

  return { pending, error, conflict, run, forget, fail, clearError };
}
