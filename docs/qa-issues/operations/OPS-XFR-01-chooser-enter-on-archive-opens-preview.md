---
id: OPS-XFR-01
title: "Enter on an archive in Columns file chooser opens preview instead of selecting the file"
status: fixed
severity: P1
area: operations
source_pass: pass1
category: "Rune Bug"
feature_nodes: [operations/archives, operations/archives/preview]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-XFR-01: Enter on an archive in Columns file chooser opens preview instead of selecting the file

## Summary

Pressing `Enter` on a previewable archive (`.zip`, `.skill`, `.7z`, `.tar`, `.tar.gz`, `.tgz`) in Columns view inside the default-keymap file chooser opens the archive preview drawer instead of accepting/selecting the archive file. This breaks the file-chooser contract in `operations/archives` where activating an archive must select it as a file.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/preview/keys.rs:83-87, 117-130` (`preview-open-archive` registered at `Stage::PreviewNavigation` with no `!app.chooser.is_active()` guard) and `crates/strata-app/src/chooser/keys.rs:67-73` (`declines_key` only blocks actions carrying a `Command` in `NOT_IN_CHOOSER`, and `preview-open-archive` has no `Command`).

## Reproduction Steps

1. Launch Strata in file-chooser mode (portal `OpenFile` or floating chooser) in Columns view with the default keymap (`tenxer_mode = false`).
2. Navigate to a folder containing a previewable archive such as `valid.zip` or `helper.skill`.
3. Select the archive file and press `Enter` (`Return`).
4. Observe that the right-hand Archive Preview drawer opens instead of confirming the archive path as the chooser result.

## Expected vs Actual

- **Expected**: In `main` (`src/ui/chooser/shortcuts/movement.rs:122-123, 139-143`, `src/ui/chooser/shortcuts.rs:34-75`), pressing `Enter` on an archive in Columns file-chooser mode runs `ChooserShortcuts::move_or_open` → `open_focused` → `confirm_focused`, selecting and confirming the archive file.
- **Actual**: In `strata-next`, `preview-open-archive` intercepts `ENTER` at `Stage::PreviewNavigation` before `Stage::ItemNavigation` can reach `chooser::confirms_focused`, opening the archive preview panel instead of selecting the file.

## Root Cause

- `crates/strata-app/src/preview/keys.rs:83-87` registers `Action::new("preview-open-archive", open_archive_in_columns)` at `Stage::PreviewNavigation` with `reads: Reads::Press(opens_archive_key)` (`RIGHT | ENTER | SPACE` at lines `117-119`) and no `.command(...)`.
- `crates/strata-app/src/preview/keys.rs:121-130` (`opens_archive_in_columns`) checks `at.in_view() && !shell::preferences(app).tenxer_mode && session::browsing_columns(app) && !filter::search_active(app)` and `archive::is_previewable_archive(&entry)`, but never checks `!app.chooser.is_active()` (or `!app.browser.is_chooser_mode()`).
- Because `Stage::PreviewNavigation` runs ahead of `Stage::ItemNavigation` (`crates/strata-app/src/commands.rs:70-73`) and `chooser::keys::declines_key` (`crates/strata-app/src/chooser/keys.rs:67-73`) only inspects actions with `action.command.is_some()`, `Enter` is unconditionally claimed by `preview-open-archive`.

## Proposed Fix

- In `crates/strata-app/src/preview/keys.rs:83-87, 117-130`, exclude `ENTER` when `app.chooser.is_active()` (e.g., split `ENTER` from `RIGHT`/`SPACE` or guard `ENTER` on `!app.chooser.is_active()` so `Space`/`Right` can still preview if desired while `Enter` falls through to `Stage::ItemNavigation` → `chooser::confirms_focused`).
- Add an offscreen chooser regression test in `crates/strata-app/src/chooser/tests.rs` (or `preview/tests.rs`) in Columns mode pressing `Enter` on `archive.zip` and `helper.skill` and asserting the chooser confirms the file path rather than opening archive preview.

## Resolution

Split `ENTER` from `RIGHT`/`SPACE` in `preview-open-archive` (`crates/strata-app/src/preview/keys.rs`) and guarded the `ENTER` trigger on `!app.browser.is_chooser_mode()`. Pressing `Enter` on a previewable archive in Columns file chooser now falls through to `Stage::ItemNavigation` (`chooser::confirms_focused`) to accept the archive file, while `Space`/`Right` still open archive preview in chooser mode and `Enter` still opens archive preview in normal Columns browsing. Added offscreen regression tests in `crates/strata-app/src/chooser/tests.rs`.
