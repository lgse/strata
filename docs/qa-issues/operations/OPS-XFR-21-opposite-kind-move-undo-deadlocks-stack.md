---
id: OPS-XFR-21
title: "Move undo/redo where every item collides with an opposite-kind item deadlocks the undo stack"
status: fixed
severity: P2
area: operations
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [operations/undo]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-XFR-21: Move undo/redo where every item collides with an opposite-kind item deadlocks the undo stack

## Summary

When undoing or redoing a move where every remaining item collides with an opposite-kind occupant at its target path (e.g., a regular file now sits where a moved folder originally lived), the conflict prompt exposes only **Cancel**. Cancelling leaves that entry permanently at the top of the undo stack, so every subsequent `Ctrl+Z` re-opens the same unresolvable prompt and blocks all older undo entries until the user manually moves or deletes the obstacle on disk.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Reproduced live in `ver-ops-xfr` on Rune `81d3d067`: moved folder `undo_test/moved_dir` into `undo_test/dest/`, created regular file `undo_test/moved_dir`, and pressed `Ctrl+Z`. AccessKit tree confirmed only `Cancel` is offered:
    ```text
    dialog#conflict-2-dialog role="dialog" name="File already exists" description="moved_dir"
      label name="An item named “moved_dir” already exists in /tmp/.../undo_test. A file and a folder can’t replace one another."
      button#conflict-2-cancel role="button" name="Cancel" [focused]
      button#conflict-2-close role="button" name="Close dialog"
    ```
    Pressing `Escape` dismissed the dialog, and pressing `Ctrl+Z` immediately re-opened `"File already exists"` for the same stuck entry.
  - Verified in `crates/strata-app/src/undo/replay.rs:199-206` and `crates/strata-app/src/undo.rs:240-299` (identical to `main` `lgse/strata#2070`).

## Reproduction Steps

1. Inside a folder `undo_test/` containing folder `moved_dir/` and folder `dest/`, cut `moved_dir` and paste it into `dest/`:
   ```json
   {"select":{"entry":"moved_dir","dir":"undo_test"}}
   {"key":"ctrl+x"}
   {"select":{"entry":"dest","dir":"undo_test"}}
   {"key":"ctrl+v"}
   {"wait":{"entry":"moved_dir","dir":"dest"},"message":"moved into dest"}
   ```
2. Create a regular file at the original path: `echo "blocker file" > undo_test/moved_dir`.
3. Press `Ctrl+Z`, observe the `"File already exists"` dialog offers only **Cancel**, press `Escape`, and press `Ctrl+Z` again:
   ```json
   {"key":"ctrl+z"}
   {"wait":{"dialog":true},"message":"undo conflict dialog"}
   {"query":"tree"}
   {"key":"Escape"}
   {"wait":{"dialog":null},"message":"dialog closed"}
   {"key":"ctrl+z"}
   {"wait":{"dialog":true},"message":"deadlock reopens same dialog"}
   ```
4. Observe that the exact same unresolvable prompt re-opens and no older undo entry can ever be reached.

## Expected vs Actual

- **Expected**: When no item in the top undo/redo move record can be replayed (every remaining item is blocked by an opposite-kind collision), the dialog should offer a way to discard/skip the unresolvable undo entry so the user can unblock older undo history without modifying unrelated files on disk.
- **Actual**: Both `main` (`src/ui/browser/transfer/replay.rs:137-141, 375-385, 414-427`, `lgse/strata#2070`) and `strata-next` hide `Skip`, `Apply to All`, and `Replace`, leaving only `Cancel`, which leaves the stuck record at the top of the undo stack indefinitely.

## Root Cause

- `crates/strata-app/src/undo/replay.rs:199-206` (`replay_prompt_visibility`) sets `applicable = accepted > 0 || remaining.iter().any(|later| later.kinds.replaceable)` and hides both `apply_to_all` and `skip` when `!applicable`.
- `crates/strata-app/src/undo.rs:280-298` sets `ConflictActions { replace: collision.kinds.replaceable, .. }` (`false` for opposite kinds), leaving only `Cancel`, and `dispatch_replay` (`undo.rs:247-249`) returns without discarding the entry when `accepted.is_empty()`.

## Proposed Fix

- When `!applicable` and `!collision.kinds.replaceable` (zero items can possibly replay), offer an explicit **Discard** (or **Skip & discard**) action alongside **Cancel** in `resolve_replay_collisions` (`crates/strata-app/src/undo.rs:264-299`) that calls `pending.replay.discard(&app.browser)` to pop the unresolvable entry and unblock older undo history.
- Add a regression unit test in `crates/strata-app/src/undo/tests.rs` verifying that an opposite-kind move collision can be discarded so a preceding undo entry executes on the next `Ctrl+Z`.

## Resolution

- Added `ConflictChoice::Discard` and `ConflictActions::discard` in `crates/strata-app/src/conflict_dialog.rs` so conflict prompts can expose a neutral **Discard** button alongside **Cancel** (keeping initial focus on **Cancel**).
- Replaced `replay_prompt_visibility` with `replay_prompt_options` in `crates/strata-app/src/undo/replay.rs`: when zero items in a move undo/redo can replay (`!applicable && !replace`), the prompt offers **Discard** alongside **Cancel** and appends a localized note explaining that **Discard** removes the step from undo/redo history without changing files on disk.
- Handled `ConflictChoice::Discard` in `resolve_replay_collisions` (`crates/strata-app/src/undo.rs`) by calling `pending.replay.discard(&app.browser)`, popping the unresolvable undo or redo entry so earlier/later history is unblocked while **Cancel** leaves the entry and disk untouched.
- Added localized **Discard** button and undo/redo history explanation strings across all 13 locales under `data/locales/`, and added regression tests in `crates/strata-app/src/undo/tests.rs` and `crates/strata-app/src/conflict_dialog/tests.rs`.
