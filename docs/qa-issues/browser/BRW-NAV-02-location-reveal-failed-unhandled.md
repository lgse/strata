---
id: BRW-NAV-02
title: "`BrowserEvent::LocationRevealFailed` is unhandled — missing typed file target fails silently"
status: fixed
severity: P1
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/navigation/location-bar]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-02: `BrowserEvent::LocationRevealFailed` is unhandled — missing typed file target fails silently

## Summary

When a user submits a typed file path in the location bar whose parent directory loads successfully, but the target file is absent from the loaded listing (for example, deleted concurrently between validation and load, or hidden/unavailable), `strata-fs` emits `BrowserEvent::LocationRevealFailed { location }`. Nothing in `crates/strata-app` subscribes to this event, so the failure is completely silent instead of showing the `"Unable to select file"` error dialog.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: `rg -n "LocationRevealFailed|Unable to select file" crates/strata-app/src/ crates/strata-fs/src/app/browser/navigate.rs` finds only the emitter at `crates/strata-fs/src/app/browser/navigate.rs:298` (`self.emit(BrowserEvent::LocationRevealFailed { location })`) and zero handlers anywhere in `crates/strata-app/src/`.

## Reproduction Steps

1. Prepare a directory containing a file `/tmp/test-dir/vanish.txt` (or use an offscreen test with a mock file source where `validate` succeeds for the file path, then the parent listing returns entries without `vanish.txt`).
2. Press `Ctrl+L`, type `/tmp/test-dir/vanish.txt`, and press `Return`.
3. Remove `vanish.txt` before the parent folder listing finishes loading (or have the mock source omit it from `list`).
4. Observe the window after the parent folder loads.

## Expected vs Actual

- **Expected**: Strata opens the parent folder and displays an `"Unable to select file"` error dialog with detail `"%{path} is not available in the loaded folder."` (matching `main`'s `src/ui/browser/events.rs:254-261`).
- **Actual**: The parent folder opens with no error dialog and no feedback that the requested file could not be selected.

## Root Cause

- `strata-next`: `crates/strata-fs/src/app/browser/navigate.rs:290-300` emits `BrowserEvent::LocationRevealFailed { location }`, but neither `crates/strata-app/src/open_failed.rs` nor `crates/strata-app/src/location/mod.rs` matches `BrowserEvent::LocationRevealFailed`.
- `main` reference: `src/ui/browser/events.rs:254-261` catches `BrowserEvent::LocationRevealFailed` and presents `"Unable to select file"` with the formatted display path.

## Proposed Fix

1. Handle `BrowserEvent::LocationRevealFailed { location }` in `crates/strata-app/src/open_failed.rs` by presenting `Error::new(tr("Unable to select file"), rust_i18n::t!("%{path} is not available in the loaded folder.", path = location.display_path()))`.
2. Also clear `app.location.typed = None` in `crates/strata-app/src/location/mod.rs` on `LocationRevealFailed` (coordinated with `BRW-NAV-10`).
3. Add an offscreen unit test in `crates/strata-app/src/location/tests.rs` submitting a file path whose file is omitted from the parent load and asserting the `"Unable to select file"` dialog opens with the formatted path.

## Resolution

- Handled `BrowserEvent::LocationRevealFailed { location }` in `crates/strata-app/src/open_failed.rs` by clearing matching pending one-shot credentials (preserving credentials for unrelated targets) and showing the `"Unable to select file"` error dialog with `"%{path} is not available in the loaded folder."` formatted using `location.display_path()`, returning focus to the active view on dismiss.
- Cleared `app.location.typed = None` in `crates/strata-app/src/location/mod.rs` on `BrowserEvent::LocationRevealFailed` so in-place parent refreshes also reset stale typed text.
- Marked `BrowserEvent::LocationRevealFailed` as a `Source::Outcome` event in `crates/strata-app/src/slots/inbox.rs` so parked tabs retain the dialog across queue outrun and display it when shown without affecting the active tab.
- Restored the `"Unable to select file"` and `"%{path} is not available in the loaded folder."` translations across all 13 locale catalogs in `data/locales/` and `data/locales/messages/`.
- Added offscreen behavioral tests in `crates/strata-app/src/location/tests.rs` and `crates/strata-app/src/open_failed/tests.rs`.
