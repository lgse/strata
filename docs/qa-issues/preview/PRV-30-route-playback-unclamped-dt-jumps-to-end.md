---
id: PRV-30
title: "Long frame-clock stall (e.g., minimized window) jumps route playback to the end"
status: fixed
severity: P2
area: preview
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [preview/preview-panel/routes]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-30: Long frame-clock stall (e.g., minimized window) jumps route playback to the end

## Summary

This existing `main` bug (known gap `#90` in `features/preview/preview-panel/routes.md`) is still present in `strata-next`: `RouteState::tick` advances route playback by the raw unclamped wall-clock elapsed delta `(now - last).max(0.0)`. If frames pause for several seconds (for example, when the window is minimized, occluded, or during a VT switch), the very next tick applies the entire elapsed wall-clock gap at once and jumps the route marker straight to the end of the track.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified directly in `crates/strata-components/src/viewers/route/state.rs:322-335`:
  ```rust
  if let Some(last) = self.last_tick.replace(now) {
      let total = self.data.distance_m;
      let to = self.distance() + (now - last).max(0.0) / PLAYBACK_SECONDS * total;
      self.move_to(to.min(total));
      if to >= total {
          self.pause();
          return self.stale();
      }
  }
  ```

## Reproduction Steps

1. Preview a `.gpx` or `.kml` route file and press **Play** to start route playback.
2. Minimize the window (or switch workspaces/VT so frame ticks pause) for longer than `PLAYBACK_SECONDS`.
3. Restore the window and observe the route playback marker position.

## Expected vs Actual

- **Expected**: Per-frame `dt` is clamped to a bounded maximum (e.g., `0.1` s or `0.25` s, consistent with `audio/analysis.rs:140`), so resuming after a long frame stall advances smoothly by at most one clamped step rather than teleporting to the end of the route.
- **Actual**: `(now - last)` is unclamped, immediately setting `to >= total`, snapping the marker to the end of the route, and pausing playback.

## Root Cause

- `crates/strata-components/src/viewers/route/state.rs:329` computes `(now - last).max(0.0)` with no `.min(MAX_DT)` upper bound.
- Reference `main`: `src/ui/preview/route/player.rs` (known gap `lgse/strata#90`).

## Proposed Fix

1. Clamp `dt` in `crates/strata-components/src/viewers/route/state.rs:329` to `(now - last).clamp(0.0, MAX_TICK_DT)` (e.g., `const MAX_TICK_DT: f64 = 0.25;` or `0.1`).
2. Add a unit test in `crates/strata-components/src/viewers/route/` starting playback, advancing `tick` by `60.0` seconds in a single step, and asserting the distance advances by at most `MAX_TICK_DT / PLAYBACK_SECONDS * total` and playback remains active.

## Resolution

Added `MAX_TICK_DT = 0.25` in `crates/strata-components/src/viewers/route/state.rs`, clamped per-tick elapsed time in `RouteState::tick` to `(now - last).clamp(0.0, MAX_TICK_DT)`, guarded against non-finite timestamps, and kept text-commit throttling resilient to backward clock jumps. Added behavioral unit tests in `crates/strata-components/src/viewers/route/tests.rs` covering long stalls, smooth completion to the end, backward timestamps, and non-finite timestamps.
