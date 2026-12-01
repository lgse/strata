---
id: APP-22
title: "Default-table overrides for Hidden files and Back/Forward still fire in 10xer mode"
status: fixed
severity: P3
area: app
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [app/keyboard-shortcuts/remapping, app/window/key-dispatch]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# APP-22: Default-table overrides for Hidden files and Back/Forward still fire in 10xer mode

## Summary

A known bug from `main` (`lgse/strata#1885`) remains present in `strata-next`: custom keys added to `[keymap.default]` for `HIDDEN_FILES`, `HISTORY_BACK`, and `HISTORY_FORWARD` still fire while 10xer mode is active, even though Settings → Keyboard's 10xer table hides them and users expect Default-table overrides to apply only in Default mode.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: `crates/strata-app/src/commands/browser.rs:170-200` registers `HIDDEN_FILES.in_map(Map::Default)` at `Stage::FileCommands` and `HISTORY_BACK.in_map(Map::Default)` / `HISTORY_FORWARD.in_map(Map::Default)` at `Stage::ItemNavigation` with no `!shell::preferences(app).tenxer_mode` guard.

## Reproduction Steps

1. In Settings → Keyboard (`Default` table) or `settings.toml` (`[keymap.default]`), add a custom key (e.g., `F9`) to `toggle_hidden_files`, `history_back`, or `history_forward`.
2. Switch Strata to **10xer mode** (`tenxer_mode = true`).
3. Press `F9` in the file list.
4. Observe that hidden files toggle (or history navigates) even though 10xer mode is active and the 10xer keymap table does not show that binding.

## Expected vs Actual

- **Expected**: Bindings configured only in `[keymap.default]` (`Map::Default`) fire only when `tenxer_mode == false`.
- **Actual**: `HIDDEN_FILES.in_map(Map::Default)`, `HISTORY_BACK.in_map(Map::Default)`, and `HISTORY_FORWARD.in_map(Map::Default)` match and execute even when `tenxer_mode == true`.

## Root Cause

- `crates/strata-app/src/commands/browser.rs:170-200` registers `Map::Default`-scoped bindings without checking `!shell::preferences(app).tenxer_mode` in their `.when(...)` predicate (matching the carried-over bug in `main`'s `src/ui/window/keyboard/commands.rs`).

## Proposed Fix

- Add a `!shell::preferences(app).tenxer_mode` guard (e.g., `when: |app, _| !shell::preferences(app).tenxer_mode`) to all `Map::Default`-only registrations in `crates/strata-app/src/commands/browser.rs:170-200`.
- Add a unit test in `crates/strata-app/src/commands/` verifying that a custom `[keymap.default]` binding for `toggle_hidden_files`, `history_back`, and `history_forward` fires in Default mode and does not fire in 10xer mode.

## Resolution

- Guarded the `Map::Default`-scoped `HIDDEN_FILES`, `HISTORY_BACK`, and `HISTORY_FORWARD` registrations in `crates/strata-app/src/commands/browser.rs` with `default_mode` (`!shell::preferences(app).tenxer_mode`) so `[keymap.default]` overrides no longer fire in 10xer mode.
- Updated `crates/strata-app/src/tenxer/preview_keys.rs` and `crates/strata-app/src/tenxer/keys.rs` so non-typed `Map::Tenxer` bindings for hidden files and history navigation continue working from focused previews and window chrome without reading `[keymap.default]`.
- Updated `docs/keymap.md` and added behavioral regression tests in `crates/strata-app/src/commands/tests.rs` and `crates/strata-app/src/tenxer/preview_keys/tests.rs`.
