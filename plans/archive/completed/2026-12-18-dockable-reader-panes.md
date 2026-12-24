# Plan: Dockable reader panes (text and notes)

Last reviewed: 2026-12-24
Date: 2026-12-18
Author: agent (owner request 2026-12-18)
Status: complete
Linked issue/PR: pending PR (branch feat/dockable-reader-panes)
Completed: 2026-12-24

## Goal

Let a reader dock the text pane at the bottom, left, or right of the reader, with the book
canvas resized to fit the remaining space instead of being covered. The notes pane should
behave the same way, and the text and notes panes must be usable at the same time. This makes
the review/notes surfaces first-class parts of the reader layout rather than overlapping
overlays.

## Out of scope

- **Splitters / draggable pane sizing** — deferred; fixed per-dock widths/heights first,
  splitters later as a follow-up.
- **Notes content and editing** — notes are an empty shell until M6; this plan changes only
  where and how the pane is docked.
- **Zoom, page-turn interaction polish** — tracked separately under M7.
- **Reading text mode / reflow** — M3.
- **Search-results panel redesign** — the search dropdown remains a header overlay (separately
  tracked in the backlog); this plan only requires no regression.

## Current state

- The notes pane is a fixed right-side overlay: `.reader__panel` is `position: fixed; top: 14px;
  right: 14px; bottom: 14px; width: min(384px, calc(100vw - 28px)); z-index: 6;` with a
  `translateX` off-screen close animation (`src/features/reader/reader.css`, `.reader__panel`).
- The text pane inherits that shell and overrides width to `min(460px, calc(100vw - 28px))` via
  `.reader__panel--text` (`reader.css`, `.reader__panel--text`).
- Both are mounted inside `Reader.tsx` as direct children of `.reader` alongside the canvas,
  `TextLayer`, header, and bar (`src/features/reader/Reader.tsx`). `useReaderPanels` makes them
  mutually exclusive (opening one closes the other), persists only text settings, and defines
  Escape order as search -> notes -> text (`src/features/reader/useReaderPanels.ts`).
- `TextSettings` (per package, key `scriptorium.text:${root}:${bookId}`) stores `open`,
  `selectText`, `highlight`, `threshold`, and `view` (`src/lib/settings.ts`); notes have no
  persisted open/dock state.
- `.reader` is `position: fixed; inset: 0; overflow: hidden` (`reader.css`). The canvas is
  absolute `inset: 0`; the header is fixed top/full-width (`z-index: 5`); the bar is fixed
  bottom/centered (`z-index: 5`); the search dropdown is absolute in the header (`z-index: 7`).
- `TextLayer` positions transparent selectable text over canvas coordinates using the published
  geometry frame (`src/features/reader/TextLayer.tsx`, `useGeometryFrame.ts`); it assumes the
  layer origin matches the canvas origin.
- Notes close returns focus to `[aria-controls="reader-notes"]` (`NotesPanel.tsx`); Text close
  returns focus to `button[aria-haspopup="menu"]` (`TextPanel.tsx` `usePanelFocus`), which is a
  broad selector and must become specific if more menus exist.
- `TextPanel.tsx` is at a 700-line policy allow (`// policy:file-size allow=700`); dock controls
  must not grow it past that cap without extraction.

## Decisions (resolve before/with implementation)

- **Dock scope: per package.** Dock/open layout is stored per package (keyed by canonical root +
  book id), like existing text settings. Rationale: reading layout is context-specific and
  matches the existing per-package settings model. This is not app-wide.
- **Defaults:** notes = `right`, closed; text = `right`, closed. Existing saved
  `TextSettings.open === true` migrates to text pane open on first load (see Persistence).
  **Behavior change (intentional):** notes open/closed state becomes persisted per package (today
  notes always start closed).
- **Both-open layout rule (deterministic):**
  - Each pane has its own dock (`left | right | bottom`) and open flag; panes are independent.
  - A side dock (`left`/`right`) is a column beside the reading stage. A bottom dock is a row
    below the reading stage and above the bottom bar.
  - If two panes share the same side dock, they stack vertically inside that dock slot in a fixed
    order: **Text above Notes**. This makes the default (both right) a defined same-side stack.
  - If panes use different docks (e.g. left + bottom, right + left, right + bottom), each occupies
    its own edge; the stage fills the remaining rectangle. **Corner ownership for mixed in-flow
    docks:** side docks (left/right) own the full-height side columns (from the top inset to the
    bottom reserve); the bottom slot (in-flow **and** overlay) always spans only the stage column
    between in-flow side docks (CSS grid `"left stage right" / "left bottom right"`). A side dock
    never sits beside less than the stage, and a bottom dock never runs under a side dock. Side
    overlays stop above any bottom dock (in-flow or overlay): their bottom inset is
    `--reader-bar-reserve` + the bottom dock height (when a bottom dock is shown), so they never
    cover it.
  - Two panes may not both claim the same non-stackable space; the only supported "same dock" case
    is vertical stacking within that edge slot. (No two-bottom special case beyond the same
    vertical stack rule.)
  - **Side dock width and single-dock trigger:** per-pane max widths stay `notes` 384px, `text`
    460px. For a side dock, `sideAvailable = 100vw - 28px - 320px` (`28px` = left+right 14px side
    gutters; `320px` = stage minimum). The slot is in-flow only when `sideAvailable >= 240px`, with
    `slotWidth = min(slotMaxWidth, sideAvailable)` where `slotMaxWidth` is the pane's max width, or
    the wider open pane's max width when two panes share that slot. When `sideAvailable < 240px`
    (e.g. viewport under 588px), that side dock **overlays** instead of crushing the stage; overlay
    width is `min(slotMaxWidth, calc(100vw - 28px))`. There is no in-flow `240px` floor — 240px is
    only the usability threshold for staying in-flow. When **both left and right side docks are
    open**, compute each slot width with the single-dock rule, then check
    `available = 100vw - leftSlotWidth - rightSlotWidth - 28px`; if `available < 320px` (or either
    slot would be below 240px), overlay both side docks (and if height also fails, overlay every
    open pane) rather than crushing the stage.
  - **Same-side stack sizing:** stacked panes share the slot width (the wider open pane's width)
    and split the slot height 50/50; each pane scrolls internally.
  - **Bottom dock height:** one bottom slot, total height capped at `min(40vh, 320px)`. When two
    panes share the bottom slot they split that capped height 50/50 (Text above Notes). The stage
    must also keep a minimum height of `min(240px, 30vh)`; if the capped bottom dock would violate
    that minimum, the bottom dock renders as an overlay (height-capped) instead of in-flow.
  - **Narrow-window fallback:** when the stage would shrink below its minimum (width < 320px, or
    height < `min(240px, 30vh)` for an in-flow bottom dock), affected docks render as overlays
    rather than crushing the canvas. Overlay panes use the same edge slots and reserved safe-area
    insets as in-flow docks (top inset 64px for header; bottom inset 120px minimum via
    `--reader-bar-reserve` for wrapped bar + note rows; side gutter 14px) — they never cover the
    header/bar. Side overlays stop above any bottom dock (in-flow or overlay): bottom inset =
    `--reader-bar-reserve` + bottom dock height, and they do not cover an in-flow dock on another
    edge. If left and right both
    overlay, cap widths so `leftWidth + rightWidth + 28px <= 100vw` (preserving the 320px stage
    minimum when possible; otherwise keep both overlays but clamp to the available width). Overlay
    fallback preserves the same Text-above-Notes stacking/order for panes sharing a side. If both
    width and height minimums fail, overlay every open pane using these same composition rules.
    Bottom dock only falls back when the height minimum cannot be met.
- **Escape order (both open):** keep deterministic order `search -> notes -> text`, closing the
  first open surface in that order. This preserves current behavior and extends it to both-open.
  **Escape-close of the text panel must use the same close handler as its Close button** (`close()`
  in `TextPanel.tsx`, which calls `cancelEdit()` then the raw layout close), so an in-progress edit
  draft is discarded. Wiring (pick one, implement it): `TextPanel` exposes `close()` through a ref
  passed from `Reader`; `Reader` passes a `requestCloseText` callback into `useReaderPanels`, and
  `closeText`/`closePanels` call it (falling back to the layout close only if TextPanel is not
  mounted). `TextPanel`'s imperative handle (`useImperativeHandle`) or a mutable
  `closeRef: MutableRefObject<(() => void) | null>` prop assigned to `close` both work; do not add
  a second window-level Escape listener that would double-fire with `useEscape`.
  **Avoid the recursive prop trap:** `TextPanel`'s `onClose` prop must be the **raw layout close**
  (`layout.text.open = false` only, e.g. a new `setTextOpen(false)` / `hideText` from
  `useReaderPanels`), NOT `closeText`. `close()` = `cancelEdit()` + that raw close;
  `requestCloseText` invokes `TextPanel.close()`; `closeText`/`closePanels` invoke
  `requestCloseText`. If `onClose` were still wired to `closeText` (the current `Reader.tsx` line
  `onClose={closeText}`), then `close()` → `onClose()` → `closeText()` → `requestCloseText()` →
  `close()` would recurse synchronously. Update `Reader.tsx`'s `TextPanel` `onClose` prop
  accordingly; add a test that clicking Close text and pressing Escape each call `cancelEdit`
  once and close once (no recursion).
- **Focus:** opening a pane moves focus into that pane (existing behavior). Closing a pane returns
  focus to its own trigger when focus was inside it (existing behavior): notes -> a stable id
  `id="reader-notes-trigger"` on the bar Notes toggle (keep `aria-controls="reader-notes"`), text ->
  the Text-menu trigger with a stable id `id="reader-text-trigger"` on the header Text button
  (`ReaderHeader.tsx`) (not a broad `button[aria-haspopup="menu"]` or `[aria-controls=...]`
  query). Opening a second pane may move focus to the newly opened pane (same as opening any
  pane); the first pane remains open.
- **Dock controls location and pattern:** add a **three-button** dock control (`Dock left` /
  `Dock bottom` / `Dock right`, current dock `aria-pressed="true"`) in each panel header, so the
  control travels with the pane and is available when that pane is open. Implement it as a small
  shared component (e.g. `PaneDockControl.tsx`) to avoid growing `TextPanel.tsx` past its 700-line
  allow. The existing Text menu "Show text" and bar "Notes" toggle remain the open/close triggers.
  (Do not overload ReaderBar with dock placement for text.) Plain buttons consume no Escape, so no
  new menu Escape scoping is needed.
- **Closed-pane rendering and transitions:** keep panes mounted with `data-open` (`"true"`/`"false"`)
  and `inert` when closed (existing semantics; e2e asserts `data-open=true` on
  `.reader__panel--text`). Distinguish the two rendering modes with a mode marker **on the pane
  element itself** (same element as `data-open`; if it is ever placed on the dock slot instead, use
  a descendant selector): `data-mode="in-flow"` vs `data-mode="overlay"`. In-flow (docked) mode: a
  closed pane takes no layout space via CSS `[data-mode="in-flow"][data-open="false"] { display:
  none; }`, no slide animation (layout closes/opens instantly; the pane stays mounted so non-edit
  state such as selection, scroll, and repair-confirm survives). Overlay fallback uses
  `[data-mode="overlay"][data-open="false"]` with per-edge transforms (`left: translateX(-100%)`,
  `right: translateX(100%)`, `bottom: translateY(100%)`), respecting reduced motion. Keep the
  `reader__panel` / `reader__panel--text` class names for e2e/test selectors. (Draft state is
  cancelled on every close path per the Escape/close rule above.)

## Approach

Make the reader a layout container with optional docked regions instead of fixed overlays. The
layout has a fixed header overlay, a body layout region, and a fixed bottom-bar overlay (the
header/bar keep their glass styling, but note the visual change: because the body/stage are inset,
the canvas no longer extends beneath the header/bar; the glass sits over the body background
instead of over the page — this is a deliberate consequence of keeping chrome clear of docked
content). The body region contains optional left dock, a center reading stage, and optional right
dock; an optional bottom dock sits below the stage inside the body. The canvas, `TextLayer`, and
`ReaderStatus` fill the stage (`position: absolute; inset: 0` inside a positioned stage) so canvas
coordinates remain local to the canvas/stage and `ResizeObserver`/geometry publishing reacts to
real stage-size changes. `Reader.tsx`'s `data-notes`/`data-text` attributes stay on the `.reader`
root (no current CSS/test consumers; keep as state attributes).

To keep fixed header/bar from covering docked content, the body/stage and dock slots are inset by
reserved safe areas: top inset `64px` (header min-height); bottom inset is a CSS variable
`--reader-bar-reserve` (minimum `120px`), computed as `max(120px, measuredBarHeight + 18px bottom
offset + 8px gap)` so it includes the bar's fixed bottom offset, not just its measured height.
Because the bar can show both a save note and a page note and can wrap (`ReaderBar.tsx`/`reader.css`),
the implementation should update `--reader-bar-reserve` from the bar's measured height
(ResizeObserver or equivalent) so docks never sit under it. Side gutters are `14px` (matching
current panel edge spacing). A bottom in-flow dock sits above that reserved bar area, not under it.
Docks and the stage share these insets so content never hides behind the fixed chrome.

Docked panes take layout space in their slots; overlay fallback is used only for the narrow-window
cases defined above (stage width or height minimum would be violated). Overlay panes use the same
edge slots and safe-area insets (not the old full-viewport `top:14px; bottom:14px`), never cover the
header/bar, and never cover an in-flow dock on another edge; side overlays also stop above any
bottom dock (in-flow or overlay). The search-results dropdown remains a header overlay (z-index 7) and may overlap an
in-flow right dock while open — an accepted overlap (search placement is separately in the
backlog), not a regression of this plan. Opening panels no longer covers the header's right-end
controls (today `.reader__panel` at z-index 6, top 14px sits over the z-index-5 header) — an
intentional behavior change to note in the changelog. Panel visibility and docks are per-package UI
state in a new layout settings object, migrated from legacy `TextSettings.open` for text. Escape
and focus semantics are preserved with the explicit rules above.

### Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep fixed overlays and add CSS-only transforms | The canvas would still be covered and could not resize to the remaining space |
| Floating/draggable windows | More interaction and window management than requested; docking covers the use case |
| Splitters and user-resizable sizes now | Deferred as requested; fixed dock widths/heights first keeps layout and state simpler |
| App-wide dock preference | Rejected for now: per-package matches existing settings and avoids surprising cross-book layout changes; can be revisited later |

## Proposed file changes

```
src/features/reader/useReaderPanels.ts       — dock/open state for text+notes, both-open, Escape order, layout persistence hookup, requestCloseText callback
src/features/reader/useReaderPanels.test.tsx — both-open, Escape order, migration/defaults, requestCloseText invocation on Escape
src/lib/settings.ts                          — per-package pane layout type/key/load/save/sanitize + migrate legacy TextSettings.open; export canonicalRoot/keyFor(prefix) helper
src/lib/settings.test.ts                     — layout defaults, sanitization, migration, per-package isolation, old-key compat
src/features/reader/Reader.tsx               — reader body/stage layout wrapper; mount panes into dock slots; pass dock props; wire TextPanel closeRef into requestCloseText; pass raw layout close as TextPanel onClose (not closeText)
src/features/reader/ReaderHeader.tsx         — give Text trigger stable id `reader-text-trigger` (no dock UI here)
src/features/reader/ReaderBar.tsx            — keep Notes toggle; give it stable id `reader-notes-trigger`; ensure aria-controls/pressed correct
src/features/reader/NotesPanel.tsx           — accept dock prop + dock control; render in dock slot; focus return to `#reader-notes-trigger`
src/features/reader/TextPanel.tsx            — accept dock prop + dock control; expose close() handle ref (cancelEdit + onClose); focus return to `#reader-text-trigger`
src/features/reader/PaneDockControl.tsx      — shared three-button dock control (Dock left/bottom/right) used by both panels
src/features/reader/TextLayer.tsx            — remain mounted in the stage; confirm origin/size assumptions still hold (no behavior change expected)
src/features/reader/reader.css               — grid body layout (left/stage/right, left/bottom/right), dock slots, stage, closed-pane display:none, overlay per-edge transforms, inset variables, z-index
src/features/reader/Reader.test.tsx          — (or focused panel-layout tests) both panes open, dock positions, Escape, narrow/overlay, closed-pane data-mode/data-open, raw-onClose no-recursion, no search/chrome regression
src/features/reader/TextPanel.test.tsx       — update focus-return test to `#reader-text-trigger` (currently selects `button[aria-haspopup="menu"]`)
src/features/reader/TextPanelDraft.test.tsx  — Escape-during-edit test: Escape calls cancelEdit and discards the draft (same as Close button)
src/features/reader/ReaderHeader.test.tsx    — assert `reader-text-trigger` id / menu behavior unchanged
e2e/specs/reader.e2e.ts                      — panel visibility/selectors (`data-open`, `.reader__panel--text`, `waitForDisplayed`) still hold
docs/user/getting-started.md                 — how panes dock and stay open together
CHANGELOG.md                                 — user-visible entry on completion
to_do.md                                     — remove plan from Next Up/Active on completion
```

Notes:
- `TextPanel.tsx` is at the 700-line allow. If dock controls push it over, extract a small shared
  pane-shell/header component (or the `PaneDockControl` component) rather than raising the cap.
- `reader.css` is not gated by the file-size hook, but keep it organized and avoid dead rules.
- `settings.ts`'s `canonicalRoot` and `keyFor` are currently module-private; export a shared helper
  (e.g. `layoutKey(root, bookId)` using the same `canonicalRoot` + `encodeURIComponent`) rather than
  duplicating the encoding.

## Persistence / settings model

Add a per-package layout setting (new key), using the same key encoding as text settings:
`scriptorium.layout:${encodeURIComponent(canonicalRoot(root))}:${encodeURIComponent(bookId)}`.
`canonicalRoot`/`keyFor` are module-private today, so export a shared helper (e.g. generalize
`keyFor(prefix, root, bookId)` or export `canonicalRoot`) and test Windows vs POSIX roots the same
way `settings.test.ts` already does.

```ts
type PaneDock = "bottom" | "left" | "right";
interface PaneLayout { open: boolean; dock: PaneDock; }
interface ReaderLayoutSettings { notes: PaneLayout; text: PaneLayout; }
```

Defaults: both `{ open: false, dock: "right" }`.

Migration/compat (single rule):
- **Layout is the sole source of truth** for pane open/dock state after migration.
- Load layout from the new key; sanitize unknown/partial values to defaults.
- If the layout key is missing, construct defaults, migrate legacy `TextSettings.open === true` to
  `layout.text.open = true` (one-way compat read), then **persist the migrated layout immediately**
  so later writes do not re-trigger migration or reopen the pane.
- Keep `TextSettings` fields (`selectText`, `highlight`, `threshold`, `view`) and their existing
  key/behavior unchanged. `TextSettings.open` remains a legacy field for migration only: do not
  read it when a layout value exists, and do not write it after layout exists (stop syncing it).
  Concretely: once layout exists, `saveTextSettings` must not persist `open` (omit the field, even
  if a legacy stored value exists); the stored text payload then contains only
  `selectText/highlight/threshold/view`. Add a test for this.
- Notes open state was not previously persisted; persisting `notes.open` in layout is intentional.
- Storage errors are ignored (same as existing settings).

## Phases & checklist

### Phase 1: Pane layout model and persistence

- [x] Add `PaneDock` / `PaneLayout` / `ReaderLayoutSettings` types, defaults, key helper
      (`canonicalRoot` + `encodeURIComponent`, same as text settings), sanitize, load/save
      functions, and migration from legacy `TextSettings.open`.
- [x] Update `useReaderPanels` so text and notes panes can both be open, each has a dock, opening
      one does not close the other, and Escape closes in order `search -> notes -> text`.
- [x] Keep `updateTextSettings` for text view/highlight/threshold/selectText; move pane open state
      to layout settings (layout is sole source of truth; legacy `TextSettings.open` only read when
      layout key is missing, migrated layout saved immediately, no further `open` writes).
- [x] Add unit tests for defaults, sanitization, legacy migration (including "save migrated layout
      on first load"), per-package isolation (different books keep separate layouts, Windows/POSIX
      key encoding), both-open combinations, Escape order, and "text-setting save does not write or
      overwrite legacy `open` after layout exists".

### Phase 2: Docked layout and reader resize

- [x] Introduce a reader body/stage layout container. The stage holds the canvas, `TextLayer`, and
      `ReaderStatus` and is the only region the engine sizes against; side/bottom docks take layout
      space.
- [x] Keep header/bar as fixed overlays for visual continuity; inset the body/stage/docks by
      reserved safe areas (top 64px; bottom `--reader-bar-reserve` = `max(120px, measuredBarHeight +
      18px bottom offset + 8px gap)`, updated from measured bar height to cover wrapped/multiple
      notes). A bottom in-flow dock sits above the reserved bar area. Note the canvas no longer
      extends beneath the header/bar (intentional visual change).
- [x] Implement dock slots for `left`, `right`, `bottom`; same-side stacks vertically (Text above
      Notes) sharing slot width (widest open pane) and splitting height 50/50. Different-edge
      combinations place panes on their own edges.
- [x] Apply size/fallback rules: single side dock in-flow only when `sideAvailable =
      100vw - 28px - 320px >= 240px` (no 240px floor in the formula; slot width =
      `min(slotMaxWidth, sideAvailable)`), else that side dock overlays (width
      `min(slotMaxWidth, calc(100vw - 28px))`). If left+right are both open and
      `viewport - leftSlotWidth - rightSlotWidth - 28px < 320px` (or either slot < 240px), overlay
      both side docks. Bottom slot height capped `min(40vh, 320px)` (split 50/50 when shared); if
      stage height would drop below `min(240px, 30vh)`, overlay the bottom dock (height-capped).
      Overlay panes use the same safe-area insets (64px top, 120px/`--reader-bar-reserve` bottom,
      14px sides), never cover the header/bar or an in-flow dock on another edge, and preserve
      Text-above-Notes stacking/order. If width and height minimums both fail, overlay every open
      pane.
- [x] Specify corner ownership: side docks own full-height side columns; bottom dock spans the
      stage column only (grid `"left stage right" / "left bottom right"`).
- [x] Implement closed-pane rendering: keep panes mounted with `data-open`/`inert` and a
      `data-mode="in-flow|overlay"` marker on the pane element (same element as `data-open`);
      in-flow closed = `display: none` (no slide); overlay closed = per-edge slide transforms;
      preserve class names and `data-open` for e2e.
- [x] Preserve canvas/text-layer coordinate alignment (TextLayer/ReaderStatus mounted inside the
      stage; stage is positioned). Confirm `useGeometryFrame`/ResizeObserver sees stage resizes.
- [x] Add component/layout tests for left/right/bottom docks, both panes open, same-side stack,
      left+right both open, two-bottom stack, mixed docks, close/escape state, and narrow/overlay
      fallback behavior (including overlay stacking order).

### Phase 3: Pane controls, accessibility, and docs

- [x] Add the shared `PaneDockControl` (three buttons: Dock left / Dock bottom / Dock right, active
      button `aria-pressed="true"`) to each panel header; changing dock updates layout without
      restart. Keep controls keyboard-operable and labeled.
- [x] Preserve focus handling: give the header Text trigger stable `id="reader-text-trigger"` and
      make TextPanel focus return target `#reader-text-trigger` (replace broad
      `button[aria-haspopup="menu"]` query); give the bar Notes toggle stable
      `id="reader-notes-trigger"` and make NotesPanel return to `#reader-notes-trigger` (keep
      `aria-controls`); Escape closes one surface at a time.
- [x] Preserve text-edit close semantics: Escape-close of the text panel must use the same close
      path as the Close button (`TextPanel.close()` = `cancelEdit()` then `onClose()`). Wire it via
      the TextPanel close-ref / `requestCloseText` callback described in Decisions (Reader passes
      the callback into `useReaderPanels`; `closeText`/`closePanels` invoke it), not a raw
      open-state toggle that leaves an edit draft behind. Add test in `TextPanelDraft.test.tsx`.
- [x] Update `TextPanel.test.tsx` focus-return test and `ReaderHeader.test.tsx` for the new trigger
      ids; update `e2e/specs/reader.e2e.ts` if panel selectors/visibility mechanics changed.
- [x] Update `docs/user/getting-started.md` and `CHANGELOG.md`; record the deferred splitter item
      in a durable backlog/plan location before archiving. Note the intentional behavior changes:
      notes open state is now persisted per package; open panels no longer cover the header
      controls; canvas no longer extends under the header/bar.
- [ ] Manual check on a dev build: dock each pane at each side, both open at once, same-side stack,
      left+right, two-bottom, mixed docks, narrow window, keyboard/focus/Escape (including while
      editing text), search dropdown, text selection/editing, page turns, and reduced motion.

## Verification

- [x] `pnpm lint`, `pnpm typecheck`, `pnpm test`, `pnpm test:coverage` green; new/updated tests
      cover layout defaults/migration (save-on-first-load), per-package persistence/key encoding,
      legacy-`open` not rewritten by text-setting saves, both-open behavior, Escape order,
      Escape-during-text-edit cancel path, dock rendering (left/right/bottom, same-side stack,
      left+right, two-bottom, mixed-dock corner ownership), narrow/overlay fallback (safe-area
      insets, no cover of in-flow dock on other edge, all-overlay composition including side+bottom
      and left+right overlay width caps), closed-pane rendering/`data-open`, and focus return
      (`#reader-text-trigger`, `#reader-notes-trigger`).
- [x] `pnpm skin:check` and `pnpm skin:lint` clean after `reader.css` changes.
- [ ] `pnpm e2e` (or the reader e2e spec) green; `TextPanel.test.tsx`, `TextPanelDraft.test.tsx`,
      and `ReaderHeader.test.tsx` updated/passing.
- [ ] Manual layout check on a dev build at desktop and narrow window sizes; confirm canvas resizes
      (page image reflows) when a dock opens/closes (engine relayout + texture refresh is the
      accepted cost, same as window resize); no regression to page turns, text selection, text
      editing, search, or reader chrome.
- [x] Same-PR close-out: update changelog and docs, move this plan to
      `plans/archive/completed/`, update `to_do.md` and `plans/README.md`, record the deferred
      splitter item.

## Resolved questions (formerly open)

- **Dock scope:** per package (canonical root + book id), not app-wide.
- **Default widths/heights:** reuse current panel max widths (notes 384, text 460) capped by a
  stage-minimum rule; bottom dock height capped at `min(40vh, 320px)`. Splitters remain deferred.
- **Same-side order:** Text above Notes (deterministic).

## Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Canvas/text-layer misalignment after layout change | med | med | Keep canvas+TextLayer inside the same positioned stage; confirm ResizeObserver/geometry publish on stage resize; add layout test |
| Bottom/side docks collide with fixed header or bar | high | med | Make body layout explicit (grid/flex rows/cols) and define header/bar offsets; test both-open + bottom dock |
| Both panes on one side crowd the reading area | med | med | Deterministic stacking, width/height caps, stage minimum, narrow-window overlay fallback |
| Accessibility regressions (focus, labels, inert, menu return) | med | med | Preserve existing panel semantics; use specific trigger selectors; add keyboard/focus tests |
| Settings migration breaks existing text settings | med | med | Sanitize defaults, migrate legacy `TextSettings.open`, keep text-setting keys/values valid, add migration tests |
| `TextPanel.tsx` exceeds 700-line allow | med | low | Extract dock-control/shared shell component instead of raising cap (shared `PaneDockControl.tsx`) |
| Dock toggle triggers engine relayout/texture refresh | med | low | Accepted cost: canvas resize already goes through the debounced engine layout path (same as window resize); verify in manual checks |

## Carried forward verification

- Manual dev-build walk (dock each pane at each edge, both open, mixed docks, narrow/overlay fallback, keyboard/focus/Escape including editing, reduced motion) and an `e2e`-labeled Linux E2E run remain for PR verification/owner review.
- Splitters / draggable pane sizing stay deferred; tracked in `to_do.md`.

## Completion steps (when status = complete)

1. Set `Status: complete`; move to `plans/archive/completed/` and repoint inbound links.
2. Remove the plan from `to_do.md` Next Up / Active plans; update `plans/README.md`.
3. Log the user-visible change in `CHANGELOG.md` and tick the manual checks.
4. Record the deferred splitter follow-up in a durable backlog/plan location.
5. Clean `.context/` scratch files; reference the completing PR in the archived header.
