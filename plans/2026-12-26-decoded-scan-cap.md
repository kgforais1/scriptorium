# Plan: Cap decoded scan size, with room for a later 4× zoom

Last reviewed: 2027-01-01
Date: 2026-12-26
Author: Grok (plan author)
Status: in-progress
Linked issue/PR: [PR #68](https://github.com/kgforais1/scriptorium/pull/68) (CodeRabbit: bound decoded scan size)

Review record in the gitignored scratch directory (Kilo Flint free and Mistral Vibe Mistral 5
Nano, 2026-12-26) listed nine findings and five checked points. Each one is
resolved in this plan or in the commit that built it. The branch was reviewed again at
`c61945a` by DeepSeek and Mistral 5 Nano (clean), and at `cfe536b` by Mistral 5 Nano and
opencode-go/iceman-contributor-free (both approve; the two commits after `c61945a` fix CI).
CodeRabbit's review of `afccdc9` found two abort-path issues, both fixed in `921e2fb`
with a test-stub follow-up in `523dfb7`:

1. The allowance uses the budget-limited `texH`, not 2048, so the landscape row is
   11584×5792 and 12000×8000 scales to it.
2. The goal says the cap bounds only scans larger than the allowance, and the 4960×7016 row is
   unchanged on purpose; it supports about 3.4× on a 2048 texture, not a full 4×.
3. "The size rule" states the algorithm: keep the source when it fits the allowance box,
   otherwise one scale, rounded, each side at least 1 and at most the allowance and the source.
4. The host-decode fallback stays unbuilt. Phase 3 decides whether it is required, and the
   plan is not marked complete or archived while a format still peaks at the full scan.
5. The worker closes the raw scan after compose; the main-thread path keeps it until upload.
6. The current-state texture-height list includes `byWidth`.
7. `decodeRaw` uses the file's pixel size when the caller passes no box aspect, and that aspect
   is the reader's file size, not the recorded size.
8. Archive removes the Active plans row and the `plans/README.md` row, not an Unplanned item
   that is already gone.
9. `decoderClient.test.ts` covers the `maxTex` on the worker request.

`d8e6e8d` excludes the first-party crate from `cargo-about`, and `cfe536b` moves shared
decode-test stubs into `src/test/decodeTestHelpers.ts` for the Sonar duplication gate;
neither changes app behaviour. `921e2fb` makes a cancelled capped decode throw the abort
reason and adds the failed-scaling abort test. Documentation commits after the code reviews
change no application code.

Phase 3 measurements for WKWebView and a Docker WebKitGTK container are recorded below
(2026-12-28), and on WebView2 (2026-12-31). The host decode and a clean WebKitGTK prefetch comparison remain open.

## Goal

The reader decodes every page at the saved image's full size, then draws the whole page into a texture whose height is at most 2048, and can be shorter when the memory budget or the GPU says so. A large scan therefore allocates a full-size bitmap that the book never shows. This plan caps the bitmap the reader keeps and paints. A scan larger than the allowance is decoded down to that allowance. A scan that already fits the allowance stays at its saved size. On a square page box whose GPU does not lower the 2048 texture, that includes the 4960×7016 example from PR #68, which stays about 139 MB as RGBA. A landscape or tall page box can lower the allowance and shrink that same scan. A GPU limit below 2048 can shrink it on a square box too. The allowance is four times the largest page texture the reader can build, so a later magnifier or pinch zoom of about 4× can use those pixels when the saved file has them. A file shorter than that allowance cannot supply a full 4× view. The saved page file is not rewritten, and the reader still shows the whole page.

## Current state

- `decodeRaw` in `src/features/reader/engine/decode.ts` and the worker in `src/features/reader/engine/workerCore.ts` both call `createImageBitmap(blob)` with no resize. `decodeWorker.ts` passes that call straight through.
- `FlipbookEngine.create` decodes page 1 with `decodeRaw` before the page box exists. The box aspect is `first.height / first.width`. A proportional resize keeps that aspect. `MAX_TEXTURE_SIZE` is read after that decode, in the engine constructor.
- Later pages decode through the worker when it can compose, and through `decodePage` on the main thread otherwise. The worker already receives `boxAspect` and `texH`. `decodePage` currently ignores the compose target. `decodeRaw` takes the page and the abort signal.
- `paintPage` fits the scan inside the page box with no stretch and no crop. `textureHeight` in `texSize.ts` is the smallest of the display height, `TEX_HEIGHT_MAX` (2048), the 256 MB budget height, the GPU `MAX_TEXTURE_SIZE`, and the height at which the texture width still fits that GPU maximum (`byWidth`). The result is never below 1.
- Prefetch can start up to eight page loads at once (`engine.ts`). On the main-thread path, the raw scan stays alive until the texture upload closes it. On the worker path, the raw scan is closed after the worker composes the texture-sized page, and only that composed bitmap reaches the main thread.
- Page size in `meta.json` is written at ingest from the display image. The loader rejects a width or height below 1. It checks the file's byte size and sha256. It does not re-read the image dimensions. The text layer places boxes from those recorded sizes and from normalized coordinates, not from the decoded bitmap.
- Ingest keeps a JPEG, PNG, or WebP display image at its original pixel size when the file needs no conversion. A JPEG, PNG, or WebP whose EXIF orientation is not 1 is converted: ingest applies that orientation and writes the display file at the upright size. A converted input is stored at the decoded size, and the untouched original is kept under `originals/`. A PDF page is already limited to a 4000 pixel long edge and 12,000,000 pixels. JPEG 2000 ingest refuses an image over 150,000,000 pixels, and the reader never decodes the JP2 itself. The loader does not read orientation again.
- CodeRabbit's example on PR #68 was a 4960×7016 scan, about 139 MB as RGBA. That finding was deferred to `to_do.md`. The Unplanned line is now this plan's Active plans row.
- No reader zoom or magnifier exists. M7 on the roadmap still owns deep zoom, a magnifier, and pinch zoom. The M1 manual check still expects a pinch not to zoom.
- The OCR input step already decodes a large JPEG at a reduced DCT scale (`src-tauri/src/ocr/input.rs`). The reader's `createImageBitmap` path does not use that step.

## The allowance

`ZOOM_ALLOWANCE` is 4. The owner confirmed that allowance. The number lives in one exported constant in `decodeSize.ts`. The allowance box, the size rule, the tests, and the decoding note read that constant. Decode paths do not repeat 4, 8192, or any other size derived from it. Changing the constant rescales the allowance. The worked sizes below are the results for the current value of 4.

The allowance is measured against the largest page texture the reader can build, not against the current window. A small window today must not throw away pixels that a maximised window would use. The current display height is left out of the allowance for that reason. The budget and the GPU stay in, because they limit the texture even on a large display.

For a book with page-box aspect `boxAspect` (height over width) and GPU limit `maxTex`:

- `texH` is `textureHeight({ boxAspect, maxTex, devicePixelHeight: Number.POSITIVE_INFINITY })`. That is the largest texture height the budget and the GPU allow, capped at 2048.
- `texW` is `textureWidth(texH, boxAspect)`.
- The allowance box is `ZOOM_ALLOWANCE * texW` wide by `ZOOM_ALLOWANCE * texH` tall.

On a square page box, with a GPU that does not lower the texture, `texH` is 2048. With `ZOOM_ALLOWANCE` at 4, the allowance is 8192 pixels on each side. On a page box of aspect 0.5, the budget height is 1448. With a GPU that does not lower that texture, `texW` is 2896, and the allowance at 4 is 11584×5792.

After this change, the engine reads `MAX_TEXTURE_SIZE` before page 1 is decoded, and every decode path receives that `maxTex`. Today that read happens after the page 1 decode.

### Size rule

The decoded scan keeps the source aspect. It is never scaled up, and it is never cropped. Letterbox bars are painted later. They are not part of the decoded bitmap.

Given source size `srcW`×`srcH` and allowance `allowW`×`allowH`:

1. If `srcW <= allowW` and `srcH <= allowH`, the target is the source size.
2. Otherwise `scale = min(allowW / srcW, allowH / srcH)`.
3. `width = max(1, round(srcW * scale))` and `height = max(1, round(srcH * scale))`. `round` is half up, matching `Math.round` for these positive sizes.
4. If rounding pushed `width` above `allowW`, set `width` to `allowW` and set `height` to `max(1, round(width * srcH / srcW))`. If rounding pushed `height` above `allowH`, set `height` to `allowH` and set `width` to `max(1, round(height * srcW / srcH))`.
5. Neither side may exceed the source side.

A scan fits inside the allowance box exactly when `paintPage` would not have to shrink it to draw it in that box. The letterboxed draw size and this fit test agree.

Page 1 has no page box yet. Its own aspect becomes the box, so page 1 uses `boxAspect = height / width` from the size the header reader returns. `decodeRaw` uses that aspect when the caller passes no box aspect. The recorded size is not the source of that aspect. The loader does not check the recorded size against the file. When the header reader returns null, page 1 uses the decoded bitmap's own aspect.

Worked sizes for `ZOOM_ALLOWANCE = 4`. The square rows assume a GPU whose limits do not lower the 2048 texture. The landscape row uses page-box aspect 0.5 and a GPU that does not lower the budget height of 1448. The wide mixed-aspect PDF row uses page-box aspect 0.125 and a GPU that does not lower the budget height of 724. The tall mixed-aspect PDF row uses page-box aspect 8 and a GPU that does not lower the 2048 texture, so the texture width is 256. If the constant changes, these rows are recomputed from it.

| Saved scan | Decoded size | Why |
|---|---|---|
| 1000×1400, square box | unchanged | Already inside the 8192×8192 allowance. |
| 4960×7016, square box | unchanged | 7016 is under 8192, so the cap leaves the saved size. Those pixels support a zoom of about 3.4× on a 2048 texture. They do not supply a full 4× view. The cap does not throw them away. |
| 10000×14000, square box | 5851×8192 | Scaled to the allowance. The whole page is still there. The saved file stays 10000×14000. |
| 12000×8000, box aspect 0.5 | 8688×5792 | The allowance is 11584×5792. The scan is scaled to the tall side of that allowance. |
| 2000×4000 PDF page, box aspect 0.125 | 1448×2896 | The page meets the PDF import limits. The allowance is 23168×2896, so the cap still scales it to the tall side. |
| 2000×4000 PDF page, box aspect 8 | 1024×2048 | The allowance is 1024×8192. The height fits, and the width does not. |

A PDF page is at most 4000 pixels on the long edge and 12,000,000 pixels. That import limit is not the decode allowance. The allowance follows the book page box, which page 1 fixes for the book. A page stays at its saved size only when both sides fit that allowance box. A wide page 1 lowers the budget height. A later PDF page can then be taller than the allowance and still shrink. With `ZOOM_ALLOWANCE` at 4 and a GPU that does not lower the texture, a page box of aspect 8 gives an allowance of 1024×8192. A 2000×4000 PDF page meets the import limits, and its height fits that allowance, but its width does not, so it decodes to 1024×2048. Large image imports are the usual case for this cap. They are not the only pages it can shrink.

## Out of scope

- Building the magnifier, pinch zoom, pan, deep zoom, or fullscreen page view. Those stay on the M7 roadmap.
- Changing ingest, PDF render caps, or any saved page file. A zoom past `ZOOM_ALLOWANCE`, and the roadmap's fullscreen view at full scan resolution, can read the saved file again.
- Raising `TEX_HEIGHT_MAX` or `TEX_BUDGET`.
- OCR, the text layer, and search. Their boxes are normalized to the recorded page size.
- Refusing a book because a page is large. The page still opens.

## Approach

Add one pure size rule, then use it on every decode path. Ask `createImageBitmap` for that size when the page is larger. If the bitmap that comes back is still larger, draw it down and close the oversized bitmap. Keep the saved file unchanged.

The size rule lives in a new `src/features/reader/engine/decodeSize.ts`, with its own tests. That file exports `ZOOM_ALLOWANCE`. The size function uses that constant, and it accepts another allowance so a test can change the factor without editing the constant. Both `decode.ts` and `workerCore.ts` call it. The size passed to that rule is the width and height the header reader returns, read before any resize. A header read does not allocate the pixels. The header reader lives in a new `src/features/reader/engine/imageHeader.ts`, with its own tests. Display pages are JPEG, PNG, or WebP. The reader uses `blob.slice` and does not decode pixels. For JPEG it walks markers from the start of image, reads the orientation tag from an EXIF APP1 segment, skips the rest of each length-prefixed segment, and reads the stored size from the first start-of-frame marker. For PNG it requires the signature and the IHDR chunk, walks later chunks, and reads orientation from an `eXIf` chunk when that chunk is present. For WebP it requires the RIFF and WEBP signatures, reads the stored size from VP8, VP8L, or VP8X, and reads orientation from an `EXIF` chunk when that chunk is present. A chunk payload other than the orientation block is skipped by its length. The byte cap counts the bytes actually read, and it is a fixed value named in that file. A missing orientation tag means orientation 1. Orientations 1 through 4 return the stored width and height, because those transforms do not swap the sides. A truncated, malformed, or unsupported header, a zero side, a size not found before the cap, an orientation tag outside 1 through 8, an EXIF block that cannot be parsed, or a walk that hits the cap before orientation is known returns null. The reader does not use the recorded width and height. `ComposeTarget` gains `maxTex`. `PageTextures` copies the host's `maxTex` onto each target, and the engine's texture host supplies `this.maxTex`. `decodePage` uses `target.boxAspect` and `target.maxTex` for the size rule. The worker request gains `target.maxTex`. The worker reads the file header itself. It does not take the resize target from the recorded width and height. `decodeRaw` gains `maxTex`. When `decodeRaw` is called with no box aspect, it uses the aspect of the size the header reader returns, or the decoded bitmap's own aspect when that reader returns null. After this change, `FlipbookEngine.create` reads `MAX_TEXTURE_SIZE` before it decodes page 1, and passes that value to `decodeRaw`. A caller-supplied decoder receives `maxTex` on the compose target.

Resize options, when the rule asks for a smaller bitmap:

- Set `resizeWidth` and `resizeHeight` from one scale of the size the header reader returned, so the aspect stays that size's aspect. Both fields are set only when the header reader returned a size.
- Set `resizeQuality` to `"high"`, matching `paintPage`.
- Do not pass a crop rectangle. The HTML rules scale the whole image. If both resize fields are set, the bitmap is scaled to those exact dimensions, and a wrong pair stretches the page. If only one field is set, the other follows the source aspect. This plan sets both only after the target has been computed from the size the header reader returned.
- Never pass a resize larger than the file.

`createImageBitmap` resize is available in Safari 15 and later, and the macOS floor is 13.3. A webview can still ignore the options. After decode, if either side of the bitmap is larger than the target, recompute the target from the bitmap's own size and draw that bitmap onto a canvas on the main thread, or an `OffscreenCanvas` in the worker, at the target size. The draw uses one scale and the bitmap's own aspect. Close the larger bitmap and keep the smaller one. Do not call `createImageBitmap` again with resize options for that scale. A webview that ignored the first resize can ignore a second one. Do not draw the bitmap into a rectangle of a different aspect.

A webview can also reject the resize request. Chromium rejects `createImageBitmap` when the bitmap cannot be allocated. The allowance width can be `ZOOM_ALLOWANCE` times `maxTex`, so a wide page box can ask for a large bitmap. If the resize call rejects, decode without the resize options and draw the result down with the same canvas scale, the path used when the header cannot be read. That path can allocate the full scan, and Phase 3 still measures the peak. If the allowance-sized bitmap still cannot be allocated, pass the full decoded bitmap to the existing compose and upload path. `paintPage` already draws that bitmap at texture size, so the page opens. That page does not meet the cap. If the full decode itself rejects, the page fails the same way it fails today.

The recorded size can disagree with the file. The loader checks the byte size and the sha256, and it does not re-read the image dimensions. Sizing the resize from the recorded width and height can stretch the page. If metadata records 10000×10000 for a 10000×14000 file, a square-box request of 8192×8192 returns a stretched bitmap. Neither side is then larger than that target, so a fallback that only checks size does nothing. The decode therefore reads the file header first and sizes the resize from that header. If the header cannot be read, the decode does not pass both resize fields from the recorded size. It decodes without those fields and draws the bitmap down with one scale from the bitmap's own size. That path can allocate the full scan, and Phase 3 still measures the peak.

The stored frame size is not always the size `createImageBitmap` returns. EXIF orientation values 5 through 8 swap width and height. A webview may apply that tag or ignore it, and JPEG, PNG, and WebP do not behave the same way in every engine. The current decode passes no resize options, so the page keeps whatever aspect that webview returns. Sizing both resize fields from the stored frame can stretch a page the webview has already turned. A stored 10000×14000 JPEG with orientation 6 can decode today with the sides swapped. A resize request computed from 10000×14000 would then stretch it. The size check after decode does not catch that stretch, because both sides already match the request. Orientations 5 through 8 therefore return null from the header reader, and the decode uses the unreadable-header path above. That keeps the aspect the current decode shows, whichever way the webview treats the tag. The decode does not pass `imageOrientation: "none"`. Current engines can still apply the tag for that value, and the page must keep the orientation the current decode shows. Ingest already rewrites a display file whose orientation is not 1, so a newly imported book should not take this path. The loader does not check orientation, so the reader still handles the tag.

Page 1 still decodes with `decodeRaw`, because the page box is not known yet. The allowance uses the budget and GPU height from "The allowance", not the current window's `texH`. The current texture height on the compose target is the paint size. It is not the decode allowance.

### Peak memory

The backlog item exists so a huge scan does not spike memory. `createImageBitmap` resize makes the returned bitmap smaller. It does not, by itself, prove that the decoder never allocated the full scan.

Current Chromium `image_bitmap.cc` decodes the frame with `DecodeFrameBufferAtIndex` and scales afterward. Current WebKit `ImageBitmap` reads the image at its stored size and draws that into the resized buffer. Those sources are the reason this plan does not treat the resize option as the whole memory fix. The app's own webviews still have to be measured: WKWebView, WebView2, and WebKitGTK.

Phase 3 records that measurement. The memory goal is met only when the peak allocation for an oversized page is below the current full-scan peak. If a webview's peak stays at the full-scan size, the reader must get a smaller image without decoding the full scan in the webview. The chosen fallback is a host decode: Rust reads the saved page and returns the smaller image. The saved file stays unchanged.

A host decode that allocates the full scan and then scales it moves the spike from the webview to the host. That does not meet the memory goal. The OCR input step already decodes a large JPEG at a reduced DCT scale. A host decode for this plan has to bound the allocation for JPEG, PNG, and WebP. Phase 3 records the process peak, and it records whether each of those formats was decoded at the capped size. If a format cannot avoid the full allocation, that limit is written in this plan. The Phase 3 memory item stays open for that format, and the plan stays active and is not marked complete or archived. The plan is marked complete, and then archived, only when the memory goal is met for JPEG, PNG, and WebP. The Active plans row in `to_do.md` is this plan's row. It is removed when the plan leaves the active set: archived, abandoned, or deferred. The fallback is part of this plan only when the measurement shows the spike remains. It is not built on a guess. The host command is designed after that measurement, not before it.

### Phase 3 measurement method (2026-12-28)

The reusable harness lives in `scripts/`: `measure-webview-memory.py` (CLI and runners), `webview_memory.py` (config, fixture generator, static server), `webview_memory_stub.js` and `webview_memory_worker_shim.js` (page/worker instrumentation), `webview_memory_wk_harness.swift` and `webview_memory_webkitgtk_harness.py` (webview host drivers), and `webview_memory_webkitgtk.Dockerfile`. Generated fixtures and run artifacts stay in a gitignored scratch directory; only the harness, method, and results are committed. Build the production frontend twice with the same Node/Vite install: capped branch and pre-cap baseline `167e454`. A small static HTTP server serves each build at `/`, its fixture files at same-origin `/fixtures/<book>/<file>`, and the SPA fallback. The WKWebView host is a minimal Swift/AppKit executable compiled with `swiftc` from `scripts/webview_memory_wk_harness.swift` that loads `http://127.0.0.1:<port>/` in a fresh `WKWebView` with a fixed 1280×820 window. A `WKUserScript` injected at document start supplies the Tauri stub API shape (`last_book`, `save_progress`, `close_book`, event stubs, `convertFileSrc`); its `convertFileSrc` returns the same-origin `/fixtures/...` URL defined by this server, not the Vite `/@fs/` URL in `scripts/reader-shots.mjs`. The server verifies each served fixture's SHA-256 against the generated file. This runs the real reader engine, worker decoder, `decodeCap`, and prefetch path in the system WKWebView.

The page script wraps `fetch`, `createImageBitmap`, `Worker.postMessage`, worker replies, and `OffscreenCanvas.transferToImageBitmap`; the server prepends the same read-only instrumentation shim to the served worker bundle for both builds so worker `createImageBitmap` options, returned dimensions, errors, and worker fetches are reported to the page script. Worker-path runs are valid only when the worker `ready` reply reports `ok: true`, each expected target page was decoded by the worker with no worker error or fallback, and the expected worker page replies arrived (0 for main-thread/EXIF, 1 for worker isolated, 7 for prefetch; `workerPages`). The main-thread isolated and EXIF runs do not require worker readiness (a webview without worker pieces legitimately uses main-thread decoding); record whether the worker was available and which path decoded each page, and label main-thread and worker measurements separately. Each run also records whether resize options were passed, the returned bitmap sizes, and any canvas scale output.

Normal fixtures use exact stored aspect 1.4: oversized 10000×14000 (full RGBA about 560 MB; allowance 5852×8192 and target 5851×8192 on a non-limiting GPU) and under-allowance 4000×5600 (about 89.6 MB, unchanged). For each of JPEG, PNG, and WebP: an isolated main-thread book is one page containing that target; an isolated worker book is two pages, a 1000×1400 same-aspect anchor as page 0 and the target as page 1, opened at spread 0 so the anchor is main-thread and page 1 is prefetched by the worker (the small anchor is included in both builds and formats); a prefetch book is 12 pages of the oversized format, opened at spread 0 and turned twice with the right arrow to spread 2; and a separate EXIF case is a one-page raw 10000×14000 JPEG with orientation 6 (stored aspect 1.4; displayed sides may swap when the webview applies the tag). The EXIF case bypasses ingest's orientation rewrite, must show no resize options and full-size decoded dimensions followed by canvas scaling, and is recorded separately from the normal capped-vs-full comparison.

A run settles explicitly: the page is ready (`.reader__canvas[data-ready=true]`, the indicator names the expected page range, and `data-turning=false`), the expected distinct fixture page fetches, decode completions, and worker page replies have finished (1 page / 0 worker pages for main-thread isolated; anchor plus target = 2 pages / 1 worker page for worker isolated), no decode or fetch is in flight, and 1 s has passed with no new work. The prefetch book opens at spread 0: the reader must settle at spread 0 (indicator `page 1 of 12`, 4 loaded pages, 3 worker page replies), then receive ArrowRight and settle at spread 1 (indicator `pages 2–3 of 12`, 6 loaded pages, 5 worker replies), then receive ArrowRight and settle at spread 2 (indicator `pages 4–5 of 12`, 8 loaded pages, 7 worker replies). The turn driver waits for `data-turning=true` or the next spread's indicator during each turn, then waits for `data-turning=false` and the expected spread before the next turn. Slots at spread 2 are `[4,5,3,6,7,2,8,1]`; slot maps to page index `slot - 1`, so slot 1 is page 0 (main thread) and slots 2–8 are pages 1–7 in the worker: 8 distinct pages total, not page 8. This exercises turn-triggered prefetch with existing textures. Only after the final settle is the lifetime peak read, while the harness stays alive; the peak covers the initial open and both turns. On macOS record the `com.apple.WebKit.WebContent` PID created for that harness instance (by before/after PID snapshot, excluding pre-existing WebContent processes), observe new WebContent processes during the run and require that exactly one appeared and is still alive for the measurement so another app's process cannot supply the peak, and record its exact lifetime peak physical footprint from `proc_pid_rusage` (`ri_lifetime_max_phys_footprint`), cross-checked against `Physical footprint (peak)` from `vmmap -summary` (which rounds to 0.1G above 1G); record the host app and GPU/Networking footprints separately, outside the webview pass/fail. Record macOS/WebKit versions and User-Agent, fixed viewport, actual devicePixelRatio, page-box aspect, `MAX_TEXTURE_SIZE` (read from the app's WebGL context via an injected `getParameter` wrapper plus a standalone query), decode target, returned dimensions, and path taken. Run each macOS case 3 times in fresh processes, alternating baseline and capped, and report every run, the median, and min/max; the memory goal is met only when the capped peak is below the full-decode peak in every repeat and the full-scan allocation is actually avoided.

For WebKitGTK, use the same served frontend, fixtures, stub, and worker instrumentation in a WebKitGTK webview inside a Docker Ubuntu 24.04 container (2 CPUs, 4 GB VM; local SonarQube containers stopped for the run) under Xvfb with `LIBGL_ALWAYS_SOFTWARE=1` and Mesa llvmpipe (`scripts/webview_memory_webkitgtk_harness.py` using WebKit2GTK 2.52.6). The container reaches the host static server through a forwarded port; fixture SHA-256 checks still apply. Identify the container's `WebKitWebProcess` PID by its `/proc/<pid>/status` Name after the fresh view starts, record `/proc/<pid>/status` `VmHWM` (peak RSS, not the same metric as macOS physical footprint), and record `MAX_TEXTURE_SIZE` via the same WebGL wrapper. Label it a container/software-GL measurement, run one repeat per case because of the container's 2 CPUs/4 GB memory, and compare capped vs full only within WebKitGTK. WebView2 requires a Windows host, which this machine does not have; its items remain open and the plan stays active. If a measured capped peak is not below the full-decode peak for a format, record it here and leave the host-decode decision open rather than adding the host decode on a guess.

### Phase 3 results (2026-12-28)

macOS WKWebView: macOS 27.2.1, Apple M5 Max; User-Agent `Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)`; viewport 1280×820, DPR 1; `MAX_TEXTURE_SIZE` 16384; page-box aspect 1.4; oversized target 5851×8192. Each value is MiB as median (min–max) of 3 fresh-process runs; `Physical footprint (peak)` from `vmmap` agreed within its 0.1G rounding. Instrumentation confirmed capped oversized runs passed `createImageBitmap` resize `{5851, 8192}` and returned 5851×8192 in both paths; worker runs had `ready ok: true` and the expected page replies (1 for worker isolated, 7 for prefetch). Under-allowance runs passed no resize options and returned 4000×5600. The EXIF orientation-6 run passed no resize options, returned 14000×10000 (the webview applied the orientation tag), then scaled on a canvas to 9688×6920. The open-and-turn prefetch rows were run with the WKWebView window visible and the screen unlocked so each turn could run and settle at spreads 0, 1, and 2.

| Case | Full-decode peak | Capped peak |
|---|---:|---:|
| main-over-jpg | 1152.7 (1152.6–1153.4) | 1116.2 (1116.1–1117.8) |
| main-over-png | 1152.8 (1151.9–1152.9) | 1109.1 (1105.5–1113.5) |
| main-over-webp | 1152.2 (1152.2–1152.6) | 1114.3 (1113.8–1114.8) |
| worker-over-jpg | 1165.4 (1165.2–1167.6) | 1167.2 (1166.4–1172.1) |
| worker-over-png | 1163.5 (1162.6–1168.4) | 1163.7 (1163.6–1164.2) |
| worker-over-webp | 1163.7 (1162.8–1163.8) | 1163.5 (1163.3–1164.3) |
| main-under-jpg | 259.5 (258.5–259.7) | 259.1 (257.9–260.4) |
| main-under-png | 258.3 (256.0–261.4) | 258.9 (258.5–259.8) |
| main-under-webp | 258.2 (257.4–261.7) | 260.2 (259.6–260.2) |
| worker-under-jpg | 269.7 (267.7–272.3) | 274.3 (271.5–274.5) |
| worker-under-png | 276.8 (267.6–277.0) | 270.3 (270.0–274.5) |
| worker-under-webp | 273.8 (267.7–275.0) | 272.0 (271.3–275.5) |
| prefetch-jpg (open + 2 turns) | 1277.3 (1178.2–1716.0) | 1343.6 (1342.1–1346.1) |
| prefetch-png (open + 2 turns) | 1214.5 (1200.4–1699.3) | 1337.3 (1335.8–1346.2) |
| prefetch-webp (open + 2 turns) | 1214.8 (1214.6–1244.1) | 1341.5 (1341.3–1347.4) |
| exif-jpg | 1157.2 (1155.0–1161.6) | 1374.2 (1373.5–1375.5) |

Paired peaks by repeat (full/capped MiB), so the every-repeat rule can be checked:

| Case | Repeat 1 | Repeat 2 | Repeat 3 |
|---|---|---|---:|
| main-over-jpg | 1153.4/1117.8 | 1152.6/1116.1 | 1152.7/1116.2 |
| main-over-png | 1152.8/1109.1 | 1151.9/1105.5 | 1152.9/1113.5 |
| main-over-webp | 1152.6/1113.8 | 1152.2/1114.3 | 1152.2/1114.8 |
| worker-over-jpg | 1167.6/1172.1 | 1165.2/1166.4 | 1165.4/1167.2 |
| worker-over-png | 1168.4/1163.6 | 1163.5/1164.2 | 1162.6/1163.7 |
| worker-over-webp | 1163.7/1163.5 | 1162.8/1163.3 | 1163.8/1164.3 |
| prefetch-jpg | 1277.3/1346.1 | 1178.2/1342.1 | 1716.0/1343.6 |
| prefetch-png | 1699.3/1335.8 | 1200.4/1346.2 | 1214.5/1337.3 |
| prefetch-webp | 1214.8/1341.3 | 1214.6/1347.4 | 1244.1/1341.5 |
| exif-jpg | 1155.0/1373.5 | 1157.2/1375.5 | 1161.6/1374.2 |
| main-under-jpg | 259.7/260.4 | 259.5/257.9 | 258.5/259.1 |
| main-under-png | 261.4/259.8 | 256.0/258.5 | 258.3/258.9 |
| main-under-webp | 258.2/259.6 | 261.7/260.2 | 257.4/260.2 |
| worker-under-jpg | 267.7/274.3 | 269.7/271.5 | 272.3/274.5 |
| worker-under-png | 277.0/270.3 | 276.8/274.5 | 267.6/270.0 |
| worker-under-webp | 267.7/271.3 | 275.0/272.0 | 273.8/275.5 |

WKWebView still reaches the full-scan order of memory for one oversized page: capped peaks are 1109–1117 MiB on the main thread (only 32–44 MiB, 3–4%, below full) and 1163–1167 MiB in the worker (equal to or up to 2 MiB above full, not below it in every repeat), while the scan's RGBA is about 534 MiB and the capped bitmap would be about 182 MiB. The peak therefore still contains the full-scan decode allocation, and the worker path does not satisfy the below-full rule. The open-and-turn prefetch capped peak is not below full: capped medians are 1337.3–1343.6 MiB, while full-decode medians are 1214.5–1277.3 MiB (full-decode has one 1699.3/1716.0 outlier). Capped exceeds full in 7 of 9 paired repeats. The peak is still well above the capped bitmap size (about 182 MiB), so the full-scan allocation remains; the memory goal is not met. The under-allowance controls are unchanged within run noise (about 258–277 MiB). The EXIF fallback is higher when capped (1374 vs 1157 MiB) because it decodes the full scan and then scales it. The memory goal is not met on WKWebView; the host-decode fallback is required before the plan can complete.

WebKitGTK (Ubuntu 24.04 aarch64 Docker container, 2 CPUs, 4 GB memory; WebKitGTK 2.52.6; Xvfb, Mesa llvmpipe, `LIBGL_ALWAYS_SOFTWARE=1`; viewport 1280×820, DPR 1; `MAX_TEXTURE_SIZE` 16384; page-box aspect 1.4). Values are one fresh-process run in MiB, `VmHWM` (peak RSS, not directly comparable with macOS physical footprint); no 3-repeat median is claimed for this container-limited measurement. The isolated worker runs and the completed capped `prefetch-jpg`/`prefetch-png` runs confirmed worker `ready ok: true` and the expected page replies; failed prefetch attempts that lost the worker were discarded rather than recorded as clean peaks.

| Case | Full-decode `VmHWM` | Capped `VmHWM` |
|---|---:|---:|
| main-over-jpg | 2079.9 | 1725.4 |
| main-over-png | 2078.4 | 1726.0 |
| main-over-webp | 2080.1 | 1726.0 |
| worker-over-jpg | 2132.3 | 1728.0 |
| worker-over-png | 2134.2 | 1731.5 |
| worker-over-webp | 2660.9 | 2262.3 |
| main-under-jpg | 731.7 | 671.7 |
| main-under-png | 731.3 | 733.2 |
| main-under-webp | 669.2 | 669.6 |
| worker-under-jpg | 766.3 | 758.6 |
| worker-under-png | 730.3 | 725.6 |
| worker-under-webp | 810.5 | 811.4 |
| prefetch-jpg | WebProcess exited | 3212.3 |
| prefetch-png | WebProcess exited | 3123.5 |
| prefetch-webp | WebProcess exited | WebProcess exited |
| exif-jpg | 2078.3 | 2987.0 |

WebKitGTK's isolated capped peaks are about 15–19% lower than full (roughly 350–400 MiB lower), while `VmHWM` includes WebProcess and software-GL overhead: the under-allowance controls sit near 670–810 MiB. That reduction is consistent with the cap taking effect, but these single container runs cannot separate retained full-scan decode memory from process overhead, so they do not establish whether WebKitGTK avoids the full-scan allocation; the WebKitGTK host-decode decision stays open pending a real Linux desktop and repeated runs. The under-allowance main-under-jpg difference of 60 MiB in one run is uncharacterized, not proof of either noise or a build difference. Baseline prefetch for all three formats and capped WebP prefetch saw `WebKitWebProcess` exit during the run in the 4 GB VM (no kernel OOM log was captured, so the cause is not established); a real Linux desktop with more memory is still needed for a clean prefetch comparison. EXIF capped is higher than full (2987 vs 2078 MiB), matching the full-decode-plus-scale fallback. The host-decode item stays open and the plan stays active.

WebView2 (2026-12-31; Windows 11 Pro 10.0.26300, ARM64, 8 GB RAM; WebView2 runtime 159.0.4402.78; viewport 1280×820, DPR 1; `MAX_TEXTURE_SIZE` 16384). Values are the renderer process's `PeakWorkingSet64` (peak working set, which includes shared pages; compare only within WebView2) in MiB, as median (min–max) of 3 fresh-process runs. All 96 runs passed validation. A check of the recorded data found exactly one renderer in every run, attributed by its per-run user-data folder. Every `main-over` and `worker-over` run returned 5851×8192 when capped and 10000×14000 at baseline. Every EXIF orientation-6 run passed no resize options and returned 14000×10000; the capped build then scaled that on a canvas to 9688×6920, and the baseline did not.

| Case | Full-decode peak | Capped peak |
|---|---:|---:|
| main-over-jpg | 1680.4 (1677.8–1680.6) | 968.6 (967.4–968.7) |
| main-under-jpg | 332.2 (331.9–335.0) | 332.1 (331.6–334.3) |
| worker-over-jpg | 1691.2 (1688.8–1691.3) | 985.1 (982.3–985.1) |
| worker-under-jpg | 343.1 (343.0–343.2) | 343.2 (343.0–346.1) |
| prefetch-jpg (open + 2 turns) | 2935.4 (2931.6–2938.0) | 2115.6 (2114.6–2118.3) |
| main-over-png | 1678.0 (1677.9–1678.0) | 968.2 (968.1–970.9) |
| main-under-png | 332.7 (331.8–334.5) | 334.9 (331.9–335.5) |
| worker-over-png | 1688.5 (1688.1–1688.6) | 981.6 (981.6–984.3) |
| worker-under-png | 343.1 (343.0–346.3) | 346.0 (345.9–346.0) |
| prefetch-png (open + 2 turns) | 2935.6 (2891.2–2937.1) | 2114.1 (2113.8–2114.8) |
| main-over-webp | 1678.4 (1678.2–1681.6) | 968.7 (968.6–968.8) |
| main-under-webp | 331.7 (331.7–332.6) | 332.2 (332.0–332.4) |
| worker-over-webp | 1689.3 (1689.3–1692.1) | 982.5 (982.4–985.2) |
| worker-under-webp | 343.4 (343.4–343.5) | 343.5 (343.5–346.1) |
| prefetch-webp (open + 2 turns) | 2939.5 (2936.8–2939.6) | 2117.7 (2114.7–2117.9) |
| exif-jpg | 1680.4 (1677.8–1680.5) | 1143.6 (1141.6–1144.2) |

The capped peak is below the full-decode peak in every repeat of every oversized case: about 42% lower for isolated pages, 28% for prefetch, and 32% for EXIF. The under-allowance controls are unchanged. The full-scan allocation still appears to remain: isolated capped peaks are about 640 MiB above the under-allowance controls, while the capped bitmap itself is only about 183 MiB; the difference is consistent with the 534 MiB full scan being decoded first and then scaled. This is inferred from process peaks, not from an allocation trace. The memory goal also requires avoiding that allocation, so it is not met on WebView2.

The renderer figure understates the capped EXIF fallback: its GPU process peaked at 2607.6 (2607.5–2607.7) MiB, against 115.6 (114.2–116.1) MiB at baseline, so the fallback adds a much larger GPU-process spike than it saves in the renderer. The machine had about 3 GB free before the runs, so memory trimming could have lowered the heaviest peaks (prefetch).

### Phase 3 follow-ups (2026-12-31)

In order. The feasibility probe is built and its results are recorded below; the Tauri command, EXIF decision, and WebKitGTK prefetch are still open.

1. **Host-decode feasibility test.** Before designing the Tauri command, show for each format whether Rust can return the capped image without holding the full scan. Use the 10000×14000 fixtures with the 5851×8192 target, and record the host process peak. The probe is designed in "Host-decode feasibility design" and its results are in "Host-decode feasibility results" below.
   - PNG: most likely to work, because the `png` crate can decode row by row into a streaming downscale.
   - JPEG: `jpeg-decoder` scales only in 1/8, 1/4, and 1/2 steps. Half size is 5000×7000, below the target, so the existing "at or above the target" rule in `src-tauri/src/ocr/input.rs` would pick full size. Test the pinned `zune-jpeg` scanline session named in the design below; if it cannot stream full-size rows, either accept fewer pixels than the 4× allowance (an owner decision) or find another decoder.
   - WebP: highest risk. Check whether the `image` crate's decoder can avoid the full-frame allocation. If it cannot, record that limit here, as "Peak memory" requires.
2. **EXIF orientation 5–8 fallback.** Include rotated JPEGs in the host-decode design. On WebView2 the capped fallback raises the GPU process peak from about 116 to 2608 MiB, and on WKWebView and WebKitGTK it raises the web process peak. Decide whether to skip the cap for these pages until the host decode ships; that removes the spike but gives up the lower WebView2 renderer peak (1144 vs 1680 MiB).
3. **WebKitGTK prefetch.** Rerun the matrix with 3 repeats on a real Linux desktop with more than 4 GB of memory. This does not block items 1 and 2.

### Host-decode feasibility design (2027-01-01)

Decide, per format, whether a Rust host decode can produce the capped image from the
10000×14000 fixture without holding the full decoded scan, and record the host process peak.
This is a measurement before a host-decode design; no Tauri command or reader change is part
of it. The probe runs on macOS and Linux; Windows/WebView2 is out of scope.

- **Fixtures and target.** Use the `oversized.jpg`, `oversized.png`, and `oversized.webp`
  fixtures generated by `scripts/webview_memory.py` (ImageMagick 10,000×14,000, quality 75
  for JPEG/WebP, PNG24 for PNG) into the generator's gitignored default `sources/`
  directory. They are not committed:
  regenerate them with `generate_fixtures()` (or the Phase 3 `prepare` step) before the probe,
  and record each file's SHA-256 in the results. Record the actual codec parameters too
  (baseline/progressive, color type, lossy/lossless); the generator does not pass
  `-interlace`, so verify the JPEG is baseline before measuring. The capped target is
  5851×8192. Generated probe output and logs stay in a gitignored scratch directory.
- **Probe shape.** Add one committed dev-only Rust example under
  `src-tauri/examples/host_decode_probe/` (`main.rs` and `support.rs`), using existing crate
  dependencies, taking
  `--format`, `--path`, `--input`, and `--target`, and producing the capped pixel buffer plus
  a JSON result. `--path` selects one candidate per run (`full`, `png-row-stream`,
  `jpeg-dct-half`, `jpeg-zune-scanline`, `webp-image`); `full` decodes through the `image`
  crate's default full-frame decoder for the format. Each run measures one candidate in a
  fresh process because peak RSS is a process-wide high-water mark and cannot be split across
  candidates in one run. Run each candidate 3 times and report median (min–max), matching the
  Phase 3 method. Record the host architecture/RAM, the selected path and output dimensions,
  peak process RSS from the OS (`/usr/bin/time -l` on macOS, `/usr/bin/time -v` on Linux), and
  peak live heap by a counting global allocator in the probe; the allocator counts Rust
  allocations, so any C-library codec allocations are covered only by RSS. Include the
  compressed input bytes and the capped output buffer in the measurement; this is a
  decode-feasibility probe, not the final Tauri command or an encoder benchmark. The example
  is committed dev-only code, not shipped, and stays through Phase 3; remove it when the plan
  is archived unless the host-decode work promotes it. CI's
  `cargo clippy --all-targets -- -D warnings` lints it, so the complexity limit (15) and
  file-size caps apply.
- **Format paths.**
  - **PNG:** stream decoded rows through the `png` crate into a row-streaming downscale that
    writes the 5851×8192 output buffer, without materializing the full source image.
    Measure this path (`png-row-stream`) and the full-decode baseline (`full`).
  - **JPEG:** measure the full-decode baseline (`full`), the existing `jpeg-decoder` 1/2
    DCT-scale path (`jpeg-dct-half`, 5000×7000, below the 5851×8192 target), and the pinned
    `zune-jpeg` 0.5 scanline session (`jpeg-zune-scanline`: `JpegDecoder::scanline_output` →
    `ScanlineDecodeSession::read_scanlines`), which streams full-size converted rows. The
    fixture is baseline; the later host-decode design must confirm that session's progressive
    behavior. If the scanline session cannot produce the target, record the peaks and leave
    the choice between accepting fewer pixels than the 4× allowance or finding another
    decoder as an owner decision.
  - **WebP:** measure the full-decode baseline (`full`) and the `image` crate's WebP decoder
    (`webp-image`: `image::codecs::webp::WebPDecoder`, the pinned `image-webp` 0.2 codec,
    reached without a new dependency). If the pinned decoder must allocate the full frame,
    record that limit and its peak rather than adding a new dependency.
- **Decision rule.** Pass means both peak RSS and peak live heap for the candidate are at
  least 25% below the full-decode baseline from the same fixture, and within 1.25× of the
  expected floor (input bytes + capped output buffer, about 137 MiB RGB or 183 MiB RGBA, plus
  working rows). A streaming candidate also records an output checksum compared against the
  full-decode baseline downscaled with the same filter, so a pass means the buffer is both
  bounded and correct. Otherwise record a format limit; a below-target path is recorded
  separately so it is not mistaken for the 4× allowance.
- **Output.** Add a "Host-decode feasibility results" table to this plan with fixture hash,
  codec parameters, candidate path, output size, checksum, peak RSS, peak live heap, and
  pass/limit per format, then tick the Phase 3 checklist item "Run the host-decode
  feasibility test for JPEG, PNG, and WebP". EXIF orientation 5–8, the Tauri command, and
  reader wiring remain out of scope until these results are recorded.

### Host-decode feasibility results (2027-01-02)

Host: macOS 27.2.1 (build 26B131), arm64 Apple M5 Max, 128 GiB RAM. Fixtures were
regenerated with `scripts/webview_memory.py`'s `generate_fixtures()` and are not committed:

- `oversized.jpg` — SHA-256 `71a19ccf1b8ae7b6baacb2ce761062d1318a87195a545ae72c335f7720e0e02a`;
  JPEG, 10000×14000, baseline (non-interlaced), 8-bit sRGB, quality 75.
- `oversized.png` — SHA-256 `d06c943c9d6088fa90f104f8e6ab142874817bd3ff8063d70af461b4a2ca3739`;
  PNG, 10000×14000, 8-bit truecolor, non-interlaced.
- `oversized.webp` — SHA-256 `cf9240f957a1d340b6b19dc8e0a5a3e4a4e822df9548bec83bdf93c1c9d51f0b`;
  WebP, 10000×14000, lossy VP8, 8-bit sRGB truecolor, non-interlaced.

Target 5851×8192. Each row is the median (min–max) over 3 fresh processes of the built
release binary (`target/release/examples/host_decode_probe`), using the probe's nearest
resample. Heap is the counting allocator's peak live heap; RSS is `/usr/bin/time -l`'s
maximum resident set size (peak memory footprint tracked RSS within 2 MiB). Raw logs remain
in the gitignored Phase 3 scratch directory. All heap and RSS values were identical across the
3 repeats except JPEG dct-half RSS, whose range is shown.

| Format | Candidate path | Output | Peak heap MiB | Peak RSS MiB | Checksum vs full | Result |
|---|---|---|---|---|---|---|
| JPEG | `full` | 5851×8192 | 538.5 | 544.1 | reference | baseline |
| JPEG | `jpeg-zune-scanline` | 5851×8192 | 140.2 | 143.2 | matches | pass |
| JPEG | `jpeg-dct-half` | 5000×7000 | 151.1 | 168.8 (168.7–170.7) | differs | below target, recorded separately |
| PNG | `full` | 5851×8192 | 538.1 | 541.0 | reference | baseline |
| PNG | `png-row-stream` | 5851×8192 | 137.9 | 140.4 | matches | pass |
| WebP | `full` | 5851×8192 | 622.4 | 753.8 | reference | baseline |
| WebP | `webp-image` | 5851×8192 | 622.4 | 753.8 | matches | limit: full frame required |

Distinct output checksums (SHA-256 over `width.to_le_bytes() || height.to_le_bytes() || RGB
bytes`; matching rows share a checksum):

- JPEG 5851×8192 (`full`, `jpeg-zune-scanline`): `9e195c74f655572a22435dbf235d4731fc2a9e06558d91e87bb174d8b9f963a1`
- JPEG 5000×7000 (`jpeg-dct-half`): `b770d5c0ec3a34dd97daf7620623edc007ec9269874d45d39cc4a66e5683e4bc`
- PNG 5851×8192 (`full`, `png-row-stream`): `bf41ddaaa620d6b2522f806bf13518c9701eca2e0a1affb36f0f32ea03b1a5b7`
- WebP 5851×8192 (`full`, `webp-image`): `0575a1c60aa18984f7e119ecefba5f8e586659dc3ef76df4f60e2d5d9be0ec50`

- **PNG passes.** `png-row-stream` holds only the 5851×8192 output and row state: peak heap
  137.9 MiB and RSS 140.4 MiB, 74% below the 538.1/541.0 MiB full-decode baseline and within
  the 1.25× output-floor margin. Output size and SHA-256 match the full baseline.
- **JPEG passes at the target with the pinned stack.** `jpeg-zune-scanline` streams full-size
  converted rows: heap 140.2 MiB and RSS 143.2 MiB, 74% below the 538.5/544.1 MiB baseline,
  with matching output and checksum. The earlier owner decision between fewer pixels and
  another decoder is no longer needed for baseline JPEG; the later host-decode design must
  confirm the scanline session's progressive behavior. `jpeg-dct-half` produces only
  5000×7000 (below target) at heap 151.1 MiB and is recorded separately, not as a pass.
- **WebP is a format limit with the pinned decoder.** `webp-image` matches the full baseline
  (heap 622.4 MiB, RSS 753.8 MiB, checksum equal), so `image-webp` 0.2.5 allocates the full
  frame and cannot meet the host-decode memory goal. The WebP-side host-decode decision stays
  open; a different decoder or accepting the full-frame cost is an owner decision.

### Alternatives considered

| Option | Why not chosen |
|---|---|
| Decode at the current texture size, about 2048 pixels tall | A later 4× view would only have the pixels of today's texture, and would look soft. |
| Cap ingest and rewrite display images | Existing books stay large, and a rewritten display image throws away pixels the saved page should keep for a later zoom past 4×. |
| Refuse pages over the allowance | A large scan should still open. |
| Trust `createImageBitmap` resize as the memory fix | Current Chromium and WebKit scale after a full decode. The measurement decides whether a host decode is required. |
| Build deep zoom now and decode tiles | That is the M7 feature. This plan only leaves pixels for about 4×. |
| Measure the allowance from `TEX_HEIGHT_MAX` alone | A landscape page box is budget-limited below 2048, and a small GPU can lower the texture further. A flat 2048 allowance would keep more pixels than 4× the texture that reader can build. |

## Proposed file changes

```
src/features/reader/engine/decodeSize.ts          — `ZOOM_ALLOWANCE` and the pure target size
src/features/reader/engine/decodeSize.test.ts     — size-rule tests
src/features/reader/engine/imageHeader.ts         — bounded JPEG, PNG, and WebP header size and orientation
src/features/reader/engine/imageHeader.test.ts    — header formats, orientation, truncation, and the byte cap
src/features/reader/engine/decode.ts              — cap the main-thread decode
src/features/reader/engine/decode.test.ts         — resize options, fallback, abort close
src/features/reader/engine/workerCore.ts          — cap the worker decode
src/features/reader/engine/workerCore.test.ts     — worker uses the same cap
src/features/reader/engine/decodeWorker.ts        — pass resize options through
src/features/reader/engine/decoderClient.ts       — send maxTex on the worker request
src/features/reader/engine/decoderClient.test.ts  — worker request carries maxTex
src/features/reader/engine/pageTextures.ts        — compose target carries the host maxTex
src/features/reader/engine/pageTextures.test.ts   — host and target fixtures include maxTex
src/features/reader/engine/engine.ts              — read maxTex before page 1, and supply it to the texture host
docs/adr/0001-flipbook-engine.md                  — decoding note states the cap and the 4× allowance
```

A host decode, if Phase 3 requires it, adds a Tauri command and changes the reader fetch for an oversized page. Those files are named in the Phase 3 note after the measurement, not before. The Phase 3 measurement itself adds no production files; its harness code lives in `scripts/` and the dev-only host-decode probe in `src-tauri/examples/host_decode_probe/`; generated fixtures/run artifacts stay in a gitignored scratch directory, while the results and method are committed in this plan.

## Phases & checklist

### Phase 1: Size rule

- [x] Add `ZOOM_ALLOWANCE = 4` and a pure function that returns the decode size for a page, given the page width and height, the page-box aspect, and `maxTex`. The decode paths pass the size the header reader returns.
- [x] Keep `ZOOM_ALLOWANCE` as the only place the allowance factor is written. The size rule and its tests read that constant.
- [x] Leave a scan unchanged when it already fits the allowance box. Never return a size larger than the source. Never crop.
- [x] Use page 1's own aspect when the book box is not known yet.
- [x] Unit-test the table in "The allowance", a letterboxed page whose aspect differs from the box, and a page already smaller than the allowance. Derive the expected allowance from `ZOOM_ALLOWANCE`.
- [x] Unit-test a second allowance value and show that the decode size follows it.
- [x] Unit-test a landscape box whose budget height is below 2048, and a GPU limit that lowers the allowance further.
- [x] Unit-test both mixed-aspect PDF rows: page-box aspect 0.125, and page-box aspect 8, each with a 2000×4000 page that meets the PDF import limits and still scales to the allowance.
- [x] Pass `maxTex` into the size rule. Leave the current display height out of the allowance.

### Phase 2: Both decode paths

- [x] `decodeRaw` and `decodePage` request the capped size and keep the whole page.
- [x] The worker reads the file header and applies the same cap before `paintPage`. The resize target does not come from the recorded width and height.
- [x] `imageHeader.ts` returns the stored size for JPEG, including a frame header after a large APP segment, for PNG IHDR, and for WebP VP8, VP8L, and VP8X, when orientation is missing or is 1 through 4. It reads that orientation from JPEG APP1, PNG `eXIf`, and WebP `EXIF`. Orientation 5 through 8, a tag outside 1 through 8, a truncated or malformed header, and a header past the byte cap return null.
- [x] If the bitmap is still larger than the target, draw it down on a canvas or `OffscreenCanvas` and close the oversized bitmap. Do not scale it with a second `createImageBitmap` resize.
- [x] An abort during decode still closes the bitmap.
- [x] Page 1's aspect, used for the book box, stays the aspect of an unresized decode within the integer rounding of the capped size.
- [x] Tests cover a page under the cap, a page over the cap, a webview that ignores the resize options, and the abort close.
- [x] If the resize request rejects, decode without the resize options, scale with one factor, and still open the page. Cover that fallback in `decode.test.ts` and `workerCore.test.ts`.
- [x] If the allowance-sized bitmap cannot be allocated, pass the full decoded bitmap to the existing compose path and still open the page. If the full decode rejects, the page fails as it does today. Cover the allocation failure and the abort close on that path.
- [x] Tests cover a recorded size that disagrees with the file. The decoded bitmap keeps the file aspect and stays inside the allowance. A 10000×14000 file recorded as 10000×10000 does not decode to a square.
- [x] Tests cover an oversized JPEG with EXIF orientation 6. The decoded bitmap keeps the same aspect as `createImageBitmap` with no resize options, and it does not stretch. The same check covers a PNG `eXIf` orientation of 6 and a WebP `EXIF` orientation of 6.
- [x] Read `MAX_TEXTURE_SIZE` before the page 1 decode, put `maxTex` on the compose target, and send that `maxTex` on the worker request. Cover the target in `pageTextures.test.ts` and the request in `decoderClient.test.ts`.
- [x] Name the ignore-resize test in `decode.test.ts` and `workerCore.test.ts`.

### Phase 3: Peak memory

- [x] On WKWebView, for each of JPEG, PNG, and WebP, decode one scan larger than the allowance and one scan under it. Record the webview memory peak for the current full decode and for the capped decode. Results are in "Phase 3 results (2026-12-28)".
- [x] On WKWebView, open and turn each oversized JPEG, PNG, and WebP book from spread 0 through spread 2 so turn-triggered prefetch runs with existing textures and up to eight distinct page loads. Record that peak for the current full decode and for the capped decode, the page-box aspect, and the GPU `maxTex`. Recorded above; the memory goal is not met because the full-scan allocation remains.
- [x] Repeat those measurements on WebView2. Recorded above.
- [ ] Repeat those measurements on WebKitGTK. WebKitGTK isolated runs are recorded above in a 4 GB Docker container (prefetch baseline for all formats and capped WebP saw `WebKitWebProcess` exit during the run in the 4 GB VM; no kernel OOM log was captured); the prefetch comparison keeps this open.
- [x] On each of those webviews, decode one oversized JPEG with EXIF orientation 6 that did not go through ingest's orientation rewrite. Record the peak. All three are recorded above. That page uses the full-decode fallback.
- [ ] If a webview still peaks at the full-scan allocation, add the host decode for oversized pages, using the same size rule, and measure again. WKWebView results show a remaining full-scan-order peak; the WebKitGTK container results are inconclusive and need a real Linux desktop; WebView2 results are also consistent with a remaining full-scan allocation; the host decode is not built, so this stays open.
- [ ] Record the isolated and prefetch results for JPEG, PNG, and WebP on WKWebView, WebView2, and WebKitGTK in this plan. WKWebView, WebView2, and partial WebKitGTK results are recorded above. Do not mark the memory goal done from the resize option alone.
- [x] Run the host-decode feasibility test for JPEG, PNG, and WebP (see "Phase 3 follow-ups" and "Host-decode feasibility design"); results are in "Host-decode feasibility results".
- [ ] Decide whether EXIF orientation 5–8 pages skip the cap until the host decode ships.
- [ ] If the host decode is added, record the process peak and whether JPEG, PNG, and WebP were decoded at the capped size. A full decode followed by a scale does not close this item.

### Phase 4: Docs and backlog

- [x] Update the decoding note in `docs/adr/0001-flipbook-engine.md` with the cap, `ZOOM_ALLOWANCE`, and the fact that saved files stay unchanged.
- [ ] When this plan is archived, remove its Active plans row from `to_do.md` and its row from `plans/README.md`, and log the change in `CHANGELOG.dev.md`. A user-visible memory fix also gets a `CHANGELOG.md` note if opening a large book no longer spikes memory.

## Verification

- [x] `pnpm lint`, `pnpm typecheck`, and `pnpm test` pass.
- [ ] A page larger than the allowance still shows the whole page, with the same letterbox as today.
- [ ] A page whose recorded size disagrees with the file still shows the file aspect, with no stretch.
- [ ] A page with EXIF orientation 6 still shows the same aspect as an unresized decode, with no stretch.
- [ ] A page at or under the allowance decodes at its saved size.
- [ ] The text layer still lines up on a capped page. Boxes stay normalized to the recorded page size.
- [ ] The Phase 3 memory notes are filled in for WKWebView, WebView2, and WebKitGTK. WKWebView, WebView2, and a container WebKitGTK run are recorded above; WebKitGTK prefetch is incomplete.
- [x] `python3 ci/scripts/check_doc_links.py --offline` reports no broken links in the edited docs.
- [x] `pnpm lint`, `pnpm typecheck`, `pnpm licenses:check`, and `pnpm test` pass on `523dfb7` (57 files, 855 tests). Documentation commits after it change only this plan.

## Open questions

- [x] Confirm `ZOOM_ALLOWANCE = 4`. The owner confirmed the 4× allowance on 2026-12-26. The factor stays a single constant so it can be changed in one place.
- [ ] Phase 3 decides whether the host decode is required. WKWebView shows a remaining full-scan-order peak, so the host decode is indicated there; WebView2 points the same way; WebKitGTK container runs are inconclusive; the host decode is not built yet.

## Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Resize options shrink the returned bitmap, and the webview still allocates the full scan | high | high | Phase 3 measures the peak. A remaining spike requires the host decode before this plan is done. |
| A host decode allocates the full scan and then scales it | med | high | Phase 3 records the process peak. A moved spike does not close the memory item. |
| A recorded page size disagrees with the file, and both resize fields distort the page | low | med | Read the file header and size the resize from that pixel size. If the header cannot be read, decode without both resize fields and scale with one factor from the bitmap's own size. |
| EXIF orientation 5 through 8 swaps the sides, and both resize fields stretch the page | low | med | Read the orientation tag. For those values, return no header size, decode without both resize fields, and scale with one factor from the bitmap's own size. Do not pass `imageOrientation: "none"`. |
| The cap uses the current window's texture height and throws away pixels a larger window needs | med | med | The allowance uses the budget and GPU height, not the current display height. |
| The allowance ignores the budget or the GPU and keeps more pixels than 4× the texture | med | med | `texH` comes from `textureHeight` with an unbounded display height. |
| Eight prefetched decodes overlap, and the peak is several capped bitmaps at once | med | med | The cap bounds each bitmap. Phase 3 records the peak with the normal prefetch, not a single page in isolation. |
| A later zoom past 4× looks soft | med | low | Saved files stay unchanged. M7 can decode the saved page again for a closer view. |
| The PR #68 scan stays about 139 MB on a square page box whose GPU does not lower the texture, because it fits that 4× allowance | high | med | The goal states that trade-off for that square box. A landscape box, a tall box, or a lower GPU limit can shrink the same scan. A different allowance is a change to `ZOOM_ALLOWANCE`. |
| A webview rejects the resize request, and the page fails to open | low | high | Catch the rejection and decode without the resize options. Draw the result down on a canvas. If the allowance bitmap still cannot be allocated, pass the full bitmap to the existing compose path. If the full decode rejects, the page fails as it does today. Phase 3 still measures that peak. |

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
