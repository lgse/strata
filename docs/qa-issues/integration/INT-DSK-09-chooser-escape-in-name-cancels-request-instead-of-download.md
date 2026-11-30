---
id: INT-DSK-09
title: "Pressing Escape in the chooser's `Name` field cancels the entire request instead of stopping a download or dismissing overlays"
status: fixed
severity: P1
area: integration
source_pass: pass1
category: "Rune Bug"
feature_nodes: [integration/portal-file-chooser, integration/portal-file-chooser/url-download]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# INT-DSK-09: Pressing Escape in the chooser's `Name` field cancels the entire request instead of stopping a download or dismissing overlays

## Summary

In non-10xer mode, pressing `Escape` while the file chooser's `Name` field has keyboard focus immediately cancels and closes the entire chooser request instead of first dismissing an open dropdown, closing a quick preview, or cancelling an in-progress URL download. Because `Name` receives initial focus and remains focused after pasting an `http(s)://` URL and pressing `Enter`, pressing `Escape` to abort a slow URL download destroys the entire dialog.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/chooser/view.rs:155-192` and `crates/strata-app/src/chooser/keys.rs:84-120`. While `escape_outside_text` (`keys.rs:84-106`) checks `dismiss_dropdown()`, `preview::dismiss_escape()`, and `cancel_download()` before calling `accept::cancel()`, both `escape_name` (`view.rs:181-192`) and `escape_in_name` (`keys.rs:108-120`) unconditionally call `accept::cancel(app, tx)` when `!shell::preferences(app).tenxer_mode`, bypassing the entire dismissal chain.

## Reproduction Steps

1. Trigger a portal **Open** file chooser request (`org.freedesktop.portal.FileChooser.OpenFile`) with 10xer mode OFF.
2. Notice the `Name` field is focused; paste an `http://` URL pointing to a slow/throttled local HTTP server and press `Enter` to begin downloading.
3. While the download is in progress (with `Name` still focused), press `Escape`.
4. Observe that the entire file chooser closes and returns a cancelled portal response instead of stopping only the download and keeping the chooser open.
5. Repeat with a quick preview or filter/choice dropdown open while `Name` has focus: pressing `Escape` closes the whole chooser rather than dismissing the open surface.

## Expected vs Actual

- **Expected**: Per `features/integration/portal-file-chooser/index.md` (`lgse/strata#175`) and `url-download.md` (`lgse/strata#1285`) as well as `main` (`src/ui/chooser/shortcuts/editing.rs:151-161`), `Escape` first dismisses an open menu, dropdown, inline edit, filter, location edit, preview, or active URL download, and only cancels the chooser request when none of those surfaces are active.
- **Actual**: Both `escape_name` (`chooser/view.rs:181-185`) and `escape_in_name` (`chooser/keys.rs:108-119`) skip dropdown/preview/download checks in default mode and immediately invoke `accept::cancel(app, tx)`.

## Root Cause

- `crates/strata-app/src/chooser/view.rs:163-164, 181-192`: `on_name_key` dispatches `ESCAPE_ANY_SHIFT` to `escape_name`, which does:
  ```rust
  if !shell::preferences(app).tenxer_mode {
      accept::cancel(app, tx);
      return;
  }
  ```
- `crates/strata-app/src/chooser/keys.rs:108-120`: `escape_in_name` duplicates the same shortcut directly to `accept::cancel(app, tx)` instead of calling `escape_outside_text` (lines `84-106`), which checks `dismiss_dropdown()`, `preview::dismiss_escape()`, and `cancel_download()` first.
- `main` reference: `src/ui/chooser/shortcuts/editing.rs:151-161`.

## Proposed Fix

- Extract a shared `dismiss_or_cancel(app: &mut App, tx: &mut Tx)` helper in `crates/strata-app/src/chooser/keys.rs` implementing the full dismissal order (`dismiss_dropdown` → `preview::dismiss_escape` → `cancel_download` → `accept::cancel`) and invoke it from `escape_outside_text`, `escape_in_name`, and `chooser/view.rs::escape_name` whenever `!shell::preferences(app).tenxer_mode`.
- Add a unit test in `crates/strata-app/src/chooser/tests.rs`: focus `Name` with `tenxer_mode = false`, start a slow download, press `Escape`, and assert the download is cancelled while `app.chooser.active.as_ref().unwrap().completion.is_some()` (chooser stays open).

## Resolution

Extracted shared `dismiss_or_cancel` and `escape_name` helpers in `crates/strata-app/src/chooser/keys.rs` implementing the full dismissal order (open filter/choice dropdown, then quick preview, then active URL download, and finally chooser cancellation). Wired `chooser/view.rs::on_name_key`, `chooser/keys.rs::escape_in_name`, `chooser/keys.rs::escape_outside_text`, and `chooser/tenxer.rs::cancel_on_escape` through these helpers while preserving 10xer mode's Escape-from-Name focus transition. Added headless behavioral regression tests in `crates/strata-app/src/chooser/tests.rs` covering both default and 10xer modes.
