---
id: INT-10X-18
title: "Reduced-motion / animations-off 10xer splash is completely suppressed instead of appearing statically"
status: fixed
severity: P2
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/10xer-mode]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-18: Reduced-motion / animations-off 10xer splash is completely suppressed instead of appearing statically

## Summary

In `main`, when animations are disabled or system reduced motion is enabled, toggling 10xer mode ON still displays the 10xer splash card statically (`tenxer-splash-static`) for 1.5 seconds without motion or fade. In `strata-next`, `tenxer_fx` cancels and skips the splash completely whenever `!app.look.animations || frame.cx.is_reduced_motion()`, showing no splash feedback at all under reduced motion or animations-off settings.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-int-10x`, Columns view): with `{"env":{"animations":false}}`, pressing `{"key":"ctrl+shift+m"}` and stepping `{"step_ms":{"ms":100,"frames":2}}` rendered zero splash card (`18-no-anim-splash.png` shows only the bare window with `10X` in the footer, contrasted with `06-splash-overlap.png` when `animations: true`).
  - Source verified at `crates/strata-app/src/tenxer_fx/mod.rs:75-78, 87-91, 141-144`.

## Reproduction Steps

1. Start `strata --qa` with `--pref tenxer_mode=false`.
2. Disable animations (`{"env":{"animations":false}}` or enable reduced motion / turn off Animations in Settings → Appearance).
3. Press `{"key":"ctrl+shift+m"}` to enable 10xer mode and step `{"step_ms":{"ms":100,"frames":2}}`.
4. Capture a screenshot and observe that no static 10xer splash artwork appears.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/window/composition/tenxer_splash.rs:90-109`), enabling 10xer mode while reduced motion is active or animations are disabled displays the 10xer splash card statically at full opacity (no plasma/electric animation, no scale/translate/fade motion) for 1.5 s and then clears it.
- **Actual**: `tenxer_fx::trigger`, `TenxerFx::poll`, and `tenxer_fx::build` all return early / cancel whenever `!app.look.animations || frame.cx.is_reduced_motion()`, suppressing the splash completely.

## Root Cause

- `crates/strata-app/src/tenxer_fx/mod.rs:75-78` (`TenxerFx::poll`) immediately cancels any active splash when `!app.look.animations`.
- `crates/strata-app/src/tenxer_fx/mod.rs:87-91` (`trigger`) clears `active` and `splash_pixels` and returns immediately when `!app.look.animations`.
- `crates/strata-app/src/tenxer_fx/mod.rs:141-144` (`build`) returns `None` when `!app.look.animations || frame.cx.is_reduced_motion()`.
- Reference `main`: `src/ui/window/composition/tenxer_splash.rs:90-109`.

## Proposed Fix

- In `crates/strata-app/src/tenxer_fx/mod.rs`:
  - Allow `trigger` and `tick` to run a 1.5 s timer even when `!app.look.animations` (scheduling a single `tx.wake_after(Duration::from_secs_f64(DURATION_SECS - elapsed))` when static instead of 60 fps redraw steps).
  - In `build`, when `!app.look.animations || frame.cx.is_reduced_motion()`, render only the centered static splash artwork card at full opacity (using `plasma_splash::SPLASH_CARD_KEY`, no plasma/electric shader arcs, no scale/translate/fade interpolation) until `elapsed >= DURATION_SECS`.
- Add an offscreen test in `crates/strata-app/src/tenxer_fx/tests.rs` with animations disabled / reduced motion enabled asserting that `tenxer-plasma-splash-card` mounts on enable and unmounts after 1.5 s.

## Resolution

Updated `crates/strata-app/src/tenxer_fx/mod.rs` and `crates/strata-app/src/tenxer_fx/plasma_splash.rs` so enabling 10xer mode while animations are disabled or reduced motion is active runs a 1.5 s static splash timer (scheduling a single `tx.wake_after` for the remaining duration instead of spinning 60 fps ticks) and mounts only the centered static `tenxer-plasma-splash-card` at full opacity (`1.0`) with zero plasma/electric shader layers and `Transition::none()`. Toggling 10xer mode off mid-display cancels and unmounts it immediately, and normal animated plasma splash behavior remains unchanged. Added offscreen regression coverage in `crates/strata-app/src/tenxer_fx/tests.rs`.
