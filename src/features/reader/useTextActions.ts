import { useCallback, useRef, useState } from "react";
import {
  importText,
  pickTextFile,
  repairTextPage,
  restoreText,
  saveText,
  setTextReviewed,
  setTextSkipped,
} from "../../lib/api";
import type { CommandError, TextView } from "../../lib/bookTypes";
import {
  editorFromView,
  signatureOf,
  toSaveLines,
  type EditorDraft,
  type EditorLine,
} from "../../lib/textEditor";
import { useTextMutations } from "./useTextMutations";

/** Inputs and results for the text panel's edit/review/history/repair actions. */
export interface TextActionsHandle {
  /** Whether the text editor is open. */
  editing: boolean;
  /** The current draft, when editing. */
  draft: EditorDraft | null;
  /** Whether the draft differs from the pristine text. */
  dirty: boolean;
  /** The page with unsaved changes, on screen or not, or null when there are none. */
  unsavedPage: number | null;
  /** How many drafts were saved, so a waiting close can tell a save from other ways to end one. */
  saves: number;
  /** Whether a mutation is in flight. */
  pending: boolean;
  /** The last mutation error, or null. */
  error: CommandError | null;
  /** Whether the last error was a stale-revision conflict. */
  conflict: boolean;
  /** Start editing the page's curator text. */
  startEdit: () => void;
  /** Leave edit mode without saving. */
  cancelEdit: () => void;
  /** Replace the draft lines. */
  changeLines: (lines: EditorLine[]) => void;
  /** Save the draft as the curator text. */
  save: () => Promise<void>;
  /** Choose and import a text file. */
  importFile: () => Promise<void>;
  /** Toggle the reviewed mark. */
  toggleReviewed: () => Promise<void>;
  /** Toggle the do-not-OCR marker. */
  toggleSkipped: () => Promise<void>;
  /** Restore a history revision. */
  restore: (historyIndex: number) => Promise<void>;
  /** Repair an invalid page file. */
  repair: () => Promise<void>;
  /** Reload from disk and discard local edit state after a conflict. */
  reload: () => void;
}

interface Session {
  page: number;
  draft: EditorDraft;
}

function isDirty(draft: EditorDraft): boolean {
  return signatureOf(draft.lines) !== draft.initial;
}

/**
 * Coordinates the text panel's mutations, edit session, and conflict recovery.
 *
 * @param params - The page, view, busy flag, effective skip state, and refresh/replace callbacks.
 * @returns The action state and handlers.
 */
export function useTextActions(params: {
  root: string;
  page: number | null;
  view: TextView | null;
  busy: boolean;
  skipped: boolean;
  refresh: () => void;
  replace: (view: TextView) => void;
}): TextActionsHandle {
  const { root, page, view, busy, skipped, refresh, replace } = params;
  const [session, setSession] = useState<Session | null>(null);
  const [saves, setSaves] = useState(0);
  // The live session, so a flow that awaits (the file picker) sees edits made while it ran
  // rather than the draft that was current when it started.
  const sessionRef = useRef<Session | null>(session);
  const draft = session !== null && session.page === page ? session.draft : null;
  const editing = draft !== null;
  const activeBase =
    editing && draft !== null ? draft.baseRevision : view?.baseRevision ?? null;
  const mutations = useTextMutations(activeBase, page);
  const { run, forget, clearError, fail } = mutations;
  const guard = busy || mutations.pending || page === null || view === null;

  const updateDraft = useCallback((next: Session | null) => {
    sessionRef.current = next;
    setSession(next);
  }, []);

  // Ends this page's edit session. A draft left on another page by a page turn stays.
  const endSession = useCallback(() => {
    if (sessionRef.current?.page === page) updateDraft(null);
  }, [page, updateDraft]);

  const startEdit = useCallback(() => {
    if (guard || view === null || page === null) return;
    if (view.invalidReason !== null) return;
    clearError();
    forget();
    updateDraft({ page, draft: editorFromView(view) });
  }, [clearError, forget, guard, page, updateDraft, view]);

  const cancelEdit = useCallback(() => {
    clearError();
    forget("save");
    updateDraft(null);
  }, [clearError, forget, updateDraft]);

  const changeLines = useCallback(
    (lines: EditorLine[]) => {
      if (session === null) return;
      if (session.page !== page) return;
      forget("save");
      clearError();
      updateDraft({ page: session.page, draft: { ...session.draft, lines } });
    },
    [clearError, forget, page, session, updateDraft],
  );

  const save = useCallback(async () => {
    if (guard || draft === null || page === null) return;
    const next = await run("save", (changeId) =>
      saveText(root, page, {
        sourceBase: draft.sourceBase,
        baseRevision: draft.baseRevision,
        ocrRevision: draft.baseOcrRevision,
        changeId,
        lines: toSaveLines(draft.lines),
      }),
    );
    if (next !== null) {
      replace(next);
      endSession();
      setSaves((count) => count + 1);
    }
  }, [draft, endSession, guard, page, replace, root, run]);

  const importFile = useCallback(async () => {
    if (guard || view === null || page === null) return;
    if (draft !== null && signatureOf(draft.lines) !== draft.initial) return;
    let path: string | null;
    try {
      path = await pickTextFile();
    } catch (error) {
      fail(error);
      return;
    }
    if (path === null) return;
    // The native picker is not modal to the reader window on every platform, so the draft can
    // gain edits while it is open. Recheck the live session: a successful import must not
    // replace or clear text the curator typed after the first dirty check.
    const live = sessionRef.current;
    if (
      live !== null &&
      live.page === page &&
      signatureOf(live.draft.lines) !== live.draft.initial
    ) {
      return;
    }
    const base = draft !== null ? draft.baseRevision : view.baseRevision;
    const next = await run(`import:${path}`, (changeId) =>
      importText(root, page, path, base, changeId),
    );
    if (next !== null) {
      replace(next);
      endSession();
    }
  }, [draft, endSession, fail, guard, page, replace, root, run, view]);

  const toggleReviewed = useCallback(async () => {
    if (guard || view === null || page === null) return;
    if (draft !== null && signatureOf(draft.lines) !== draft.initial) return;
    const target = !(view.curator?.reviewed ?? false);
    const base = draft !== null ? draft.baseRevision : view.baseRevision;
    const next = await run(`reviewed:${target}`, (changeId) =>
      setTextReviewed(root, page, target, { baseRevision: base, changeId }),
    );
    if (next !== null) {
      replace(next);
      if (draft !== null) updateDraft({ page, draft: editorFromView(next) });
    }
  }, [draft, guard, page, replace, root, run, updateDraft, view]);

  const toggleSkipped = useCallback(async () => {
    if (guard || view === null || page === null) return;
    if (draft !== null && signatureOf(draft.lines) !== draft.initial) return;
    const target = !skipped;
    const base = draft !== null ? draft.baseRevision : view.baseRevision;
    const next = await run(`skipped:${target}`, (changeId) =>
      setTextSkipped(root, page, target, { baseRevision: base, changeId }),
    );
    if (next !== null) {
      replace(next);
      if (draft !== null) updateDraft({ page, draft: editorFromView(next) });
    }
  }, [draft, guard, page, replace, root, run, skipped, updateDraft, view]);

  const restore = useCallback(
    async (historyIndex: number) => {
      if (guard || view === null || page === null) return;
      if (draft !== null && signatureOf(draft.lines) !== draft.initial) return;
      const base = draft !== null ? draft.baseRevision : view.baseRevision;
      const next = await run(`restore:${historyIndex}`, (changeId) =>
        restoreText(root, page, { baseRevision: base, changeId, historyIndex }),
      );
      if (next !== null) {
        replace(next);
        endSession();
      }
    },
    [draft, endSession, guard, page, replace, root, run, view],
  );

  const repair = useCallback(async () => {
    if (guard || view === null || page === null) return;
    if (view.invalidReason === null) return;
    const next = await run("repair", (changeId) =>
      repairTextPage(root, page, view.baseRevision, changeId),
    );
    if (next !== null) {
      replace(next);
      endSession();
    }
  }, [endSession, guard, page, replace, root, run, view]);

  const reload = useCallback(() => {
    clearError();
    forget();
    endSession();
    refresh();
  }, [clearError, endSession, forget, refresh]);

  return {
    editing,
    draft,
    dirty: draft !== null && isDirty(draft),
    unsavedPage: session !== null && isDirty(session.draft) ? session.page : null,
    saves,
    pending: mutations.pending,
    error: mutations.error,
    conflict: mutations.conflict,
    startEdit,
    cancelEdit,
    changeLines,
    save,
    importFile,
    toggleReviewed,
    toggleSkipped,
    restore,
    repair,
    reload,
  };
}
