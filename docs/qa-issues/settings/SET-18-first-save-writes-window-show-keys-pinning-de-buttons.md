---
id: SET-18
title: "First save with no `settings.toml` writes `window_show_*` keys, pinning desktop-default buttons across DEs"
status: fixed
severity: P2
area: settings
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [settings/preferences/storage]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# SET-18: First save with no `settings.toml` writes `window_show_*` keys, pinning desktop-default buttons across DEs

## Summary

Both `main` and `strata-next` serialize the full `Preferences` snapshot (`snapshot.clone()`) when creating `$XDG_CONFIG_HOME/strata/settings.toml` for the first time. Because `window_show_close`, `window_show_minimize`, and `window_show_maximize` are initialized to desktop-detected defaults (`default_window_buttons()`) and serialized unconditionally, changing any unrelated preference on a fresh profile under GNOME permanently writes `window_show_* = true` to disk — causing subsequent launches under Hyprland/Sway to keep all three window buttons visible instead of hiding them.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-desktop/src/settings/persistence.rs:124-141` (`merged_settings`): when `on_disk` is `None`, returns `snapshot.clone()` verbatim rather than writing only `changed` keys (or omitting untouched desktop-detected button defaults).
  - `crates/strata-desktop/src/settings.rs:183-188`: `window_show_close`, `window_show_minimize`, and `window_show_maximize` are plain `bool` fields populated from `default_window_buttons()` and always included in `snapshot`.

## Reproduction Steps

1. Start with a clean `$XDG_CONFIG_HOME/strata` directory (no `settings.toml`).
2. Launch Strata under `XDG_CURRENT_DESKTOP=GNOME`.
3. Open Settings (`Ctrl+,`) and toggle an unrelated preference (e.g., `Units` → `Imperial`).
4. Inspect `$XDG_CONFIG_HOME/strata/settings.toml` — `window_show_close = true`, `window_show_minimize = true`, and `window_show_maximize = true` were all written even though the user never touched Window buttons.
5. Restart Strata with the same config directory under `XDG_CURRENT_DESKTOP=Hyprland` — all three window buttons remain shown instead of following Hyprland's default (hidden).

## Expected vs Actual

- **Expected**: Untouched desktop-default `window_show_*` settings are not pinned to disk when an unrelated preference triggers the initial creation of `settings.toml`, so moving a fresh profile from GNOME to Hyprland continues to respect each desktop's default window-button policy (`lgse/strata#2448`).
- **Actual**: The first save writes `snapshot.clone()`, unconditionally persisting all three `window_show_*` booleans from whichever desktop environment happened to run first.

## Root Cause

- `crates/strata-desktop/src/settings/persistence.rs:129-139`:
  ```rust
  let merged = match on_disk {
      None => snapshot.clone(),
      Some(contents) => { ... }
  };
  ```
- `crates/strata-desktop/src/settings.rs:183-188`: `window_show_close`, `window_show_minimize`, and `window_show_maximize` are serialized unconditionally as `bool` values instead of optional overrides or being excluded when untouched on initial save.
- `main` reference: `src/ui/preferences/persistence.rs:124-136` (`lgse/strata#2448`).

## Proposed Fix

1. Either serialize only `changed` keys (plus required baseline keys like `mode`/`theme`) when `on_disk == None` in `merged_settings()`, or model `window_show_close` / `window_show_minimize` / `window_show_maximize` as `Option<bool>` (`skip_serializing_if = "Option::is_none"`) resolved via `default_window_buttons()` at read time so untouched defaults are never persisted.
2. Add a unit test in `crates/strata-desktop/src/settings/persistence` verifying that starting with no `settings.toml` under `XDG_CURRENT_DESKTOP=GNOME`, changing `unit_system`, and reloading under `XDG_CURRENT_DESKTOP=Hyprland` keeps Hyprland's default window-button visibility.

## Resolution

Updated `merged_settings_observing` (`crates/strata-desktop/src/settings/persistence.rs`) to strip untouched desktop-detected `window_show_close`, `window_show_minimize`, and `window_show_maximize` keys from the initial `settings.toml` table when no file exists on disk (`on_disk.is_none()`), keeping any key present in `changed` and preserving explicit keys on subsequent saves. Added cross-desktop behavioral persistence tests in `crates/strata-desktop/src/settings/saving/tests.rs`.
