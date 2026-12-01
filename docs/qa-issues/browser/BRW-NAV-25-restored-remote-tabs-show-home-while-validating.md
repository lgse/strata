---
id: BRW-NAV-25
title: "Restored remote URI tabs display \"Home\" instead of their location name while validating"
status: fixed
severity: P3
area: browser
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [browser/tabs/session-restore, browser/tabs]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-25: Restored remote URI tabs display "Home" instead of their location name while validating

## Summary

During tab session restore, remote URI tabs (`sftp://`, `smb://`, etc.) return early before calling `set_awaited(app, key, Some(location.clone()))`. While such a tab is validating or mounting, its `active_location()` is `None` and its `awaited` location is `None`, so the tab label renders `"Home"` instead of the share's name. This `main` bug persists identically in `strata-next`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/shell/tabs/session.rs:89-97`:
  ```rust
  fn reopen_tab(app: &mut App, key: TabKey, location: Location, tx: &mut Tx) {
      if location.native_path().is_none() {
          navigate_tab(app, key, location, tx);
          return;
      }
      set_awaited(app, key, Some(location.clone()));
      if key == shown_tab(app) {
          app.retitle(tx);
      }
  ```
  The `location.native_path().is_none()` early return skips `set_awaited` and `app.retitle(tx)`, leaving `located()` returning `None` → `"Home"` until validation completes.

## Reproduction Steps

1. Seed `$XDG_STATE_HOME/strata/tabs.toml` with a saved remote URI tab (e.g., `sftp://host/share`) whose mount/validation is slow or pending.
2. Launch Strata cleanly (restoring the saved tab session).
3. Inspect the tab strip label for the pending remote tab before validation finishes.

## Expected vs Actual

- **Expected**: While a restored remote URI tab is validating or mounting, its tab label (and window title if active) displays the remote location's name (e.g., `"share"`), not `"Home"`.
- **Actual**: Because `set_awaited` is skipped on the `native_path().is_none()` branch, `located()` returns `None` and the tab displays `"Home"` until navigation succeeds.

## Root Cause

- `strata-next`: `crates/strata-app/src/shell/tabs/session.rs:89-97` (`reopen_tab`) returns early for non-native locations before setting `set_awaited(app, key, Some(location.clone()))` and calling `app.retitle(tx)`.
- `main` reference: `src/ui/window/composition/tabs.rs:726-731` has the same ordering bug.

## Proposed Fix

1. In `crates/strata-app/src/shell/tabs/session.rs:89-97`, call `set_awaited(app, key, Some(location.clone()))` and `if key == shown_tab(app) { app.retitle(tx); }` **before** the `if location.native_path().is_none()` check.
2. Ensure `awaited` is cleared once the remote navigation settles or fails.
3. Add a session-restore unit test with a pending `sftp://host/share` tab asserting its label is `"share"`, not `"Home"`.

## Resolution

Updated `reopen_tab` (`crates/strata-app/src/shell/tabs/session.rs`) so restored non-native URI tabs record their `awaited` location (bound to the browser's navigation generation) and refresh the window title while validation or mounting is in flight, preserving pending remote URIs during session saves. Cleared `awaited` cleanly whenever navigation arrives, fails (validation rejection, mount failure, abandoned auth retry, or cancelled mount), or is superseded by another navigation. Added behavioral tests in `crates/strata-app/src/shell/tabs/session/tests.rs`.
