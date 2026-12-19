# Plan: Dockable reader panes (text and notes)

Last reviewed: 2026-12-18
Date: 2026-12-18
Author: agent (owner request 2026-12-18)
Status: draft
Linked issue/PR: n/a (owner request; tracked here)

## Goal

Let a reader dock the text pane at the bottom, left, or right of the reader, with the book
canvas resized to fit the remaining space instead of being covered. The notes pane should
behave the same way, and the text and notes panes must be usable at the same time. This makes
the review/notes surfaces first-class parts of the reader layout rather than overlapping
overlays.

## Out of scope

- **Splitters / draggable pane sizing** — deferred; fixed per-dock widths first, splitters
  later as a follow-up.
- **Notes content and editing** — notes are an empty shell until M6; this plan changes only
  where and how the pane is docked.
- **Zoom, page-turn interaction polish** — tracked separately under M7.
- **Reading text mode / reflow** — M3.

## Current state

- The notes pane is a fixed right-side overlay: `.reader__panel` is `position: fixed; right:
  14px; width: min(384px, calc(100vw - 28px));` (`src/features/reader/reader.css:206-228`).
- The text pane inherits that shell and overrides width to `min(460px, calc(100vw - 28px))`
  via `.reader__panel--text` (`reader.css:354-356`).
- Both are mounted inside `Reader.tsx` as siblings of the canvas/header/bar; `useReaderPanels`
  makes them mutually exclusive (opening one closes the other) and persists only text settings
  (`src/features/reader/useReaderPanels.ts`, `src/lib/settings.ts`).
- The canvas fills the reader; engine resize handling already responds to container size
  changes, so a pane taking layout space should resize the book view naturally.

## Approach

Make the reader body a layout container with optional docked regions instead of fixed
overlays. Each pane has a dock choice (`bottom`, `left`, `right`), defaulting to the current
side (right). When open, a docked pane takes its edge slot and the canvas fills the remaining
area; when both panes are open they stack or share their dock side according to their chosen
docks. Panel visibility and docks are per-package UI state alongside the existing text
settings. Pane chrome gets a dock control and keeps close/escape behavior; accessibility
(labeling, focus return, `data-open` semantics) is preserved. Splitters stay out of v1.

### Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep fixed overlays and add CSS-only transforms | The canvas would still be covered and could not resize to the remaining space |
| Floating/draggable windows | More interaction and window management than requested; docking covers the use case |
| Splitters and user-resizable sizes now | Deferred as requested; fixed dock widths first keeps layout and state simpler |

## Proposed file changes

```
src/features/reader/useReaderPanels.ts       — dock state for text/notes, both open, close/Escape rules, persistence hookup
src/lib/settings.ts                          — persist per-package pane layout (open flags, docks) with safe sanitation
src/features/reader/Reader.tsx               — reader layout wrapper; mount panes into dock slots
src/features/reader/ReaderBar.tsx            — pane menu controls (show/hide, dock side) as needed
src/features/reader/TextPanel.tsx            — consume shared dock shell instead of fixed overlay assumptions
src/features/reader/NotesPanel.tsx           — same shell; keep empty-state copy until M6
src/features/reader/reader.css               — layout container and dock positions (left/right/bottom) with canvas resizing
src/features/reader/*.test.tsx               — panel state, layout, accessibility, simultaneous panes
docs/user/getting-started.md                 — how panes dock and stay open together
CHANGELOG.md                                 — user-visible entry on completion
to_do.md                                     — remove plan from Next Up/Active on completion
```

## Phases & checklist

### Phase 1: Pane layout model and persistence

- [ ] Add `PaneDock = "bottom" | "left" | "right"` and per-pane dock settings with defaults
      (`right`) to the package settings, sanitized like the existing text settings.
- [ ] Update `useReaderPanels` so the text and notes panes can both be open; opening one no
      longer closes the other; Escape still closes the panes in a defined order.
- [ ] Add unit tests for defaults, sanititation, both-open combinations, and persistence per
      package while different books keep separate layouts.

### Phase 2: Docked layout and reader resize

- [ ] Replace the fixed overlay positioning with a reader layout container that gives each
      open pane a dock slot (`left`, `right`, or `bottom`) and lets the canvas fill the
      remaining space.
- [ ] Keep both panes open simultaneously: define stacking/ordering when both share a dock
      side, and verify the canvas resizes without overlaying either pane.
- [ ] Remove the fixed `.reader__panel` right offset/width assumptions; keep the notes and
      text widths distinct and responsive to narrow windows.
- [ ] Add component tests for left/right/bottom docks, both panes open, and close/escape
      state; verify reduced-motion and existing reader controls are unaffected.

### Phase 3: Pane controls, accessibility, and docs

- [ ] Add per-pane dock controls (choose bottom/left/right) and make the change visible
      without restarting; preserve focus handling, labels, and the inert-closed behavior.
- [ ] Update `docs/user/getting-started.md` and `CHANGELOG.md`; record the deferred splitter
      item in a durable place before archiving.
- [ ] Walk the manual check on a dev build: dock each pane at each side, both open at once,
      resize the window narrow, keyboard/focus/Escape, and reduced motion.

## Verification

- [ ] `pnpm lint`, `pnpm typecheck`, `pnpm test`, `pnpm test:coverage` green; new/updated tests
      cover state persistence, dock layouts, both-open behavior, and accessibility.
- [ ] `pnpm skin:check` and `pnpm skin:lint` clean after `reader.css` changes.
- [ ] Manual layout check on a dev build at desktop and narrow window sizes; no regression
      to page turns, text editing, or reader chrome.
- [ ] Same-PR close-out: update changelog and docs, move this plan to
      `plans/archive/completed/`, update `to_do.md` and `plans/README.md`, record the deferred
      splitter item.

## Open questions

- [ ] Default widths for left/right/bottom panes when both are open (reuse current 384/460
      widths or share remaining space)? Decide during Phase 1 with a narrow-window check.
- [ ] Should the dock choice be per book (package keyed) or app-wide? Current plan assumes
      per package, like text settings.

## Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Canvas does not resize or crops after layout change | med | med | Verify engine resize path first; test both panes and narrow widths |
| Both panes on the same dock crowd the reading area | low | med | Define stacking/ordering and minimum widths; check narrow-window fallback |
| Accessibility regressions (focus, labels, inert) | low | med | Preserve existing panel semantics; add keyboard/focus tests |
| Settings migration breaks existing text settings | low | low | Add defaults during sanitization; keep old keys/values valid |

## Completion steps (when status = complete)

1. Set `Status: complete`; move to `plans/archive/completed/` and repoint inbound links.
2. Remove the plan from `to_do.md` Next Up / Active plans; update `plans/README.md`.
3. Log the user-visible change in `CHANGELOG.md` and tick the manual checks.
4. Record the deferred splitter follow-up in a durable backlog/plan location.
5. Clean `.context/` scratch files; reference the completing PR in the archived header.
