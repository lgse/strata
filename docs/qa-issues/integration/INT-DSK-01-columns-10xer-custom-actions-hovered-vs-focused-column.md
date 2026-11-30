---
id: INT-DSK-01
title: "Columns 10xer `;` custom actions target the hovered column while passing `parent` from the focused column"
status: fixed
severity: P1
area: integration
source_pass: pass1
category: "Rune Bug"
feature_nodes: [integration/custom-actions, integration/10xer-mode/file-verbs]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: [INT-10X-15]
---

# INT-DSK-01: Columns 10xer `;` custom actions target the hovered column while passing `parent` from the focused column

## Summary

In Columns view with 10xer mode enabled, pressing `;` (or invoking custom-action slots) resolves the target entries from the pointer-hovered column (`app.columns.targeted()`) while resolving `parent` (`STRATA_ACTION_PARENT` / `{parent}` / `WorkingDirectory::Parent`) from the keyboard-focused column (`app.columns.active_depth()`). When the pointer rests over column 0 while keyboard focus is in column 1, actions run against column 0's entries with column 1's directory as their parent.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/custom_actions/slots.rs:213-249`: `focused_folder(app)` at line `219` reads `app.browser.location_at(app.columns.active_depth())`, whereas `command_targets(app)` at lines `241-242` reads `Some(app.columns.targeted())` (defined in `crates/strata-components/src/columns/state.rs:290-292` as `self.held.or(self.targeted).unwrap_or(self.active)`). By contrast, `crates/strata-app/src/tenxer.rs:301-327` correctly uses `focused_listing_depth(app)` (`app.columns.active_depth()`).

## Reproduction Steps

1. Start Strata in Columns view with 10xer mode enabled (`Ctrl+Shift+M`) in a directory containing a subfolder (`parent/sub/file.txt`), with at least one custom action configured.
2. Navigate keyboard focus into column 1 (`sub/`) so `active_depth() == 1`.
3. Move the pointer over an item in column 0 (`parent/`) so `columns.targeted() == 0` while keyboard focus remains in column 1.
4. Press `;` to open the custom-action chord panel and run an action that logs `{parent}` and `{paths}`.
5. Observe that the matched/executed entries come from column 0 (`parent/`) while `{parent}` and `WorkingDirectory::Parent` point to column 1 (`parent/sub/`).

## Expected vs Actual

- **Expected**: On `main` (`src/ui/browser/file_commands.rs:528-581`), both `parent` (`focused_folder()`) and `entries` (`command_targets()`) derive from `focused_listing_depth()` (the keyboard-focused column), matching all other 10xer file verbs.
- **Actual**: `custom_actions/slots.rs:219` uses `app.columns.active_depth()` for `parent`, while `custom_actions/slots.rs:241-242` uses `app.columns.targeted()` for `entries`, mixing two different columns whenever pointer hover and keyboard focus diverge.

## Root Cause

- `crates/strata-app/src/custom_actions/slots.rs:191-192`: `actions_for_targets` calls `focused_folder(app)` and `command_targets(app)` separately.
- `crates/strata-app/src/custom_actions/slots.rs:218-219`: `focused_folder` reads `app.columns.active_depth()`.
- `crates/strata-app/src/custom_actions/slots.rs:240-245`: `command_targets` reads `app.columns.targeted()` instead of `crate::tenxer::focused_listing_depth(app)` (or delegating directly to `crate::tenxer::command_targets(app)`).
- `main` reference: `src/ui/browser/file_commands.rs:528-581`.

## Proposed Fix

- Replace `Some(app.columns.targeted())` in `crates/strata-app/src/custom_actions/slots.rs:241-245` with `crate::tenxer::focused_listing_depth(app)` (or delegate `command_targets` to `crate::tenxer::command_targets(app)` so all 10xer file commands share a single target-resolution source of truth).
- Add a unit test in `crates/strata-app/src/custom_actions/tests.rs` setting Columns depth 0 hovered (`targeted`) and depth 1 focused (`active_depth`) in 10xer mode, asserting that `numbered_actions` matches depth 1 entries and depth 1 `parent`.

## Resolution

Removed the duplicate `command_targets` helper from `crates/strata-app/src/custom_actions/slots.rs` so `actions_for_targets` delegates to `crate::tenxer::command_targets(app)` and `focused_folder` resolves non-filter columns through `crate::tenxer::focused_listing_depth(app)`. Both target entries and `parent` now derive consistently from the keyboard-focused column (or active filter column) while context-menu custom actions continue to target the right-clicked column. Added behavioral regression tests in `crates/strata-app/src/custom_actions/tests.rs` covering Columns depth 0 hovered (`targeted == 0`) with depth 1 keyboard-focused (`active_depth == 1`) in both 10xer (`;` / `; .`) and default slot-shortcut modes.
