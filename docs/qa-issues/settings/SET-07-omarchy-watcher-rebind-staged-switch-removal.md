---
id: SET-07
title: "Omarchy theme watcher fails to rebind symlinks, flashes on staged switch, and never persists `mode = \"theme\"` on removal"
status: fixed
severity: P1
area: settings
source_pass: pass1
category: "Rune Bug"
feature_nodes: [settings/themes/omarchy, settings/themes]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# SET-07: Omarchy theme watcher fails to rebind symlinks, flashes on staged switch, and never persists `mode = "theme"` on removal

## Summary

Three live-tracking regressions affect Omarchy theme integration in `strata-next`: the resolved `current/theme` symlink target is watched only once at startup and never rebound after a theme switch, transient missing/mid-write states during a staged Omarchy switch flash Strata back to the built-in theme, and permanently deleting `~/.local/state/omarchy` leaves `preferences.mode = "omarchy"` on disk and fails to cancel any active theme-editor preview.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/theme.rs:131, 411-441`: `install_watches()` calls `omarchy_watch_dirs()` once during `ThemeEngine::load()` (`fs::canonicalize(state.join("theme")).ok()`); `reload_omarchy()` never updates `self.watches` when the symlink target changes.
  - `crates/strata-app/src/theme.rs:328-339, 373-381`: `read_omarchy()` returns `None` whenever either `theme.name` or `theme/colors.toml` is momentarily missing/unreadable, and `reload_omarchy()` unconditionally executes `self.omarchy = next` — dropping the active palette immediately without distinguishing staged switches from permanent Omarchy removal, and never writing `mode = "theme"` or cancelling editor preview.

## Reproduction Steps

1. **Symlink watch never rebinds**: Start Strata with `mode = "omarchy"` pointing `~/.local/state/omarchy/current/theme` to theme directory A; repoint the symlink to theme directory B; then edit `B/colors.toml` in place. Strata never live-reloads the edit to `B/colors.toml`.
2. **Mid-switch flash**: While running in `mode = "omarchy"`, briefly unlink `current/theme` or truncate `current/theme/colors.toml` as `omarchy-theme-set` does during a staged switch. Strata immediately flashes to the built-in theme instead of holding the last valid Omarchy palette.
3. **Permanent removal**: Delete `~/.local/state/omarchy` while Strata is running in `mode = "omarchy"`. Inspect `settings.toml` — `mode` remains `"omarchy"` instead of being saved as `"theme"`, and any active theme-editor preview is not cleared.

## Expected vs Actual

- **Expected**:
  1. `reload_omarchy()` rebinds the folder watch whenever `fs::canonicalize(current/theme)` moves to a new target directory, with 75 ms debouncing (`lgse/strata#1909`).
  2. Transient missing `current/theme` or unreadable/invalid `colors.toml` during a staged switch retains the last valid `OmarchyState` palette without flashing (`lgse/strata#958`, `lgse/strata#1554`).
  3. Permanent removal of `~/.local/state/omarchy` (neither `current` nor `theme.name` exists) clears any active theme-editor preview, saves `mode = "theme"`, restores the built-in theme, and hides the Omarchy switch (`lgse/strata#958`, `lgse/strata#1533`).
- **Actual**: None of the three behaviors occur in `strata-next`.

## Root Cause

- `crates/strata-app/src/theme.rs:411-441` (`install_watches`, `omarchy_watch_dirs`): canonicalizes `current/theme` only at startup and installs no dynamic rebinding or debounce.
- `crates/strata-app/src/theme.rs:328-339` (`ThemeEngine::reload_omarchy`) and `373-381` (`read_omarchy`): collapses both "state directory removed" and "transient staged switch / invalid TOML" into `None`, overwrites `self.omarchy = None`, and never updates `settings` (`mode = "theme"`) or clears `theme_preview`.
- `main` reference: `src/ui/theme/omarchy_state.rs`, `src/ui/theme/watch.rs`, `src/ui/theme.rs`, `src/ui/theme/tests/omarchy.rs`.

## Proposed Fix

1. Classify Omarchy reload reads into `Present(OmarchyState)` (valid `colors.toml`), `TransientInvalid` (`current` or `theme.name` still exists, keep last valid `OmarchyState`), and `Removed` (Omarchy state directory gone).
2. On `Removed`, clear any active theme-editor preview (`settings.clear_theme_preview()`), save `mode = "theme"` if currently `"omarchy"`, and set `self.omarchy = None`.
3. Track the watched canonical `current/theme` path on `ThemeEngine` and rebind the directory watch whenever it changes in `reload_omarchy()`, with a 75 ms debounce.
4. Port tests matching `src/ui/theme/tests/omarchy.rs` (repoint symlink + edit new target, briefly remove `current/theme`, truncate `colors.toml`, and delete `~/.local/state/omarchy`).

## Resolution

Replaced the static startup-only Omarchy folder watches with `OmarchyWatcher` (`crates/strata-app/src/theme/omarchy.rs`) mirroring `main` and `CustomThemeWatcher`:

- Classifies off-UI-thread reads of `~/.local/state/omarchy/current` into `OmarchyRead::Present(OmarchyState)` (valid `theme.name` and parseable Quattro `theme/colors.toml`), `OmarchyRead::TransientInvalid` (`theme.name` still exists while `current/theme` is unlinked or `colors.toml` is truncated/invalid), and `OmarchyRead::Removed` (`theme.name` gone).
- Retains the last valid `OmarchyState` on `TransientInvalid` so staged theme switches never flash back to the built-in theme or rewrite `settings.toml`.
- On `Removed` while `mode == "omarchy"`, clears any active theme-editor preview and closes any open Omarchy variant popover, persists `mode = "theme"` to `settings.toml` (propagating to sibling windows), clears `self.omarchy`, restores the built-in theme, and hides the Omarchy switch.
- Watches the canonical `current/theme` target directory plus existing state ancestors up to `HOME` with 75 ms debouncing, event filtering, dynamic monitor rebinding on symlink switches and state-tree deletion/recreation, generation guards against stale queued snapshots, and timer/monitor cleanup on `Drop`.
- Added behavioral regression tests in `crates/strata-app/src/theme/omarchy/tests.rs`.
