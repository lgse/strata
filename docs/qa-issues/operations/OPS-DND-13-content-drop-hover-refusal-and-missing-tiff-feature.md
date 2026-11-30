---
id: OPS-DND-13
title: "Content drops reject image+non-web/credentialed URI offers on hover and fail to decode image/tiff"
status: fixed
severity: P2
area: operations
source_pass: pass1
category: "Rune Bug"
feature_nodes: [operations/drag-and-drop/content-drops]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-DND-13: Content drops reject image+non-web/credentialed URI offers on hover and fail to decode image/tiff

## Summary

Two content-drop bugs break browser and external image drops on `strata-next`: (1) hover policy requires `!offer.offers(URI_LIST)` before checking `CONTENT_TYPES`, so dragging an image that offers both `image/png` (or `application/octet-stream;name="…"`) and a `data:image/…` or credentialed `https://user:pass@…` URI in `text/uri-list` is refused on hover even though drop classification would save the image; and (2) `dnd/content.rs` advertises `"image/tiff"` in `CONTENT_TYPES`, but workspace `Cargo.toml` omits the `"tiff"` feature on the `image` crate, so every raw `image/tiff` drop fails with `"Unsupported image format"`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/dnd/content.rs:50-52`: `pub(crate) fn offered(offer: &DropOffer) -> bool { !offer.local && !offer.offers(URI_LIST) && CONTENT_TYPES.iter().any(|mime| offer.offers(mime)) }`.
  - `crates/strata-app/src/dnd/policy.rs:134-156`: Because `content::offered` returns `false` whenever `URI_LIST` is advertised, offers containing `data:image/png;base64,...` or `https://user:pass@host/img.png` fall through `web_link_action` / `locations_from_uris` and return `None` (refusing the drop on hover).
  - `crates/strata-app/src/dnd/content.rs:26-37`: `CONTENT_TYPES` lists `"image/tiff"` at line `32` (and omits `"image/avif"` and `"image/x-icon"`).
  - `crates/strata-app/src/dnd/content/decode.rs:13-21`: `png_of` decodes non-PNG payloads with `image::load_from_memory(bytes)`.
  - `Cargo.toml:39`: `image = { version = "0.25.10", default-features = false, features = ["bmp", "gif", "jpeg", "png", "webp"] }` — `"tiff"` is not enabled.

## Reproduction Steps

1. Offer a drag with MIME types `["text/uri-list", "image/png"]` where `text/uri-list` contains `data:image/png;base64,...` or `https://user:pass@example.com/pic.png`, and hover over a local folder in Strata: observe `policy::drop_action` returns `None` (refused) instead of `Some(DropAction::Copy)`.
2. Offer an external drag with MIME type `"image/tiff"` containing valid TIFF bytes and drop onto a local folder: observe `decode::png_of` returns `None` and Strata reports `"Unsupported image format"`.

## Expected vs Actual

- **Expected**: On `main` (`src/ui/browser/content_drop.rs:72-79,91-115,242-249,340-375`), hover accepts external image/file-contents offers into local folders even when accompanied by a non-file `text/uri-list` (e.g. `data:` or credentialed URLs), and raw `image/tiff` (and `image/x-icon`) payloads decode cleanly to PNG.
- **Actual**: Hover rejects external image offers paired with `data:` or credentialed `text/uri-list`, and raw `image/tiff` drops always fail decoding because the `image` crate lacks the `"tiff"` feature.

## Root Cause

- `crates/strata-app/src/dnd/content.rs:50-52` and `crates/strata-app/src/dnd/policy.rs:134-156`: `content::offered` unconditionally excludes any offer advertising `URI_LIST`, and `drop_action` never falls back to image/file-contents acceptance when `uris` contains non-file / non-web-link entries.
- `Cargo.toml:39` and `crates/strata-app/src/dnd/content/decode.rs:17`: `"tiff"` is omitted from `image`'s Cargo features despite `"image/tiff"` being advertised in `CONTENT_TYPES` (`dnd/content.rs:32`).

## Proposed Fix

1. In `crates/strata-app/src/dnd/policy.rs:134-156`, when `!offer.local && destination.native_path().is_some()` and the offer advertises an image or `application/octet-stream` content MIME type alongside a `URI_LIST` whose URIs are neither local file locations nor a mixed file+web refusal, return `Some(DropAction::Copy)` so hover accepts the drop consistently with `classify.rs`.
2. Enable `"tiff"` (and `"ico"` if adding `"image/x-icon"` to `CONTENT_TYPES`) in workspace `Cargo.toml:39`, or route unsupported image formats through a decoder that supports TIFF.
3. Add unit tests in `crates/strata-app/src/dnd/tests.rs` and `crates/strata-app/src/dnd/content/tests.rs` covering `image/png` + `data:` URI hover, `image/png` + credentialed URL hover, and `image/tiff` decoding to PNG.

## Resolution

- Unified `text/uri-list` classification (`dnd::content::classify_uri_list` and `is_file_uri`) across hover (`dnd/policy.rs`) and drop classification (`dnd/content/classify.rs`), so external image and `application/octet-stream` offers paired with non-file (`data:`, `blob:`, etc.) or credentialed HTTP(S) URIs accept with `DropAction::Copy` on hover and save the image payload on drop into local folders, while continuing to refuse mixed file+web/non-file lists, non-local destinations, and credentialed URLs without image payloads.
- Enabled the `"tiff"` and `"ico"` features on the workspace `image` dependency in `Cargo.toml` (both already locked in `Cargo.lock`) and added `"image/x-icon"` to `CONTENT_TYPES` in `crates/strata-app/src/dnd/content.rs`, so raw `image/tiff` and `image/x-icon` drops decode cleanly via `png_of`. (`image/avif` raw-MIME decode remains deferred as `image`'s AVIF decoder requires native `libdav1d`; browser `application/octet-stream` AVIF drops are preserved by byte detection in `DroppedFile::image`.)
- Added behavioral unit tests in `crates/strata-app/src/dnd/tests.rs` and `crates/strata-app/src/dnd/content/tests.rs`.
