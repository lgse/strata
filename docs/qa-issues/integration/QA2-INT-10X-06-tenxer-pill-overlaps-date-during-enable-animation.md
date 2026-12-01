---
id: QA2-INT-10X-06
title: "10X footer pill briefly overlaps right-aligned item date text during enable splash animation"
status: fixed
severity: P3
area: integration
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [integration/10xer-mode]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-INT-10X-06: `10X` footer pill briefly overlaps right-aligned item date text during enable splash animation

## Summary

When toggling 10xer mode ON with animations enabled, the newly inserted `10X` footer pill renders immediately at the right edge while the existing `footer-count` text (`alpha_folder — Nov 14, 2023`) is still spring-interpolating leftward to make room for it. Mid-transition, the `10X` pill overlaps the right end of the date string (`Nov 14, 202310X`) before layout settles cleanly once the spring finishes.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-int-10x`, Rune `81d3d067`, `1200×760`, `animations: true`):
    - Immediately after `{"key":"ctrl+shift+m"}` + `{"step_ms":{"ms":100,"frames":3}}`:
      ```text
      status#footer-count role="status bar" name="alpha_folder — Nov 14, 2023" (979,738 178x12)
      status#footer-tenxer role="status bar" name="10xer mode ..." (1151,732 37x24)
      ```
      `footer-count` spans `x = 979..1157` while `footer-tenxer` starts at `x = 1151` — a **6 px horizontal overlap**, clearly visible in screenshot `06-splash-overlap.png` (`Nov 14, 202310X`).
    - Once settled (`animations: false` / after spring completes): `footer-count` sits at `(960,738 178x12)` (`960..1138`), leaving a clean 13 px gap before `footer-tenxer` at `(1151,732 37x24)`.
  - Source verified at `crates/strata-components/src/footer/bar.rs:179-192, 236-259`.

## Reproduction Steps

1. Start `strata --qa` with `--pref tenxer_mode=false --pref view_mode=columns` so `alpha_folder — Nov 14, 2023` displays in the footer.
2. Enable animations (`{"env":{"animations":true}}`).
3. Send `{"key":"ctrl+shift+m"}`, then step `{"step_ms":{"ms":100,"frames":3}}`.
4. Run `{"query":"tree"}` and capture a screenshot. Observe `status#footer-count`'s right edge (`1157px`) overlaps `status#footer-tenxer`'s left edge (`1151px`).

## Expected vs Actual

- **Expected**: `footer-count` shifts left before or in lockstep with the `10X` pill reveal so status text and pill never overlap during the transition.
- **Actual**: Because `group#footer` animates child position changes while the newly mounted `footer-tenxer` pill renders immediately at its final `x = 1151`, `footer-count` overlaps `footer-tenxer` mid-transition.

## Root Cause

- `crates/strata-components/src/footer/bar.rs:179-192` constructs `group#footer` as a `row().key(key).w_full()...` without `.instant_changes()`.
- When `self.tenxer` flips from `false` to `true` (`bar.rs:251-259`), `footer-tenxer` is newly mounted at its final right-aligned coordinate (`x = 1151`) while existing keyed sibling `footer-count` smoothly animates its `x` position from its pre-10xer position (`~1010`) to its new position (`960`), crossing behind/under `footer-tenxer` during the spring transition.

## Proposed Fix

- Add `.instant_changes()` on the footer `row()` in `crates/strata-components/src/footer/bar.rs:179` (so toggling status pills snaps sibling positions cleanly without text-on-pill collisions), or animate `footer-tenxer`'s entrance in lockstep with the sibling layout shift.
- Add a headless animation-step test toggling `tenxer(true)` with animations enabled and asserting `footer-count.right() <= footer-tenxer.left()` on every intermediate frame.

## Resolution

- Added `.instant_changes()` to the footer bar `row()` in `crates/strata-components/src/footer/bar.rs` so Rune snaps child layout shifts and pill mount/unmount inside the footer (inherited by keyed children such as `footer-count` and `footer-tenxer`, while preserving button color springs and the separate 10xer splash overlay).
- Added headless animation-step regression test `footer::tests::bar_layout::toggling_tenxer_pill_with_animations_never_overlaps_footer_count` in `crates/strata-components/src/footer/tests.rs` stepping across both enable and disable animated commits and verifying zero overlap on every frame.
