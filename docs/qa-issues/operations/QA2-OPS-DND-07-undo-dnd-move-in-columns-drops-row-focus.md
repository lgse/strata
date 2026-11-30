---
id: QA2-OPS-DND-07
title: "Undoing (Ctrl+Z) an internal drag-and-drop move in Columns view drops row focus to null"
status: fixed
severity: P2
area: operations
source_pass: pass2
category: "Rune Bug"
feature_nodes: [operations/undo, operations/drag-and-drop]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-OPS-DND-07: Undoing (Ctrl+Z) an internal drag-and-drop move in Columns view drops row focus to null

## Summary

After moving a file into a sibling folder via drag-and-drop in **Columns** view (leaving row focus on the neighboring entry `todo.txt` with an empty selection), pressing `Ctrl+Z` to undo the move brings the file back into the column but drops row focus completely (`focused: null`, `selected: []`), stranding keyboard focus on the `list-box` container.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-ops-dnd`, Rune `81d3d067`):
    - After dragging `readme.md` onto `archive`: `{"focused":"todo.txt","focused_pane":"strata-qa-fixture-H42Kw4","panes":[{"focused":"todo.txt","name":"strata-qa-fixture-H42Kw4","selected":[]}]}`.
    - After `{"key":"ctrl+z"}` and waiting for `readme.md` to return: `{"focused":null,"focused_pane":"strata-qa-fixture-H42Kw4","panes":[{"focused":null,"name":"strata-qa-fixture-H42Kw4","selected":[]}]}` and `focus: list-box role="list" name="strata-qa-fixture-H42Kw4"`.
  - Source verified at `crates/strata-app/src/columns/mod.rs:489-515`, `crates/strata-app/src/columns/selection.rs:60-79`, and `crates/strata-app/src/handover.rs:42-83`.

## Reproduction Steps

1. Start in **Columns** view in a folder containing `archive/`, `readme.md`, and `todo.txt`.
2. Drag `readme.md` onto `archive` and wait for it to disappear from the root column:
   ```json
   {"drag":{"from":{"entry":"readme.md","dir":"<ROOT>"},"to":{"entry":"archive","dir":"<ROOT>"}},"steps":12}
   {"wait":{"entry_gone":"readme.md","dir":"<ROOT>"}}
   {"query":"state"}
   ```
   Observe `focused: "todo.txt"`, `selected: []`.
3. Press `Ctrl+Z` to undo the move and inspect state/tree:
   ```json
   {"key":"ctrl+z"}
   {"wait":{"entry":"readme.md","dir":"<ROOT>"}}
   {"query":"tree"}
   ```
4. Observe `focused: null`, `selected: []`, and `focus: list-box role="list" name="<ROOT>"`.

## Expected vs Actual

- **Expected**: Undoing the drag-and-drop move either focuses/selects the restored item (`readme.md`) or preserves row focus on the current neighbor row (`todo.txt`), never clearing row focus to `null`.
- **Actual**: Row focus is cleared to `null` and falls back to the `list-box` container.

## Root Cause

- `crates/strata-app/src/handover.rs:42-83` and `crates/strata-app/src/columns/mod.rs:493-515`:
  1. When dragging `readme.md` removes it from column 0, `settle()` runs `adopt_settled_marks`: `browser`'s `marks` is unplaced (`cursor: None, selected: []`), so `kept_neighbour` (`handover.rs:42-54`) substitutes the neighbor `todo.txt`, `self.adopt(depth, &kept)` updates `self.held[0] = Held::of(collection)` without publishing `todo.txt` back to `browser` (leaving `browser`'s cursor `None`), and `self.kept[0].keep(Some(todo.txt))` remembers `Kept(Some(todo.txt))`.
  2. When `Ctrl+Z` (`browser.undo_move`) moves `readme.md` back and triggers reloads of column 0, `browser` still emits unplaced `marks` (`cursor: None, selected: []`), `unpublished` is `false`, and `has_live_cursor` is `false`.
  3. On the first `adopt_settled_marks` pass (`columns/mod.rs:493-499`), `todo.txt` was NOT removed so `self.kept_neighbour(...)` returns `None`. Although `self.adopt` preserves `todo.txt` via `self.kept[0].marks(...)`, **line `497` immediately executes `slot.keep(kept.as_ref())` with `None`, erasing `self.kept[0]`**.
  4. On the subsequent `settle` pass from the reload/filesystem monitor, `self.kept[0]` is now `None` while `marks` is still unplaced, so `handover::adopt` restores `Position { cursor: None, selected: [] }` and wipes out row focus.

## Proposed Fix

1. In `crates/strata-app/src/columns/mod.rs:493-499` (`adopt_settled_marks`), do not overwrite `self.kept[depth]` with `None` when `kept` is `None` if `self.kept[depth]` is still actively preserving the cursor across an unplaced `marks` update — only clear `Kept` when `marks` is placed or the kept entry disappears / cursor moves elsewhere (as `Kept::marks` in `handover.rs:75-82` already does!).
2. Consider also publishing the kept neighbor cursor to `Browser` (or revealing the undone item on `undo_move` completion) so `Browser` and `Columns` never diverge with `browser.cursor == None` while the UI focuses a row.
3. Add an offscreen regression test in `crates/strata-app/src/columns/tests/moved.rs` dragging `readme.md` into `archive` and pressing `Ctrl+Z`, asserting `focused` remains non-null (`Some("todo.txt")` or `Some("readme.md")`).

## Resolution

- Updated `Columns::adopt_settled_marks` in `crates/strata-app/src/columns/mod.rs` to only update `self.kept[depth]` when `kept_neighbour` returns `Some`, matching `Pane::settle` in `crates/strata-app/src/pane.rs` so `Kept::marks` retains the neighbour focus across subsequent unplaced `marks` settles until the browser places marks or the cursor leaves that entry.
- Tightened `Kept::keep` in `crates/strata-app/src/handover.rs` to accept `&Marks` instead of `Option<&Marks>` so callers cannot accidentally clear a kept neighbour on settles that removed nothing.
- Added the offscreen regression test `columns::tests::moved::an_undone_move_out_leaves_the_keyboard_on_the_neighbour` in `crates/strata-app/src/columns/tests/moved.rs`.
