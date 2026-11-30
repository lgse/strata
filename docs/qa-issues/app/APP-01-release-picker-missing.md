---
id: APP-01
title: '"Install a specific release" release picker is missing'
status: fixed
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

## Resolution

Ported `main`'s **Install a specific release** release picker into `crates/strata-app/src/settings_dialog/updates/release_picker.rs` (with unit tests in `release_picker/tests.rs`):

- Shown in Settings → Updates under **PREFERENCES** and indexed in Settings search (`"release"`) only when `updater_enabled()`, no managed install metadata is present, and `method == Some(UpdateMethod::InPlace)` (with update method detection kicked off when Settings opens).
- Lazily fetches signed releases for the active channel via `strata_desktop::services::fetch_releases` when the menu opens, reusing the cached list for the same channel and invalidating/cancelling in-flight requests across channel switches and Settings close.
- Renders radio menu items (`menuitemradio`) showing version, build kind, localized publication date, and checked state on the installed version, plus loading, empty, and error/retry states with keyboard navigation.
- Selecting a non-installed release resolves its commit via `strata_desktop::services::resolve_release_commit` (disabling the picker until ready, falling back to original metadata on disconnect) and opens the standalone Update Dialog (`APP-02`) stacked over Settings with `UpdateOffer::Chosen` and focus return to the picker toggle.
- Ported all 6 missing release-picker strings across all 13 locales in `data/locales/` and `data/locales/messages/`.
