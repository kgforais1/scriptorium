# Plan: WebView2 Phase 3 peak-memory measurements (decoded scan cap)

Date: 2026-12-29
Status: complete (remaining memory work is tracked in the parent plan)
Completed: 2027-01-01
Linked issue/PR: PR #143
Branch: `feat/phase3-webview2-measure`
Parent plan: `plans/2026-12-26-decoded-scan-cap.md` — Phase 3 items still open for WebView2
(PRs #138 and #140 merged: WKWebView + container WebKitGTK results recorded; harness committed).

## Status (2026-12-31)

- Implemented in this repo: new `scripts/webview_memory_webview2.py` (driver:
  `build_webview2_harness`, `run_webview2_once`, process enumeration via the
  `-EncodedCommand` PowerShell helper, pure `parse_process_type` /
  `attribute_processes` helpers), new `scripts/webview_memory_webview2_harness/`
  (`webview-memory-webview2.csproj` + `Program.cs`), `webview2` subcommand wiring in
  `scripts/measure-webview-memory.py` (parser loop, repeats default, handlers dict,
  module docstring), the `webview2` validation branch in `scripts/webview_memory.py`,
  and new `tests/test_webview_memory_webview2.py` (20 tests, all passing).
- `tests/test_webview_memory.py` and the new WebView2 tests all pass (49 tests).
- No `policy:file-size allow=` marker was added to `scripts/webview_memory.py`
  (620 lines > 600 soft cap); that needs owner approval per AGENTS.md principle 14.
- The C# host now compiles cleanly on this machine: `dotnet build -c Release` on the
  harness csproj reports 0 warnings / 0 errors (CS8632 nullable-annotation cleanups;
  `[STAThread]` on `Main`; the WebView2 runtime folder under
  `C:\Program Files (x86)\Microsoft\EdgeWebView\Application\...` was located via
  `FindWebView2RuntimeFolder`, since removed; the headless controller is parented to the form handle).
- Driver/build fixes: `-r` uses the detected RID (`win-arm64` here), the published
  exe is named `webview2-harness.exe` via `<AssemblyName>`, the host process peak is
  read via the new `webview2_process_record(pid)`, and the timeout result is now
  written (the `WriteResult` guard no longer blocks the timeout latch).
- The earlier smoke timeouts were host bugs, now fixed: one-shot polling off the UI thread,
  unset controller bounds, an unreferenced controller, and an activity comparison that never
  matched. Polling is a 100 ms WinForms timer; host failures are now logged and reported.
- The host peak query no longer assigns PowerShell's read-only `$PID`.
- Environment: ImageMagick 7.1.2 (arm64 portable) and Node v24.22.3 installed under
  `tmp/kilo/tools` (not on the default PATH; prefix `PATH` to use them), `pnpm
  install --frozen-lockfile` and `prepare` succeeded (fixtures + `dist-capped` +
  `dist-baseline` under `tmp/phase3-measure`).
- The smoke and the full matrix (96 of 96 runs valid) completed on 2026-12-31. Results are in
  `plans/2026-12-26-decoded-scan-cap.md` under "Phase 3 results". PR #143 is open.
- Review fixes: the host uses WebView2's own runtime discovery and records `runtimeVersion` with
  each run, parses the timeout culture-independently, and shares result building with the
  WKWebView runner (`scripts/webview_memory_run.py`). All 96 matrix runs used runtime
  159.0.4402.78 (read from the process command lines, because those runs predate the field). Six runs repeated with the fixed host matched the
  matrix peaks to within 5 MiB.
- Second review round: the host takes one final snapshot instead of possibly overlapping ones;
  process queries skip the PowerShell profile, time out after 30 s, and reject only their own
  run on failure.

## Goal

Run the same Phase 3 measurement matrix on Windows WebView2 that PR #138 recorded for
WKWebView and WebKitGTK: isolated main-thread and worker decodes, normal prefetch, and the
EXIF orientation-6 fallback, for JPEG, PNG, and WebP, capped build vs pre-cap baseline
`167e454`, 3 fresh-process repeats each. Record peaks in the plan and close the WebView2
checklist items; the host-decode decision stays governed by the plan's memory goal.

## Environment findings (this machine)

- OS: Windows (ARM64 Python installs present; WebView2 runtime 159.0.4402.78 installed
  under `C:\Program Files (x86)\Microsoft\EdgeWebView\Application\159.0.4402.78\`).
- .NET SDKs 6.0.428 and 10.0.300 → only the 10.0.300 SDK can target the pinned
  `net10.0-windows` host target.
- Node v24.14.0, `packageManager: pnpm@11.17.0` via corepack. `node_modules` not yet
  confirmed installed — run `corepack pnpm install --frozen-lockfile` first.
  (`package.json` `engines` requires node >=24.15.0; the installed v24.14.0 does not
  satisfy it.)
- Python 3.12.10. ImageMagick (`magick`) NOT installed — required by
  `webview_memory.generate_fixtures`; install via `winget install ImageMagick.ImageMagick`.
- PowerShell works only via `-File` script or `-EncodedCommand` (inline `-Command` quoting
  is mangled by the shell) — the process-enumeration helper must account for this.
- `tmp/phase3-measure/` does not exist yet; `prepare` will create it (gitignored).

## Design

### 1. WebView2 host — `scripts/webview_memory_webview2_harness/`

New directory with `webview-memory-webview2.csproj` + `Program.cs` (single file, mirroring
the one-file Swift/Python harnesses). WinForms app targeting **`net10.0-windows`** (SDK
10.0.300 is installed; `Microsoft.Web.WebView2` NuGet is netstandard2.0 and compatible,
pinned to a specific version per repo convention — needs nuget.org access; verify
restore early).

CLI contract identical to the other hosts, plus one extra trailing arg:

```
webview2-harness <url> <stub-js> <result-json> <timeout> <width> <height>
  <expected-indicator> <expected-loaded> <require-worker:1|0> <quiet-ms>
  <expected-worker-pages> <user-data-dir>
```

Behavior (mirroring `webview_memory_wk_harness.swift`):

- Fixed-size Form (1280×820 default), `WebView2` docked fill.
- `CoreWebView2Environment.CreateAsync(userDataFolder: <arg>)` — the unique per-run
  user-data dir is the process-attribution key.
- `AddScriptToExecuteOnDocumentCreatedAsync(stubSource)` — document-start injection,
  same as WK `atDocumentStart`. Unlike WK's `forMainFrameOnly: true`, this API injects
  into every frame; harmless if the frontend has no iframes.
- `NavigationStarting`: cancel anything that is not the measurement server's exact HTTP
  origin (allow `about:blank`).
- WinForms `Timer` at 100 ms polls `ExecuteScriptAsync("window.__phase3Status ? ...")`.
  Guard the poll with a reentrancy flag (one in-flight `ExecuteScriptAsync` at a time),
  like the `polling` flag in the WK/GTK hosts. `ExecuteScriptAsync` returns the JS
  result JSON-encoded: a JS string comes back as a JSON string literal
  (`"\"{...}\""`), so unwrap with
  `JsonSerializer.Deserialize<string>` first, then `JsonDocument.Parse` the inner text.
- Settle condition identical to GTK `handle_status`: ready=="true", turning=="false",
  indicator match, loaded>=expected, inflight==0, workerPages>=expected, workerReady when
  required; activity must be unchanged for `quiet-ms`.
- On settle: `ExecuteScriptAsync("window.__phase3Snapshot ? ...")`, unwrap the JSON
  string literal the same way as the status poll, then write the parsed snapshot JSON
  atomically (temp + `File.Move` overwrite), print `PHASE3_DONE`.
- Timeout: latch `{"timeout":true,"status":<lastStatus>}`, publish, print
  `PHASE3_TIMEOUT`. Same latch semantics as GTK (timeout payload wins over late snapshot).
- **The process must stay alive after publishing** — keep `Application.Run` alive after
  writing the result (same as WK/GTK); Python reads child-process peaks while the host
  is still running, then terminates it.

### 2. Driver — new module `scripts/webview_memory_webview2.py`

`measure-webview-memory.py` is already 761 lines (hard cap 1000); the Windows-only
WebView2 pieces do not fit. Put the Windows-only code in a new module
`scripts/webview_memory_webview2.py` containing `build_webview2_harness`,
`run_webview2_once`, and the process-enumeration helper. `run_webview2` and
`_run_webview2_jobs` stay in `measure-webview-memory.py`, mirroring
`_run_wk_jobs`/`run_wkwebview`; the CLI imports `run_webview2_once` from the new
module, so there is no circular import (the new module imports only `webview_memory`,
not the hyphen-named CLI module). WebView2 tests go in a new
`tests/test_webview_memory_webview2.py` for the same reason.

- `build_webview2_harness(out_dir)`: `dotnet build -c Release` the csproj once per `prepare`
  (or lazily per run, cached by output timestamp like `compile_wk_harness`); publish the
  single-file exe into `out_dir`.
- `run_webview2_once(case, build, repeat, out_dir, timeout)`:
  - `StaticServer(dist-{build}, fixtures, WORKER_SHIM)` on 127.0.0.1 (same as WK).
  - Unique `userDataDir = out_dir/udf/<run_id>` per run (fresh profile each repeat).
  - Snapshot `msedgewebview2.exe` processes **before** launch; launch host exe with the
    12-arg contract; poll for result file like `run_wk_once`.
  - After result: enumerate WebView2 processes belonging to this run; each is recorded
    per the pinned schema below: `{pid, ppid, type, peakWorkingSet, workingSet,
    privateMemorySize, commandLine}`.
  - Attribution: primary = command line contains the run's `userDataDir`; fallback =
    parent-PID chain (browser process is a child of the host exe; renderer/gpu are
    children of the browser process). Record which signal matched. Mark the record's
    `attribution` as `user-data-dir` if any process matches the run's userDataDir,
    else `parent-pid` if the chain from every process reaches the host exe, else
    `ambiguous`; verify on the smoke run which signals actually fire before the matrix.
  - `measure` block schema (pinned):

    ```json
    "measure": {
      "metric": "PeakWorkingSet64 (peak working set)",
      "userDataDir": "<run udf path>",
      "attribution": "user-data-dir | parent-pid | ambiguous",
      "webview2": [
        {"pid": 0, "ppid": 0, "type": "renderer|gpu-process|utility|browser|crashpad|other",
         "peakWorkingSet": 0, "workingSet": 0, "privateMemorySize": 0,
         "commandLine": "<full cmdline for audit>"}
      ],
      "host": {"pid": 0, "peakWorkingSet": 0}
    }
    ```

    The results table uses the **renderer** process peak: at least one renderer is
    required; if several appear, record all and report the max (noted in prose). Other
    process types are context, like WK's gpu/networking records.
- `_run_webview2_jobs` + `run_webview2` mirroring `_run_wk_jobs`/`run_wkwebview`, with
  `_ordered_builds` alternation and `runs-webview2-all.json` output; per-run result
  files are named `{runId}.webview2-full.json`, like the WK `.full.json` and GTK
  `.gtk-full.json` conventions.
- Parser: add `("webview2", "run WebView2 measurements on Windows")` to the subcommand
  loop in `measure-webview-memory.py`; default repeats 3 like wkwebview (change the
  loop's repeats default from `3 if name == "wkwebview" else 1` to
  `3 if name in ("wkwebview", "webview2") else 1`); the matrix driver is defined in
  `measure-webview-memory.py` and the Windows-only runner is imported from the new
  module. Update the `measure-webview-memory.py` module docstring command list to
  include the `webview2` command.

Process enumeration helper (Windows-only):

- One PowerShell call via `-EncodedCommand` (base64 UTF-16LE — inline `-Command` quoting
  is mangled by cmd) running `Get-CimInstance Win32_Process -Filter
  "Name='msedgewebview2.exe'"` joined in-script with `Get-Process -Id` for
  `PeakWorkingSet64`/`WorkingSet64`/`PrivateMemorySize64`, emitting JSON. Parse
  `--type=` from `CommandLine`: absent → `browser`, and the flags are
  `renderer`, `gpu-process`, `utility`, or `crashpad` (cmdline
  `--type=crashpad-handler`); anything else → `other`. Exited pids are skipped.
- `PeakWorkingSet64` is a lifetime peak maintained by the OS — read once after settle is
  sufficient (no polling needed). Document that it is peak *working set* (includes shared
  pages), not a physical-footprint equivalent — label honestly in results.

### 3. Validation — `scripts/webview_memory.py`

- `_measurement_errors`: add a `webview2` branch keyed on `"webview2" in measure`
  (checked before the WK fallback): require ≥1 process with `type == "renderer"` and a
  positive integer `peakWorkingSet`; error strings `"no WebView2 renderer peak
  measurement"` / `"no usable WebView2 renderer peak"`. `attribution == "ambiguous"`
  adds `"WebView2 process attribution ambiguous"`.
- Keep WK/GTK branches unchanged.

### 4. Tests — `tests/test_webview_memory_webview2.py`

- WebView2 measure shapes (valid/invalid) through `validate_result`.
- Driver helpers that are pure (e.g., command-line `--type=` parsing, attribution
  filtering) with mocked process tables.
- Parser accepts `webview2` subcommand and `--out` on it.
- The shared tests stay in `tests/test_webview_memory.py`; the WebView2 driver lives in
  a separate module, so its tests get a separate file (see §2).

### 5. Execution

1. `corepack pnpm install --frozen-lockfile`; `winget install ImageMagick.ImageMagick`;
   `dotnet restore` the harness csproj (verify NuGet reachability first — blocker check).
   (`package.json` requires node >=24.15.0; the installed v24.14.0 does not satisfy it —
   upgrade Node or record the mismatch as a known environment deviation.)
2. `python scripts/measure-webview-memory.py prepare` → fixtures + `dist-capped` +
   `dist-baseline` under `tmp/phase3-measure/`.
3. Smoke: `webview2 --cases main-over-jpg --builds capped --repeats 1`. Verify
   `validationErrors == []`, resize options present in `js.decodes`, renderer peak sane.
4. Full matrix: `webview2` (16 cases × 2 builds × 3 repeats = 96 runs, alternating order).
   Runs are sequential like WK; expect roughly 1–2 h. Run in background, monitor.
5. Record a "Phase 3 results — WebView2" subsection in the plan mirroring the WK/GTK
   tables (median/min–max MiB of renderer `PeakWorkingSet64`, per-case table,
   interpretation), tick the WebView2 checklist items, update `to_do.md` Active plans
   row wording. Environment facts for the method/results prose: WebView2 runtime version
   from `HKLM\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}\pv`
   (159.0.4402.78 at plan time), OS build via `winver`/`[System.Environment]::OSVersion`,
   GPU `MAX_TEXTURE_SIZE` + UA + DPR from the JS snapshot (`maxTex`/`maxTexStandalone`,
   `userAgent`, `viewport.dpr`) — same sources as WK/GTK.
6. Open PR (docs + harness + tests). Changelog: dev changelog entry if warranted.

## Review

- Plan review: Kilo Flint free via Paseo — `paseo run --provider kilo --model
  kilo/recursive/flint-v1.1:free` (Paseo strips the `kilo/` namespace; the
  fully-qualified ID is required — see `kilo-paseo-shim` README). **Completed
  2026-12-30** via existing agent `9228d70c-b8e3-4d57-a35e-5a46575983e9`;
  findings applied to this plan (module split, parser repeats default,
  snapshot unwrap, attribution rules, `--type=` mapping, arg-count guard,
  per-run result filename, Node engine mismatch noted). Remaining
  unverifiable-until-runtime items stay in Risks.

## Risks / open questions

- **NuGet restore** may fail offline → fallback: download
  `Microsoft.Web.WebView2` nupkg manually, or use `WebView2Loader.dll` + raw COM
  interop (much more work — avoid).
- **Process attribution**: if `--user-data-dir` is absent from child cmdlines, parent-PID
  chain is the fallback; verify on the smoke run before the matrix.
- **PeakWorkingSet64 vs physical footprint**: not identical metrics across webviews;
  comparisons stay within WebView2 (capped vs baseline), same rule as WebKitGTK's VmHWM.
- **ARM64 vs x64**: WebView2 runtime is present; the harness targets `net10.0-windows`,
  which runs on arm64. `MAX_TEXTURE_SIZE` and decode behavior may differ from x64 — record them.
- **DPR/scaling**: Windows display scaling could make DPR ≠ 1; record actual DPR from the
  snapshot (`viewport.dpr`) and note it.
- **Prefetch stability**: WebView2 may throttle background/occluded windows; the host
  window is shown normally and the stub drives turns via `setTimeout`, but if prefetch
  cases flake, record it rather than fudge.
- File-size policy (observed, no `allow=` marker added without owner approval):
  `scripts/measure-webview-memory.py` is 820 lines (over the 600 soft cap, under the
  1000 hard cap; keeps only a soft warning), the new
  `scripts/webview_memory_webview2.py` (265 lines) and
  `tests/test_webview_memory_webview2.py` (242 lines) are new files,
  `tests/test_webview_memory.py` stays unchanged, and `scripts/webview_memory.py`
  is 620 lines (over the 600 soft cap — needs a `# policy:file-size allow=...`
  marker if the owner agrees to exceed the soft cap).
