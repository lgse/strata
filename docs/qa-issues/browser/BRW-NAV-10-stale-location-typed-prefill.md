---
id: BRW-NAV-10
title: "`app.location.typed` is not cleared on rejected navigation, remote mount failure/cancel, or in-place file reveal"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Rune Bug"
feature_nodes: [browser/navigation/location-bar, remote/network-locations]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: [REM-06]
---

# BRW-NAV-10: `app.location.typed` is not cleared on rejected navigation, remote mount failure/cancel, or in-place file reveal

## Summary

After submitting a syntactically valid location in the location bar, `app.location.typed` is only cleared when columns are added, truncated, or relocated. Consequently, if the navigation fails asynchronously (non-existent path or failed/cancelled remote mount) or resolves as an in-place file reveal inside the already-open folder, pressing `Ctrl+L` next prefills the stale failed or file path instead of the active folder's path. *(Consolidates `REM-06`.)*

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-nav` run on Rune `81d3d067`:
    1. Submitted `/tmp/does-not-exist-xyz-999` via `Ctrl+L` + `Return`, dismissed the error dialog, and pressed `Ctrl+L` → field prefilled `"/tmp/does-not-exist-xyz-999"` instead of the active folder path.
    2. While already in `<FIXTURE>/documents`, submitted `<FIXTURE>/documents/report.md` via `Ctrl+L` + `Return`, waited 200 ms, and pressed `Ctrl+L` → field prefilled `"/tmp/strata-qa-fixture-EvVyC4/documents/report.md"` instead of `"/tmp/strata-qa-fixture-EvVyC4/documents"`.
  - Source check: `crates/strata-app/src/location/mod.rs:101-108` (`renames`) matches only `ColumnsTruncated | ColumnAdded | ColumnsRelocated`. Neither `LocationNavigationRejected`, `LocationRevealFailed`, `PreviewRequested` / in-place reveal, nor remote mount failure/cancel in `crates/strata-app/src/open_failed/mounting.rs:291-365` (`report_mount_failure`, `abandon_mount_retry`) ever clears `app.location.typed`.

## Reproduction Steps

1. Rejected path:
   ```bash
   "$QA" ver-brw-nav send '{"key":"ctrl+l"}' '{"type":"/tmp/does-not-exist-xyz-999"}' '{"key":"Return"}' '{"wait_ms":300}' '{"key":"Escape"}'
   "$QA" ver-brw-nav send '{"key":"ctrl+l"}' | jq '{field: .app.field}'
   ```
2. In-place file reveal:
   ```bash
   "$QA" ver-brw-nav send '{"key":"ctrl+l"}' '{"type":"<FIXTURE>/documents"}' '{"key":"Return"}' '{"wait_ms":200}'
   "$QA" ver-brw-nav send '{"key":"ctrl+l"}' '{"type":"<FIXTURE>/documents/report.md"}' '{"key":"Return"}' '{"wait_ms":200}'
   "$QA" ver-brw-nav send '{"key":"ctrl+l"}' | jq '{directory: .app.directory, field: .app.field}'
   ```
3. Remote mount failure/cancel (`REM-06`): submit an unmounted `sftp://` / `smb://` address via `Ctrl+L`, cancel the password prompt or fail the mount, and press `Ctrl+L` again.

## Expected vs Actual

- **Expected**: After async navigation rejection, remote mount failure/cancellation, or in-place file reveal, `app.location.typed` is cleared so the next `Ctrl+L` prefills the currently open folder's path (`main`'s `src/ui/browser/events.rs:250-253`, `src/ui/browser/location.rs:156-164, 355-372`).
- **Actual**: `app.location.typed` retains the failed path or file path, causing the next `Ctrl+L` to prefill stale text.

## Root Cause

- `strata-next`:
  - `crates/strata-app/src/location/intents.rs:122` sets `app.location.typed = Some(input)` on valid input submission.
  - `crates/strata-app/src/location/mod.rs:101-108` (`renames`) only clears `app.location.typed` on `BrowserEvent::ColumnsTruncated | ColumnAdded | ColumnsRelocated`.
  - `crates/strata-app/src/open_failed/mounting.rs:291-302` (`report_mount_failure`) and `:353-365` (`abandon_mount_retry`) never clear `app.location.typed` on mount error or cancellation (`REM-06`).
- `main` reference: `src/ui/browser/events.rs:250-253` and `src/ui/browser/location.rs:156-164, 355-372`.

## Proposed Fix

1. Expand `renames` in `crates/strata-app/src/location/mod.rs:101-108` (or add a dedicated clearing listener) to clear `app.location.typed = None` on `BrowserEvent::LocationNavigationRejected`, `BrowserEvent::LocationRevealFailed`, and in-place reveal completion (`BrowserEvent::PreviewRequested` / `SelectionSetChanged` / `FocusChanged` when triggered by reveal).
2. Clear `app.location.typed = None` in `report_mount_failure` and `abandon_mount_retry` (`crates/strata-app/src/open_failed/mounting.rs:291-365`) so failed or cancelled remote mounts do not leave stale URIs in `Ctrl+L`.
3. Add tests in `crates/strata-app/src/location/tests.rs` verifying `Ctrl+L` prefills the active folder after: (a) a rejected local path, (b) revealing a file in the already-open folder, and (c) a failed or cancelled remote mount.

## Resolution

- Cleared `app.location.typed` via `location::clear_typed` when by-path navigation fails (`open_failed::fail_by_path_rejection`), when a navigation remote mount fails (`open_failed::mounting::report_mount_failure`), when an auth-retry prompt is abandoned (`open_failed::mounting::abandon_mount_retry`), when a mounted navigation target resolves to the already-active folder (`open_failed::mounting::complete_mount_success`), and when an active mount is cancelled externally (`open_failed::cancel_active_mount`) while preserving `typed` when a newer mount replaces an in-flight one or while a slow mount is still running.
- Extended `location::Bar::listen` to clear `app.location.typed` when an in-place file reveal selects `browser.preview_revealed_location()` (`reveals_typed`), without clearing on unrelated selection changes during an in-flight mount.
- Added offscreen regression tests in `crates/strata-app/src/location/tests.rs` covering rejected local paths, in-place and reload-assisted file reveals, slow in-flight mounts across unrelated selections and replacements, external cancellation, transport failure, GVfs password prompt cancellation, and auth-retry cancellation.
