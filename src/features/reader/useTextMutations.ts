import { useCallback, useEffect, useRef, useState } from "react";
import { newTextChangeId } from "../../lib/api";
import type { CommandError, TextView } from "../../lib/bookTypes";
import { toCommandError } from "../../lib/errors";

/** A mutation failure tagged with the page session that raised it. */
interface Failure {
  /** The normalized error. */
  error: CommandError;
  /** The page the failing mutation ran on, or null when it ran with no page. */
  page: number | null;
}

/** Shared mutation state for the text panel. */
export interface TextMutationRunner {
  /** Whether a mutation is in flight. */
  pending: boolean;
  /** The last mutation error for the active page session, or null. */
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
 * Errors are tagged with the page session that raised them and only surface while that session
 * is active: a mutation that rejects after the panel moved to another page must not show its
 * error or conflict controls on the new page.
 *
 * @param baseRevision - The active base revision; changing it clears remembered change ids.
 * @param page - The active page, or null when no page applies.
 * @returns The mutation runner.
 */
export function useTextMutations(
  baseRevision: string | null,
  page: number | null,
): TextMutationRunner {
  const [pending, setPending] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);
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
    setFailure(null);
  }, []);

  const fail = useCallback((error_: unknown) => {
    const normalized = toCommandError(error_);
    setFailure({ error: normalized, page });
  }, [page]);

  const run = useCallback(
    async (
      key: string,
      work: (changeId: string) => Promise<TextView>,
    ): Promise<TextView | null> => {
      if (inFlight.current) {
        return null;
      }
      inFlight.current = true;
      // The page this mutation belongs to, even if the panel navigates while it runs.
      const origin = page;
      setPending(true);
      let changeId = ids.current.get(key);
      if (changeId === undefined) {
        changeId = newTextChangeId();
        ids.current.set(key, changeId);
      }
      try {
        const next = await work(changeId);
        ids.current.delete(key);
        setFailure(null);
        return next;
      } catch (error_) {
        const normalized = toCommandError(error_);
        setFailure({ error: normalized, page: origin });
        return null;
      } finally {
        inFlight.current = false;
        setPending(false);
      }
    },
    [page],
  );

  const error = failure !== null && failure.page === page ? failure.error : null;
  return {
    pending,
    error,
    conflict: error !== null && error.kind === "Conflict",
    run,
    forget,
    fail,
    clearError,
  };
}
