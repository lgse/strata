---
id: BRW-NAV-04
title: "Startup location arguments lack async mount, delayed \"Connecting to location…\" overlay with Cancel, and inline unavailable Retry overlay"
status: fixed
severity: P1
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/navigation/startup-arguments]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-04: Startup location arguments lack async mount, delayed "Connecting to location…" overlay with Cancel, and inline unavailable Retry overlay

## Summary

Opening Strata with a CLI location argument (for example, an unmounted `sftp://` file URI, a slow network share, or a missing path) lacks the async mount and inline overlay pipeline from `main`. Instead of mounting on `NotMounted`, displaying a 1 s delayed `"Connecting to location…"` card with `Cancel`, or showing an inline `"The requested location is unavailable"` overlay with `Retry`, `strata-next` runs a bare `query_info_future` and falls straight through to `browser.navigate_location(location, true)`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/application/argument.rs:23-82`. `kind()` (`lines 57-82`) performs only `query_info_future("standard::type", ...)` with a symlink fallback and does not mount on `IOErrorEnum::NotMounted`. `open()` (`lines 23-35`) installs no `CONNECTING_DELAY` timer, no connecting/Cancel overlay, and `shown()` (`lines 37-55`) routes `None` directly to `browser.navigate_location(location, true)`.

## Reproduction Steps

1. Launch `strata /tmp/does-not-exist-startup-arg`:
   - Observe a blank pane behind a modal `"Unable to open location"` dialog (or failed listing) instead of an inline `"The requested location is unavailable"` overlay with a `Retry` button.
2. Launch `strata sftp://user@host/share/file.txt` while the SFTP share is unmounted:
   - Observe `query_info_future` fails with `NotMounted` without attempting to mount first, so the URI is not classified as a file and fails to reveal `file.txt` in its parent folder.
3. Launch `strata` against a slow/stalling mount (>1 s):
   - Observe no `"Connecting to location…"` spinner overlay and no `Cancel` button to abort the mount and fall back to Home.

## Expected vs Actual

- **Expected** (matching `main`'s `src/ui/window/open_argument.rs:96-322`):
  1. On `IOErrorEnum::NotMounted`, mount the enclosing volume via `MountOperation` and retry `query_info_future` so unmounted remote file URIs reveal the file in its parent.
  2. If classification takes longer than 1 s (`CONNECTING_DELAY`), show an inline overlay with a spinner, `"Connecting to location…"`, and a `Cancel` button that aborts the mount, bumps navigation generation, and navigates to Home.
  3. On failure (missing, unreadable, or unreachable path/host), log via `location.diagnostic_path()` + `sanitize_failure_message(...)` and display an inline `"The requested location is unavailable\n<display_path>"` overlay with a `Retry` button (no modal error dialog, no credential leakage).
- **Actual**: None of the three behaviors exist; `kind()` returns `None` on errors/unmounted volumes and `shown()` calls `browser.navigate_location(location, true)`.

## Root Cause

- `strata-next`: `crates/strata-app/src/application/argument.rs:23-82` implements only a minimal `query_info_future` probe with no mount-on-`NotMounted`, no `CONNECTING_DELAY` timer, no `gio::Cancellable`, and no inline connecting or unavailable/Retry overlay state.
- `main` reference: `src/ui/window/open_argument.rs:96-322` (`OpenRequest`, `CONNECTING_DELAY`, `query_kind`, connecting/unavailable overlays).

## Proposed Fix

1. Port `OpenRequest`, `CONNECTING_DELAY` (1 s), `gio::Cancellable`, and mount-on-`NotMounted` (using `crate::mount_prompts`) to `crates/strata-app/src/application/argument.rs`.
2. Add inline connecting (`"Connecting to location…"` + spinner + `Cancel` → Home) and unavailable (`"The requested location is unavailable"` + sanitized display path + `Retry`) overlay states rendered in the pane surface.
3. Log failures with `location.diagnostic_path()` and `sanitize_failure_message(...)` so embedded credentials are never logged or displayed.
4. Reuse this pipeline from `shell/tabs.rs` / `tab_strip` for `BRW-NAV-06`.
5. Add offscreen tests for slow mount → connecting overlay → Cancel → Home, missing directory → Retry after creating it, and unmounted remote file URI classification.

## Resolution

Ported `OpenRequest`, `CONNECTING_DELAY` (1 s), `gio::Cancellable`, mount-on-`NotMounted` via `crate::mount_prompts::operation::BoundOperation`, and per-tab `OpenArgument` state to `crates/strata-app/src/application/argument.rs` with inline Rune overlays (`crates/strata-app/src/application/argument/view.rs`) rendered inside `body-files`. Added the missing `"Connecting to location…"` and `"The requested location is unavailable\n%{value1}"` entries across all 13 `data/locales/messages/` catalogs and offscreen behavioral tests in `crates/strata-app/src/application/argument/tests.rs`.
