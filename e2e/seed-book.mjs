/* global process */
// Seeds an isolated data root for the E2E suite: generates the fixture book (with a known
// OCR layer) into a temp library and points state.json at it, so the app auto-opens it and
// never touches a real library. The Open dialog is a native picker WebDriver cannot drive,
// so lastBook is the only path the suite uses.

import { execFileSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  readdirSync,
  renameSync,
  rmdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { join } from "node:path";

/** The fixture book's id prefix; each run gets its own library folder from it. */
const BOOK_ID = "e2e-fixture";

/** Text written into every page's OCR layer; page N gets "page N" appended. */
export const OCR_TEXT = "the quick brown fox";

/** Older than a day: a leftover is from an interrupted run, not a concurrent one. */
const STALE_MS = 24 * 60 * 60 * 1000;

/**
 * Removes generated fixture books left by an interrupted run. State backups are kept:
 * a stale one may hold the only copy of a real profile's state, so it is never deleted
 * automatically.
 *
 * @param {string} library - The library directory.
 */
function sweepStaleBooks(library) {
  const now = Date.now();
  for (const name of readdirSync(library)) {
    if (!name.startsWith(`${BOOK_ID}-`)) continue;
    const path = join(library, name);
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
 * Generates the fixture book into an isolated library and points state.json at it.
 * An existing state.json is kept aside and restored by the returned cleanup, and the
 * book lives in a per-run directory, so nothing pre-existing is modified or deleted.
 *
 * @param {string} repoRoot - The repository root.
 * @param {string} appData - The app-data directory the app will read.
 * @returns {{ book: string, library: string, stateFile: string, cleanup: () => void }}
 *   The seeded paths and the cleanup to run after the suite.
 */
export function seedBook(repoRoot, appData) {
  const library = join(appData, "library");
  // Unique per run: an earlier run's book (or a user's) is never regenerated over or
  // deleted by this run's cleanup.
  const book = join(library, `${BOOK_ID}-${Date.now()}-${process.pid}`);
  mkdirSync(library, { recursive: true });
  sweepStaleBooks(library);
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
  const stateFile = join(appData, "state.json");
  // Unique per run, so a backup left by an interrupted run is never restored over
  // newer state; cleanup only ever restores this run's own backup.
  const backup = `${stateFile}.e2e-backup-${Date.now()}-${process.pid}`;
  // Backed up on every platform: an explicit data root may be a real profile, and
  // cleanup would otherwise delete its state.json.
  if (existsSync(stateFile)) {
    renameSync(stateFile, backup);
  }
  writeFileSync(
    stateFile,
    `${JSON.stringify({ lastBook: book, libraryRoot: library }, null, 2)}\n`,
  );
  const cleanup = () => {
    rmSync(book, { recursive: true, force: true });
    try {
      // Only removes it when the fixture was its only content.
      rmdirSync(library);
    } catch {
      // A non-empty library (another book) is left alone.
    }
    if (existsSync(backup)) {
      renameSync(backup, stateFile);
    } else {
      rmSync(stateFile, { force: true });
    }
    try {
      // On a disposable runner this folder is ours; remove it once empty.
      rmdirSync(appData);
    } catch {
      // A real profile's other files keep it, which is correct.
    }
  };
  return { book, library, stateFile, cleanup };
}
