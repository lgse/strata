---
id: QA2-SET-12
title: "`Search themes` and `Search keybinds` place their `×` Clear button outside the input border, shrinking and misaligning the field"
status: fixed
severity: P2
area: settings
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [settings/themes, app/keyboard-shortcuts/remapping]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-SET-12: `Search themes` and `Search keybinds` place their `×` Clear button outside the input border, shrinking and misaligning the field

## Summary

Unlike the sidebar `Search settings` input (which embeds its `×` Clear button cleanly inside the search input frame), both `Appearance → Search themes` and `Keyboard → Search keybinds` render `Clear search` (`×`) as a sibling `IconButton` **outside** the right border of the `TextInput`. Typing into `Search keybinds` shrinks the input from `816 px` to `788 px` so its right edge misaligns with `Reset all` and the shortcut cards below; on `Appearance`, the `×` floats unattached in the gap between `Search themes` and the `All / Light / Dark` pill group.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-set` Accessibility tree:
    - Appearance (`Search themes`):
      ```text
      text-input#input role="text" name="Search themes" text="zzzzzz" (699,172 180x16)
      button#settings-theme-search-clear role="button" name="Clear search" (891,168 24x24)
      ```
      (`button#settings-theme-search-clear` sits outside the input box at `x = 891..915`.)
    - Keyboard (`Search keybinds`):
      ```text
      text-input#input role="text" name="Search keybinds" text="rename" [focused] (320,146 772x16)
      button#settings-keymap-search-clear role="button" name="Clear search" (1104,142 24x24)
      ```
      (Input shrinks from full `816 px` card width to `788 px` frame / `772 px` text rect, with `Clear search` outside at `x = 1104..1128`.)

## Reproduction Steps

1. Launch Strata via `qa-drive.sh` or `qa-agent.sh`:
   ```json
   {"key":"ctrl+comma"}
   {"wait":{"dialog":"Settings"}}
   {"click":{"role":"button","name":"Keyboard settings"}}
   {"click":{"role":"text","name":"Search keybinds"}}
   {"type":"rename"}
   {"query":"tree"}
   ```
2. Observe `button#settings-keymap-search-clear` sits outside the `TextInput` frame, shrinking the input width so it no longer aligns with the cards below.
3. Repeat on `Appearance settings` → `Search themes` and observe `button#settings-theme-search-clear` floating between the input and the `All / Light / Dark` segmented control.

## Expected vs Actual

- **Expected**: `Search themes` and `Search keybinds` embed the `×` Clear button inside the search input border (matching `Search settings` / `rune_kit::SearchInput` or a trailing adornment inside the bordered input container) so the input keeps constant width and crisp alignment when text is entered.
- **Actual**: `controls::search_field()` appends `IconButton` as a separate sibling in an outer `row().gap(look.space.xs)` outside `TextInput`'s border.

## Root Cause

- `crates/strata-app/src/settings_dialog/controls.rs:780-807` (`search_field`): builds a standalone `TextInput::new(edit)...build(&look.kit)` inside `row().gap(look.space.xs)` and conditionally appends a separate sibling `IconButton` (`spec.clear_key`) after it whenever `!edit.text.is_empty()`.
- Both `appearance_page.rs:451-461` (`Search themes`) and `keyboard.rs` (`Search keybinds`) call `controls::search_field()`.

## Proposed Fix

1. Refactor `controls::search_field()` (`crates/strata-app/src/settings_dialog/controls.rs:780-807`) to render a single bordered search field container (matching `SettingsSearch`'s `SearchInput` styling) with the `×` Clear button embedded inside the trailing edge of the frame (keeping fixed outer width whether empty or non-empty).
2. Verify via `query: elements` and screenshots on both `Appearance` and `Keyboard` that typing text does not change the search input's outer width or right-edge alignment.

## Resolution

- Refactored `controls::search_field()` (`crates/strata-app/src/settings_dialog/controls.rs`) to embed the `Clear search` (`×`) `IconButton` inside `TextInput::trailing(...)` via shared `search_clear_button()` / `finish_search_input()` helpers, keeping the outer search field width constant whether empty or non-empty and preserving focus-within border styling, `buttons::on_return`, and focus restoration on clear.
- Applied the same embedded trailing clear button pattern to `font_picker::search_bar()` (`Search fonts`, also letting `Return` activate the focused clear button instead of picking a font) and `actions/examples::search_bar()` (`Search templates`) so no Settings search field floats `×` outside its border.
- Added headless behavioral/invariant coverage in `crates/strata-app/src/settings_dialog/controls/tests.rs` verifying constant outer bounds, embedded clear button containment and non-overlap, right-edge alignment with `Reset all` on Keyboard, and pointer/Return clear + focus return across desktop and compact layouts.
