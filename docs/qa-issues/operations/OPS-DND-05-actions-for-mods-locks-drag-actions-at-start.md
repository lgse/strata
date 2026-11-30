---
id: OPS-DND-05
title: "Starting a drag with Ctrl or Shift held permanently locks offered actions, causing silent cross-device moves"
status: fixed
severity: P1
area: operations
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [operations/drag-and-drop/copy-or-move, operations/drag-and-drop]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-DND-05: Starting a drag with Ctrl or Shift held permanently locks offered actions, causing silent cross-device moves

## Summary

Both `main` and `strata-next` restrict a drag source's offered `DropActions` mask based on whichever modifier keys (`Ctrl` or `Shift`) happen to be held at drag start, instead of offering `COPY | MOVE` (whenever moving is permitted) and applying modifiers at hover/drop time. Releasing `Ctrl` before dropping on the same filesystem still copies instead of moving, and releasing `Shift` (commonly held right after a `Shift+click` range selection) before dropping onto another device under `Always ask` or `Always copy` silently moves files across devices without asking.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-ops-dnd`, Rune `81d3d067`): executed `key_down: ctrl` → `drag` `readme.md` onto `archive` (`release: false`) → `key_up: ctrl` → `button_up: 1`. Disk verification confirmed **both** `/tmp/strata-qa-fixture-H42Kw4/readme.md` and `/tmp/strata-qa-fixture-H42Kw4/archive/readme.md` existed — it copied instead of moving on the same filesystem.
  - Source verified at `crates/strata-app/src/dnd/adapter.rs:25-38` (`actions_for_mods`) and `crates/strata-components/src/contract/dnd.rs:129-154` (`choose_action`).

## Reproduction Steps

1. Start a live QA session (`qa-drive` or `qa-agent.sh`):
   ```json
   {"key_down":"ctrl"}
   {"drag":{"from":{"entry":"readme.md","dir":"<ROOT>"},"to":{"entry":"archive","dir":"<ROOT>"}},"steps":10,"release":false}
   {"key_up":"ctrl"}
   {"button_up":1}
   ```
2. Inspect `$FIXTURE/readme.md` and `$FIXTURE/archive/readme.md`: both files exist (same-filesystem drop copied instead of moving).
3. Cross-device data-safety case: set `Cross-device drag and drop` to `Always ask` (or `Always copy`), `Shift+click` to select a range of files, begin dragging while `Shift` is still down, release `Shift`, and drop onto another mount (e.g. `/dev/shm` or a USB drive): observe files are silently moved without showing `"Copy or move?"` or keeping sources.

## Expected vs Actual

- **Expected**: Releasing `Ctrl` before drop on the same filesystem moves the file (`qa/sweeps/operations.md` probe); releasing `Shift` before drop onto another device respects the configured `Always ask` / `Always copy` policy (`lgse/strata#248`) and never silently moves without asking.
- **Actual**: Starting with `Ctrl` held locks `offered` to `DropActions::COPY` permanently (`can_move == false`), and starting with `Shift` held locks `offered` to `DropActions::MOVE` permanently (`can_copy == false`), causing `choose_action` (`contract/dnd.rs:150`) to return `DropAction::Move` even under `CrossDevice::Copy | CrossDevice::Ask`.

## Root Cause

- `crates/strata-app/src/dnd/adapter.rs:25-38`:
  ```rust
  pub(crate) fn actions_for_mods(mods: Mods, can_move: bool) -> DropActions {
      let allowed = if can_move { DropActions::COPY | DropActions::MOVE } else { DropActions::COPY };
      if mods.ctrl { DropActions::COPY }
      else if mods.shift && can_move { DropActions::MOVE }
      else { allowed }
  }
  ```
- Same bug inherited from `main` (`src/ui/browser/clipboard.rs:595-605`, `drag_actions_for_modifiers`).
- `crates/strata-components/src/contract/dnd.rs:145-151`: When `can_copy == false` (locked to `MOVE` at start), `CrossDevice::Copy | CrossDevice::Ask` falls through line `150` to `DropAction::Move`.

## Proposed Fix

1. Change `actions_for_mods` in `crates/strata-app/src/dnd/adapter.rs:25-38` (and its callers in `dnd/mod.rs`) to always offer `DropActions::COPY | DropActions::MOVE` when `can_move` is true, and `DropActions::COPY` otherwise — letting live hover/drop-time modifiers in `choose_action` choose Copy vs Move.
2. Add unit tests in `crates/strata-app/src/dnd/tests.rs` and an E2E QA scenario covering:
   - `Ctrl`-down at drag start, released before same-FS drop → **moves**.
   - `Shift`-down at drag start, released before cross-FS drop under `Always ask` → opens `"Copy or move?"` dialog; under `Always copy` → **copies**.

## Resolution

Removed start-time modifier narrowing of offered drag actions across both `strata-app` and `strata-platform`:

- Replaced `actions_for_mods` in `crates/strata-app/src/dnd/adapter.rs` with `allowed_actions(can_move)` and updated `build_entries_payload` and its callers in `crates/strata-app/src/dnd/mod.rs` so entry drags always offer `DropActions::COPY | DropActions::MOVE` when all sources are removable and `DropActions::COPY` otherwise.
- Updated `hub::start_drag` in `crates/strata-platform/src/dnd/hub.rs` to offer `item.actions` directly without narrowing through start-time modifiers and removed `negotiate::source_actions` from `crates/strata-platform/src/dnd/negotiate.rs`, preventing Wayland/X11 session negotiation (`session::land_at`, X11 `proposed_action`, and outgoing offers) from locking out the opposite action for the rest of the drag.
- Added behavioral and unit regression tests in `crates/strata-app/src/dnd/tests.rs` and `crates/strata-platform/src/dnd/{hub,negotiate,session}/tests.rs` (and updated `crates/strata-platform/tests/session/p1.rs`). Live mid-drag Wayland modifier propagation (`hub.out.mods` / `Wiring::repick`) is tracked separately in `OPS-DND-04` and `OPS-DND-11`.
