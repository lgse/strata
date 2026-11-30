---
id: BRW-NAV-16
title: "Drag-to-pin in the file chooser does not reject remote folders before probing"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/sidebar/pins/drag-to-pin]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-16: Drag-to-pin in the file chooser does not reject remote folders before probing

## Summary

In portal file-chooser mode (whose sidebar only shows local pins), dragging a remote folder URI (`sftp://`, `smb://`, etc.) onto a `PINNED` drop gap is not rejected up front. Instead, `strata-next` passes remote locations through `valid_pin_locations`, spawning an async `folder_names` GIO metadata probe and allowing a remote bookmark to be written.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/sidebar/drops.rs:59-101, 126-150` and `crates/strata-app/src/dnd/mod.rs:190-194`. `valid_pin_locations(&uris)` checks only `dnd::can_pin_location` (`!is_trash && !is_recent && !has_web_scheme`), with zero check for `app.browser.is_chooser_mode()` or `location.native_path().is_some()`.

## Reproduction Steps

1. Open Strata in portal file chooser mode (`strata --portal`).
2. Drag an external remote folder URI (e.g., `sftp://host/share` or `smb://host/share`) onto a `PINNED` gap in the sidebar.
3. Observe that `pin_hover` transitions to `PinVerdict::Checking` and spawns `folder_names(locations)` instead of immediately refusing the drop with `PinVerdict::Refused`.

## Expected vs Actual

- **Expected**: Per `browser/sidebar/pins/drag-to-pin` (`lgse/strata#1713`), in chooser mode (local-only sidebar), remote folder drags onto `PINNED` gaps are immediately rejected (`PinVerdict::Refused`) before issuing any GIO metadata probe.
- **Actual**: Chooser mode treats remote URIs identically to normal browser mode, triggering `folder_names` probes and writing remote bookmarks on drop.

## Root Cause

- `strata-next`:
  - `crates/strata-app/src/sidebar/drops.rs:146-150` (`valid_pin_locations`) accepts any location passing `dnd::can_pin_location` (`crates/strata-app/src/dnd/mod.rs:190-194`), ignoring `app.browser.is_chooser_mode()`.
  - Both `pin_hover` (`sidebar/drops.rs:77`) and `validate_and_pin` (`sidebar/drops.rs:128`) call `valid_pin_locations(&uris)` without checking `local_only`.
- `main` reference: `src/ui/window/pinned_drop.rs` (`lgse/strata#1713`).

## Proposed Fix

1. Pass `local_only: bool` (`app.browser.is_chooser_mode()`) into `valid_pin_locations` (and any local-drag pin filter such as `known_pin_folders`) in `crates/strata-app/src/sidebar/drops.rs`, requiring `location.native_path().is_some()` whenever `local_only` is `true`.
2. Add a unit test in `crates/strata-app/src/sidebar/tests.rs` verifying remote URIs yield `PinVerdict::Refused` immediately in chooser mode without running `folder_names`.

## Resolution

- Added `local_only: bool` enforcement (`!local_only || location.native_path().is_some()`) to `dnd::can_pin_location` (`crates/strata-app/src/dnd/mod.rs`) and wired `app.browser.is_chooser_mode()` through `build_entries_payload`, `valid_pin_locations`, `pin_hover` (including immediate `dnd::repick` on refusal), `known_pin_folders`, and `validate_and_pin` (`crates/strata-app/src/sidebar/drops.rs`).
- Remote URIs (`sftp://`, `smb://`, `admin://`, etc.) and mixed local+remote drags in chooser mode now immediately refuse `PINNED` gaps (`PinVerdict::Refused`) without spawning `folder_names` GIO probes or writing bookmarks, while local folders in chooser mode and remote folders in browser mode continue to validate and pin.
- Added behavioral tests in `crates/strata-app/src/sidebar/drops/tests.rs`.
