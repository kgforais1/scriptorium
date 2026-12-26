<!-- markdownlint-disable MD033 MD041 -->
<p align="center">
  <img src="design/icons/app-icon.svg" alt="The Scriptorium icon: an open book with a gold quill." width="128" height="128">
</p>

<h1 align="center">Scriptorium</h1>

<p align="center">Turn folders of scanned pages into books you can page through.</p>

<p align="center">

[![CI](https://github.com/kgforais1/scriptorium/actions/workflows/ci.yml/badge.svg)](https://github.com/kgforais1/scriptorium/actions/workflows/ci.yml)
[![License: PolyForm Shield 1.0.0](https://img.shields.io/badge/license-PolyForm%20Shield%201.0.0-b8873f)](LICENSE)
[![Quality Gate Status](https://sonarcloud.io/api/project_badges/measure?project=kgforais1_scriptorium&metric=alert_status)](https://sonarcloud.io/summary/new_code?id=kgforais1_scriptorium)

</p>
<!-- markdownlint-enable MD033 MD041 -->

Last reviewed: 2026-12-26

Scriptorium turns a folder of scanned pages into a book you can read like the real thing. Pages
curl as you turn them, the scans stay exactly as they were captured, and the app remembers
where you stopped.

It is made for libraries, archives and galleries that want to share old books, and for the
people who read them.

| | |
|---|---|
| ![A two-page spread of an open book on a wooden desk.](docs/screenshots/reader-spread.jpg) | ![A page curling over mid-turn, with the next page showing beneath it.](docs/screenshots/reader-turn.jpg) |

## Features

- **Make a book from scans.** Choose a folder of JPEG, PNG, WebP, TIFF, JPEG 2000, BMP, GIF or PDF pages. PDF import starts with 0.3.0. Scriptorium
  sorts them in natural order, so `page2` comes before `page10`, and copies them into your
  library.
- **Turn pages naturally.** Drag a corner, click a page, use the arrow keys, or jump with the
  **Go to page** scrubber.
- **Keep your place.** Scriptorium reopens the last book at the page you left.
- **Respect your settings.** With reduced motion turned on, pages fade instead of curling.
- **Keep the originals.** Every page image stays untouched in an open, documented
  [book format](docs/book-format.md).

| | |
|---|---|
| ![The reader with the Notes panel open beside the book.](docs/screenshots/reader-notes.jpg) | ![The Go to page scrubber jumping to another spread mid-turn.](docs/screenshots/reader-scrub.jpg) |

## Get started

Scriptorium is in early development. Download the packages from the
[latest release](https://github.com/kgforais1/scriptorium/releases/latest).
Version 0.3.0 and later publish the Apple silicon `.dmg` (macOS 13.3 or later),
the Windows NSIS installer, and the Linux x86-64 `.deb` and AppImage.
The packages are unsigned. If the latest release is still
[v0.2.0](https://github.com/kgforais1/scriptorium/releases/tag/v0.2.0), only the
Apple silicon DMG is published. Until 0.3.0 is published, build from source on
Windows or Linux x86-64, as described in
[Developing Scriptorium](docs/development.md). On a Mac, the first launch is
blocked; open **System Settings → Privacy & Security** and click **Open Anyway**.
On Windows, SmartScreen may warn. Intel Macs and Linux ARM64 are not supported
yet, because the OCR sidecar has no build for those hosts. Then:

1. Click **Open…** and choose a folder of scanned pages.
2. Check the title in the dialog and press **Create**.
3. Read. Press **Close book** to return to the home screen.

The [getting-started guide](docs/user/getting-started.md) covers each step, the keyboard
controls, and where your books are stored. The [Dulac tutorial](docs/user/tutorial-dulac.md)
builds a sample book from a public-domain picture book.

## Roadmap

Searchable OCR text starts with 0.3.0. Coming next are a library view
of all your books and curator notes that pin stories to places on a page. See the
[product roadmap](plans/2026-08-23-product-roadmap.md) for the full plan, and the
[changelog](CHANGELOG.md) for what each release added.

## Contributing and security

Read [Developing Scriptorium](docs/development.md) to set up a build. Report security problems
privately, as described in [`SECURITY.md`](SECURITY.md).

## Licence

Scriptorium is source-available under the [PolyForm Shield License 1.0.0](LICENSE). Anyone,
companies included, may use, change, and share it for free. Nobody may use it to offer a
product that competes with it, or with any product the licensor or its affiliates provide
using it.

Third-party code keeps its own licences. The bundled C libraries are listed in
[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md), and the Rust and npm dependencies in
[`THIRD_PARTY_LICENSES.generated.md`](THIRD_PARTY_LICENSES.generated.md).
