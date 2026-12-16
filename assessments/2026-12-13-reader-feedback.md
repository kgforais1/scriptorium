# Reader feedback — 2026-12-13

Source: `Scriptorium Page Shading Bug Report.txt`, uploaded by the project owner on 2026-12-13
after the packaged-app OCR run. This is a durable triage record, not a plan. Do not rewrite it in
place; add a new assessment or a plan for later decisions.

## Raw feedback

```text
shading on right side of the left page suddenly changes when you let go of the mouse - it should be more smooth and if you drag the page over all the way and hold the mouse button down, when you let go, any change after that should be small and fairly subtle. Also seems true if paging the other way on the left side of the right page. I do like the shading effect, but should be slightly less prominent and fade in more smoothly as the page turns

slider bar on bottom should hide when pages are not being turned, mouse/tap is not near there; a key press like spacebar could also show/hide it, and/or a small mostly transparent button to click

mouse scroll wheel should flip pages

later maybe a magnifying glass or ability to pinch and zoom and pan?

also eventually should be able to click on the page numbers and enter a page to go there

also at some point should have it not open on the last read book but to a library of books inventoried to choose from, and should have 'public' mode where it does not remember the last loaded place on a book.
eventually having that library show like a bookshelf with fake books with the names of the books in the user's library would be great

also, do we save books to some location and scan it at startup? Probably should, and allow deleting/removing. Also should be able to view/review the OCR'd text.
```

## Routing

| Feedback | Route | Status |
|---|---|---|
| Page shading jumps when the pointer is released; make it less prominent and fade in smoothly | [M1 follow-ups](../plans/2026-11-02-m1-followups.md) (bug), with M7 owning the visual polish | Added to the M1 follow-ups checklist |
| Bottom slider hides when idle; spacebar or a faint button reveals it | M7 reader interaction | [Roadmap M7](../plans/2026-08-23-product-roadmap.md#m7--polish--extraction) |
| Mouse wheel flips pages | M7 reader interaction | Roadmap M7 |
| Magnifier, pinch zoom, and pan | M7 deep zoom (existing bullet; magnifier added) | Roadmap M7 |
| Click page numbers to enter a page | M7 reader interaction | Roadmap M7 |
| Open on a library instead of the last-read book; public mode | M5 library | [Roadmap M5](../plans/2026-08-23-product-roadmap.md#m5--library--multi-book) |
| Bookshelf styled like books with spines and titles | M5 bookshelf | Roadmap M5 |
| Save books to a location, scan at startup, delete/remove | M5 (already scoped) | M5 inventory, remove, and library scan |
| View and review the recognised text | [M2c plan](../plans/archive/completed/2026-12-13-m2c-highlighting-and-correction.md); M3 for a clean text reader | M2c text panel and curator editor |

## Notes

- The app currently reopens the last book at its saved spread (manual test A6,
  `lastReadPage` in `meta.json`). The library home is the M5 bookshelf; public mode is a new M5
  behavior that never writes or restores the saved place.
- The current release stores OCR text but does not display it. M2c adds the text panel and
  correction editor; M2b adds search and the hidden selectable layer; M3 adds rendered text mode.
- The page-turn shading is the lit page effect in the M1 engine, not the low-confidence OCR
  highlighting in M2c. They are separate features, and the M2c control must be labeled so the two
  are not confused.
- No code changed in this record. The M2c plan is a draft; the other items are roadmap or backlog
  pointers until their plans are written.
