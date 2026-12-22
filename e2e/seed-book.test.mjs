// Failure-path tests for the E2E seeding helper. Each case uses real files in its own
// temp directory; no mocks.

import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  utimesSync,
  writeFileSync,
} from "node:fs";
import { join, resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { seedBook } from "./seed-book.mjs";

const repoRoot = resolve(import.meta.dirname, "..");
const scratchRoot = join(repoRoot, "tmp");

/** @type {string[]} */
const dirs = [];

function makeAppData() {
  mkdirSync(scratchRoot, { recursive: true });
  const dir = mkdtempSync(join(scratchRoot, "seed-book-test-"));
  dirs.push(dir);
  return dir;
}

/** @param {string} appData */
function seedError(appData) {
  try {
    seedBook(repoRoot, appData);
  } catch (error) {
    return /** @type {Error} */ (error);
  }
  throw new Error("expected seedBook to throw");
}

afterEach(() => {
  for (const dir of dirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

describe("seedBook failure paths", () => {
  it("refuses a held lock and leaves it in place", () => {
    const appData = makeAppData();
    const lock = join(appData, "state.json.e2e-lock");
    writeFileSync(lock, "999999\n");

    const error = seedError(appData);

    expect(error.message).toContain(lock);
    expect(error.message).toContain("stale");
    expect(existsSync(lock)).toBe(true);
  });

  it("reports a held lock ahead of a leftover backup", () => {
    const appData = makeAppData();
    const lock = join(appData, "state.json.e2e-lock");
    const backup = join(appData, "state.json.e2e-backup-123-456");
    writeFileSync(lock, "999999\n");
    writeFileSync(backup, '{"lastBook":"/real/book"}\n');

    const error = seedError(appData);

    expect(error.message).toContain(lock);
    expect(error.message).toContain("stale");
    expect(error.message).not.toContain("backup");
    expect(existsSync(lock)).toBe(true);
    expect(existsSync(backup)).toBe(true);
  });

  it("refuses a leftover state backup and releases the lock before generating a library", () => {
    const appData = makeAppData();
    const backup = join(appData, "state.json.e2e-backup-123-456");
    writeFileSync(backup, '{"lastBook":"/real/book"}\n');

    const error = seedError(appData);

    expect(error.message).toContain(backup);
    expect(existsSync(backup)).toBe(true);
    expect(existsSync(join(appData, "state.json.e2e-lock"))).toBe(false);
    expect(existsSync(join(appData, "library"))).toBe(false);
  });

  it("backs up an existing state.json and restores it on cleanup", () => {
    const appData = makeAppData();
    const stateFile = join(appData, "state.json");
    const original = '{"lastBook":"/real/library/book"}\n';
    writeFileSync(stateFile, original);

    const seeded = seedBook(repoRoot, appData);

    const backups = readdirSync(appData).filter((name) =>
      name.startsWith("state.json.e2e-backup-"),
    );
    expect(backups).toHaveLength(1);
    expect(JSON.parse(readFileSync(stateFile, "utf8")).lastBook).toBe(seeded.book);

    seeded.cleanup();

    expect(readFileSync(stateFile, "utf8")).toBe(original);
    expect(
      readdirSync(appData).filter((name) => name.startsWith("state.json.e2e-backup-")),
    ).toHaveLength(0);
    expect(existsSync(seeded.book)).toBe(false);
  });

  it("cleanup removes this run's book but keeps a pre-existing book", () => {
    const appData = makeAppData();
    const library = join(appData, "library");
    const existing = join(library, "existing-book");
    mkdirSync(existing, { recursive: true });
    writeFileSync(join(existing, "book.json"), "{}\n");

    const seeded = seedBook(repoRoot, appData);

    expect(existsSync(seeded.book)).toBe(true);

    seeded.cleanup();

    expect(existsSync(seeded.book)).toBe(false);
    expect(existsSync(existing)).toBe(true);
    expect(existsSync(join(library, ".e2e-harness"))).toBe(false);
  });

  it("sweeps a stale harness book and keeps a fresh one", () => {
    const appData = makeAppData();
    const harness = join(appData, "library", ".e2e-harness");
    const stale = join(harness, "stale-book");
    const fresh = join(harness, "fresh-book");
    mkdirSync(stale, { recursive: true });
    mkdirSync(fresh, { recursive: true });
    const old = new Date(Date.now() - 2 * 24 * 60 * 60 * 1000);
    utimesSync(stale, old, old);

    const seeded = seedBook(repoRoot, appData);

    expect(existsSync(stale)).toBe(false);
    expect(existsSync(fresh)).toBe(true);
    expect(existsSync(seeded.book)).toBe(true);

    seeded.cleanup();

    expect(existsSync(seeded.book)).toBe(false);
    expect(existsSync(fresh)).toBe(true);
  });
});
