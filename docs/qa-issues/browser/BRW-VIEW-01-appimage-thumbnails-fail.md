---
id: BRW-VIEW-01
title: ".AppImage thumbnails always fail with 'Not a browser thumbnail operation'"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [browser/thumbnails]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-01: .AppImage thumbnails always fail with "Not a browser thumbnail operation"

## Summary

Both `main` and `strata-next` recognize `.AppImage` files as thumbnail-eligible and map them to `ParseOperation::ThumbnailAppImage`, yet `sandbox::browser::thumbnail()` lacks a dispatch arm for `ThumbnailAppImage`. Every `.AppImage` thumbnail request fails immediately with `"Not a browser thumbnail operation"` and falls back to the generic executable/application icon.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-preview/src/sandbox/browser.rs:265-292` at `8c235cb5c`: line 268 handles only `ParseOperation::ThumbnailCover(_)` via one-shot `super::parse`, and lines 283–291 match `ThumbnailImage`, `ThumbnailRaw`, `ThumbnailPdf`, `ThumbnailVideo`, and `ThumbnailModel(...)` before hitting `_ => return Err("Not a browser thumbnail operation".into())` for `ParseOperation::ThumbnailAppImage`. Meanwhile `crates/strata-app/src/thumbnails/kind.rs:109-113` still routes `.appimage` into `sandbox::browser::thumbnail` and `crates/strata-preview/src/sandbox_helper/operations.rs:209-211` already implements `"thumbnail-appimage"`.

## Reproduction Steps

1. Place any valid `.AppImage` file containing an embedded `.DirIcon` / desktop icon into a browsable directory.
2. Open the directory in Strata (`Icons`, `List`, or `Columns` view) with **Show thumbnails** enabled and `RUST_LOG=debug`.
3. Observe that the `.AppImage` renders a generic file icon instead of its embedded icon, and debug logs emit `"no thumbnail" error="Not a browser thumbnail operation"`.

## Expected vs Actual

- **Expected**: `.AppImage` files extract and render their embedded icon thumbnail via the sandboxed `thumbnail-appimage` helper.
- **Actual**: `sandbox::browser::thumbnail()` returns `Err("Not a browser thumbnail operation")` on every `.AppImage` file; the thumbnail is cached as failed for 30 s and falls back to a generic icon.

## Root Cause

- `crates/strata-app/src/thumbnails/kind.rs:109-113` maps `.appimage` to `ParseOperation::ThumbnailAppImage` and invokes `sandbox::browser::thumbnail(...)`.
- `crates/strata-preview/src/sandbox/browser.rs:268-292` only routes `ParseOperation::ThumbnailCover(_)` to one-shot `super::parse` and only maps `ThumbnailImage`, `ThumbnailRaw`, `ThumbnailPdf`, `ThumbnailVideo`, and `ThumbnailModel(...)` to persistent worker `Operation` variants, rejecting `ThumbnailAppImage` in the wildcard `_` arm at line 291.
- The helper implementation already exists in `crates/strata-preview/src/sandbox_helper/operations.rs:209-211` (and `sandbox_helper/appimage.rs`).
- Same bug exists in `main` (`src/ui/thumbnail/kind.rs:99`, `crates/strata-preview/src/sandbox/browser.rs:157-169`).

## Proposed Fix

- In `crates/strata-preview/src/sandbox/browser.rs:268`, either route `ParseOperation::ThumbnailAppImage` through the one-shot `super::parse` path alongside `ParseOperation::ThumbnailCover(_)` (`matches!(operation, ParseOperation::ThumbnailCover(_) | ParseOperation::ThumbnailAppImage)`), or add an `Operation::AppImage` variant to the persistent browser worker wire protocol.
- Add an integration test in `crates/strata-preview/src/sandbox/browser/tests.rs` rendering a minimal synthetic AppImage through `sandbox::browser::thumbnail` and verifying a valid PNG is returned.

## Resolution

- Added `Operation::AppImage` to the persistent browser worker protocol (`crates/strata-preview/src/sandbox/browser/wire.rs`) and wired `ParseOperation::ThumbnailAppImage` through `sandbox::browser::thumbnail()` (`crates/strata-preview/src/sandbox/browser.rs`) and `sandbox_helper::browser::browser_render()` (`crates/strata-preview/src/sandbox_helper/browser.rs`), keeping `parse_operation()` mapped to `ParseOperation::ThumbnailAppImage` for the `Worker::OneShot` fallback.
- Exempted `Operation::AppImage` from the 512 MiB raster input cap in `check_input_size` (matching `ParseOperation::ThumbnailAppImage::input_size_limit() == None`) and classified it as slow in `Pool::acquire` so `unsquashfs` jobs preserve pool capacity for plain image thumbnails.
- Routed extracted AppImage icon rendering in `sandbox_helper::appimage::render_icon` through `document_media::image` so embedded SVG icons render directly via `resvg` before falling back to `render_raw`.
- Added behavioral tests in `crates/strata-preview/src/sandbox/browser/tests.rs` and `crates/strata-preview/src/sandbox_helper/appimage/tests.rs` covering worker dispatch, wire round-trip, large-input admission, pool accounting, valid PNG/SVG AppImages, and corrupt inputs.
