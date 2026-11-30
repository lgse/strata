---
id: INT-10X-09
title: "Portal file chooser displays the full browser footer (F1 button, item counts, clipboard status) even when 10xer mode is OFF"
status: fixed
severity: P1
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/10xer-mode/file-chooser]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-09: Portal file chooser displays the full browser footer (`F1 Shortcuts`, item counts, clipboard status) even when 10xer mode is OFF

## Summary

In `main`, the shortcut/status footer in a portal file chooser window is hidden whenever 10xer mode is off, showing only the chooser action bar (`Cancel` / `Open` / `Save`). In `strata-next`, `App::new_chooser` mounts `footer::Footer` unconditionally alongside `chooser::Chooser`, and `footer::build` never checks `app.browser.is_chooser_mode()`, so portal chooser windows always display the full browser footer bar (`F1 Shortcuts`, item counts, and `"Files on clipboard"` badge) even when 10xer mode is disabled.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/shell.rs:275-295` (`App::new_chooser`) mounts the full `PARTS` table including `footer::Footer` and `chooser::Chooser`, both contributing to `Slot::Footer` (`crates/strata-app/src/shell/chrome.rs:380, 454`).
  - `crates/strata-app/src/footer.rs:51-77` (`build`) builds `Bar::new("footer")` with `.shortcuts(...)`, `.clipboard(clipboard::has_files(app))`, and `.count(count::shown(app))` with zero `is_chooser_mode()` check.

## Reproduction Steps

1. With `tenxer_mode = false`, open a portal file chooser window (via `org.freedesktop.impl.portal.FileChooser` or a chooser offscreen test host).
2. Inspect the bottom chrome above the chooser action bar (`Cancel` / `Open`).
3. Observe that `group#footer` renders with `F1 Shortcuts`, item count status, and (when files are on the clipboard) the `"Files on clipboard"` badge.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/chooser/layout.rs:841-859`), in portal file chooser windows the shortcut footer sits above the chooser action bar and is visible **only** when `tenxer_mode` is ON (and does not display the browser clipboard status badge). When `tenxer_mode` is OFF, the footer bar is completely hidden.
- **Actual**: Every portal file chooser window unconditionally displays the full browser footer (`F1 Shortcuts`, item counts, and `"Files on clipboard"`) regardless of `tenxer_mode`.

## Root Cause

- `crates/strata-app/src/footer.rs:51-77` (`build`) never checks `app.browser.is_chooser_mode()`, so `Bar::new("footer")` always returns `Some(El)` whenever `show_keybinding_hints` is true, clipboard has files, or `count::shown(app)` is `Some`.
- Reference `main`: `src/ui/chooser/layout.rs:841-859` (binds `chooser-footer` container visibility directly to `tenxer_mode`).

## Proposed Fix

- In `crates/strata-app/src/footer.rs::build`:
  - Return `None` early when `app.browser.is_chooser_mode() && !prefs.tenxer_mode`.
  - When `app.browser.is_chooser_mode()` is true (with `tenxer_mode` enabled), pass `.clipboard(false)` so chooser windows never show browser clipboard paste status.
- Add a chooser offscreen test asserting that `footer` is absent when `tenxer_mode = false`, appears above the chooser action bar when `tenxer_mode = true`, and omits `footer-clipboard` even when files are yanked/copied.

## Resolution

Updated `crates/strata-app/src/footer.rs::build` to return `None` in chooser mode (`app.browser.is_chooser_mode()`) whenever `tenxer_mode` is disabled, and to omit browser-only clipboard (`footer-clipboard`) and custom-action jobs (`jobs`) badges when `tenxer_mode` is enabled in chooser mode, matching `main`'s `chooser_footer` behavior. Added offscreen behavioral coverage in `crates/strata-app/src/footer/tests.rs` verifying chooser footer hiding when `tenxer_mode` is off, placement above `chooser-footer` and omission of browser-only badges when on, live toggling (both in-window and via sibling preference sync), and unaffected normal browser windows.
