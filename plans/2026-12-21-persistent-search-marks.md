# Plan: Persistent search marks

Last reviewed: 2026-12-21
Date: 2026-12-21
Author: owner request in the M2b session
Status: draft
Linked issue/PR: PR #129 follow-up
Roadmap: M2 polish under [M7 — Polish & extraction](2026-08-23-product-roadmap.md#m7--polish--extraction)
Depends on: [`2026-12-19-m2b-search-text-layer.md`](2026-12-19-m2b-search-text-layer.md)

## Goal

Keep a query's hit marks on the visible pages after the results dropdown
closes, so the reader can dismiss the list (which covers the right page) and
still see where the hits are. Marks stay until the query changes or is cleared.

## Out of scope

- Changing the dropdown's size or placement (tracked separately in `to_do.md`).
- Persisting marks across page loads or app restarts; they belong to the open
  query in this session.
- Any change to matching, the index, the DTOs, or mark styling.

## Current state

`Reader.tsx` computes marks only while `search.open` is true:

```ts
const marks = useMemo(
  () => (search.open ? marksForHits(search.result, search.active) : EMPTY_MARKS),
  [search.open, search.result, search.active],
);
```

`useSearch.close()` keeps the query and the applied result, so the data for the
marks is still there after an outside click; only the `open` condition hides
them. `TextLayer` already drops marks whose page revision does not match the
loaded layer, and `marksForHits` maps the active hit plus the other hits.

## Approach

1. Add a pure helper in `useSearch.ts`:
   `marksForSearch(result, query, active): TextLayerMarks` - returns `{}` when
   the result is null, or when `result.query !== query` (the typed query has
   moved on and the shown hits are stale), otherwise `marksForHits(...)`.
2. Compute it **inside `useSearch`** and expose it on `SearchHandle` as
   `marks`, memoized on exactly `[result, query, active]`. Keeping this in the
   hook makes the gating testable through the existing hook harness, and
   `Reader.tsx` then passes `marks={search.marks}` with no gate of its own.
3. Keep the existing clearing paths: input Escape with a query clears it
   (`clear`), an error clears the result, and a new query hides the old marks
   until its response arrives.
4. No change to `TextLayer`, `SearchBar`, or the revision gating.

Consequences to check: jumping to a hit keeps its marks after the dropdown is
closed by an outside click or by the reader-level Escape (when focus is outside
the field); opening the text or notes panel keeps them; typing a new query hides
them for the debounce window; Escape in the field clears them (it clears the
query). Escape in the results list only returns focus to the field and leaves
the list open.

## Proposed file changes

- `src/features/reader/useSearch.ts` (helper, `marks` on the handle).
- `src/features/reader/useSearch.test.tsx` (helper and harness cases).
- `src/features/reader/Reader.tsx` (pass `search.marks`).
- `src/features/reader/ReaderHeader.test.tsx` (the `SearchHandle` mock gains `marks`).
- `CHANGELOG.md`, this plan, `to_do.md` on close-out.

## Phases & checklist

### Phase 1: helper and wiring
- [x] `marksForSearch` with tests: null result, query mismatch, matching result
      with the active and other hits.
- [x] `useSearch` exposes `marks`, memoized on `[result, query, active]`, with
      harness tests that pin the integration: marks appear with a result, stay
      after `close()`, are empty while a newer query is pending, and are empty
      after `clear()`.
- [x] `Reader` passes `search.marks`; no `open` gate remains for marks.

### Phase 2: verify
- [x] `pnpm lint`, `pnpm typecheck`, `pnpm test`, coverage, `pnpm build`.
- [ ] Manual on the Dulac book: marks stay after an outside click and after a
      jump; they hide while a new query loads and clear on Escape; the active
      hit is still the strongest.

## Verification

- [ ] Marks remain after the dropdown closes by an outside click or the
      reader-level Escape (focus outside the field). Escape in the list keeps the
      list open, and Escape in the field clears the query and the marks.
- [ ] Marks never describe a superseded query, and stale revisions are still
      dropped by `TextLayer`.
- [ ] The active/other distinction and the 27%/12% styling are unchanged.

## Open questions

- Should marks also survive opening another book surface (text panel, notes)?
  Proposed: yes; only a query change or clear removes them.

## Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Marks linger for a query the user replaced | low | low | The helper requires `result.query === query`; a new query hides them until its response. |
| Marks outlive a page text change | low | low | `TextLayer` already gates each mark on the page revision. |
