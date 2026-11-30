---
id: INT-DSK-06
title: "Double-Enter on a file with no default handler resets/reopens the fallback Open With chooser"
status: fixed
severity: P2
area: integration
source_pass: pass1
category: "Rune Bug"
feature_nodes: [integration/open-with]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# INT-DSK-06: Double-Enter on a file with no default handler resets/reopens the fallback Open With chooser

## Summary

Pressing `Enter` twice quickly on a file that has no default application handler spawns two concurrent `recent::read()` futures, both of which pass the modal guard in `show_fallback`. When the second future completes, it calls `show_chooser` again, incrementing `opened` and recreating `view::Form` from scratch — wiping any search text or selection the user had already begun.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/open_with/launch.rs:134-154` and `crates/strata-app/src/open_with.rs:145-161`. `show_fallback` checks `if super::foreign_modal_open(app) { return false; }` at `launch.rs:139`, but `foreign_modal_open` (`open_with.rs:145-149`) explicitly excludes `part.name == "open_with"`. Therefore an already-open Open With chooser does not block a second `show_fallback` completion from overwriting `app.open_with.form`.

## Reproduction Steps

1. Navigate to a folder containing a file whose MIME type has no default application registered (e.g., an unknown extension).
2. Press `Enter` twice in rapid succession before the first async `recent::read()` finishes (or invoke `open_location_at` twice in a unit test).
3. Observe `app.open_with.opened` and any typing entered into the chooser's search field.
4. Observe that the second `show_fallback` completion reopens and resets `view::Form`, discarding user input.

## Expected vs Actual

- **Expected**: Per `features/integration/open-with/index.md` (`lgse/strata#1729`) and `main` (`src/ui/browser/desktop.rs:177-207`), the fallback chooser opens only if the window shows **no other dialog** (including an already-open Open With dialog: `!foreign_modal_visible(&window, None)`). Pressing Enter twice on an unassociated file opens exactly one chooser.
- **Actual**: `show_fallback` calls `super::foreign_modal_open(app)`, which skips `"open_with"`, allowing the second fallback completion to call `super::show_chooser` again and reset the open dialog.

## Root Cause

- `crates/strata-app/src/open_with/launch.rs:138-142`:
  ```rust
  later.then(move |app, tx| {
      if super::foreign_modal_open(app) {
          return false;
      }
      super::show_chooser(...);
  ```
- `crates/strata-app/src/open_with.rs:145-149`: `foreign_modal_open` filters `part.name != "open_with"`, which is appropriate for explicit user-initiated re-opens but wrong for the async `ActivationFallback` guard.
- `main` reference: `src/ui/browser/desktop.rs:177-207`.

## Proposed Fix

- Change the guard in `crates/strata-app/src/open_with/launch.rs:139` to `if app.open_with.open || super::foreign_modal_open(app)` (or `if shell::modal_open(app)`), matching `main`'s `!foreign_modal_visible(&window, None)` check (and also verify the window is still active/visible if needed).
- Add a unit test in `crates/strata-app/src/open_with/tests.rs` calling `open_location_at` twice on an unassociated file and asserting `app.open_with.opened == 1` and existing search text is preserved.

## Resolution

- Guarded `open_with::launch::show_fallback` and `open_with::menu::target_guard_holds` with `shell::window_on_screen(app)` and `shell::modal_open(app)` (removing `open_with::foreign_modal_open`, which skipped `"open_with"`), matching `main`'s `window.is_visible()` and no-modal-layer checks.
- Added behavioral regression coverage in `crates/strata-app/src/open_with/tests.rs` (`fallback_chooser_opens_once_on_double_activation_and_preserves_search_input`) verifying single-open on rapid double activation, search query preservation on late fallback completion, blocking while hidden or behind another modal, and normal reopen and explicit Open With behavior.
