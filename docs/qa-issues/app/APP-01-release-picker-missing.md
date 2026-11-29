---
id: APP-01
title: '"Install a specific release" release picker is missing'
status: open
severity: P1
area: app
source_pass: pass1
category: "Parity Gap"
feature_nodes: [app/updates/release-picker]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# APP-01: "Install a specific release" release picker is missing

## Summary

The **Install a specific release** row and release-list menu in Settings → Updates are completely absent on `strata-next`, even though `strata-desktop` still exports `fetch_releases` and `resolve_release_commit`. Users on in-place installs cannot browse signed releases on their active channel, switch builds, or roll back to an older version.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**: Verified in `crates/strata-app/src/settings_dialog/updates/view.rs:44-75` (renders only `managed_banner_row`, `check_status_row`, `auto-updates` switch, and `channel_row`) and live in Settings → Updates where no release-picker row appears. Zero callers of `fetch_releases` or `resolve_release_commit` exist in `crates/strata-app/` (only a stale fixture label in `crates/strata-components/src/controls/settings_search/fixture.rs:446`).

## Reproduction Steps

1. Start an in-place build of `strata` (without `STRATA_UPDATER=disabled` and outside package-managed installs).
2. Open Settings (`Ctrl+,`) and select the **Updates** page.
3. Inspect the Updates group card and search Settings for `"Install a specific release"`.
4. Observe that no **Install a specific release** row or release-selection menu exists.

## Expected vs Actual

- **Expected**: On `UpdateMethod::InPlace` installs (`main` `src/ui/settings/release_picker.rs`), Settings → Updates includes an **Install a specific release** row that lazily fetches signed releases on the active channel, lists them as radio menu items with build kind and date, and opens the update dialog for the selected release.
- **Actual**: `settings_dialog/updates/view.rs:44-75` never constructs a release-picker row or menu, and `settings_dialog/search_index.rs` does not index it.

## Root Cause

- `crates/strata-app/src/settings_dialog/updates/view.rs:44-75` (`build`) populates `rows` with only `managed_banner_row`, `check_status_row`, the `auto-updates` switch, and `channel_row`.
- `crates/strata-desktop/src/services/mod.rs:17` still exports `fetch_releases` and `resolve_release_commit`, but no module under `crates/strata-app/src/settings_dialog/updates/` was ported from `main`'s `src/ui/settings/release_picker.rs:1-420`.

## Proposed Fix

- Port `main`'s `src/ui/settings/release_picker.rs` into `crates/strata-app/src/settings_dialog/updates/` as a row shown only when `method == UpdateMethod::InPlace`, using `strata_desktop::services::{fetch_releases, resolve_release_commit}` to lazily fetch and resolve signed releases.
- Wire selection into the standalone Update Dialog (`APP-02`) and register the row in `crates/strata-app/src/settings_dialog/search_index.rs` (available only when `method == UpdateMethod::InPlace` and updater is enabled).
- Add unit tests mirroring `main`'s `src/ui/settings/tests/release_picker.rs` covering lazy fetch, channel switching, radio state, and error recovery.
