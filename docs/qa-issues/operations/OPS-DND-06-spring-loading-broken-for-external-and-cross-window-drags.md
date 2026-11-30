---
id: OPS-DND-06
title: "Spring-loaded folder and sidebar navigation never triggers for external, content, or cross-window drags"
status: fixed
severity: P1
area: operations
source_pass: pass1
category: "Rune Bug"
feature_nodes: [operations/drag-and-drop, operations/drag-and-drop/content-drops]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-DND-06: Spring-loaded folder and sidebar navigation never triggers for external, content, or cross-window drags

## Summary

Spring-loaded navigation (holding a drag over a folder row or sidebar place for 750 ms to open it) is gated on `dnd::is_dragging(app)`, which is only `true` for drags started inside the same Strata window. External file drags from other apps, browser image/link/text content drops, and drags from a second Strata window never arm the spring-load timer.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/dnd/policy.rs:514-517`: `current_spring_target(app)` starts with `if !super::is_dragging(app) || drops_blocked(app) { return None; }`.
  - `crates/strata-app/src/dnd/mod.rs:101-103`: `is_dragging(app)` evaluates `app.dnd.out.is_some() || app.dnd.wiring.is_dragging()`.
  - `crates/strata-app/src/dnd/router.rs:73-75`: `Wiring::is_dragging()` checks `self.0.in_window.borrow().is_some()`, which is `None` for all drags originating outside the current window (external apps, browser content, or another Strata window).

## Reproduction Steps

1. Open two Strata windows (or Strata alongside a web browser or another file manager).
2. Drag a file from Window 1 (or an image/URL/text from a browser) over a closed folder row or a sidebar place in Window 2.
3. Hold the pointer still over the folder or sidebar item for >1 second (well past the 750 ms spring-load delay).
4. Observe that the hovered folder never spring-opens.

## Expected vs Actual

- **Expected**: On `main` (`src/ui/browser/drag_drop/spring.rs`, `src/ui/browser_modes/drag_drop.rs`), hovering any valid drag — internal, cross-window, external file, or browser content — over a folder row or non-Trash sidebar item for 750 ms spring-opens it.
- **Actual**: `current_spring_target` returns `None` immediately because `is_dragging(app)` is `false` for any drag not started in the target window.

## Root Cause

- `crates/strata-app/src/dnd/policy.rs:514-517` guards `current_spring_target` on `super::is_dragging(app)`, conflating "this window started an outgoing drag" with "a drag is currently hovering this window".
- `crates/strata-app/src/dnd/mod.rs:101-103` and `crates/strata-app/src/dnd/router.rs:73-75` do not query `strata_platform::dnd::Dnd`'s incoming drag state (`self.0.drag.borrow().is_some()`).

## Proposed Fix

1. Expose `pub fn has_incoming_drag(&self) -> bool` on `strata_platform::dnd::Dnd` (checking `self.0.drag.borrow().is_some()`) and forward it through `Wiring::has_incoming_drag()` in `crates/strata-app/src/dnd/router.rs`.
2. Update `current_spring_target` in `crates/strata-app/src/dnd/policy.rs:514-517` to allow `super::is_dragging(app) || app.dnd.wiring.has_incoming_drag()` (keeping `drops_blocked(app)` and `!is_drag_self_or_descendant(...)` checks intact).
3. Add unit/integration tests verifying spring-load arming and firing for incoming external file/content offers and cross-window drags.

## Resolution

- Exposed `Dnd::has_incoming_drag()` and `Dnd::incoming_offer()` in `crates/strata-platform/src/dnd/window.rs` and forwarded them through `Wiring` (`crates/strata-app/src/dnd/router.rs`) and `crates/strata-app/src/dnd/mod.rs` (also preventing `ids_prune` from pruning while an incoming drag is active).
- Updated spring-loading in `crates/strata-app/src/dnd/policy.rs` (`current_spring_target`, `sidebar_spring_target`, `view_spring_target`, `is_drag_self_or_descendant`, and `poll_spring`) to:
  - Arm and fire spring-loaded navigation for incoming external file, content (image/text/web URL), and cross-window drags in addition to same-window drags, while keeping `drops_blocked` (open modal / sidebar reorder) and Trash/non-native guards intact.
  - Reject spring-loading on sidebar rows for unsupported MIME types and non-copy/move offers while preserving same-parent no-op file drag spring-loading.
  - Enforce the self-or-descendant guard for cross-window (`offer.local`) and external (peeked `text/uri-list`) drags as well as same-window drags.
  - Track the active drag serial in `Spring` so back-to-back drags never reuse an earlier drag's timer or fired state.
- Added behavioral tests in `crates/strata-platform/src/dnd/window/tests.rs` and `crates/strata-app/src/dnd/tests.rs`.
