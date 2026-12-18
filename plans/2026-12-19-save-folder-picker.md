# Plan: User-selectable save folder (library root for new imports)

Last reviewed: 2026-12-19
Date: 2026-12-19
Author: opencode (plan author)
Status: in-progress (manual acceptance pending owner walk)
Linked issue/PR: n/a
Manual acceptance: pending owner walk of the Verification manual matrix below; all functional chunks and automated gates are done.

> Dates use **2026-12-19** throughout, matching the plan filename (America/New_York; the
> environment clock read 2026-12-18 UTC). `Date` and `Last reviewed` are consistent.

## Goal

Today every imported book is copied into a fixed folder under the app-data directory, so a
reader cannot put new books where they want or find them in the Finder/Explorer. This plan
makes the library root a remembered, user-selectable folder for **new imports only**: on first
run it defaults to `<Documents>/Scriptorium` (with a safe fallback), the user can point the app
at a different folder, and the choice is stored in `state.json` beside `lastBook`. **No files
are moved.** Existing books stay at their absolute paths and keep opening and saving normally.
A later release can add a "move my books" action.

## Root cause (where the root is fixed today)

1. `src-tauri/src/commands/mod.rs::setup` (lines 76–84) computes
   `let data_dir = app.path().app_data_dir()?; let library = data_dir.join("books");`,
   creates it, and `app.manage(Paths { library, state_file: data_dir.join("state.json") })`.
   `Paths` is managed once and never changes; there is no picker command or config field.
2. Every library consumer reads that immutable field:
   - `inspect_folder` (`commands/mod.rs:203`) passes `app.state::<Paths>().library` to
     `inspect::inspect_folder` for `suggest_book_id`.
   - `create_and_open` (`commands/mod.rs:240`) clones `app.state::<Paths>().library` and
     passes it to `create_book_from_folder_with`, which writes temp packages and books under it.
   - `setup` (`commands/mod.rs:80,104`) clones `library` into the startup
     `sweep_orphans(&swept, ORPHAN_AGE)` thread.
3. `src-tauri/src/commands/state_file.rs` stores only
   `State { last_book: String }` (lines 10–12) as `{ "lastBook": "<absolute package path>" }`.
   `write_last_book` (lines 15–28) serializes a fresh `State`, replacing the whole file through
   `write_atomic`; it has no room for a root setting and would clobber a sibling field.
   `open_and_register` writes the absolute `book.root` at `commands/mod.rs:178`; `last_book`
   reads it at `commands/mod.rs:438` and reopens that absolute path with no root check.
4. Book identity and writers are path-keyed:
   - `commands/session.rs::canonical_key` (`line 17`) calls `path.canonicalize()`, and
     `Session.books` is a `HashMap<PathBuf, Entry>` keyed by that canonical path.
   - `load_book` (`library/load.rs:225`) canonicalizes its root; `BookView.root` is absolute
     (`commands/view.rs:50`, simplified with `dunce`).
   - OCR jobs (`ocr/job/api.rs:60`, `ocr/status.rs:21`) canonicalize the root they are given
     and store jobs under that key; the webview passes `BookView.root` back to `run_ocr`,
     `ocr_status`, the text commands, `save_progress`, and `close_book`.
   Because no file moves in this design, these existing absolute-root keys remain valid across
   a root change and need no remapping.
5. Packages are relocatable (`docs/book-format.md`: all paths inside a package are relative).
   Only external references are absolute: `lastBook`, in-memory book roots, and the
   asset-protocol grants made per open from verified page paths (`tauri.conf.json` has an empty
   `assetProtocol.scope`, so no config change is needed). The ingest
   rule in `docs/book-format.md:241` still hardcodes `<app-data>/books/`, and the user docs
   `docs/user/getting-started.md:190-192` and `docs/manual-test-m1.md:29-33` describe the old
   fixed app-data location and that `state.json` is one level above `books/`.

## Out of scope

- **Migration is explicitly out of scope** (owner decision 2026-12-19: no one is using the
  app yet except trial use). Switching roots moves/copies/deletes nothing; existing books stay
  where they are. A future "move my books" action can be planned separately.
- Moving individual books, auto-discovering books in a picked folder, or importing
  `.scriptorium` bundles (M5).
- Multi-library / multiple roots at once, cloud sync, or a Finder/Explorer "Reveal" button.
- Changing the package format or storing any absolute path inside `meta.json`.
- Onboarding wizards: first run resolves and persists the default root; the Home screen shows
  where new books are saved and offers a Change control.
- Changing the reader, text editor, OCR algorithm, or settings-in-localStorage behaviour.

## Approach

### 1. One resolved root owned by managed state

Replace `Paths.library` with a managed `LibraryRoots` state (new
`src-tauri/src/commands/library_root.rs`). It owns a `Mutex<RootResolution>` — a **separate**
mutex from the `StateStore`'s `Mutex<StateData>` described below; the locks nest one-way
(resolution → state store) and acyclic, and `StateStore` never calls back into `LibraryRoots`.
`resolve_now()`'s read → validate → update is a single critical section on that mutex: a
concurrent `library_info` cannot observe a half-committed switch or overwrite a just-committed
resolution. It holds:

- `Ready { root: PathBuf, warning: Option<String> }` — root canonicalized and verified to
  exist as a writable directory; `warning` carries a visible message when the first-run
  state write failed and the root is only in memory for this run.
- `Unavailable { root: PathBuf, reason: String }` — a well-formed configured root that cannot
  currently be used: missing (for example an unmounted drive or deleted folder), not a
  directory, or unreadable/unwritable. The configured path is preserved; the app never
  re-defaults or recreates it.
- `ConfigError { reason: String }` — `state.json` is corrupt/unreadable (I/O error other than
  `NotFound`), or its `libraryRoot` value is malformed: invalid JSON/wrong types, empty,
  relative, or containing a NUL. No default is chosen, no directory is created, and the file is
  not overwritten.

Classification is therefore disjoint: **`Unavailable` is for a usable-looking absolute path
that currently is not usable; `ConfigError` is for malformed config values or unreadable
JSON.** A configured root that is missing is `Unavailable`, not `ConfigError`.

`LibraryRoots::resolve_now()` re-reads/validates the state and checks the root each time it
is asked (no stale cached status for `library_info`); it updates the stored resolution. A
ready root is handed to callers as a **cloned canonical `PathBuf` snapshot** under the short
mutex; the guard is never held across an ingest or any blocking file work.

Every library-scoped operation obtains its root through one accessor:

- `create_and_open` (`commands/mod.rs:240`) snapshots the ready root once at command start
  and uses that snapshot for `create_book_from_folder_with` and the OCR start destination.
  The import holds no lock during the copy; a switch that races an import lets the in-flight
  import finish in the root it captured, and the next import uses the new root.
- `inspect_folder` (`commands/mod.rs:203`) uses a root snapshot for `suggest_book_id` when the
  folder is scans. Inspecting a finished book (`FolderInfo::Book`) does not require a ready
  root, so existing books can still be opened while the root is `Unavailable`/`ConfigError`.
- `setup` (`commands/mod.rs:80,104`) spawns the orphan sweep with the resolved root it just
  loaded. After a switch, the next `create_book` sweeps the root it is given (existing
  `create_book_from_folder_with` behaviour); no extra sweep is scheduled.
- Book-scoped commands (`open_book`, `save_progress`, `close_book`, OCR, text) keep using the
  absolute canonical book root from `BookView.root`, which is unaffected by a root change.
  `open_book` continues to open any package the user picks in place.

### 2. State file, first run, and corrupt config

Extend `state.json` (`state_file.rs`) to:

```json
{
  "lastBook": "<absolute package path>",
  "libraryRoot": "<absolute library root path>"
}
```

Both fields are optional when reading (`#[serde(default)]`); unknown old fields are ignored
as today, and missing `lastBook` is tolerated. A `StateStore` managed once owns
`Mutex<StateData>` plus a mode (`Writable` or `Corrupt(reason)`) so `lastBook` and
`libraryRoot` are updated together and every write serializes the full document through the
existing `write_atomic` (`library/mod.rs:277`). `write_last_book` updates only `lastBook`
under the mutex and never clobbers `libraryRoot`; a failed write is logged and does not fail
opening a book (current behaviour).

**Corrupt-state guard (B3):** while the store is in `Corrupt` mode, automatic
`write_last_book` calls from `open_and_register` (`commands/mod.rs:178`) are **suppressed**
(logged and skipped), so ordinary book opens can never overwrite a corrupt `state.json`.
`read_last_book` continues to return `None` on a corrupt/unreadable file (existing behaviour,
`state_file.rs:32-36`), so `last_book()` shows the Home screen. The file changes only when
the user explicitly chooses a folder through `set_library_root`, which first copies it to a
sibling `state.json.corrupt-<unix-timestamp>` (and aborts if that backup cannot be written).

On startup and on every `library_info()` resolution:

- **Missing file, or valid JSON without `libraryRoot`** (first run or upgrade from the trial
  build) resolve the default:
  1. `app.path().document_dir()` (Tauri path resolver; on headless Linux XDG user dirs may be
     unavailable) → `app.path().document_dir()?.join("Scriptorium")`. Try `create_dir_all`;
     if the resolver errors or
     creation/permission fails, fall back to 2.
  2. `app.path().app_data_dir()?.join("books")` (the legacy fixed location); try
     `create_dir_all`. If this also fails, enter `Unavailable`/`ConfigError` and surface it;
     never panic or use the current working directory.
  Persist the chosen canonical path into `state.json` atomically, preserving any existing
  `lastBook`. If that write fails, memoize the resolved root in `LibraryRoots` for this run
  (so later `library_info` calls reuse it rather than re-resolving and retrying the write) and
  show a visible warning in the UI; the next launch re-resolves. No existing book is moved.
- **Valid JSON with `libraryRoot`:** if the value is non-string, empty, relative, contains
  NUL, or cannot be represented as UTF-8, that is **`ConfigError`**. Otherwise canonicalize
  it; if it exists as a directory and is readable/writable it is `Ready`; if it is missing,
  not a directory, or permission-denied it is **`Unavailable`** (never recreated or
  re-defaulted).
- **Corrupt JSON, wrong top-level types, or read I/O error → `ConfigError`.** Do not write,
  move, or delete anything; leave the file untouched and show the error with the state path.
  The UI offers Retry (re-resolves via `library_info`) and Choose folder (allowed from any
  resolution state; see §3).

`lastBook` rules are unchanged because nothing moves:

- `lastBook` is left untouched by a root switch. It is an absolute package path; an old-root
  book still opens from there.
- A `lastBook` whose book no longer exists (or whose folder is not a loadable package, or
  whose path equals the old root itself) still fails `open_and_register` and returns `None`
  from `last_book()`, so the app opens on the Home screen — existing behaviour, needing no new
  rule. Tests cover the deleted-book, `lastBook == old root`, and `ConfigError` cases.
- Under `ConfigError`, `read_last_book` returns `None` (existing swallow) and automatic writes
  are suppressed; the state file stays byte-identical until an explicit user action.

### 3. Choosing a new root (config-only switch)

New commands in a new `commands/library_cmd.rs` (registered in `lib.rs`):
`library_info()` (re-resolves the state/root and returns status, message, and `bookCount`;
`root` is the remembered path for `Ready` **and** `Unavailable`, and `null` for `ConfigError`,
which has no usable remembered root. `bookCount` counts package directories containing a
`meta.json`, not every entry) and `set_library_root(folder: String)`.

`set_library_root` works from **any** resolution state (`Ready`, `Unavailable`,
`ConfigError`) and does exactly this:

1. Canonicalize `folder`; require it to exist as a directory, be writable (probe a unique
   temp file inside it and remove it), and not be a book package: reject a top-level `meta.json`
   and walk ancestors for one too, so a folder *inside* a package (for example `<book>/pages`) is
   not accepted as a root.
   Reject with `LibraryUnavailable` before writing anything. (No overlap/conflict checks are
   needed because nothing is moved; `create_book` already checks destination ids in the root
   it is given.)
2. Under the `StateStore` mutex: if the store is `Corrupt`, copy the original `state.json` to
   `state.json.corrupt-<unix-timestamp>-<pid>-<counter>` with a unique suffix, refusing an
   existing name (abort without writing if the backup fails); then
   atomically write the full document with `libraryRoot = canonical folder`. When the previous
   state was valid, preserve `lastBook` unchanged; when it was corrupt, write no `lastBook`
   (it was unreadable). Update the in-memory resolution to `Ready` only after the atomic write
   succeeds. If the write fails, return the error and leave the previous resolution and
   `session`/open-book state untouched.
3. Nothing else happens: no files move, `lastBook` is unchanged, and existing books with their
   open sessions, OCR jobs, and text writers continue against their absolute roots. The
   switch applies only to the next `create_book`/scans-suggestion snapshot. The switch holds
   no writer-exclusion lock and claims none.

A `create_book` that races `set_library_root` may finish in the root it snapshotted at start;
that book is still a normal absolute-path book. Tests assert the snapshot semantics and that a
failed switch leaves the open book's page state/session untouched.

### 4. Cross-platform and path handling

- Store roots and `lastBook` with `dunce::simplified(...).to_str()` (ordinary `C:\...` on
  Windows, no `\\?\` prefix; unchanged on macOS/Linux), matching `BookView.root`. Reject
  non-UTF-8 paths with a clear error rather than lossy conversion.
- Compare/contain paths only after canonicalizing (`canonical_key`), never by raw string
  prefixes. Windows drive letters and UNC shares go through `PathBuf`/`canonicalize`; symlinked
  Documents or a chosen folder resolve to their canonical target, so config, session, OCR and
  view roots agree. The canonical target is what is remembered.
- `libraryInfo()` and `set_library_root` use the existing `tauri-plugin-dialog` folder picker
  (`pickFolder`, already installed and permitted by `dialog:allow-open`).

### 5. Frontend

- `api.ts` gains `libraryInfo()` and `setLibraryRoot(folder)` (and `pickFolder` accepts an
  optional `defaultPath`); `bookTypes.ts` gains `LibraryInfo`
  (`status: "ready" | "unavailable" | "configError"`, `root: string | null`, `message`,
  `bookCount`) and the set-root result (`root`).
- New `src/features/home/LibrarySettings.tsx` shows "New books are saved in `<path>`" (or the
  `Unavailable`/`ConfigError` message with **Retry** and **Choose folder** actions). `commands::setup`
  always returns `Ok` and manages the error state (skipping the orphan sweep when the root is not
  `Ready`), so the repair UI is reachable. The panel also has a
  Change… button, and a confirmation modal showing the picked folder with text that existing
  books stay where they are (no migrate checkbox, no move option). On confirm it calls
  `setLibraryRoot(folder)` with a busy state; cancel does nothing; failures go through
  `onError`. Retry calls `libraryInfo()` again (re-resolve). `Home.tsx` mounts it; `App.tsx`
  does not mount it over the Reader.
- After a successful switch the component refreshes `libraryInfo()`. No book is open on Home;
  the backend does not depend on that for correctness because nothing moves.

### Alternatives considered

| Option | Why not chosen |
|---|---|
| Move books between roots | Out of scope by owner decision; a later release can add a "move my books" action. |
| Keep a fixed root plus an Export/Move action per book | Does not meet first-run default in Documents or let new imports go where the user wants. |
| Separate `library.json` next to `state.json` | Backlog asks for the setting beside app state; one mutexed `StateStore` with full-document atomic writes keeps `lastBook` and `libraryRoot` from clobbering each other. |
| Rewrite/clear `lastBook` or remap sessions on switch | Unnecessary and risky when no paths change; absolute book roots and `lastBook` stay valid. A missing book already falls back to Home. |
| Re-default to Documents if the configured root is missing | Hides an unmounted drive or permission problem; `Unavailable` preserves the remembered path until the user retries or chooses another folder. |
| Hold a read guard for the whole ingest and block switches | Can block a switch indefinitely; a short root snapshot makes `create_book` lock-free during the copy and gives honest semantics for racing imports. |

## Invariants

1. `LibraryRoots` is the only source of library-root paths; no command or setup thread joins
   `app_data_dir()/books` directly. Callers receive a canonical `PathBuf` snapshot, not a guard
   held across blocking work.
2. `state.json` is always written atomically as a full document; `write_last_book` never
   removes `libraryRoot`, and `set_library_root` never rewrites or clears `lastBook`.
3. The resolved root is persisted on first run and upgrade, **except** when the state write
   fails: then the root is active in memory with a visible warning and is re-resolved next
   launch. Relaunch reuses a persisted root and never re-defaults it.
4. A corrupt/unreadable config or missing configured root never causes deletion, creation, or
   silent re-defaulting; automatic `lastBook` writes are suppressed while `ConfigError`; only an
   explicit `set_library_root` (after backing up the corrupt file) changes the state.
5. A root switch moves no files and changes only `libraryRoot` in state; open books, sessions,
   OCR jobs, text writers, and `lastBook` keep their absolute paths. A failed switch leaves the
   previous root, open-book page state, and sessions untouched.
6. Existing books stay at their absolute paths and open/save normally; `lastBook` continues to
   reopen them. A missing/invalid `lastBook` package falls back to Home (existing behaviour).
7. Package contents remain relative-path-only (`docs/book-format.md`); no package file is
   touched by this feature.

### Deferred (recorded 2026-12-19, Chunk 1 review)

- **`commands::setup` still propagates an `app_data_dir()` resolver failure** with `?` instead of
  always returning `Ok` and managing an error state, as the Chunk 3 statement above promises.
  This matches the pre-feature behaviour (the old `create_dir_all(&library)?` also failed startup
  when app-data was unusable) and moving it now would require a state-path fallback outside
  Chunk 1's scope. **Follow-up:** make setup non-fatal with a real error state, and add a test for
  an unusable app-data directory. Not blocking for the picker; record it here so it is not dropped.

## Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Ordinary book open overwrites a corrupt `state.json` via `write_last_book` | med | high | `StateStore` is `Corrupt` until explicit repair; `open_and_register` suppresses automatic writes while corrupt; tests assert byte-identical file after an open attempt. |
| User cannot repair `ConfigError`/`Unavailable` | med | high | `library_info` re-resolves on every call; UI Retry calls it; `set_library_root` is accepted from every state and backs up corrupt config before writing. |
| Switch races an import or an open book | low | med | Switch is config-only; imports snapshot the root at start; open books/sessions/OCR keep absolute roots and are never touched; tests cover in-flight snapshot and post-switch saves. |
| Corrupt vs unavailable misclassification | low | med | Disjoint rules in §2 with table-driven tests for missing dir, file-instead-of-dir, no permission, relative/empty/NUL/malformed JSON. |
| Documents folder missing/headless Linux | med | med | Fallback to `app_data_dir()/books` and persist; if both fail show an error; never panic or use cwd. |
| First-run persist fails (read-only app data) | low | med | Root stays active for the session with a visible warning; invariant 3 records this exception; next launch re-resolves. |
| Windows long/UNC paths, symlinks, case differences | med | med | Canonicalize for comparisons/keys, store `dunce::simplified` UTF-8, reject non-UTF-8, path-helper tests where host allows. |
| User docs still claim fixed app-data location | high | med | Chunk 4 updates `docs/book-format.md`, `docs/user/getting-started.md`, `docs/manual-test-m1.md`, and the stale adjacent backlog wording. |

## Proposed file changes

```
src-tauri/src/commands/state_file.rs        — StateData (optional lastBook/libraryRoot), StateStore mutex + Corrupt/Writable mode, full-document atomic writes, read classification, corrupt backup, suppressed auto-writes; tests
src-tauri/src/commands/library_root.rs      — NEW: LibraryRoots managed state, resolve_now, Ready/Unavailable/ConfigError, default/fallback resolution, canonical root snapshots; tests
src-tauri/src/commands/library_cmd.rs       — NEW: library_info (re-resolves) and set_library_root (works from any state, backup-on-corrupt, atomic config-only write); tests
src-tauri/src/commands/library_tests.rs     — NEW: switch/error-state/snapshot/lastBook tests without a Tauri runtime
src-tauri/src/commands/mod.rs               — setup resolves via LibraryRoots/StateStore; replace Paths.library reads; snapshot root in create/inspect; suppress lastBook write on Corrupt; delegate
src-tauri/src/library/inspect.rs            — optional library root for scans suggestion so finished-book inspection does not require a ready root
src-tauri/src/library/mod.rs                — add LibraryUnavailable and LibraryConfig errors and Display text
src-tauri/src/library/command_error.rs      — map new BookError variants; update every_variant test
src-tauri/src/lib.rs                        — register library_info and set_library_root
src/lib/bookTypes.ts                        — LibraryInfo / set-root result types
src/lib/api.ts                              — libraryInfo, setLibraryRoot, pickFolder defaultPath
src/lib/errors.ts                           — headings for LibraryUnavailable / LibraryConfig; tests
src/features/home/LibrarySettings.tsx       — NEW: current/failed root display, Retry + Choose folder, change confirm modal (no move option), busy state
src/features/home/Home.tsx                  — mount LibrarySettings
src/features/home/home.css                  — library settings styles
src/features/home/LibrarySettings.test.tsx  — NEW component tests
docs/book-format.md                         — library-root wording in ingest rules, relocation/state note, Last reviewed
docs/user/getting-started.md                — "Where your books live" (lines 190-192) and saved-place text updated for selectable root and unchanged absolute last book
docs/manual-test-m1.md                      — root/state path assertions (lines 29-33 and nearby library-move test lines) updated
CHANGELOG.md                                — user-visible entry per policies/changelog-conventions.md
to_do.md                                    — remove plan from Active/Next Up on completion (already updated this change)
plans/2026-12-19-save-folder-picker.md      — checklist/status updates, archive on completion
```

No changes are planned to `commands/session.rs`, `commands/ocr.rs`, `ocr/job/*`, or
`commands/text.rs`: with no file movement, their absolute-root keys stay valid.

## Chunks

### Chunk 1: State document and library-root resolution

**Done 2026-12-19** (commit on `feat/save-folder-picker`; reviewed by the orchestrator and
SubQ Savant Free through a fix round). Gates: fmt, clippy `-D warnings`, 406 Rust tests, file-size
hook. The one blocking finding — a fresh install could not write `state.json` because the
app-data directory was never created — was fixed both in `setup` and in the atomic write path and
covered by a regression test that reads the persisted root back.

- **Files:** `commands/state_file.rs`, new `commands/library_root.rs`, `commands/mod.rs`,
  `library/mod.rs`, `library/command_error.rs`, `library/inspect.rs`, `lib.rs` (compile
  wiring), `commands/tests.rs` as needed.
- **Change:** Implement `StateStore` with optional `{ lastBook, libraryRoot }`, atomic
  full-document writes, field-preserving `write_last_book`, `Writable`/`Corrupt` mode with
  suppressed auto-writes while corrupt, corrupt backup helper, and read classification
  (missing file or missing `libraryRoot` → default resolution; malformed values/JSON →
  `ConfigError`). Implement `LibraryRoots` with `resolve_now()`, first-run
  `<Documents>/Scriptorium` default, `app_data_dir()/books` fallback, `Ready` / `Unavailable` /
  `ConfigError`, and canonical snapshot accessors. Point `setup`, `inspect_folder`, and
  `create_and_open` at the new APIs; add `LibraryUnavailable`/`LibraryConfig` errors and
  `CommandError` mappings.
- **Tests (discriminating):** `LibraryRoots` takes injected dirs (a small resolver seam:
  `DocumentDirs { documents: Option<PathBuf>, app_data: PathBuf }` passed at construction, with
  the Tauri resolver used only in `setup`), so no Tauri runtime is needed in tests. First run
  creates `<docs>/Scriptorium`, persists it, and re-resolves to it on next call; missing/unwritable Documents falls back to app-data/books
  and persists; both unavailable gives error without panic; old `{"lastBook": ...}` state gets
  the default root persisted while `lastBook` bytes/value are preserved and no files move;
  configured root is reused and never re-defaulted; missing root, file-instead-of-dir, and
  permission-denied root are `Unavailable` and not recreated; malformed JSON, wrong field
  types, relative/empty/NUL root are `ConfigError` and the file is byte-identical after
  startup and after an `open_and_register`/`write_last_book` attempt (B3); corrupt backup
  copies bytes and fails closed if backup cannot be written; state-write failure keeps the
  in-memory resolution and logs; concurrent `write_last_book`/root writes do not clobber
  fields; `read_last_book` returns `None` on corrupt; existing-book inspection works without a
  ready root; error variant mapping test updated.

### Chunk 2: Config-only switch command and runtime integration

- **Files:** new `commands/library_cmd.rs`, new `commands/library_tests.rs`,
  `commands/mod.rs`, `lib.rs`, `commands/tests.rs`.
- **Change:** Add `library_info` (always calls `resolve_now`, exposing status/path/message/
  `bookCount`) and `set_library_root(folder)` callable from `Ready`, `Unavailable`, and
  `ConfigError`: validate target, back up corrupt state if needed, atomically write
  `libraryRoot` preserving `lastBook` on valid state, update the resolution only after the
  write succeeds. Wire `create_book` to snapshot the ready root once and use that same
  canonical destination for the book and its OCR start; scans suggestion uses a snapshot.
  Ensure a failed switch leaves sessions/open-book state untouched and never touches
  session, OCR, or text save paths.
- **Tests:** `library_info` re-resolves after an external fix (file repaired or missing root
  recreated) rather than returning a cached status; `set_library_root` from `Ready` changes
  only `libraryRoot`, preserves `lastBook`, and leaves old books' files/meta untouched;
  from `Unavailable` replaces the configured path; from `ConfigError` backs up the corrupt
  bytes then writes valid state and becomes `Ready`; backup failure or atomic-write failure
  aborts with no state/resolution change and leaves open session page state untouched (B1);
  old-root book still opens, saves progress, and keeps its `lastBook` path after a switch;
  an insert/import started before a switch finishes in its captured old root and the next one
  uses the new root (B2 snapshot semantics, no long-held lock); `last_book` returns `None`
  for a deleted package, a path equal to the old root, and under `ConfigError` while the
  state file stays untouched (M3); library_info result JSON shape test.

### Chunk 3: Home-screen library folder UI

- **Files:** `src/lib/bookTypes.ts`, `src/lib/api.ts`, `src/lib/api.test.ts`,
  `src/lib/errors.ts`, `src/lib/errors.test.ts`, new
  `src/features/home/LibrarySettings.tsx`, `src/features/home/LibrarySettings.test.tsx`,
  `src/features/home/Home.tsx`, `src/features/home/home.css`.
- **Change:** Add typed calls (`libraryInfo`, `setLibraryRoot(folder)`, `pickFolder`
  default path), error headings for the new kinds, and `LibrarySettings`: display the ready
  path and that it applies to new books; display `Unavailable`/`ConfigError` messages with
  Retry (re-calls `libraryInfo`) and Choose folder (works in these states); Change… opens the
  picker and a confirm modal stating existing books stay where they are (no migrate checkbox),
  with busy state; cancel is a no-op; successful switch refreshes info; errors call
  `onError`. Mount on Home only. Keep complexity ≤ 15 and JSDoc on exports.
- **Tests:** API payload assertions (`library_info` no args, `set_library_root { folder }`,
  `pickFolder` default path); component tests for ready path text, Retry re-resolve in
  `ConfigError`, choose/confirm from `ConfigError` and `Unavailable`, cancel picker invokes
  nothing, confirm invokes only `{ folder }`, busy disables controls, error propagation;
  assert no "move/migrate" copy or checkbox is rendered; error heading tests.

### Chunk 4: Docs, changelog, and acceptance

**Done 2026-12-19** (committed as `12f7744` on `feat/save-folder-picker`): updated
`docs/book-format.md`, `docs/user/getting-started.md`, `docs/manual-test-m1.md`, `CHANGELOG.md`,
`to_do.md` (stale backlog path wording; plan stays listed until archive), and this plan. All
automated gates below passed; the manual matrix was not walked in the non-interactive session
and remains for the owner. The plan is not archived yet — archiving and removing it from
`to_do.md` belong in the completing PR after the owner's manual pass.

- **Files:** `docs/book-format.md`, `docs/user/getting-started.md`,
  `docs/manual-test-m1.md`, `CHANGELOG.md`, `to_do.md`,
  `plans/2026-12-19-save-folder-picker.md`.
- **Change:** Update the ingest rule/library-root wording and relocation note in
  `docs/book-format.md`; update "Where your books live" (`getting-started.md:190-192`) and
  the saved-place text to say the root is user-selectable (default
  `<Documents>/Scriptorium`, fallback `<app-data>/books` for new imports), existing books stay
  at the folder they were copied into, and `lastBook` stores the absolute package path.
  Update `docs/manual-test-m1.md:29-33` (and nearby `books/`/`state.json`/library-move
  assertions around lines 47–48 and 275) so they describe the selectable root and no longer
  say `state.json` is one level above `books/`. Add the user-visible changelog entry; update
  the adjacent backlog wording; run manual matrix; mark plan complete, archive it under
  `plans/archive/completed/`, and remove its Active/Next Up entries per
  `policies/plans-and-todos.md` (repoint links in the same PR).
- **Tests:** all automated gates below plus the manual matrix recorded in the plan/PR.

## Verification

Automated (must pass before each chunk is reviewable, and all before completion):

- [x] `cd src-tauri && cargo fmt --check`
- [x] `cd src-tauri && cargo clippy --all-targets -- -D warnings`
- [x] `cd src-tauri && cargo test`
- [x] `pnpm lint`
- [x] `pnpm typecheck`
- [x] `pnpm test`
- [x] `pnpm skin:check` and `pnpm skin:lint` (mandatory: Chunk 3 changes `home.css`)
- [x] `python3 hooks/scripts/check_file_size.py <changed files>`
- [x] `python3 ci/scripts/check_doc_links.py` (run with `--internal-only --strict` on the changed markdown and on all tracked markdown; the unscoped run also flags pre-existing broken links in gitignored `.context/`, `tmp/`, `src-tauri/target/`, and `.venv/`)
- [x] `python3 hooks/scripts/check_doc_freshness.py <changed markdown>` (or via pre-commit)
- [x] `python3 hooks/scripts/check_todo_limits.py to_do.md` and
      `python3 hooks/scripts/check_todo_plan_sync.py to_do.md` (Next Up 3–5, Active linked)

Manual checks (record OS/version in the plan/PR):

> **Pending owner acceptance.** None of the manual checks below have been run or ticked. They
> need a real GUI/hardware session (including macOS, Windows, and Linux where available), which
> this non-interactive implementation session cannot perform. They are tracked here in this
> plan; the owner must walk them before the completing PR archives the plan and removes it from
> `to_do.md`.

- [ ] **Fresh install, first run, each OS (macOS, Windows, Linux if available):** with
      `state.json` absent, app starts with root `<Documents>/Scriptorium`, creates it, imports
      a book there, and the folder is visible in Finder/Explorer/file manager.
- [ ] **Relaunch remembers:** quit and relaunch; root stays the chosen Documents folder and is
      not re-defaulted; a second import lands in the same folder.
- [ ] **Headless/no Documents fallback:** with Documents unavailable/unwritable, first run
      uses `<app-data>/books`, persists it, and remembers it; no crash.
- [ ] **Pick new folder, new imports only:** with an existing book in the old root, change the
      root to a new empty folder; the old book and its files stay untouched and it still opens
      and saves progress; a new import lands in the new folder; relaunch keeps the new root.
- [ ] **Open book before switch:** open a book at saved page N, return to Home, switch roots,
      relaunch; `lastBook` still points at the same absolute path and opens at page N; its
      in-progress save/OCR completes against the old root without interference.
- [ ] **Configured root disappears:** configure a root on a removable/simulated mount, then
      remove it; app shows `Unavailable` with the remembered path, does not recreate or
      re-default; restoring the folder and clicking Retry returns to `Ready`.
- [ ] **Corrupt config:** corrupt `state.json`; app shows `ConfigError`, opening a book does not
      overwrite the file, Retry re-resolves, and Choose folder backs up the corrupt file then
      succeeds.
- [ ] **Missing/stale lastBook:** delete the last-opened book (and separately set `lastBook` to
      the old root itself); app starts on Home without error, as before.
- [ ] **Cross-platform paths:** Windows drive path and UNC target switch works, symlinked
      Documents/folder canonicalizes consistently, and non-UTF-8 path surfaces an error.
- [ ] **Upgrade from the trial build:** a `state.json` with only `lastBook` gains the persisted
      `<Documents>/Scriptorium` root on first run, the `lastBook` value is preserved (the file is
      re-serialized), the old
      app-data book still opens, and new imports land under Documents (no book moves).
- [ ] **Choose folder while `Unavailable`:** with a configured root unmounted/deleted, Choose
      folder from the error state succeeds and the app opens new books in the new root.

## Open questions

None blocking; decisions and assumptions are recorded below.

## Assumptions

- The folder picked by the user **is** the library root for new imports (book packages are its
  immediate subdirectories), not a parent of an extra `Scriptorium/` subfolder. The first-run
  default is `<Documents>/Scriptorium`.
- First-run default resolution uses Tauri's `document_dir()`; if it errors or the folder
  cannot be created, the fallback is `app_data_dir()/books`. The resolved root is persisted,
  except when that write fails (in-memory root with a visible warning; re-resolved next run).
  A configured root that later disappears is never recreated or re-defaulted.
- Existing books are not moved. Books imported before this change (including under
  `app_data_dir()/books`) stay there and keep opening by absolute path; upgrade from a state
  file without `libraryRoot` resolves and persists the default root for new imports while
  preserving `lastBook`.
- `lastBook` is never rewritten or cleared by a root switch. A missing/invalid package or a
  `lastBook` pointing at a directory without `meta.json` already falls back to Home. Under
  `ConfigError`, `read_last_book` yields `None` (existing behaviour) and automatic writes are
  suppressed.
- Switching is offered on the Home screen only, but correctness does not depend on the UI:
  the switch changes one config field and moves nothing, so open books, sessions, OCR jobs,
  text writers and `lastBook` are intentionally unaffected. An import already in flight
  finishes in the root it snapshotted at start; the next import uses the new root.
- The switch does not hold a lock against book writers and promises no quiescence; the only
  serialization is the short `StateStore` mutex for the atomic state document and root
  snapshot.
- Explicit `set_library_root` requires an existing, writable directory that is not a book
  package; the dialog picks existing folders. Only the first-run default creates its folder.
- State paths must be valid UTF-8 (same constraint as the existing `lastBook`); symlinked
  roots are stored as canonical targets; path comparisons are canonicalized, never raw string
  prefixes.
- The adjacent backlog item "Document where books (and their OCR text) are kept" is updated
  only for its now-stale hardcoded app-data path; its user-facing help work remains separate.

## Completion steps (when status = complete)

When this plan is complete, follow this workflow:

1. **Update plan status** to `complete` or `abandoned`
2. **Move this file** to `plans/archive/completed/` (or `plans/archive/superseded/` if abandoned;
   `plans/deferred/` if postponed). See [`../plans/README.md`](../plans/README.md).
3. **Log every meaningful completion once** (skip only truly trivial edits; public impact
   first — see [`../policies/changelog-conventions.md`](../policies/changelog-conventions.md)):
   - User-visible changes (incl. caller-facing security) → `CHANGELOG.md`
   - Internal/harness/CI tooling → `CHANGELOG.dev.md`
   - Operational maintenance → `MAINTENANCE.md`
4. **Remove related items from `to_do.md`** (**Next Up** and **Active plans**); it is not a
   completion-history file.
5. **Clean up `.context/` scratch files** (archive or delete)
6. **Update `orchestration-state.md`** if present (set phase to `complete`/`blocked`)
7. **Reference the completion** with links to related commits/PRs

Use [`prompts/cleanup-completed-work.md`](../prompts/cleanup-completed-work.md) for systematic cleanup.
