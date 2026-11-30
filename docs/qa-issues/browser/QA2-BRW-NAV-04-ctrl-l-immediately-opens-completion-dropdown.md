---
id: QA2-BRW-NAV-04
title: "Pressing `Ctrl+L` immediately pops up the path-completion dropdown before any typing"
status: fixed
severity: P2
area: browser
source_pass: pass2
category: "Rune Bug"
feature_nodes: [browser/navigation/location-bar, browser/navigation/location-bar/completion]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-BRW-NAV-04: Pressing `Ctrl+L` immediately pops up the path-completion dropdown before any typing

## Summary

Immediately upon pressing `Ctrl+L` (with the current path fully selected and zero characters typed), the path-completion dropdown (`list-box#location-suggestions`) opens underneath the location entry, obscuring the top rows of the file listing. `LocationBarState::begin_edit` unconditionally triggers `self.edited()`, requesting completion for the untouched prefilled path.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-nav` run on Rune `81d3d067`: pressing `Ctrl+L` immediately produced:
    ```text
    focus: text-input role="text" name="Location (Ctrl+L)"
        list-box#location-suggestions role="list" (34,36 934x208)
            list-box-option#location-option-0 role="list item" name="a_very_long_folder_name_that_should_test_tab_truncation_and_breadcrumb_overflow_01/" ...
    ```
  - Source check: `crates/strata-components/src/location_bar/state.rs:196-216` (`LocationBarState::begin_edit`) calls `out.merge(self.edited())` on both lines `203` and `214`, immediately emitting `LocationIntent::Complete` for the prefilled text.

## Reproduction Steps

1. Start a live QA session in any directory containing subfolders:
   ```bash
   "$QA" ver-brw-nav send '{"key":"ctrl+l"}'
   "$QA" ver-brw-nav send '{"query":"tree"}' | jq -r .result | grep -E "focus:|location-suggestions|location-option"
   ```

## Expected vs Actual

- **Expected**: Per `browser/navigation/location-bar` (`lgse/strata#1206`), pressing `Ctrl+L` opens the location editor with the current path selected and **no suggestion popup** until the user edits the text or explicitly invokes completion (`Tab` / `Down`).
- **Actual**: `list-box#location-suggestions` immediately pops open over the file listing on `Ctrl+L`.

## Root Cause

- `strata-next`: `crates/strata-components/src/location_bar/state.rs:196-216` (`LocationBarState::begin_edit`) calls `out.merge(self.edited())` unconditionally both when starting a new edit session (line `214`) and when re-selecting an already-open edit session (line `203`).

## Proposed Fix

1. Remove the `out.merge(self.edited())` calls from `LocationBarState::begin_edit` in `crates/strata-components/src/location_bar/state.rs:196-216` so opening or re-focusing the location bar clears any stale completion state without firing `LocationIntent::Complete`.
2. Keep completion triggered on subsequent user text edits and explicit completion keys (`Tab` / `Shift+Tab` / `Down`).
3. Add a test in `crates/strata-app/src/location/completion/tests.rs` asserting that pressing `Ctrl+L` does not open `#location-suggestions` until text is edited or completion is requested.

## Resolution

- Removed the unconditional `self.edited()` calls from `LocationBarState::begin_edit` and cleared any stale completion state in both initial-open and re-select (`Ctrl+L` while editing) paths.
- Added `LocationBarState::request_completion` for explicit gallery/perf scene setup, leaving runtime completion triggered by text edits and explicit `Down` / `Tab` requests.
- Added component and offscreen-host regression tests covering `Ctrl+L`, clicking empty breadcrumb space, subsequent edits (`/` and `Backspace`), and immediate `Down` / `Tab` completion.
