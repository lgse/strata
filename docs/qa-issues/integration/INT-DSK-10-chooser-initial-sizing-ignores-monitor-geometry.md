---
id: INT-DSK-10
title: "Chooser initial sizing never queries monitor geometry (hardcoded `920×580` fallback whenever `parent_size_hint` is absent)"
status: fixed
severity: P1
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/portal-file-chooser/window-placement]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: [anomalyco/rune#2854]
consolidated_ids: []
---

# INT-DSK-10: Chooser initial sizing never queries monitor geometry (hardcoded `920×580` fallback whenever `parent_size_hint` is absent)

## Summary

Both portal file choosers (`host/portal.rs`) and floating destination choosers (`host/floating.rs`) hardcode `None` for the monitor-dimensions argument of `chooser_initial_dimensions(monitor, parent_size_hint)`. Whenever `parent_size_hint` is absent (all X11 sessions, non-Hyprland Wayland compositors, Hyprland multi-window apps, or requests without an app ID), choosers fall back to hardcoded `920×580` — overflowing small displays (e.g., `800×600`) and failing to expand up to `1000×680` on 1440p/4K screens — and even when `parent_size_hint` is present, oversized parents are never capped against monitor bounds.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - Verified in `crates/strata-app/src/host/portal.rs:318` (shifted from `:308` after the `#2839` Wayland `starts_visible()` patch) and `crates/strata-app/src/host/floating.rs:117`: both call `chooser_initial_dimensions(None, request.parent_size_hint)`.
  - **Partially unblocked by Rune `81d3d067` repin**: Rune `81d3d067` now ships `Display::work_area(&self) -> ((i32, i32), (u32, u32))` (`crates/rune/src/window/spec/display.rs:216`, via `#2838`), `WindowPlacement::logical_work_area(&self)` (`crates/rune/src/window/placement.rs:97`), `rune::displays()` (`crates/rune/src/window/displays.rs:58`), and `App::on_displays` (`crates/rune/src/app/hooks.rs:339`). This unblocks X11, macOS/Windows, and single-monitor Wayland immediately.
  - **Remaining upstream Rune gap**: On multi-monitor Wayland, `WindowHandle::placement()` returns `None` and `rune::displays()` sets `primary: false` on all outputs; `WindowHandle::display()` (to resolve the parent window's current `wl_output` monitor) is still absent at Rune `81d3d067` (`crates/rune/src/window/handle.rs`) and tracked upstream in `anomalyco/rune#2854`.

## Reproduction Steps

1. Run Strata in an X11 or non-Hyprland Wayland session (or Xvfb/Sway at `800×600` and separately at `2560×1440`).
2. Trigger a portal file chooser request (`org.freedesktop.portal.FileChooser.OpenFile`) or open a floating destination chooser (`Move to…` / `Copy to…`).
3. Measure the chooser's initial logical window dimensions.
4. Observe that the chooser always opens at `920×580` regardless of monitor size (instead of `640×460` at `800×600` or `1000×680` at `2560×1440`).

## Expected vs Actual

- **Expected**: On `main` (`src/ui/chooser/geometry.rs:29-78`, `src/ui/chooser/layout.rs:175-178, 714-718`), `detect_monitor_geometry` queries the active/primary monitor's logical dimensions and passes `Some((mw, mh))` to `chooser_initial_dimensions(monitor, parent_size_hint)`, sizing the chooser to 80%×78% (capped by monitor minus `120×100` px and clamped to `640×460..1000×680`), intersected with `parent_size_hint` when both are available.
- **Actual**: `host/portal.rs:318` and `host/floating.rs:117` pass `None`, forcing the hardcoded `920×580` fallback whenever `parent_size_hint` is `None` and never capping `parent_size_hint` by monitor geometry.

## Root Cause

- `crates/strata-app/src/host/portal.rs:318`: `let (width, height) = chooser_initial_dimensions(None, request.parent_size_hint);`
- `crates/strata-app/src/host/floating.rs:117`: `let (width, height) = chooser_initial_dimensions(None, request.parent_size_hint);`
- `crates/strata-app/src/chooser/geometry.rs:26-40`: `chooser_initial_dimensions` already implements the monitor-bound math, but receives `None` from both hosts.
- On multi-monitor Wayland, resolving which monitor a specific parent `WindowHandle` occupies additionally requires `WindowHandle::display()` (`anomalyco/rune#2854`).
- `main` reference: `src/ui/chooser/geometry.rs:29-78`, `src/ui/chooser/layout.rs:175-178, 714-718`.

## Proposed Fix

- Add a monitor-geometry helper in `crates/strata-app/src/host/` using the APIs now shipped in Rune `81d3d067`:
  1. For floating destination choosers (`host/floating.rs`), check the parent browser's `WindowHandle::placement().and_then(|p| p.logical_work_area())` (works on X11) and fall back to `rune::displays()` (selecting the `primary` display or the sole display, converting `display.work_area()` / `display.size` by `display.scale`).
  2. For portal choosers (`host/portal.rs`), query `rune::displays()` (using primary/single display logical work area) and, on Hyprland, also read the focused monitor logical bounds when available.
- Pass `Some((mw, mh))` into `chooser_initial_dimensions(monitor, request.parent_size_hint)` in both `host/portal.rs:318` and `host/floating.rs:117`.
- Once `anomalyco/rune#2854` (`WindowHandle::display()`) lands upstream, upgrade multi-monitor Wayland floating choosers to query the parent window's exact `Display`.
- Add tests covering `800×600` (`640×460`), `2560×1440` (`1000×680`), and oversized `parent_size_hint` clamping against a smaller monitor.

## Resolution

Added shared logical monitor work-area resolution in `crates/strata-app/src/host/monitor.rs` and wired it into both chooser hosts:

- **Floating destination choosers (`host/floating.rs`)**: read the parent browser's `WindowHandle::placement().and_then(|p| p.logical_work_area())` (resolving the exact monitor on X11, macOS, and Windows), falling back to `rune::displays()` (primary display or sole Wayland output, scaling physical `Display::work_area()` by `Display::scale`).
- **Portal file choosers (`host/portal.rs`, `portal/window_geometry.rs`, `portal/dbus.rs`)**: query Hyprland's focused monitor logical work area (`j/monitors`, accounting for transform, scale, and reserved insets) off the UI thread alongside `parent_size_hint`, falling back to `rune::displays()` (kept live across monitor hotplug/scale changes via `App::on_displays`).
- Degenerate scales (`<= 0`, `NaN`, infinite), zero dimensions, and ambiguous multi-monitor Wayland setups without a primary display or compositor hint fall back cleanly to `chooser_initial_dimensions(None, parent_size_hint)`.
- All Rune `81d3d067`-supported monitor queries are now wired; per-window `wl_output` monitor affinity for multi-monitor Wayland floating choosers remains tracked upstream in `anomalyco/rune#2854`.
