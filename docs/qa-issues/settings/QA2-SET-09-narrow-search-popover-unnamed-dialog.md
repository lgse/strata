---
id: QA2-SET-09
title: "Compact narrow-window Settings search popover exposes an unnamed `dialog` node (`name=\"\"`)"
status: fixed
severity: P2
area: settings
source_pass: pass2
category: "Accessibility Bug"
feature_nodes: [settings/preferences, app/accessibility]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-SET-09: Compact narrow-window Settings search popover exposes an unnamed `dialog` node (`name=""`)

## Summary

When Settings runs in narrow compact-navigation mode (e.g., `640×480`), clicking the compact `Search settings` magnifying-glass button opens an anchored modal popover (`dialog#settings-search-popover`) whose accessible name is empty (`""`). Screen readers announce an untitled dialog when the search popover opens.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-set` Accessibility tree at `640×480` after clicking `Search settings`:
    ```text
    dialog#settings-search-popover role="dialog" (76,32 260x46)
      search-input#settings-search-field role="text" name="Search settings" text="" [focused] (116,45 204x20)
    ```
    `dialog#settings-search-popover` has no `name="..."` attribute (app snapshot reports `"dialog": ""`).

## Reproduction Steps

1. Launch Strata via `qa-drive.sh` or `qa-agent.sh`:
   ```json
   {"key":"ctrl+comma"}
   {"wait":{"dialog":"Settings"}}
   {"resize":{"width":640,"height":480}}
   {"click":{"role":"button","name":"Search settings"}}
   {"query":"tree"}
   ```
2. Observe `dialog#settings-search-popover role="dialog"` has an empty accessible name.

## Expected vs Actual

- **Expected**: `dialog#settings-search-popover` exposes `.label(tr("Search settings"))` so assistive technologies announce `"Search settings"` as the dialog name.
- **Actual**: `build_compact_search_popover()` calls `.modal_tx(...)` (which gives the element `role="dialog"` in AccessKit) without setting `.label(...)`, leaving the dialog unnamed.

## Root Cause

- `crates/strata-app/src/settings_dialog/mod.rs:839-875` (`build_compact_search_popover`): creates `col().key(COMPACT_SEARCH_POPOVER_KEY)...modal_tx(...)` with no `.label(tr("Search settings"))` attached.

## Proposed Fix

1. Add `.label(tr("Search settings"))` to `body` in `build_compact_search_popover()` (`crates/strata-app/src/settings_dialog/mod.rs:845-865`).
2. Add an offscreen accessibility test opening Settings at `640×480`, clicking `Search settings`, and asserting `dialog#settings-search-popover` exposes `name == "Search settings"`.

## Resolution

Added `.role("dialog")` and `.label(tr("Search settings"))` to `body` in `build_compact_search_popover()` (`crates/strata-app/src/settings_dialog/mod.rs`), matching the other Settings modal popovers (audited `actions/examples.rs`, `actions/icon_chooser.rs`, `controls.rs`, `font_picker.rs`, and `updates/release_picker.rs`, all of which already set explicit roles and localized labels). Added an offscreen accessibility regression test (`compact_search_popover_exposes_named_dialog_and_dismisses_on_escape` in `crates/strata-app/src/settings_dialog/tests.rs`) verifying `settings-search-popover` exposes `role="dialog"` and `name="Search settings"` at `640×480` and dismisses cleanly on Escape while restoring focus to `settings-search-compact`.
