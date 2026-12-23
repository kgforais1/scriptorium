// Seeds an isolated data root for the E2E suite: generates the fixture book (with a known
// OCR layer) into a harness directory and points state.json at it, so the app auto-opens it
// and never touches a real library. The Open dialog is a native picker WebDriver cannot
// drive, so lastBook is the only path the suite uses.

import { execFileSync } from "node:child_process";
import {
  closeSync,
  existsSync,
  mkdirSync,
  openSync,
  readdirSync,
  renameSync,
  rmdirSync,
  rmSync,
  statSync,
  writeFileSync,
  writeSync,
} from "node:fs";
import { join } from "node:path";

/** Text written into every page's OCR layer; page N gets "page N" appended. */
export const OCR_TEXT = "the quick brown fox";

/** Older than a day: a leftover is from an interrupted run, not a concurrent one. */
const STALE_MS = 24 * 60 * 60 * 1000;

/** The backup prefix; a leftover one means an earlier run was interrupted. */
const BACKUP_PREFIX = "state.json.e2e-backup-";

/**
 * Removes books left in the harness directory by an interrupted run. State backups are
 * kept: a stale one may hold the only copy of a real profile's state.
 *
 * @param {string} harness - The harness-owned book directory.
 */
function sweepStaleBooks(harness) {
  const now = Date.now();
  for (const name of readdirSync(harness)) {
    const path = join(harness, name);
    if (now - statSync(path).mtimeMs > STALE_MS) {
      rmSync(path, { recursive: true, force: true });
    }
  }
}

/** The interpreter that runs the Python fixture generator. */
function python() {
  if (process.env.PYTHON) return process.env.PYTHON;
  return process.platform === "win32" ? "python" : "python3";
}

/**
 * Atomically creates the per-profile seed lock and writes this process's pid into it.
 * An existing lock is refused without touching it; a write failure after creation removes
 * the lock this call created.
 *
 * @param {string} lockFile - The lock file path.
 */
function acquireLock(lockFile) {
  let fd;
  try {
    fd = openSync(lockFile, "wx");
  } catch (error) {
    if (error?.code === "EEXIST") {
      const lockError = new Error(
        `Another e2e run holds the seed lock: ${lockFile}. Remove it if stale.`,
      );
      Object.assign(lockError, { cause: error });
      throw lockError;
    }
    throw error;
  }
  try {
    writeSync(fd, `${process.pid}\n`);
  } catch (error) {
    try {
      closeSync(fd);
    } catch {
      // Best effort; the write failure is the error to report.
    }
    try {
      rmSync(lockFile, { force: true });
    } catch {
      // Best effort; do not mask the write failure.
    }
    throw error;
  }
  closeSync(fd);
}

/**
 * Removes the seed lock, best effort, so teardown and error reporting do not fail on it.
 *
 * @param {string} lockFile - The lock file path.
 */
function removeLock(lockFile) {
  try {
    rmSync(lockFile, { force: true });
  } catch {
    // Best effort.
  }
}

/**
 * Generates the fixture book into an isolated harness directory and points state.json at
 * it. An existing state.json is kept aside and restored by the returned cleanup; if an
 * earlier run left a backup behind, this stops instead of risking the wrong state.
 *
 * @param {string} repoRoot - The repository root.
 * @param {string} appData - The app-data directory the app will read.
 * @returns {{ book: string, library: string, stateFile: string, cleanup: () => void }}
 *   The seeded paths and the cleanup to run after the suite.
 */
export function seedBook(repoRoot, appData) {
  const stateFile = join(appData, "state.json");
  const lockFile = `${stateFile}.e2e-lock`;

  mkdirSync(appData, { recursive: true });
  acquireLock(lockFile);

  try {
    // Checked under the lock: a concurrent run's backup must read as "busy", not
    // "interrupted", and this path releases the lock before propagating the error.
    const leftover = readdirSync(appData).find((name) => name.startsWith(BACKUP_PREFIX));
    if (leftover !== undefined) {
      // Do not restore it automatically: it may be the only copy of a real state.
      throw new Error(
        `Found a state backup from an interrupted run: ${join(appData, leftover)}. ` +
          "Restore it manually, then rerun.",
      );
    }

    const library = join(appData, "library");
    // Location is the ownership proof: only this directory is ever swept or removed.
    const harness = join(library, ".e2e-harness");
    mkdirSync(harness, { recursive: true });
    sweepStaleBooks(harness);

    const book = join(harness, `${Date.now()}-${process.pid}`);
    execFileSync(
      python(),
      [
        join(repoRoot, "scripts", "generate-fixture-book.py"),
        "--out",
        book,
        "--pages",
        "4",
        "--ocr-text",
        OCR_TEXT,
      ],
      { cwd: repoRoot, stdio: "inherit" },
    );

    // Unique per run, so cleanup only ever restores this run's own backup.
    const backup = `${stateFile}.e2e-backup-${Date.now()}-${process.pid}`;
    if (existsSync(stateFile)) {
      renameSync(stateFile, backup);
    }
    const tempState = `${stateFile}.tmp-${process.pid}`;
    try {
      writeFileSync(
        tempState,
        `${JSON.stringify({ lastBook: book, libraryRoot: library }, null, 2)}\n`,
      );
      // Atomic replace: state.json is always either the old file or the complete new one.
      renameSync(tempState, stateFile);
    } catch (error) {
      try {
        rmSync(tempState, { force: true });
      } catch {
        // Best-effort removal; a lingering temp file must not block the restore.
      }
      // Put the original back before failing; otherwise it is left only in the backup.
      if (existsSync(backup)) {
        renameSync(backup, stateFile);
      }
      throw error;
    }

    const cleanup = () => {
      rmSync(book, { recursive: true, force: true });
      try {
        rmdirSync(harness);
      } catch {
        // Another run's book is still there; it is swept later.
      }
      try {
        // Only removes it when the harness was its only content.
        rmdirSync(library);
      } catch {
        // A real book keeps the library, which is correct.
      }
      if (existsSync(backup)) {
        renameSync(backup, stateFile);
      } else {
        rmSync(stateFile, { force: true });
      }
      removeLock(lockFile);
      try {
        // On a disposable runner this folder is ours; remove it once empty.
        rmdirSync(appData);
      } catch {
        // A real profile's other files keep it, which is correct.
      }
    };
    return { book, library, stateFile, cleanup };
  } catch (error) {
    removeLock(lockFile);
    throw error;
  }
}
