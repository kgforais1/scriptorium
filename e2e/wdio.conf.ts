// WebdriverIO configuration for the gated E2E suite. It drives the built Tauri app through
// tauri-driver (the external provider) on Linux and Windows; macOS stays manual because
// tauri-driver does not support it. See plans/archive/completed/2026-12-21-e2e-smoke-testing.md.

import { rmSync } from "node:fs";
import { resolve } from "node:path";
import { SevereServiceError } from "webdriverio";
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
