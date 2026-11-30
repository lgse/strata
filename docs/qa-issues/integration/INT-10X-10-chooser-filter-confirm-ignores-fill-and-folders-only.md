---
id: INT-10X-10
title: "Multiple-file portal chooser over f/s filter results submits only one file and omits 'Choose folders only' on files"
status: fixed
severity: P1
area: integration
source_pass: pass1
category: "Rune Bug"
feature_nodes: [integration/10xer-mode/file-chooser]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-10: Multiple-file portal chooser over `f`/`s` filter results submits only one file and omits `"Choose folders only"` on files

## Summary

When confirming (`Enter` or `o`) a file hit in 10xer `f` filter or `s` search results inside a portal file chooser, `filter::open_hit` calls `app.browser.open_location(entry.location)` which dispatches to `chooser::accept::activate_file` instead of `chooser::accept::confirm_file`. As a result, a multiple-file open chooser ignores the user's multi-file `Space` fill selection and submits only the single focused file, and a folder-only chooser silently does nothing on file activation instead of displaying `"Choose folders only"`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/filter/mod.rs:766-779` (`open_hit`) unconditionally executes `app.browser.open_location(entry.location)` on non-directory hits, emitting `BrowserEvent::OpenRequested`.
  - `crates/strata-app/src/chooser/mod.rs:165-171` routes `BrowserEvent::OpenRequested` to `accept::activate_file(app, &location, tx)`.
  - `crates/strata-app/src/chooser/accept.rs:327-341` (`confirm_file`) checks `ChooserKind::Open { directory: true, .. }` → `show_error(tr("Choose folders only"))` and `ChooserKind::Open { multiple: true, .. } if has_fill(app)` → `accept(app, tx)`, whereas `activate_file` (`accept.rs:352-384`) skips both checks and submits only the single `location`.

## Reproduction Steps

1. Open a portal file chooser with `multiple = true` in 10xer mode (`tenxer_mode = true`).
2. Press `f`, filter to match two or more files, and press `Return`.
3. Mark two files with `Space` (creating a multi-file fill selection) and press `Enter` or `o`.
4. Observe that only the single cursor file is submitted instead of all selected files.
5. Repeat in a folder-only chooser (`directory = true`): press `f`, focus a file hit, and press `Enter` or `o`. Observe that the chooser silently ignores the press instead of showing `"Choose folders only"`.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/window/keyboard/items/tenxer_cursor.rs:131`), confirming a file hit over `f`/`s` results in a chooser routes through `confirm_file`, submitting the entire multi-file selection when `multiple = true` and `has_fill(app)` is true, and displaying `"Choose folders only"` in a directory-only chooser.
- **Actual**: `open_hit` routes through `BrowserEvent::OpenRequested` → `activate_file`, dropping multi-file fill selections and silently ignoring file confirmation in directory-only choosers.

## Root Cause

- `crates/strata-app/src/filter/mod.rs:766-779` (`open_hit`):
  ```rust
  if entry.is_directory() {
      app.browser.navigate(entry.location);
  } else {
      app.browser.open_location(entry.location);
  }
  ```
- `crates/strata-app/src/chooser/mod.rs:165-171` handles `BrowserEvent::OpenRequested` by calling `accept::activate_file`, which does not consult `has_fill(app)` or emit `"Choose folders only"` for `ChooserKind::Open { directory: true, .. }`.
- Reference `main`: `src/ui/window/keyboard/items/tenxer_cursor.rs:131`.

## Proposed Fix

- Pass `tx: &mut Tx` into `filter::open_hit` (or handle chooser mode at its call site in `filter/mod.rs`) and when `app.browser.is_chooser_mode()` is true, call `crate::chooser::accept::confirm_file(app, &entry, tx)` instead of `app.browser.open_location(entry.location)`.
- Verify that `chooser::accept::has_fill(app)` and `chooser::accept::accept(app, tx)` also inspect active `f`/`s` filter result selections (via `filter::targets::selected(app)`), not only the underlying listing column selection.
- Add chooser offscreen tests selecting two `f` hits with `Space` and confirming with `Enter`/`o` (asserting both paths are returned), plus confirming a file hit in a `directory = true` chooser (asserting `"Choose folders only"`).

## Resolution

- Routed non-directory `filter::open_hit` activations in chooser mode through `chooser::accept::confirm_file(app, &entry, tx)` (threading `tx` through `open_hit` and `Rows::activate`) so `Enter`, `o`, double-click, and `Ctrl+F` field confirmation all honor multi-file fills and folder-only errors.
- Updated `chooser::confirms_focused` to consult `filter::targets::under_cursor` when filter/search hits are shown, matching `main`.
- Checked `ChooserKind::Open { directory: true, .. }` before `!app.browser.allows_entry(entry)` in `chooser::accept::confirm_file` so confirming a file in a folder-only chooser reports `"Choose folders only"` instead of returning silently.
- Guarded `preview::keys::on_filtered_result` with `!shell::preferences(app).tenxer_mode` so default-mode `Space` quick-preview no longer steals subsequent `Space` toggles when marking multiple 10xer `f`/`s` hits.
- Added behavioral offscreen regression tests in `crates/strata-app/src/chooser/tests/filter_confirm.rs` covering 10xer `f`/`s` multi-fill confirmation (`Enter`, `o`, `v` visual range, and the Accept button across Columns, List, and Icons), `Ctrl+F` multi-selection and field confirmation, folder-only descent and `"Choose folders only"` refusal, and `SaveFile` overwrite confirmation.
