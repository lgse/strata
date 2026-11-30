---
id: SET-03
title: "User stylesheet / `overrides.toml` (and `style.css` migration) is unwired in `strata-app`"
status: fixed
severity: P1
area: settings
source_pass: pass1
category: "Parity Gap"
feature_nodes: [settings/themes]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# SET-03: User stylesheet / `overrides.toml` (and `style.css` migration) is unwired in `strata-app`

## Summary

`strata-kit` already implements `overrides.toml` parsing and one-time `style.css` → `overrides.toml` migration as the Rune replacement for `main`'s live-reloaded `$XDG_CONFIG_HOME/strata/style.css` user stylesheet. However, `strata-app` never loads, migrates, watches, or applies `$XDG_CONFIG_HOME/strata/overrides.toml` to `Look`, leaving users with no working customization mechanism beyond the 9 theme tokens and providing no migration for existing `style.css` files.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-kit/src/overrides/` and `crates/strata-kit/src/overrides/MIGRATION.md` implement `overrides.toml` parsing, application, and `style.css` migration (and are demonstrated in `crates/strata-gallery/examples/shell/args.rs`).
  - Searching `overrides` across `crates/strata-app/src/` yields zero references; `ThemeEngine::build_look()` (`crates/strata-app/src/theme.rs:259-303`) returns `theme.look().with_params(&params)` without applying user overrides.

## Reproduction Steps

1. Place a valid `$XDG_CONFIG_HOME/strata/overrides.toml` (or legacy `$XDG_CONFIG_HOME/strata/style.css`) in Strata's config directory.
2. Launch `strata-next` and observe the UI and config directory.
3. Edit or delete `overrides.toml` while Strata is running.

## Expected vs Actual

- **Expected**: On startup, `strata-app` runs one-time `style.css` → `overrides.toml` migration if applicable, loads `$XDG_CONFIG_HOME/strata/overrides.toml`, applies it on top of `theme.look().with_params(&params)`, and watches it (with 75 ms debounce, symlink target support, warning logs on invalid rules with partial apply, and clean reset on deletion) (`main`: `src/ui/theme.rs`, `src/ui/theme/watch.rs`, `docs/themes.md`).
- **Actual**: Both `overrides.toml` and `style.css` are completely ignored; no migration runs and edits have zero visual effect.

## Root Cause

- `crates/strata-app/src/theme.rs:113-145` (`ThemeEngine::load`), `crates/strata-app/src/theme.rs:259-303` (`ThemeEngine::build_look`), and `crates/strata-app/src/theme.rs:411-424` (`install_watches`) contain no integration with `strata_kit::overrides`.
- `main` reference: `src/ui/theme.rs`, `src/ui/theme/watch.rs`.

## Proposed Fix

1. On `ThemeEngine::load` (`crates/strata-app/src/theme.rs`), invoke `strata_kit::overrides` one-time migration from `$XDG_CONFIG_HOME/strata/style.css` to `overrides.toml` when present and `overrides.toml` does not yet exist.
2. Load and store parsed `Overrides` on `ThemeEngine`, applying them in `ThemeEngine::build_look()` right after `theme.look().with_params(&params)`.
3. Watch `$XDG_CONFIG_HOME/strata/overrides.toml` (and resolved symlink targets) with a 75 ms debounce, logging warnings on invalid rules while preserving partial apply and resetting cleanly when the file is removed or unreadable.
4. Add unit tests covering initial load, live reload, symlink edits, invalid rule warning + partial apply, file deletion reset, and `style.css` migration.

## Resolution

Wired `strata_kit::overrides` into `strata-app` (`crates/strata-app/src/theme/overrides.rs`, `crates/strata-app/src/theme.rs`, and `crates/strata-app/src/shell/preferences.rs`):

- Runs a process-deduplicated one-time migration from `$XDG_CONFIG_HOME/strata/style.css` to `$XDG_CONFIG_HOME/strata/overrides.toml` in `ThemeEngine::load` when `overrides.toml` (including any dangling symlink) is absent, creating `overrides.toml` atomically without modifying `style.css` or creating an empty file when zero rules convert, and logging `tracing::warn!` for unconverted rules.
- Loads and stores parsed `Overrides` on `ThemeEngine` and applies them last in `ThemeEngine::build_look()` on top of built-in themes, custom themes, Omarchy, follow-system polarity, theme-editor previews, and appearance parameters (`LookParams`).
- Added `OverridesWatcher` to watch `$XDG_CONFIG_HOME/strata/overrides.toml` (falling back to the nearest existing ancestor directory when the config directory does not exist yet) plus every resolved multi-hop or dangling symlink target directory with a 75 ms debounce, off-UI-thread disk reads via `storage::writer::run`, generation guards against stale queued snapshots, `tracing::warn!` on invalid rules/read errors with partial apply or clean reset on deletion/unreadable files, and timer/monitor cleanup on `Drop`.
- Added behavioral tests in `crates/strata-app/src/theme/overrides/tests.rs` covering startup load across modes, one-time `style.css` migration, live direct/atomic edits, partial apply + warnings, unreadable/deletion reset, multi-hop and dangling symlink rebinding, missing config directory creation, 75 ms burst debouncing, clean `Drop` cancellation, and stale snapshot rejection.
