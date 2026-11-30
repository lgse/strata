---
id: APP-02
title: "Standalone Update Dialog is missing (sidebar notice jumps to Settings)"
status: fixed
severity: P1
area: app
source_pass: pass1
category: "Parity Gap"
feature_nodes: [app/updates/install, app/updates, app/updates/release-channels, app/updates/package-managed]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# APP-02: Standalone Update Dialog is missing (sidebar notice jumps to Settings)

## Summary

The dedicated modal Update Dialog (`"Strata vX is available"` / `"Install Strata vX"`) is missing on `strata-next`. Clicking the sidebar update notice jumps directly to Settings → Updates instead, losing the version transition header, release identity rows, formatted release notes with GitHub link, dismiss-to-cancel behavior, finalizing lock, and live channel-withdrawal banner.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: `crates/strata-app/src/sidebar/update_notice.rs:59` binds `.on_press_tx(|app: &mut App, tx: &mut Tx| settings_dialog::open_updates_page_tx(app, tx))`. Searching `crates/strata-app/` confirms no `update_dialog` module or modal implementation exists.

## Reproduction Steps

1. Run a build of `strata` with an available update (e.g., `STRATA_RELEASE_TAG=v0.0.1` against a mock/live release feed) so the sidebar update notice renders.
2. Click the sidebar update notice row (`update_notice.rs`).
3. Observe that Settings opens to the Updates page instead of presenting a standalone modal Update Dialog.

## Expected vs Actual

- **Expected**: Clicking the sidebar update notice (or choosing a release from the release picker in `APP-01`) opens a dedicated modal dialog (`main` `src/ui/settings/update_dialog.rs`) displaying `"Installed vA → Available vB"`, metadata rows (`Channel`, `Tag`, `Commit`, `Published`) for prerelease/chosen releases, scrollable formatted `"What's new"` notes with `"View release on GitHub"`, live download/verifying/finalizing progress with dismiss-to-cancel and finalizing-lock protection, and live channel-withdrawal notice (`"This build is no longer offered on your update channel — check for updates again."`).
- **Actual**: Clicking the notice calls `settings_dialog::open_updates_page_tx(app, tx)`, and no standalone update modal exists in `strata-app`.

## Root Cause

- `crates/strata-app/src/sidebar/update_notice.rs:59` routes press events to `settings_dialog::open_updates_page_tx` instead of opening an update modal.
- `main`'s `src/ui/settings/update_dialog.rs:1-450` has not yet been ported onto `strata_components::dialog::StrataDialog`.

## Proposed Fix

- Port `main`'s `src/ui/settings/update_dialog.rs` onto `StrataDialog` (e.g., `crates/strata-app/src/settings_dialog/updates/dialog.rs`), supporting version transition header, prerelease/picked-release identity rows, formatted release notes (`APP-03`), `"View release on GitHub"`, live progress/cancellation, `.blocking(true)` while finalizing, and live channel-withdrawal handling.
- Wire `crates/strata-app/src/sidebar/update_notice.rs:59` and the release picker (`APP-01`) to open the standalone Update Dialog.
- Add unit tests mirroring `main`'s `src/ui/settings/tests/update_dialog.rs`.

## Resolution

Ported `main`'s standalone Update Dialog onto `StrataDialog` under `crates/strata-app/src/settings_dialog/updates/dialog/` (`mod.rs`, `view.rs`, `tests.rs`), hosted in `Place::Dialogs` so it opens directly from the sidebar update notice without opening Settings and stacks cleanly above Settings when opened for a chosen release (`APP-01`). Wired `crates/strata-app/src/sidebar/update_notice.rs` to open the dialog directly with focus restoration to `sidebar-update-notice`, ported missing translations across all 13 locale catalogs, fixed `InstallLock::try_acquire` so a rejected acquisition does not drop and release the held lock, and added behavioral offscreen tests covering notes/links, metadata rows, dismiss-to-cancel, finalizing lock, package-managed instructions/retry, and live channel withdrawal.
