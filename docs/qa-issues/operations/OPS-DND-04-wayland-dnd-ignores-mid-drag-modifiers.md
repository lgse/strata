---
id: OPS-DND-04
title: "Wayland drag-and-drop ignores mid-drag Ctrl/Shift modifier changes and external drag modifiers"
status: fixed
severity: P1
area: operations
source_pass: pass1
category: "Rune Bug"
feature_nodes: [operations/drag-and-drop/copy-or-move, operations/drag-and-drop]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-DND-04: Wayland drag-and-drop ignores mid-drag Ctrl/Shift modifier changes and external drag modifiers

## Summary

On Wayland, outgoing drags snapshot keyboard modifiers once at drag start and never update them, while incoming external drags pass `mods: None`. Pressing or releasing `Ctrl` (force Copy) or `Shift` (force Move) mid-drag has zero effect on hover cursors or drop actions for in-app drags, and holding `Ctrl` or `Shift` while dropping files from another application or another Strata process is completely ignored.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-platform/src/dnd/window.rs:327`: `hub::start_drag(self.0.id, item, tx.mods())` snapshots `tx.mods()` once into `Out::mods` (`crates/strata-platform/src/dnd/hub.rs:103`) and never updates it.
  - `crates/strata-platform/src/dnd/hub.rs:489-491`: `local_mods(hub, local)` returns `hub.out.as_ref().filter(|o| local && !o.x11).map(|o| o.mods)`.
  - `crates/strata-platform/src/dnd/hub.rs:534,563`: Wayland `DragEnter` and `DragMotion` both forward `local_mods(hub, local)` — stale start-time mods when `local == true`, and `None` whenever `local == false` (external / cross-process drags).
  - `crates/strata-app/src/dnd/adapter.rs:170,256-259`: `dropped_of_p1` and `target_of` both unwrap `mods.unwrap_or_default()`, ignoring live window modifiers (`shell::held_modifiers(app)`).

## Reproduction Steps

1. Run `strata` in a real Wayland session (`STRATA_QA_DISPLAY=wayland` or desktop Wayland compositor).
2. Start dragging a file with no modifier keys held toward a sibling folder on the same filesystem, then press and hold `Ctrl` before releasing: observe the file is moved instead of copied.
3. Start dragging a file with `Ctrl` held, release `Ctrl` before dropping onto a sibling folder: observe the file is still copied (also compounded by `OPS-DND-05`).
4. Drag a file from an external Wayland file manager (or a second Strata process) into Strata while holding `Ctrl` or `Shift`: observe modifiers do not override the default copy/move action.

## Expected vs Actual

- **Expected**: On `main` (`src/ui/browser/clipboard.rs:595-660`), GTK reads live seat keyboard modifiers at every motion and drop event, so pressing or releasing `Ctrl` / `Shift` at any point before drop updates the negotiated action and cursor immediately for both internal and external drags.
- **Actual**: On Wayland, `strata-platform` freezes `Out::mods` at drag start and sends `None` (defaulting to no modifiers) for all external/cross-process drags.

## Root Cause

- `crates/strata-platform/src/dnd/window.rs:327` and `crates/strata-platform/src/dnd/hub.rs:103,489-491,534,563`: Wayland `wl_data_device` motion events do not carry keyboard modifiers, and `strata-platform` neither subscribes to live modifier changes from Rune nor updates `hub.out.mods` / `Core::drag.offer.mods` on modifier key transitions.
- `crates/strata-app/src/dnd/adapter.rs:170,256-259`: Falls back to `Mods::default()` instead of the window's live held modifiers when `offer.mods` is `None`.

## Proposed Fix

1. Add a `Dnd::set_mods(&self, mods: Mods, tx: &mut Tx)` (or hub modifier sync) API on `strata_platform::dnd::Dnd` invoked from `crates/strata-app/src/dnd/mod.rs::modifiers_changed` (alongside `shell/held.rs` live modifier tracking) that updates both `hub.out.mods` and any active incoming Wayland `Core::drag.offer.mods`, then triggers `pick(tx)` (see `OPS-DND-11`).
2. For Wayland incoming drags where `offer.mods` is `None` (external/cross-process), read live seat/window modifiers (from `wl_keyboard::modifiers` on the Wayland transfer connection or Rune's held modifier state) before falling back to `Mods::default()`.
3. Add private Sway compositor tests (`mise run test-platform`) verifying mid-drag `Ctrl`/`Shift` press and release for both internal and cross-process Wayland drags.

## Resolution

- Tracked live seat keyboard modifiers from `wl_keyboard::Event::Modifiers` (`mods_depressed | mods_latched`) in `crates/strata-platform/src/transfer/wayland/mod.rs`, emitting `transfer::Event::DragModifiers` when modifiers change while a Wayland drag hovers over an app window and clearing cached modifiers on `wl_keyboard::Event::Leave` / connection failure.
- Added `Dnd::set_mods(&self, mods: Mods, tx: &mut Tx)` and hub routing for `InEvent::Modifiers` in `crates/strata-platform/src/dnd/{hub.rs,window.rs}` so mid-drag modifier changes immediately update Wayland `hub.out.mods`, active Wayland incoming `offer.mods` (including cross-window same-process drags), and re-pick the target without waiting for pointer motion, while leaving X11's authoritative `query_pointer` modifiers untouched.
- Wired `crates/strata-app/src/dnd/mod.rs::modifiers_changed` through `router::Wiring::modifiers_changed` to `Dnd::set_mods`, and updated `adapter::dropped_of_p1`, `adapter::target_of`, and `router::Wiring::drop_target_by_point` to fall back to `shell::held_modifiers(app)` when `offer.mods` is `None`.
- Added unit and headless behavioral tests in `strata-platform` (`transfer::wayland::tests`, `dnd::hub::tests`, `dnd::window::tests`) and `strata-app` (`dnd::tests`).
