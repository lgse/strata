---
id: OPS-DND-11
title: "Wiring::repick is a no-op in windowed mode and Core::peeked does not re-pick or update port.status"
status: fixed
severity: P2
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

# OPS-DND-11: Wiring::repick is a no-op in windowed mode and Core::peeked does not re-pick or update port.status

## Summary

In windowed mode (Wayland/X11), `Wiring::repick` only inspects `self.0.in_window` (which is `None` for all drags routed through `strata-platform::dnd::Dnd`), making modifier changes, async volume-lookup completions, and async foreign-pin validations silent no-ops until the pointer moves. Separately, `Core::peeked` appends peeked `text/uri-list` bytes to `d.offer.peeked` and invokes `on_hover` with the stale `d.landing.hover()`, never re-picking the action or calling `port.status(...)`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/dnd/router.rs:364-369`:
    ```rust
    pub(crate) fn repick(&self, tx: &mut Tx) {
        let at = self.0.in_window.borrow().as_ref().map(|d| d.at);
        if let Some(at) = at { self.move_to(at, tx); }
    }
    ```
    Callers at `crates/strata-app/src/dnd/policy.rs:79` (async volume lookup ready), `crates/strata-app/src/sidebar/drops.rs:97` (async foreign pin validation ready), and `dnd::modifiers_changed` all hit this no-op in windowed mode.
  - `crates/strata-platform/src/dnd/window.rs:549-568`: `Core::peeked` pushes `(mime, bytes)` into `d.offer.peeked`, reads the old `d.landing.hover()`, and calls `t.on_hover` directly without calling `self.pick(tx)` or updating `port.status(...)`.

## Reproduction Steps

1. Run `strata` in windowed mode (Wayland or X11).
2. Drag a file from an external application over a folder row, the sidebar `PINNED` drop gap (triggering async foreign-pin validation), or the sidebar `Trash` row (requiring peeked `text/uri-list`), holding the pointer completely still.
3. Observe that once the async URI peek, volume lookup, or foreign-pin validation completes, the drag cursor (Copy vs Move vs No-Drop) and drop-target highlight remain stale until the pointer moves by at least 1 pixel.
4. Similarly, press or release `Ctrl`/`Shift` while holding the pointer still during a windowed drag: observe `Wiring::repick` does nothing.

## Expected vs Actual

- **Expected**: On `main` (`src/ui/browser/clipboard.rs`, `src/ui/window/sidebar_trash.rs:145-156`), completing URI peeking, async volume lookup, foreign-pin checks, or modifier changes immediately re-evaluates drop validity/action and calls `offered.status(...)` so the cursor and highlight update without requiring pointer motion.
- **Actual**: `Wiring::repick` is a no-op in windowed mode, and `Core::peeked` never re-runs `self.pick(tx)` or updates `port.status(...)`.

## Root Cause

- `crates/strata-app/src/dnd/router.rs:364-369`: `Wiring::repick` only handles `self.0.in_window` and never forwards to `self.0.p1.borrow()` when `self.0.windowed.get()` is true.
- `crates/strata-platform/src/dnd/window.rs:549-568`: `Core::peeked` replays `on_hover` with the stale `d.landing.hover()` instead of calling `self.pick(tx)` to re-run target `action` callbacks and update `d.port.status(...)`.

## Proposed Fix

1. Add `pub fn repick(&self, tx: &mut Tx)` on `strata_platform::dnd::Dnd` (calling `self.0.pick(tx)` whenever `self.0.drag.borrow().is_some()`).
2. In `crates/strata-app/src/dnd/router.rs:364-369`, when `self.0.windowed.get()` is true, call `self.0.p1.borrow().repick(tx)` alongside the `in_window` check.
3. In `crates/strata-platform/src/dnd/window.rs:549-568`, have `Core::peeked` call `self.pick(tx)` (after inserting into `d.offer.peeked`) so drop action, `Hover::Accepting`/`Rejecting`, and `port.status(...)` all recompute immediately.
4. Add unit tests in `crates/strata-platform/src/dnd/` covering `peeked` changing an offer from accepting to rejecting (e.g., web URL over Trash) and `Dnd::repick` updating `port.status` without a motion event.

## Resolution

- Added `Dnd::repick(&self, tx: &mut Tx)` in `crates/strata-platform/src/dnd/window.rs` to re-run `Core::pick(tx)` whenever a drag is active.
- Updated `Wiring::repick` in `crates/strata-app/src/dnd/router.rs` to forward to `self.0.p1.borrow().repick(tx)` when `self.0.windowed.get()` is true alongside the `in_window` path (keeping `modifiers_changed` routed through `set_mods` + `in_window` to avoid duplicate picks).
- Updated `Core::peeked` in `crates/strata-platform/src/dnd/window.rs` to record the peeked MIME/bytes, mark the drag's hover state dirty (`peek_dirty`), and call `self.pick(tx)` so target action, `Hover`, and `port.status(...)` recompute immediately without re-requesting already-peeked MIMEs.
- Added headless unit tests in `crates/strata-platform/src/dnd/window/tests.rs` and `crates/strata-app/src/dnd/tests.rs`.
