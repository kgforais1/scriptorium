# Scriptorium book package format

Last reviewed: 2026-12-19

Normative spec for a Scriptorium **book package** (formatVersion 2; formatVersion 1 is still read). A package is a
self-contained directory that the app can open, verify, and re-locate on disk without
dangling references. The locked decisions here come from the
[M0 foundation plan](../plans/archive/completed/2026-08-23-m0-tauri-foundation.md); this doc is the
human-readable source of truth. Field *types* are normative in
[`book-format.v2.schema.json`](book-format.v2.schema.json) (and
[`book-format.v1.schema.json`](book-format.v1.schema.json) for v1 packages) — when a schema and
this doc disagree, the schema wins on types, this doc wins on rules and intent.

## Package layout

```
<book-id>/
├── meta.json          # required — see fields below
├── pages/             # required — display images, relative paths stored in meta.json
├── originals/         # v2, optional — untouched originals of converted pages (see sources[])
├── ocr/               # page text, one layer per source (schema v1, below)
└── annotations.json   # reserved — empty form is `[]` (canonical); `{}` tolerated on read, never written
```

### Page text (`ocr/`, schema v1) and reserved annotations

Neither lives in `meta.json`, so both add files without a `formatVersion` bump.
[`ocr.v1.schema.json`](ocr.v1.schema.json) covers the three `ocr/` files: the page files,
`index.json`, and `forced.json`. M2a fixes the `ocr/`
layout. Annotations stay provisional until M6.

- `ocr/<NNNN>.json` holds one page, named by its 0-based position in the book and padded like
  `pages/`. It is `{ "schema": 1, "layers": { … } }`, with one layer per source:
  - `ocr` holds `engine`, `generatedAt`, `runId`, `imageSha256` (the page's `sha256` when it
    ran), `text` (lines joined with `\n`, paragraphs with `\n\n`), and `lines`. Each line has a
    `bbox` and `words`. Each word has `text`, `bbox`, and `conf` from 0 to 1. A plate with no
    text has an empty `text` and no lines.
  - `pdf` holds `{ "text": … }`, the text the PDF carried. It has no boxes.
  - `curator` is the M2c layer. New layers carry `format: "curator-v1"` and the required
    `updatedAt`, plus optional `text`, `lines` (each with `text`, a nullable `bbox`, and `words`
    with `text` and nullable `bbox`), `reviewed`/`reviewedAt`, `skipped`, `lastChangeId`, a
    bounded `history`, a `repair` receipt, and the original open-shape object in `legacy`. A paragraph break is an
    empty line with `bbox: null`. Objects without the marker are the legacy open shape and stay
    valid: a legacy string `text` reads as text-only with synthesized null-box lines and is
    upgraded on the first save. OCR never writes or removes `curator`. A `reviewed` mark is
    read as the effective state of the published transcript: it stands while the layer's `text`
    is the published text, and on a metadata-only layer until a later OCR run replaces the
    transcript it was set on. A mark set on an OCR-backed page records that transcript's
    `runId` in `reviewedRunId`, and the recorded run is what the mark is compared against —
    not wall-clock order — so a package whose OCR `generatedAt` is ahead of the local clock
    still reads as reviewed. A mark set on a page with no OCR layer records the `pdf` text's
    sha256 in `reviewedPdfSha256`, and a first OCR run — or replaced PDF text — clears the
    mark whatever the clocks say. Marks written before these fields existed fall back to the
    stamp order (`reviewedAt` at or after the OCR layer's `generatedAt`).
- A `bbox` is `[x, y, w, h]` in **normalized page coordinates**, from 0 to 1, origin top-left
  of the display image, rounded to 5 decimal places.
- **Published text** is the first layer present in the order `curator`, `ocr`, `pdf`. A
  `curator` layer counts once it has a `text`; a metadata-only layer (`reviewed` or `skipped`
  without `text`) does not hide the OCR/PDF text. `skipped: true` suppresses future OCR only;
  `skipped: false` is an explicit unskip. `ocr` beats `pdf` so the published text and its boxes
  come from one transcript.
- A page file exists only once some layer has content. No file means nothing recorded yet.
- OCR replaces only `layers.ocr`. It never rewrites a file it cannot parse and validate; that
  page is marked `failed` and the file is left as it is.
- `ocr/index.json` is a cache, rebuilt from the page files before each OCR run. It is
  `{ "schema": 1, "engine", "updatedAt", "pages": {…}, "summary": {…} }`. `pages` maps every
  page position (decimal, no padding) to a `status` of `pending`, `done` (with `imageSha256`
  and `runId`), `failed` (with `error`, `failedAt`, and an optional `afterRunId`), or
  `skipped`. `skipped` comes from `curator.skipped: true`, with a legacy index-level skip
  retained until the page marker is migrated; `skipped: false` unskips. `summary` counts
  `pages`, each status, and `withText`, the pages whose published text is not empty, recounted
  from the page files after every text mutation. OCR status
  never goes in `meta.json`.
- `ocr/repair-backups/<NNNN>-<timestamp>.json` holds the raw copy of an invalid page file made
  by an explicit repair. It is not a page or index file, is not validated by the schema, and is
  ignored by index rebuild and `load_book`.
- `ocr/forced.json` is `{ "runId": … }` and exists only while a forced re-run is unfinished.

**Reading v0.** M1.5 wrote v0 page files, `{ "source": "pdf", "text": "…" }`
([`ocr.v0.schema.json`](ocr.v0.schema.json)). A valid v0 page reads as v1 with only a `pdf`
layer. A file that is neither valid v0 nor valid v1 is invalid. A v0 index reads as missing.

The calibration method, the measured confidence cutoff, and the highlighting decision are in
[`ocr.md`](ocr.md).

**What PDF ingest writes:**

- For each PDF page that has text, `ocr/<NNNN>.json` is
  `{ "schema": 1, "layers": { "pdf": { "text": "…" } } }`. `NNNN` is the page's position in the
  book, not the PDF's page number.
- `ocr/index.json` lists every page of the book as `pending`, with `engine` `pdfium` and
  `withText` counting the PDF pages with text.
- A book with no PDF pages gets no `ocr/` files, only the empty directory. A missing index
  reads as every page `pending`.
- Every `ocr/` write is atomic, and ingest validates both files against the v1 schema before
  the package is renamed into place. `load_book` does not read `ocr/`.
- `annotations.json` regions use the same normalized page coordinates, as `xywh` or a polygon.

**Portability:** everything inside the package is addressed with **relative paths**.
`meta.json` MUST NOT contain absolute paths (no home directory, no root-anchored source
path). Page `file` values MUST be package-relative, use forward slashes only, and MUST NOT
contain `.` or `..` path segments or null bytes (enforced in the schema and in Rust
`BookMeta::validate`). A package directory can be moved or copied to another machine and
still load.

**Library root and remembered state:** the library root used for new imports is
user-selectable. On first run the app resolves `<Documents>/Scriptorium`, falling back to
`<app-data>/books` when Documents cannot be used. The chosen canonical root is stored as the
absolute `libraryRoot` in `state.json` under the app-data directory, beside the absolute
package path of the last opened book (`lastBook`). Changing the root moves no files: packages
already on disk stay at their absolute paths and keep opening and saving there; the new root
applies only to the next import. Neither `libraryRoot` nor `lastBook` belongs inside a
package.

## meta.json fields (formatVersion 2)

Every v1 field below is unchanged in v2. v2 adds the optional `sources[]` and page `source`
([Originals](#originals-formatversion-2)).

| Field | Type | Required | Notes |
|---|---|---|---|
| `formatVersion` | number | yes | `2` for new packages; a `1` package is read as-is and saved as `2` |
| `id` | string | yes | stable book identifier **and** package directory name; lowercase slug (1–64 chars); no trailing `.`; not a Windows-reserved device name (`con`/`prn`/`aux`/`nul`/`com1`–`9`/`lpt1`–`9`, optional extension) |
| `title` | string | yes | display title (`maxLength: 4096`) |
| `createdAt` | string | yes | RFC 3339 / ISO 8601 date-time (enforced in schema + `BookMeta::validate`) |
| `updatedAt` | string | yes | RFC 3339 / ISO 8601 date-time (enforced in schema + `BookMeta::validate`) |
| `renderMode` | string | yes | `"scan"` default; `"text"` / `"hybrid"` reserved |
| `lastReadPage` | number | yes | 0-based index; loader MUST clamp or reject when `>= pages.length` |
| `rights` | string | yes | may be empty (`maxLength: 8192`) |
| `attribution` | string | yes | may be empty (`maxLength: 8192`) |
| `pages[]` | array | yes | one entry per page, in order (`minItems: 1`, `maxItems: 100000`) |
| `sources[]` | array | no (v2) | originals of converted pages; omit when there are none, never write `[]` |

`pages[]` item:

| Field | Type | Required | Notes |
|---|---|---|---|
| `index` | number | yes | 0-based position; MUST equal array position (`pages[i].index == i`) |
| `file` | string | yes | relative path under the package (no `.` / `..` segments, no absolutes, no trailing `.`; Windows-reserved components + case-insensitive uniqueness enforced in `BookMeta::validate`) |
| `width` | number | yes | image width in px (`minimum: 1`) |
| `height` | number | yes | image height in px (`minimum: 1`) |
| `byteSize` | number | yes | bytes on disk (`exclusiveMinimum: 0`) |
| `sha256` | string | yes | hex digest of the page file |
| `pageLabel` | string | no | optional human label (`maxLength: 256`) |
| `storage` | string | no | `"copied"` default; `"referenced"` reserved, not implemented in M1 |
| `source` | object | no (v2) | `ref` (a `sources[].id`) and, for a multi-frame source, a 0-based `frame` |

## Originals (formatVersion 2)

M1 ingest accepts formats the webview cannot show, such as TIFF and JPEG 2000, and converts
some JPEG, PNG, and WebP inputs. `file` stays the display image. When a display image was
converted, the untouched original is kept. Input formats and conversion rules are in the
[M1 plan](../plans/archive/completed/2026-08-23-m1-scan-viewer.md#input-formats-normative-for-m1).

- Originals live under `originals/`, numbered by position among the kept originals and keeping
  the input's lowercase extension (`originals/0000.tif`). Input names may hold spaces or
  non-ASCII characters that the path rules forbid, so they are never used in the package.
- `sources[]` item fields: `id` (lowercase slug, 1–64 characters, unique in the book), `file`,
  `format` (`jpeg`, `png`, `webp`, `bmp`, `gif`, `tiff`, `jp2`, or `pdf`), `frames` (number of
  frames, 1 for a single image), `byteSize`, and `sha256`.
- A page's `source` has `ref` and an optional `frame`. Pages of one multi-frame source share
  it, at most one page per frame (ingest writes one page for every frame); a single-frame
  source is referenced by exactly one page.
- `frames` is written at ingest. `load_book` checks it against the frame count the file reports.
  For a PDF that is its page count, which needs pdfium. When pdfium is not loaded, a PDF
  original is checked by checksum only, so a missing library does not make PDF books unreadable.
- A PDF is always kept as an original, one page per frame. Each page is rendered at up to
  300 DPI, scaled down to a long edge of at most 4000 px and at most 12 MP, flattened onto
  white, and stored as a JPEG. An encrypted PDF is refused (`EncryptedPdf`).
- `load_book` verifies each `sources[]` sha256 once. Drift is `ChecksumMismatch`.
- Free-space preflight counts originals plus display copies in `estimated_bytes`.

Validation rules (in addition to the [loader table](#loader-validation)):

- `sources[].file` follows the same path rules as `pages[].file`, starts with `originals/`, and
  does not collide case-insensitively with another source file or any page file.
- `sources[].frames` is at least 1; `byteSize` is above 0; `sha256` is 64 lowercase hex.
- Every page `source.ref` names an existing `sources[].id`, and every source is referenced by
  at least one page.
- `source.frame` is present exactly when the source has more than one frame, is below
  `frames`, and is unique among pages that share the source.
- `sources` and `source` appear only when `formatVersion` is 2 or higher
  (`FieldRequiresVersion`).

### Migrating v1 to v2

A v1 package is a valid v2 package once `formatVersion` is set to `2`: v1 has no originals,
so no other field changes. The app reads v1 as-is and writes v2 the next time it saves the
package, for example when it records `lastReadPage`. After that save, a build that reads only
v1 refuses the package. That is accepted before 1.0.

## Evolution rule

Each `formatVersion` has its own schema file:
[`book-format.v1.schema.json`](book-format.v1.schema.json) and
[`book-format.v2.schema.json`](book-format.v2.schema.json). Loaders read `formatVersion`
first, then validate against the matching file. Any other version is rejected
(`UnsupportedFormatVersion`); a v1-only reader rejects a v2 package the same way. Version 2
keeps the same strict policy as v1.

In every version, the schema and Rust loaders reject unknown keys
(`additionalProperties: false` / `#[serde(deny_unknown_fields)]`). Therefore any
**new field** in `meta.json` (or nested page objects) REQUIRES bumping
`formatVersion` and a migration note — older v1 readers cannot ignore unknown keys.

Within a given `formatVersion`, do not rename or remove fields, and do not change
the meaning of existing fields. Forward-compatible additive extensions are only
allowed for future versions whose readers deliberately support them (for example
by dropping `deny_unknown_fields` or documenting an extension map). A breaking
change (rename, remove, or semantic change of an existing field) likewise requires
bumping `formatVersion` and a migration note describing how to upgrade packages.

## Loader validation

Loaders read `formatVersion` first and validate against that version's schema (the app
embeds both schema files). After JSON Schema validation, loaders MUST run the Rust `BookMeta::validate` checks (or
an equivalent):

| Check | Behavior |
|---|---|
| `id` | MUST be a portable library directory slug: lowercase `[a-z0-9][a-z0-9._-]{0,63}`, no trailing `.`, not a Windows-reserved device name (incl. `con.txt`-style extensions). |
| `title` / `rights` / `attribution` | MUST respect schema max lengths (4096 / 8192 / 8192). |
| `createdAt` / `updatedAt` | MUST parse as RFC 3339 date-time. |
| `lastReadPage` | MUST be `< pages.length`. Prefer reject (`LastReadPageOutOfRange`); UI may clamp to `pages.length - 1` if recovering a corrupt bookmark. |
| `pages` | MUST have `1..=100000` entries. |
| `pages[].index` | MUST equal array position (`pages[i].index == i`); reject duplicates / gaps / out-of-order. |
| `pages[].file` | Reject absolute paths, `.` / `..` segments, backslashes, null bytes, empty segments, trailing `.`, and Windows-reserved components (`con`/`prn`/`aux`/`nul`/`com1`–`9`/`lpt1`–`9`, optional extension, case-insensitive). |
| `pages[].file` (cross-page) | Reject two pages whose `file` paths collide case-insensitively (`pages/A.png` vs `pages/a.png`) — required for Windows/macOS default volumes; not expressible in JSON Schema. |
| `pages[].width` / `height` | Reject values `< 1` (degenerate images). |
| `pages[].byteSize` | Reject `0` (empty page files). |
| `pages[].pageLabel` | When present, MUST be at most 256 Unicode characters. |
| `formatVersion` | MUST be `1` or `2`; any other value is `UnsupportedFormatVersion`. |
| `sources[]` / `source` (v2) | See [Originals](#originals-formatversion-2). |

### Page `file` schema pattern (invariants)

The JSON Schema `file` regex encodes these invariants (also enforced in Rust
`validate_page_file`):

1. Not absolute (`/` or `\` prefix); no backslashes anywhere.
2. No `.` or `..` path segments (including terminal).
3. No path segment ending with a trailing `.` (Windows-invalid), e.g. reject `pages/page.`.
4. Only ASCII alnum / `.` / `_` / `-` / `/` characters.

Windows-reserved device-name segments and case-insensitive collisions across pages are
**not** fully expressible in the pattern; `BookMeta::validate` rejects those.

## Ingest rules

Each ingest copies source page images into a new package under the current library root — a
user-selectable folder that defaults to `<Documents>/Scriptorium` and falls back to
`<app-data>/books` when Documents cannot be used. The rules below are load-bearing; the error
names are what the ingest pipeline returns on failure.

| Rule | Behavior on violation | Error |
|---|---|---|
| **Page names** | Display images are named by final 0-based page position, at least four digits (`pages/0000.jpg`), never by input name. | — |
| **Storage default** | Copy page bytes into `pages/`. Symlinks are rejected. `storage: "referenced"` is reserved and NOT implemented in M1. | — |
| **Source collisions** | If two source files map to the same destination stem, including case-insensitive match on APFS/NTFS (e.g. `1.jpg` + `1.JPG`), ingest fails — never silently overwrite. | `DuplicatePageStem` |
| **Atomic write** | Write to a temp dir under the destination parent → validate → rename into place. If a destination book id already exists, ingest fails. | `DestinationExists` |
| **Input format** | A file's contents must match its extension (a TIFF named `.png` is refused), because the extension decides how the page is stored. | `UnreadableFile` |
| **Orphan cleanup** | Before each ingest (and, once Phase 2 wires it, at app startup), delete `.ingest-tmp-*` directories older than 1 hour unless a running ingest holds their `.ingest.lock`, and `*.scriptorium-tmp` files older than 1 hour at the library root and inside each book. Only `.ingest-tmp-*` directories are ever deleted: a directory that merely ends in the temp suffix is treated as a book. | — |
| **Checksums** | Compute `sha256` at ingest and store it in `meta.json`. `load_book` re-verifies the sha256 of each page file; drift is a hard failure. Skip re-verify only behind an explicit future flag — not in M1. | `ChecksumMismatch` |
| **Free space** | Pre-flight check: refuse the copy if free space is less than `estimated_bytes × 1.1 + 50 MB` headroom. `estimated_bytes` is the total ingest will write: every display image plus every retained original (v2). A PDF page is budgeted at 12 MB, plus 64 KB for its `ocr/` text. | `InsufficientDiskSpace` |
| **Page limit** | The pages of all inputs together, PDF pages included, must not exceed 100000. The check runs before any page is rendered. | `TooManyPages` |
| **PDF import** | A PDF needs the bundled pdfium library. An encrypted PDF, a PDF with no pages, and a damaged PDF are refused. If the library cannot be loaded, only PDF import fails. | `EncryptedPdf`, `UnreadableFile`, `PdfiumUnavailable` |

## Planned: export and import (M5)

A built book is exported as one `.scriptorium` file and imported on another machine. The
bundle format is specified here before M5 builds it. Planned shape, provisional:

- A `.scriptorium` file is a zip of the package folder with the package's own layout at the
  zip root (`meta.json`, `pages/`, and the rest). Entries are stored, not compressed.
- A manifest at `bundle.json` in the zip root records the bundle version, `formatVersion`, and
  the exporting app version.
- Import unpacks into an `.ingest-tmp-*` directory under the library root, so the orphan sweep
  covers a crashed import. It rejects entries with absolute paths, `..`, or symlinks, caps the
  unpacked size, and extracts only `meta.json`, `annotations.json`, `bundle.json`, the files
  `meta.json` names, and files under `ocr/` (bounded only by the size cap, since `meta.json`
  does not list them). Anything else is rejected. `bundle.json` is read for validation and
  not kept in the package. Then `load_book` runs before the book joins the library.
- A taken `id` is never overwritten. Importing under a new id rewrites both the directory name
  and `meta.json`'s `id`, and the new id follows the usual id rules.

Because a package already holds only relative paths, a plain folder copy is also a valid
export; the bundle just makes it one file.

## Provenance and privacy

`meta.json` MUST NOT store an absolute `sourcePath`. The package is self-contained and
portable; binding it to a specific source location breaks that.

EXIF / XMP metadata embedded in source images is copied **bytes-as-is** in M1. Stripping
or policy (GPS removal, etc.) is deferred but documented here so a future ingest path can
add it without a schema change.
