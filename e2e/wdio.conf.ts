// WebdriverIO configuration for the gated E2E suite. It drives the built Tauri app through
// tauri-driver (the external provider) on Linux and Windows; macOS stays manual because
// tauri-driver does not support it. A failed test writes a screenshot and the error text
// into a per-run directory under tmp/. See
// plans/archive/completed/2026-12-21-e2e-smoke-testing.md.
//
// Inputs: SCRIPTORIUM_E2E_APP, SCRIPTORIUM_E2E_DATA, SCRIPTORIUM_E2E_ARTIFACTS.
// Outputs: seeded app data, and on failure the artifact directory named above.

import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { browser } from "@wdio/globals";
import { SevereServiceError } from "webdriverio";
// Loads WebdriverIO's type augmentation for the browser commands.
import type {} from "webdriverio";
import { seedBook } from "./seed-book.mjs";

const repoRoot = resolve(import.meta.dirname, "..");

// Always an isolated data home: an ambient XDG_DATA_HOME is the developer's real app data,
// and seeding there would clobber it. Only an explicit E2E override is honored; the default
// is unique per run, so teardown can only delete this run's root. Workers re-import this
// config, so the launcher's choice is pinned in SCRIPTORIUM_E2E_RUN_ROOT for them to inherit.
// Windows Known Folders cannot be redirected, so a Windows run writes the runner's disposable
// profile and must never run on a dev machine.
const ownedDataHome = !process.env.SCRIPTORIUM_E2E_DATA;
const dataHome =
  process.env.SCRIPTORIUM_E2E_DATA ??
  process.env.SCRIPTORIUM_E2E_RUN_ROOT ??
  resolve(repoRoot, `tmp/e2e-data-${process.pid}-${Date.now()}`);
process.env.SCRIPTORIUM_E2E_RUN_ROOT = dataHome;

// Failure artifacts stay outside the data root: onComplete deletes that root, and CI
// uploads this directory after the process exits. Workers inherit the launcher's choice.
const artifactDir =
  process.env.SCRIPTORIUM_E2E_ARTIFACTS ??
  resolve(repoRoot, `tmp/e2e-artifacts-${process.pid}-${Date.now()}`);
process.env.SCRIPTORIUM_E2E_ARTIFACTS = artifactDir;
let failureIndex = 0;

/** Filesystem-safe stem from a test title. */
function artifactStem(title: string): string {
  // One dash per run of disallowed characters, as before. A plain negated class is linear.
  const cleaned = title.replace(/[^A-Za-z0-9._-]+/g, "-");
  // Trim edge dashes with indices: an anchored alternation backtracks badly (S8786).
  let start = 0;
  let end = cleaned.length;
  while (start < end && cleaned[start] === "-") start += 1;
  while (end > start && cleaned[end - 1] === "-") end -= 1;
  return start < end ? cleaned.slice(start, end) : "test";
}

/** Error text for a failed test, preferring the stack when one exists. */
function failureText(result: { error?: unknown; exception?: string }): string {
  if (result.error instanceof Error) {
    return result.error.stack ?? result.error.message;
  }
  if (typeof result.exception === "string" && result.exception.length > 0) {
    return result.exception;
  }
  return result.error === undefined ? "test failed" : String(result.error);
}

/** Resolve the app-data directory; Windows needs APPDATA rather than a local fallback. */
function resolveAppData() {
  if (process.platform === "win32") {
    const appData = process.env.APPDATA;
    if (!appData) {
      throw new Error(
        "APPDATA is not set; a Windows E2E run needs the application-data folder.",
      );
    }
    return resolve(appData, "dev.scriptorium.app");
  }
  return resolve(dataHome, "dev.scriptorium.app");
}

const appData = resolveAppData();
// Workers re-import this config too, so seeding happens once, in the launcher's onPrepare.
let seeded: ReturnType<typeof seedBook> | undefined;

// The installed app by default, or the release binary the bundle tests already inspect.
const appBinary =
  process.env.SCRIPTORIUM_E2E_APP ??
  resolve(
    repoRoot,
    `src-tauri/target/release/scriptorium${process.platform === "win32" ? ".exe" : ""}`,
  );

export const config = {
  runner: "local",
  specs: ["./specs/**/*.e2e.ts"],
  maxInstances: 1,
  services: [
    [
      "@wdio/tauri-service",
      {
        driverProvider: "external",
        autoInstallTauriDriver: true,
        // Surfaces the app's own output when a WebDriver session fails to start.
        captureBackendLogs: true,
        env: process.platform === "win32" ? {} : { XDG_DATA_HOME: dataHome },
      },
    ],
  ],
  capabilities: [
    {
      browserName: "tauri",
      "tauri:options": { application: appBinary },
    },
  ],
  framework: "mocha",
  mochaOpts: { ui: "bdd", timeout: 180_000 },
  logLevel: "info",
  waitforTimeout: 20_000,
  connectionRetryTimeout: 120_000,
  connectionRetryCount: 2,
  /** On failure, write the error text and a screenshot into the per-run artifact dir. */
  afterTest: async (
    test: { title: string },
    _context: unknown,
    result: { passed: boolean; error?: unknown; exception?: string },
  ) => {
    if (result.passed) return;
    mkdirSync(artifactDir, { recursive: true });
    failureIndex += 1;
    const base = `${String(failureIndex).padStart(2, "0")}-${artifactStem(test.title)}`;
    writeFileSync(resolve(artifactDir, `${base}.txt`), `${failureText(result)}\n`);
    try {
      await browser.saveScreenshot(resolve(artifactDir, `${base}.png`));
    } catch (error) {
      // A dead session cannot screenshot; keep the capture error beside the test error.
      writeFileSync(
        resolve(artifactDir, `${base}-screenshot-error.txt`),
        `${error instanceof Error ? error.message : String(error)}\n`,
      );
    }
  },
  /** Seed the isolated data root once, before any worker starts. */
  onPrepare: () => {
    try {
      seeded = seedBook(repoRoot, appData);
    } catch (error) {
      // Ordinary errors are only logged by the launcher; SevereServiceError is fatal.
      const seedError = new SevereServiceError(
        `Failed to seed the isolated E2E data root: ${
          error instanceof Error ? error.message : String(error)
        }`,
      );
      Object.assign(seedError, { cause: error });
      throw seedError;
    }
  },
  /** Remove the seeded library, and put a developer's Windows state.json back. */
  onComplete: () => {
    // onComplete still runs from a finally when onPrepare threw before seeding.
    if (seeded === undefined) return;
    seeded.cleanup();
    // The default per-run scratch root is ours; an explicit SCRIPTORIUM_E2E_DATA is shared
    // and protected by the seed lock, so it is never removed here.
    if (ownedDataHome) {
      rmSync(dataHome, { recursive: true, force: true });
    }
  },
};
