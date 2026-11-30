---
id: SET-04
title: "Custom theme live watcher drops symlink targets, loses mid-write palette, and lacks debounce"
status: fixed
severity: P1
area: settings
source_pass: pass1
category: "Rune Bug"
feature_nodes: [settings/themes]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# SET-04: Custom theme live watcher drops symlink targets, loses mid-write palette, and lacks debounce

## Summary

`strata-next`'s custom theme reloader regresses three live-reload guarantees from `main`: it never watches the resolved target directories of symlinked `.toml` theme files, it drops the active custom theme back to `azure-glow` if its file is truncated mid-write or temporarily invalid, and it runs an un-debounced, unfiltered directory reload while silently swallowing TOML parse errors without logging warnings.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live` (silent parse error verified live; symlink and mid-write palette loss verified in source)
- **Evidence**:
  - Live `qa-agent.sh ver-set`: placing malformed `broken.toml` (`not valid toml = [`) into `$XDG_CONFIG_HOME/strata/themes/` and restarting logged zero warnings or errors mentioning `broken` or `parse_custom` in `strata.log`.
  - Verified in `crates/strata-app/src/theme.rs:319-326, 350-371, 401-409`: `watch_custom_themes()` watches only `themes_directory()`, `reload_custom()` replaces `self.library = Library::new(read_custom_themes())` unconditionally, and `read_custom_themes()` discards `Err` from `parse_custom(stem, &contents)` via `if let Ok(theme) = ...`.

## Reproduction Steps

1. **Silent parse errors** (live via `qa-agent.sh`):
   ```bash
   "$QA" ver-set exec 'mkdir -p "$XDG_CONFIG_HOME/strata/themes" && echo "not valid toml = [" > "$XDG_CONFIG_HOME/strata/themes/broken.toml"'
   "$QA" ver-set restart
   "$QA" ver-set log | grep -iE "broken|theme|parse"
   ```
   Observe zero warnings logged.
2. **Symlinked theme**: Symlink `$XDG_CONFIG_HOME/strata/themes/my.toml -> ~/dotfiles/my.toml`, select `my`, and edit `~/dotfiles/my.toml` in place — Strata does not live-reload because `~/dotfiles` is not watched.
3. **Mid-write truncation**: Select a non-bundled custom theme `my.toml`, truncate or write partial TOML to it — `reload_custom()` immediately removes `my` from `self.library` and flashes Strata back to `azure-glow`.

## Expected vs Actual

- **Expected**: Custom theme watcher debounces reloads (75 ms), filters to `.toml` paths, resolves symlink targets (and canonical parent folders for dangling links) rebinding on every reload, retains the currently active non-bundled custom theme's last valid in-memory palette while its file is unreadable/invalid mid-write, and logs `tracing::warn!` on invalid `.toml` files (`main`: `src/ui/theme/watch.rs:1-220`, `src/ui/theme/library.rs`, `lgse/strata#1620`, `lgse/strata#1887`).
- **Actual**: Symlink targets are never watched, mid-write truncation resets active colors to `azure-glow`, non-`.toml` file churn triggers immediate full reloads, and parse errors are silently discarded.

## Root Cause

- `crates/strata-app/src/theme.rs:401-409` (`watch_custom_themes`): calls `watch(&Location::local(themes_directory()), Watched::Folder, ...)` with no `.toml` filter, no 75 ms debounce, and no resolution of symlink target directories.
- `crates/strata-app/src/theme.rs:319-326` (`ThemeEngine::reload_custom`): unconditionally constructs `Library::new(read_custom_themes())`, dropping any active custom theme whose file is temporarily truncated/invalid rather than preserving its last valid `Theme`.
- `crates/strata-app/src/theme.rs:350-371` (`read_custom_themes`): `if let Ok(theme) = parse_custom(stem, &contents)` silently ignores `Err` without logging a warning.
- `main` reference: `src/ui/theme/watch.rs:1-220`, `src/ui/theme/library.rs`, `src/ui/theme/tests/live.rs`.

## Proposed Fix

1. Port `main`'s debounced (75 ms), `.toml`-filtered custom theme watcher into `crates/strata-app/src/theme.rs` that resolves `.toml` symlink targets (and canonical parent folders for dangling links) and rebinds target watches on every reload.
2. In `reload_custom()`, preserve the currently active non-bundled custom theme's last valid `Theme` inside `Library` while its file is temporarily unreadable or invalid on disk.
3. Log `tracing::warn!` (with filename and error) whenever `parse_custom` fails in `read_custom_themes()`.
4. Add tests mirroring `src/ui/theme/tests/live.rs` covering symlink rewrites, dangling link creation, mid-write truncation, burst writes, and invalid-TOML warning logging.

## Resolution

- Added `crates/strata-app/src/theme/watch.rs` (`CustomThemeWatcher`) with a 75 ms debounced, `.toml`-filtered folder watch on `themes_directory()` that resolves `.toml` symlink targets (and canonical parent folders for dangling links), rebinds linked target directory watches on every reload, runs disk scans off the UI thread via `storage::writer::run`, and cancels pending timers and monitor handles on drop.
- Updated `ThemeEngine::reload_custom()` / `adopt_custom_themes()` to retain the active custom theme's last valid `Theme` while its `.toml` entry remains on disk during mid-write truncation or invalid edits, while still dropping it cleanly when the file is actually removed.
- Emitted `tracing::warn!` (with path and error details) on custom theme read/parse failures.
- Added behavioral tests in `crates/strata-app/src/theme/watch/tests.rs` covering symlink target edits, dangling link resolution and unbinding, mid-write truncation vs deletion, bundled override mid-write vs deletion, non-`.toml` filtering, 75 ms burst debounce, invalid-TOML warnings, and clean drop with an armed timer.
