---
id: PRV-28
title: "Folder peek lacks .bounds()/.follow_sideways() wiring in List view and 150 ms directional slide animation"
status: fixed
severity: P3
area: preview
source_pass: pass1
category: "Parity Gap"
feature_nodes: [preview/quick-preview/folder-peek]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-28: Folder peek lacks .bounds()/.follow_sideways() wiring in List view and 150 ms directional slide animation

## Summary

`FolderPeek` in `strata-components` already exposes `.bounds(...)` (to keep the peek card clipped inside the visible viewport bounds) and `.follow_sideways(...)` (to dismiss the peek card during horizontal scrolling in List view), but neither `strata-app/src/peek.rs` nor `strata-app/src/list/view.rs` wires them — allowing folder peek cards in List view to clip past the right window edge (confirmed live in Pass 2). In addition, `folder_peek/card.rs` opens with a plain `HoverCard` opacity fade instead of `main`'s 150 ms directional slide (`SlideRight` / `SlideLeft`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified directly in:
  - `crates/strata-app/src/peek.rs:294-318`: `peek()` builds `FolderPeek::new(...)` with `.labels(...)`, `.on_change(...)`, and `.on_open(...)`, never calling `.bounds(...)` or `.follow_sideways(...)`.
  - `crates/strata-components/src/folder_peek/mod.rs:248-265`: defines both `.bounds(...)` and `.follow_sideways(...)` (unused in `strata-app`).
  - `crates/strata-components/src/folder_peek/card.rs:28-49`: renders via `HoverCard` opacity without a 150 ms `SlideRight`/`SlideLeft` directional transition.
  - Also confirmed visually in Pass 2 (`folder-peek-tx24-list.png`), where the List view folder peek clipped past the right window edge.

## Reproduction Steps

1. Switch to **List** view (`Ctrl+2`) and open a folder containing subdirectories (and enough columns or text scale to allow horizontal scrolling or place rows near the right pane edge).
2. Hover a folder row (or press `Space` / trigger peek) to open the folder peek popover.
3. Observe placement near the right window edge (card can clip past the viewport edge) and scroll the List view horizontally (peek is not hidden via `follow_sideways`).
4. With animations enabled, observe the open transition: it fades in rather than sliding 150 ms away from the anchor side.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/browser/peek.rs:53,131-136`), the folder peek stays within visible viewport bounds, hides automatically on horizontal List scroll, and opens with a 150 ms directional slide (`SlideRight` / `SlideLeft`, disabled when animations are off).
- **Actual**: `.bounds(...)` and `.follow_sideways(...)` are unwired in `strata-app`, allowing List-view peeks to clip past the right window edge and stay open during horizontal scroll, and the card uses opacity fade only.

## Root Cause

- `crates/strata-app/src/peek.rs:294-318` never chains `.bounds(...)` onto `FolderPeek`.
- `crates/strata-app/src/list/view.rs:17-55` never wires `ListTable`'s horizontal scroll observer into `peek().follow_sideways(app)`.
- `crates/strata-components/src/folder_peek/card.rs:28-49` wraps the card in `HoverCard` without directional slide offset animation.
- Reference `main`: `src/ui/browser/peek.rs:53,131-136`.

## Proposed Fix

1. Wire `ListTable`'s horizontal scroll callback in `crates/strata-app/src/list/view.rs` to `peek::follow_sideways(app)` so sideways scrolling dismisses active folder peeks cleanly.
2. Provide clipped pane/window viewport bounds via `.bounds(...)` in `crates/strata-app/src/peek.rs:294-318` so peek cards flip or clamp cleanly inside the window at all `text_size` settings.
3. Add a 150 ms directional slide transition matching `Placement::side` (`SlideRight` / `SlideLeft`) in `crates/strata-components/src/folder_peek/card.rs`, disabled when `!look.animations`.
4. Add unit/offscreen tests verifying List-view folder peek stays within window bounds, dismisses on horizontal scroll, and respects `look.animations`.

## Resolution

- PR #3164 already wired `.bounds(list_bounds)`, `.follow_sideways(crate::peek::follow_sideways)`, and `.on_viewport(crate::peek::constrain_list_viewport)` for List view along with offscreen viewport/scroll tests in `crates/strata-app/src/peek/tests.rs`.
- Added `PeekBehavior::slide` (default 150 ms) and replaced `HoverCard`'s default scale/fade in `crates/strata-components/src/folder_peek/card.rs` with a 150 ms directional slide+fade transition matching `Placement::side` (sliding rightward for `Side::Right` and `Side::Over`, leftward for `Side::Left`).
- Passed `&Cx<S>` into `FolderPeek::card(...)` so the transition honors both `look.animations` and `!cx.is_reduced_motion()`, snapping immediately without lingering frames when animations are disabled or reduced motion is active.
- Added behavioral tests in `crates/strata-components/src/folder_peek/tests.rs` and `crates/strata-app/src/peek/tests.rs` covering rightward, leftward, and trailing-edge slides, mid-slide hit-testing, folder switching/closing, and reduced-motion bypass.
