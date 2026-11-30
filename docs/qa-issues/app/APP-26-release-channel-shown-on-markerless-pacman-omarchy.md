---
id: APP-26
title: "Release channel row is shown and enabled instead of hidden on markerless Omarchy and pacman installs"
status: fixed
severity: P2
area: app
source_pass: pass1
category: "Parity Gap"
feature_nodes: [app/updates/release-channels, app/updates/package-managed]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# APP-26: Release channel row is shown and enabled instead of hidden on markerless Omarchy and pacman installs

## Summary

On markerless Omarchy and pacman package-managed installs (where no `install-source.toml` marker exists and Strata always tracks `Channel::Stable`), `strata-next` still displays an enabled **Release channel** dropdown in Settings → Updates. Selecting a channel from that dropdown is silently ignored by `effective_update_channel()`, confusing users.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/settings_dialog/updates/view.rs:51,72`: `channel_disabled` only checks `!prefs.check_for_updates || managed.is_some() || updates.is_installing()`, and line 72 unconditionally pushes `channel_row(...)` regardless of `method.is_package_managed()`.
  - `crates/strata-app/src/settings_dialog/updates/messages.rs:10-15`: `effective_update_channel()` ignores the saved channel on markerless package-managed installs.

## Reproduction Steps

1. Run Strata with `UpdateMethod::Omarchy` or `UpdateMethod::Pacman` and no `install-source.toml` marker (`managed == None`) and `check_for_updates = true`.
2. Open Settings (`Ctrl+,`) → **Updates**.
3. Observe that the **Release channel** row is visible and enabled, and changing it has no effect on update checks.

## Expected vs Actual

- **Expected** (`main` `src/ui/settings/channel.rs:183-187`, `lgse/strata#196`): `channel_row` is shown (and searchable in Settings search) only when `managed.is_some() || !method.is_package_managed()`; markerless Omarchy and pacman installs hide the row completely.
- **Actual**: `updates/view.rs:72` always renders `channel_row`, leaving it enabled on markerless Omarchy/pacman installs while `effective_update_channel()` ignores it.

## Root Cause

- `crates/strata-app/src/settings_dialog/updates/view.rs:72` unconditionally pushes `channel_row(...)` without checking `managed.is_some() || !method.is_package_managed()`, and `settings_dialog/search_index.rs` does not gate the row's search availability on that condition.

## Proposed Fix

- In `crates/strata-app/src/settings_dialog/updates/view.rs:72`, push `channel_row` only when `managed.is_some() || !method.is_package_managed()`.
- Gate the Release channel row's search availability in `crates/strata-app/src/settings_dialog/search_index.rs` on the same predicate.
- Add unit tests in `crates/strata-app/src/settings_dialog/updates/tests.rs` asserting the Release channel row is hidden for `UpdateMethod::Omarchy` and `UpdateMethod::Pacman` when `managed.is_none()`, and shown when `managed.is_some()` or `UpdateMethod::InPlace`.

## Resolution

- Added shared `show_release_channel(method, managed)` in `crates/strata-app/src/settings_dialog/updates/messages.rs` (`managed.is_some() || method.is_some_and(|m| !m.is_package_managed())`) and exposed `UpdatesState::has_release_channel()` in `crates/strata-app/src/settings_dialog/updates/mod.rs`.
- Gated rendering of the **Release channel** row (and its choice menu) in `crates/strata-app/src/settings_dialog/updates/view.rs` on `updates.has_release_channel()`, closed any open `"release-channel"` choice popover in `sync_open_settings` when unavailable, and gated the `"channel"` search target in `crates/strata-app/src/settings_dialog/search_index.rs` via `Availability::update_channel`.
- Added unit and offscreen regression tests in `crates/strata-app/src/settings_dialog/search_index/tests.rs` and `crates/strata-app/src/settings_dialog/updates/tests.rs` covering markerless package-managed installs, pending detection, managed installs with a marker, and in-place installs.
