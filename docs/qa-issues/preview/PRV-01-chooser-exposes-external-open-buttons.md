---
id: PRV-01
title: "File chooser exposes external Open buttons in preview header and password-protected PDF card"
status: fixed
severity: P1
area: preview
source_pass: pass1
category: "Parity Gap"
feature_nodes: [preview/preview-panel]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-01: File chooser exposes external Open buttons in preview header and password-protected PDF card

## Summary

In portal and floating file-chooser mode, the preview panel must never expose actions that launch external applications. On `strata-next`, both the preview header's **Open in default application** button and the password-protected PDF error card's **Open** button remain visible and functional in chooser mode, and `preview::open_current` has no chooser guard.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified directly in `/home/wmfeht/dev/strata-next/crates/strata-app/src/preview/mod.rs:434-445,573-582` (`PreviewDrawer::open_allowed` is never called and `open_current` does not check `is_chooser_mode()`) and `crates/strata-app/src/preview/load.rs:447` (`let offers_open = message == strata_preview::sandbox::PDF_PASSWORD_PROTECTED;` without a chooser check).

## Reproduction Steps

1. Launch Strata in file-chooser mode (`strata --portal` or an in-process floating chooser).
2. Select a regular previewable file (for example, a text file or PNG image) and open the preview panel (`Space`).
3. Observe the preview header action bar: `button#preview-open` (`Open in default application`) is visible and clicking it calls `app.browser.open_location(location)`.
4. Select a password-protected PDF (`password-protected.pdf`) in chooser mode.
5. Observe the `"Preview unavailable"` error card: it offers an external **Open** action button.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/preview/drawer.rs:10-34`, `src/ui/preview/drawer/header.rs:29-34,110-123`, `src/ui/preview/loading.rs:263`), chooser mode suppresses external open completely: `PreviewDrawer::open_allowed(false)` hides the header Open button, password-protected PDF error cards omit the Open action, and `open_current` is a no-op in chooser mode.
- **Actual**: `PreviewDrawer::open_allowed` defaults to `true` and is never configured by `strata-app`; `offers_open` in `load::render_failed` ignores chooser mode; and `preview::open_current` launches external applications unconditionally.

## Root Cause

- `crates/strata-components/src/preview_drawer/mod.rs:278` already provides `pub fn open_allowed(mut self, on: bool) -> Self`, documented specifically for chooser mode, defaulting to `true`.
- `crates/strata-app/src/preview/mod.rs:434-445` (`wrap`) builds `PreviewDrawer::new(...)` without calling `.open_allowed(!app.browser.is_chooser_mode())`.
- `crates/strata-app/src/preview/load.rs:447` (`render_failed`) computes `let offers_open = message == strata_preview::sandbox::PDF_PASSWORD_PROTECTED;` without ANDing `!app.browser.is_chooser_mode()`.
- `crates/strata-app/src/preview/mod.rs:573-582` (`open_current`) invokes `app.browser.open_location(location)` without checking `if app.browser.is_chooser_mode() { return; }`.
- Reference `main`: `src/ui/preview/drawer.rs:10-34`, `src/ui/preview/drawer/header.rs:29-34,110-123`, `src/ui/preview/loading.rs:263`.

## Proposed Fix

1. In `crates/strata-app/src/preview/mod.rs` (`wrap`), chain `.open_allowed(!app.browser.is_chooser_mode())` onto the `PreviewDrawer` builder.
2. In `crates/strata-app/src/preview/load.rs` (`render_failed`), gate `offers_open` on `!app.browser.is_chooser_mode() && message == strata_preview::sandbox::PDF_PASSWORD_PROTECTED`.
3. In `crates/strata-app/src/preview/mod.rs` (`open_current`), return early when `app.browser.is_chooser_mode()` is `true`.
4. Add an offscreen `strata-app` test in chooser mode selecting both a normal file and a password-protected PDF, asserting `preview-open` and `preview-open-external` are absent and `DrawerIntent::Open` does not invoke `open_location`.

## Resolution

- Wired `.open_allowed(!app.browser.is_chooser_mode())` onto `PreviewDrawer` in `crates/strata-app/src/preview/mod.rs` (`wrap`) and `.open_button(!app.browser.is_chooser_mode())` onto `PdfView` in `crates/strata-app/src/preview/pdf.rs` (`build_view`).
- Gated `offers_open` in `crates/strata-app/src/preview/load.rs` (`render_failed`) and `can_open` in `crates/strata-app/src/preview/viewer.rs` (`message_view`) on `!app.browser.is_chooser_mode()`.
- Guarded `open_current` in `crates/strata-app/src/preview/mod.rs` and `MediaIntent::HandOff` in `crates/strata-app/src/preview/media/mod.rs` against `app.browser.is_chooser_mode()`.
- Added offscreen regression tests in `crates/strata-app/src/preview/tests/chooser.rs` covering chooser mode (header Open, password-protected PDF card, locked `PdfView`, `DrawerIntent::Open`, `open_current`, and media `HandOff`) and normal browser mode.
