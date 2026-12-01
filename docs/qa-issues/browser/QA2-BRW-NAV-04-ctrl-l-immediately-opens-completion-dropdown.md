---
id: QA2-BRW-NAV-04
title: "Pressing `Ctrl+L` immediately pops up the path-completion dropdown before any typing"
status: wontfix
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

- Closed as `wontfix` (not a parity bug): `upstream/main` intentionally triggers path completion immediately upon entering location edit mode (`Ctrl+L` or clicking empty space in the breadcrumb strip).
- Ground truth on `upstream/main` (`lgse/strata#388`):
  - `src/ui/browser/location.rs:122-128` (`ViewState::begin_location_edit`, called by `Ctrl+L` via `src/ui/window/keyboard/commands.rs:110` and `src/ui/chooser/shortcuts/commands.rs:106`, and by clicking empty breadcrumb space via `src/ui/browser/view_setup.rs:594-602`) switches to the `"entry"` child, focuses and selects all text, and immediately calls `self.path_completion.refresh(&self.location_entry, &self.browser)`.
  - `src/ui/browser/location/completion.rs:269-296,426-492` (`PathCompletion::refresh`, `show`, and `present_for_entry`) lists candidates for the current path and uses a `pending_reveal` tick callback specifically so the initial popup aligns and opens as soon as the newly revealed entry is mapped.
  - `src/ui/browser/location/completion/tests.rs:96-146` (`first_reveal_shows_suggestions_after_switching_from_breadcrumbs`) explicitly asserts that switching from breadcrumbs to the entry and refreshing immediately displays the suggestion popover.
  - `lgse/strata#1206` only fixed exit-path cleanup (switching back to `"breadcrumbs"` before calling `restore_location_text()` so resetting text no longer flashed or left a stale popover visible-but-unmapped); it did not suppress initial completion on `begin_location_edit`. Similarly, `lgse/strata#1943` only dismisses active completion when the window becomes inactive.
- `strata-next` matches `upstream/main` intentionally: `crates/strata-components/src/location_bar/state.rs:239-259` (`LocationBarState::begin_edit`) selects the full path and calls `out.merge(self.edited())` (lines `246` and `257`), which is pinned by `crates/strata-components/src/location_bar/tests.rs:46-54` (`begin_edit_selects_the_whole_path_and_asks_for_suggestions`).
- PR `lgse/strata#3140` was closed without merging to preserve `upstream/main` parity.
