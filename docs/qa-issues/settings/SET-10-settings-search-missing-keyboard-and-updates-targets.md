---
id: SET-10
title: "Settings-wide search does not search Keyboard shortcuts/actions and omits Updates rollback & release-notes targets"
status: fixed
severity: P1
area: settings
source_pass: pass1
category: "Parity Gap"
feature_nodes: [settings/preferences, app/keyboard-shortcuts/remapping]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: [APP-12]
---

# SET-10: Settings-wide search does not search Keyboard shortcuts/actions and omits Updates rollback & release-notes targets

## Summary

Settings-wide search in `strata-next` registers only a single static row for the entire Keyboard page (`KEYBOARD_SHORTCUTS`), so searching for any individual action name (`"Rename"`, `"Sort chord"`), keybinding (`"F2"`, `"Ctrl+R"`), or installed custom-action slot name fails to find or filter the Keyboard page (nor switch Default/10xer tables). Additionally, `search_index.rs` omits the Updates `"release"` (`rollback`/`downgrade`) and `"notes"` (`release notes`) targets, drops `"desktop integration"` from the `"desktop"` row's aliases, and omits `正體中文` from `"language"` aliases.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-set` Accessibility tree:
    - Typing `"rollback"` in `Search settings`:
      ```text
      search-input#settings-search-field role="text" name="Search settings" text="rollback" [focused]
      status#settings-search-status role="status bar" name="No settings match your search."
      label#settings-search-empty role="label" name="No settings match your search."
      ```
    - Typing `"rename"` in `Search settings`:
      ```text
      search-input#settings-search-field role="text" name="Search settings" text="rename" [focused]
      status#settings-search-status role="status bar" name="1 result"
      label role="label" name="Default sort"
      ```
      (Only 1 fuzzy hit on General → Default sort; Keyboard page's `"Rename"` shortcut is never indexed or shown.)
  - Verified in `crates/strata-app/src/settings_dialog/search_index.rs:454-488` and `crates/strata-app/src/settings_dialog/keyboard.rs:136-163`.

## Reproduction Steps

1. Launch Strata via `qa-drive.sh` or `qa-agent.sh`:
   ```json
   {"key":"ctrl+comma"}
   {"wait":{"dialog":"Settings"}}
   {"click":{"role":"text","name":"Search settings"}}
   {"type":"rollback"}
   {"query":"tree"}
   ```
2. Observe `"No settings match your search."`.
3. Replace the query with `"rename"` or `"F2"` or `"desktop integration"`:
   ```json
   {"key":"ctrl+a"}
   {"type":"rename"}
   {"query":"tree"}
   ```
4. Observe that Keyboard shortcuts are completely absent from Settings search results.

## Expected vs Actual

- **Expected**:
  1. Searching `"Rename"`, `"F2"`, `"Ctrl+R"`, `"Sort chord"`, or an installed custom action's name in Settings-wide search surfaces the Keyboard page and filters it to matching shortcut rows, keeping the Default/10xer switcher visible even when only the non-active map matches, while `"keybindings"` matches both General's Shortcuts row and Keyboard rows (`main`: `src/ui/settings/search/matching.rs:192-229`, `lgse/strata#1885`).
  2. Searching `"rollback"`, `"downgrade"`, or `"release notes"` matches Updates → `"release"` / `"notes"` targets when available (`main`: `src/ui/settings/search/targets.rs:347-358`, `lgse/strata#1781`, `lgse/strata#1934`).
  3. Searching `"desktop integration"` matches General → `"System file manager"` and `"正體中文"` matches Language.
- **Actual**: None of the per-command Keyboard shortcuts, Updates `"release"`/`"notes"` rows, or `"desktop integration"`/`正體中文` aliases match in Settings-wide search.

## Root Cause

- `crates/strata-app/src/settings_dialog/search_index.rs:454-460`: registers only one static `KEYBOARD_SHORTCUTS` row with generic keywords instead of per-command `IndexRow::group(KEYBOARD_SHORTCUTS)` member rows carrying command titles, live Default/10xer bindings, and custom action slot names.
- `crates/strata-app/src/settings_dialog/keyboard.rs:136-163`: `keyboard::build()` checks only `ctx.search.shows_row(app, KEYBOARD_SHORTCUTS)` and filters solely by the page-local `Search keybinds` query rather than `ctx.search.shows_row` per command.
- `crates/strata-app/src/settings_dialog/search_index.rs:468-488`: Updates indexes only `"check"`, `"auto-updates"`, and `"channel"`, omitting `"release"` and `"notes"` (and `updates/view.rs` lacks the release-picker row, tracked separately under `APP-01`).
- `crates/strata-app/src/settings_dialog/search_index.rs:266-271`: `"desktop"` row uses title `"System file manager"` without `"desktop integration"` in its aliases.
- `main` reference: `src/ui/settings/search/matching.rs:192-229`, `src/ui/settings/search/targets.rs:21, 347-358`, `src/ui/settings/keyboard.rs`.

## Proposed Fix

1. Extend `search_index::build_index` (`crates/strata-app/src/settings_dialog/search_index.rs`) to accept live keymap and custom-action catalog metadata and register per-command Keyboard member rows via `IndexRow::group(KEYBOARD_SHORTCUTS)` (supported by `strata-components`'s `SettingsSearch` `row_group`), including live bindings from both Default and 10xer maps and custom-action slot names.
2. Update `keyboard::build()` (`crates/strata-app/src/settings_dialog/keyboard.rs`) to filter rows by `ctx.search.shows_row` when Settings search is active, keeping the Default/10xer switcher visible when only the hidden map matches.
3. Add Updates `"release"` and `"notes"` search targets (gated on availability), add `"desktop integration"` to `"desktop"`, and add `"正體中文"` to `"language"`.
4. Add unit/offscreen tests in `settings_dialog` verifying Settings-wide search for `"Rename"`, `"F2"`, `"Ctrl+R"`, `"Sort chord"`, `"rollback"`, `"release notes"`, and `"desktop integration"`.

## Resolution

- Indexed per-command Keyboard member rows via `IndexRow::member(..., KEYBOARD_SHORTCUTS, ...)` in `crates/strata-app/src/settings_dialog/search_index.rs` and `keyboard/names.rs` with localized/English command titles, live Default and 10xer key labels, and installed custom-action slot names, backed by `IndexStamp` live refresh when keybindings, custom actions, locale, or target availability change.
- Updated `crates/strata-app/src/settings_dialog/keyboard.rs` and `keyboard/rows.rs` to filter rows via `ctx.search.shows_row`, wrap rows with `ctx.search.row`, highlight matching titles, keep the Default/10xer switcher visible, and automatically switch `keyboard.shown` when Settings-wide search matches only the hidden table (while respecting manual table switches and leaving page-local keybind filtering scoped to the shown table).
- Added Updates `"release"` (`rollback`/`downgrade`) and `"notes"` (`release notes`) targets gated on `UpdatesState::has_release_picker()` and `UpdatesState::has_release_notes()`, extracted `release_notes_row` in `updates/view.rs` keyed with `ctx.search.row(..., "notes", ...)`, added `"desktop integration"` to `"desktop"` and `"正體中文"` to `"language"`, and localized the Updates target strings/keywords across all 13 `data/locales/` catalogs.
- Also resolved consolidated `APP-12` inactive keybind chip strikethrough/dashed styling and added unit and offscreen coverage in `search_index/tests.rs`, `keyboard/tests.rs`, and `updates/tests.rs`.
