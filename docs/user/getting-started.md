# Getting started with Scriptorium

Last reviewed: 2026-12-26

Scriptorium turns a folder of scanned pages into a virtual book. You open the book on a
wooden desk and turn its pages like a real one. This guide is for curators who make books and
for readers who open them.

## Install

Download the packages from the
[latest release](https://github.com/kgforais1/scriptorium/releases/latest). They are unsigned,
the same posture as the earlier Apple silicon DMG.

Version 0.3.0 and later publish the Apple silicon DMG, the Windows NSIS installer,
and the Linux x86-64 `.deb` and AppImage. If the latest release is still
[v0.2.0](https://github.com/kgforais1/scriptorium/releases/tag/v0.2.0), only the
Apple silicon DMG is published. Until 0.3.0 is published, build from source on
Windows or Linux x86-64.

On a Mac with Apple silicon and macOS 13.3 or later, download the `.dmg` file. Open it and drag
Scriptorium to your Applications folder. The app is not notarized yet, so macOS blocks the first
launch:

1. Open Scriptorium. macOS says it cannot check the app, and you close the message.
2. Open **System Settings → Privacy & Security**, scroll down, and click **Open Anyway**.
3. Confirm. Scriptorium opens, and later launches work normally.

On macOS 14 and earlier you can instead right-click the app and choose **Open**.

On Windows, download the NSIS `-setup.exe` from a 0.3.0 or later release and run it.
SmartScreen may warn because the installer is unsigned. If the latest release is still
[v0.2.0](https://github.com/kgforais1/scriptorium/releases/tag/v0.2.0), build from source.

On Linux x86-64, download the `.deb` or the AppImage from a 0.3.0 or later release.
Install the `.deb` with your package manager, or mark the AppImage executable and run it.
If the latest release is still v0.2.0, build from source.

Intel Macs and Linux ARM64 are not supported yet. The OCR sidecar has no build
for those hosts, and `pnpm tesseract:fetch` stops on them.

To build from source on a supported host, follow [Developing Scriptorium](../development.md).
On a Mac, a release build also needs one extra setting with current Xcode versions; see
[Release build on macOS](../development.md#release-build-on-macos).

To try the app without a full build, run `pnpm tauri dev` instead.

## Make a book from a folder of scans

1. Put your scans in one folder.
2. Start Scriptorium and click **Open…**.
3. Choose the folder.

Scriptorium reads these file types:

- JPEG, PNG, and WebP files.
- BMP and GIF files. A GIF uses its first frame.
- TIFF files. Each page of a multi-page TIFF becomes one page of the book.
- JPEG 2000 files (`.jp2`, `.j2k`, and `.jpf`).
- PDF files, starting with 0.3.0. Each page of a PDF becomes
  one page of the book, drawn as an image. Scriptorium keeps the PDF itself too, and saves any
  text the PDF holds. A PDF that needs a password to open is refused. Pages are drawn at up to
  300 DPI, and very large pages are scaled down. The published v0.2.0 build does not import PDFs.

Scriptorium puts the files in natural order. That means `page2` comes before `page10`, and
capital letters do not matter. If you want a page in a certain place, number the file names.
Two files may not share a name once the extension is removed. `a.png` and `a.jpg` clash.

The app then shows a dialog titled "Create a book from these scans?". It tells you how many
files it found, how many pages they make, and about how much space the book will take.
You can fill in these fields:

- **Title** is the name shown above the book. It starts as the folder name.
- **Book id** is the name of the book's folder in your library. It starts as a short form of
  the title. It may use only lowercase letters, digits, dots, underscores, and dashes. The app tells you if the id
  is not allowed.
- **Rights** and **Attribution** are optional. Use them to record where the scans came from.

Press **Create**. A progress bar counts the pages as they are copied. Your original scans are
not changed. When the copy ends, the book opens.

You can also choose a folder that is already a Scriptorium book. It opens at once, with no
dialog and no copy.

## Read the book

The book shows two pages at a time. The first page lies alone on the right. The title and the
page numbers sit above the book. The controls sit in a bar below it.

With a mouse:

- Drag a page by its corner, then let go. Past the middle, the page finishes the turn. Before
  the middle, it falls back.
- Click a page to turn it.
- Move the pointer to a corner, and the corner lifts a little.

With the keyboard:

| Key | What it does |
|---|---|
| Right arrow, Page Down | Next page |
| Left arrow, Page Up | Previous page |
| Home | First page |
| End | Last page |

The keys do nothing while a dialog is open, while you are typing in a field, or while you hold
Shift, Ctrl, Alt, or Cmd.

With a touch screen:

- Drag a page with one finger.
- Tap a page to turn it.

In the bottom bar, **Previous page** and **Next page** turn the book. The **Go to page**
scrubber jumps to any page. The numbers beside it show the pages you will land on. **Notes**
opens a panel beside the book. Books have no notes yet. The panel docks on the right by default;
the **Left**, **Bottom**, and **Right** buttons in its header move it to another edge, and the
book resizes to fit the remaining space. On a narrow window the panel floats over the book
instead of squeezing it. Drag the divider at a panel's edge to resize it; see [Resize the panels](#resize-the-panels).
The open state, dock position, and size are remembered per book.

If your computer is set to reduce motion, the book fades from one spread to the next. It does
not curl the page.

Press **Close book** to return to the home screen.

## Text recognition (OCR)

Searchable OCR starts with 0.3.0. The published v0.2.0 build does not recognise page text.

Scriptorium recognises the text on each page after you import a book and stores it with the
book. The text is used by search and by selecting and copying page text (see
[Search the book and copy text](#search-the-book-and-copy-text)). Recognition runs in the
background. The header can say:

- "Reading text… N of M" — pages processed so far;
- "Stopping…" — Stop was pressed; the page being recognised is interrupted and left
  pending, while finished pages are kept;
- "Text incomplete, N pages left" — some pages remain; **Resume** continues them;
- "Text ready" — every page is done;
- "Text ready, N pages failed" — done, but N pages could not be read; try **Recognise text
  again**;
- "Reading text in another window" — another Scriptorium window is working on this book;
- "Text recognition unavailable" — the engine could not start or a page could not be
  written; the message gives the reason.

The **Text** menu offers **Show text**, **Stop**, **Resume**, and **Recognise text again**.
Opening an existing book does not start recognition; use **Resume** for pages that have not been
read.

Recognised text is good on ordinary printed prose and weaker on:

- small caps and decorative or display type;
- faint captions under plates;
- languages other than English.

Recognition can also leave a word out entirely. Highlighting can only mark words the engine
wrote, so it cannot show a missing one. Compare the page with its scan when the text matters.

## View and review the text

Choose **Show text** from the **Text** menu to open a panel beside the book. The panel docks on
the right by default; the **Left**, **Bottom**, and **Right** buttons in its header move it to
another edge, and the book resizes to fit the remaining space. The text and notes panels can be
open at the same time. When they share the left or right edge they stack with **Text** above
**Notes**. On the bottom edge they sit side by side, or stack when the window is narrow. In a
narrow window a panel floats over the book instead of squeezing it. Open state, dock positions,
and sizes are remembered per book. The panel shows the pages of the current spread as tabs. **Published**
shows the text a reader would see: your corrected text when one exists, otherwise the original
OCR text, otherwise text from a PDF. PDF text is view-only; you can still type a new transcription
or import one.

**Original OCR** shows the words the engine wrote, with their stored confidence. Highlighting is
off by default and is set per book (per package folder). Turn on **Highlight uncertain words** to
show a slider (starting at 0.9313 for a package that has no saved setting) and a count and
percentage of flagged words. Words with
confidence below the slider value are tinted and underlined, and each flagged word says so in its
label as well as its colour. Moving the slider re-renders the stored confidence; it never runs
recognition again. The panel is read-only while recognition is running and updates when a page
finishes, when you change text in this window, or when another window changes the book.

### Resize the panels

Drag the divider between a panel and the book to make the panel wider, narrower, taller, or
shorter. When the two panels share an edge, a second divider between them sets how much room each
one gets. Double-click a divider to go back to the default size. With the keyboard, press Tab to
reach a divider, then use the arrow keys, or Home and End for the smallest and largest size. A
docked panel stops growing when the book reaches its minimum size. If panels are docked on both
sides, making one wider can make the other narrower.

### Edit or import text

Choose **Edit** to work on the page's words and lines. **Split** divides a word in two and
divides its source box; **Merge** joins a word with the next one. You can also duplicate a word
(a duplicate starts with no source box), remove it, move it left or right, add words, and add or
remove line breaks and paragraph breaks. **Save** computes word boxes from the words' source
positions; imported or brand-new words have no box. **Cancel** leaves the original text alone.
If you close the panel or the book, press Escape, or switch pages in the panel with unsaved
changes, the app asks before it discards them.

**Import text…** reads a UTF-8 `.txt` file up to 1 MiB and saves it as a new transcription with
no word boxes. Blank lines become paragraph breaks. A page whose file is damaged must be repaired
before you can edit or import into it.

Each text change adds the previous version to **History**, keeping the 20 most recent revisions
(up to 256 KB). **Restore** brings a revision back and clears its reviewed mark. **Mark reviewed**
records that you checked the page; any later text change clears it, including a later
**Recognise text again** run that replaces the OCR text behind a page you have not corrected.
**Do not OCR this page**
keeps recognition from touching the page on future runs and never hides existing text;
**Allow OCR** clears the skip: the page is done again if its OCR layer is current, otherwise it
is pending for the next run. **Recognise text again** still skips pages marked Do not OCR.

### Repair an invalid page file

If a page file is malformed, the panel says so and offers **Repair page file**. Confirm to copy
the raw file to the book's `ocr/repair-backups/` folder first. Repair keeps any valid OCR, PDF,
and curator layers; if nothing can be kept it writes a valid metadata-only page with a repair
receipt and last change id instead of deleting the record. The backup path is shown after
repair. Repair does not run OCR: a current OCR layer stays done, and a missing or stale one
becomes pending for the next run.

## Search the book and copy text

Search works on a book that has recognised text. Click the search field in the header, or
press Cmd+F on a Mac (Ctrl+F elsewhere), and type a word or phrase. A list opens under the
field with each match's page and a snippet, the match marked inside it.

- Press Enter, click a result, or use the ‹ and › buttons to jump to a match. The book turns
  to its page, and the match is marked on the scan. A page with no positioned words (for
  example a PDF-only page) still jumps, but shows no mark; the snippet is the only guide
  there.
- The list says which match you are on, such as "3 of 12". It lists at most the first 500
  matches and says so when there are more.
- "Search covers the first N of M pages" means the book was too large to index in full, or a
  page was too large to read, so indexing stopped there. Check this note before assuming the
  rest of the book was searched.
- "This book has no searchable text yet" means no page contributed text. If the same list
  also says pages could not be read, repair or restore those page files instead of running
  recognition again; otherwise run recognition first (see above).
- A note about pages that could not be read means those page files are damaged or
  unreadable. Other pages were still searched unless the coverage note above says indexing
  stopped.
- While recognition is still running, the list says results may be incomplete. It updates
  as pages finish, so wait for "Text ready" in the header if you need the whole book.

Search reads the same text the panel calls **Published**: your corrected text when one
exists, otherwise the OCR text, otherwise text saved from a PDF. A word you corrected in the
panel is what search finds.

Matching is literal and ignores case. It rejoins a word broken across a line with a hyphen
(`exam-\nple` matches "example"), and it matches CJK text with or without spaces. It does
not fold Arabic letter shapes or remove diacritics, and a hyphenated query ("well-known")
does not match text that was already joined ("wellknown"). Ligatures match through their
expanded form. Only English recognition is bundled today, so matching is best on English.

### Select and copy text

Choose **Select text** from the **Text** menu to make the page text selectable. Drag over
the scan to select, then copy as usual. The toggle is saved per book and starts off: while
it is on, a drag that starts on text selects instead of turning the page. You can still turn
pages from the margins around the text, the controls, the scrubber, or the keyboard.

The text sits invisibly over the scan, so what you copy is the recognised text, not the
image. On a page with no positioned words (for example a PDF-only page), the whole page is
one selectable block.

This overlay is hidden from screen readers. Open **Text → Show text** for an accessible view
of the same text.

## Where your books live

Scriptorium copies each new book into its library folder. The folder name is the book id.
The library folder is selectable: the home screen shows where new books are saved and offers
a **Change…** button. Changing it affects only new imports. Existing books stay in the folder
they were copied into and keep opening and saving there.

By default new books go in `Scriptorium` inside your Documents folder. If Documents is not
available, Scriptorium falls back to its app-data folder:

| System | Default library folder | Fallback library folder |
|---|---|---|
| macOS | `~/Documents/Scriptorium/` | `~/Library/Application Support/dev.scriptorium.app/books/` |
| Windows | `Scriptorium` in your Documents folder (usually `%USERPROFILE%\Documents`) | `%APPDATA%\dev.scriptorium.app\books\` |
| Linux | `~/Documents/Scriptorium/` (the system Documents folder) | `$XDG_DATA_HOME/dev.scriptorium.app/books/`, which is `~/.local/share/dev.scriptorium.app/books/` when `XDG_DATA_HOME` is not set |

Scriptorium keeps its own records in `state.json` in the app-data folder
(`dev.scriptorium.app`), not next to your library folder. It stores the chosen library folder
(`libraryRoot`) and the absolute path of the last opened book (`lastBook`). If the saved
library folder is missing or `state.json` is corrupt, the home screen says so and offers
**Retry** and **Choose folder**. If the `state.json` path is instead a directory, symlink, or
other non-regular file, the home screen tells you to move it aside or restore a regular
`state.json`, and hides those buttons because neither can fix that path.

Each book folder holds a `meta.json` file and the page images. To move or back up a book, copy
its folder. To open a copy, click **Open…** and choose that folder.

## How your place is saved

Scriptorium saves the page you are on while you read. It writes at most once a second, and it
writes once more when you close the book or the window. The next time you start the app, it
opens the last book at that page. It remembers the book by its absolute folder path in
`state.json` (`lastBook`), so changing the library folder for new books does not move it or
forget it. If you move the book's folder away, the app starts at the home screen instead.

If the bar shows "Your place could not be saved.", Scriptorium could not write to the book's
folder. The folder may be read-only, or the disk may be full. The book keeps working. The app
tries again every few seconds, and the note goes away once a save works.

## When something goes wrong

A problem opens a dialog with a heading and a message. Press **OK** to close it.

| Heading | What it means and what to do |
|---|---|
| Folder is empty | The folder has nothing in it. Choose the folder that holds your scans. |
| No supported images or PDFs | The folder has no file of a type that Scriptorium reads. Check the file types above. |
| Can't read a file | One file is damaged, or its type does not match its name. The message names the file. Replace it or take it out. |
| Book already exists | Your library already has a book with that id. Choose another id in the dialog. |
| Two files share a name | Two files differ only by their extension. Rename one of them. |
| Not enough disk space | The disk is too full to hold the copy. Free some space and try again. |
| Book is from a newer version | A newer Scriptorium made this book. Update the app to open it. |
| Not a valid book | The folder looks like a book but is missing parts or is malformed. Open the original scans instead. |
| Book is damaged | A page no longer matches what was saved. Restore the book from a backup, or make it again from the scans. |
| Too many pages | The files add up to more than 100000 pages. Split them into two books. |
| PDF is password-protected | A PDF needs a password. Save an unprotected copy and use that. |
| PDF import is unavailable | The part of the app that reads PDFs could not start. Reinstall Scriptorium. Images still import. |
| Access denied | Your system refused access to a folder. Check its permissions, or choose another folder. |
| Scriptorium hit a problem | Something unexpected failed. Try again. If it keeps happening, report it with the text in the message. |
| Something went wrong | Scriptorium could not tell what failed. Try again. |

If a single page fails to show, the bar below the book says which page could not be loaded.
The rest of the book still works.

## Next

Follow the [Dulac tutorial](tutorial-dulac.md) to build and read a real book.
