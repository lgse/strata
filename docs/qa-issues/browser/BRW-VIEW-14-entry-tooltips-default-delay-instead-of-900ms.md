---
id: BRW-VIEW-14
title: "Entry hover tooltips use Rune's default help delay instead of main's 900 ms rest delay"
status: blocked-upstream
severity: P2
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/view-modes/entry-tooltips]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: ["anomalyco/rune#2846", "anomalyco/rune#2857"]
consolidated_ids: []
---

# BRW-VIEW-14: Entry hover tooltips use Rune's default help delay instead of `main`'s 900 ms rest delay

## Summary

In `main` (`lgse/strata#1553`, `lgse/strata#2533`), entry hover tooltips intentionally wait a **900 ms** pointer-rest delay (with a 4 px movement deadzone) so sweeping across dense file rows or icon tiles does not flash metadata tooltips, while toolbar/sidebar buttons keep the shorter system tooltip delay. In `strata-next`, `Look::help_look()` never configures `.delay(...)` and Rune lacks both a per-element delay override (`anomalyco/rune#2857`) and intra-element pointer-motion timer reset (`anomalyco/rune#2846`), causing entry tooltips to pop up prematurely (~500 ms) even while the pointer is still moving across a row.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-brw-views` on Rune `81d3d067`): Moving the pointer onto an entry and sleeping only `600 ms` (`{"move":{"entry":"Alpha.csv"}}`, `{"sleep":600}`) popped open the entry tooltip (`ver-brw-view-15-list-mod-hidden.png`, `ver-qa2-brw-view-03-tooltip-240char.png`, `ver-qa2-brw-view-04-columns-left.png`), confirming the delay is well under `main`'s 900 ms.
  - Source verified at `8c235cb5c` + Rune `81d3d067`:
    - `crates/strata-kit/src/look.rs:158-167`: `Look::help_look()` never calls `.delay(...)` (contrast `crates/strata-gallery/src/scenes/c3.rs:39, 779` which sets `.delay(0.9)`).
    - Rune `81d3d067` `crates/rune/src/runtime/input/help.rs:58, 126, 310-313` still has no `El::help_delay(f64)` (`anomalyco/rune#2857`) and never resets `Tip::Waiting { since }` when the pointer moves inside the same element (`anomalyco/rune#2846`).

## Reproduction Steps

1. Open any directory in Columns, Icons, or List view.
2. Hover over a file row or icon tile (`{"move":{"entry":"Alpha.csv"}}`) and wait `600 ms` (`{"sleep":600}`).
3. Observe that the entry tooltip is already visible before `900 ms` has elapsed.
4. Additionally, sweep the pointer slowly across a wide file row (never resting for 500 ms) and observe that the tooltip still pops open while the pointer is in motion (`anomalyco/rune#2846`).

## Expected vs Actual

- **Expected** (`main` `src/ui/entry_tooltip.rs:16-17`): Entry hover tooltips wait **900 ms** of pointer rest (resetting on movement beyond 4 px), while chrome icon buttons keep the standard ~500 ms hover delay.
- **Actual**: Entry tooltips use Rune's shorter default window-wide delay (~500 ms) and never reset the timer on intra-element pointer movement.

## Root Cause

- **Strata-side**: `crates/strata-kit/src/look.rs:158-167` (`Look::help_look()`, installed at `crates/strata-app/src/shell/chrome.rs:441`) leaves `HelpLook::delay` as `None`.
- **Upstream Rune (`81d3d067`)**:
  - `anomalyco/rune#2857`: `El` has no per-element `.help_delay(secs)` override (`crates/rune/src/runtime/input/help.rs:310-313` always reads window-wide `HelpLook::delay`).
  - `anomalyco/rune#2846`: `Tip::Waiting { target, since }` in `crates/rune/src/runtime/input/help.rs:58, 126` ignores intra-element pointer motion, so continuous movement inside a wide row/tile does not reset `since`.

## Proposed Fix

- Once `anomalyco/rune#2857` lands, set `.help_delay(0.9)` on entry tooltip elements in `columns/badge.rs`, `icons_grid`, and `list_table` (keeping toolbar/sidebar chrome at default ~0.5 s).
- Once `anomalyco/rune#2846` lands, verify intra-element pointer movement (> 4 px) resets the rest timer.
- Add timing & drift-reset assertions to `crates/strata-app/src/list/tests/tooltips.rs`.

## Upstream Blocker

Confirmed blocked on both upstream Rune issues on pinned Rune `81d3d067` (`e8987caec`):

- **No per-element tooltip delay (`anomalyco/rune#2857`)**:
  - `crates/rune/src/el/help.rs:197-295`: `El` exposes only `help`, `set_help`, `help_when_truncated`, `help_row`, `help_keys`, `help_above`, `help_open`, and `help_side` — no per-element `.help_delay(f64)`.
  - `crates/rune/src/runtime/input/help_look.rs:25-27, 108, 217-222` and `crates/rune/src/runtime/input/help.rs:304-313, 351-352`: `HelpLook::delay` is window-wide only (defaulting to `RuntimeCore::help_delay = 0.5` s in `crates/rune/src/runtime/init.rs:49`).
- **No intra-element motion timer reset (`anomalyco/rune#2846`)**:
  - `crates/rune/src/runtime/input/help.rs:58, 126, 133, 384`: `Tip::Waiting { target, since }` records no pointer position, `step()` returns `Effects::none()` for `Over::Help(at)` while `tip.target() == Some(&at)`, and `help_changes()` returns `false` on the same target, so pointer movement > 4 px inside a row or tile never resets `since`.
- **Why a window-wide `.delay(0.9)` workaround is rejected**:
  - `upstream/main:src/ui/entry_tooltip.rs:16-17, 26-38, 60-76, 116-118` scopes the 900 ms rest delay (`REST_DELAY`) and 4 px deadzone (`REST_SLOP_PX`) strictly to entry rows and icon cards; toolbar and sidebar chrome buttons retain the standard ~500 ms hover delay.
  - Setting `.delay(0.9)` in `Look::help_look()` / `Look::help_look_in()` (`crates/strata-kit/src/look.rs:163-184`, installed window-wide at `crates/strata-app/src/shell/chrome.rs:580`) would regress all toolbar and sidebar chrome tooltips from ~500 ms to 900 ms and would still fail to reset the rest timer on intra-element pointer movement > 4 px (`anomalyco/rune#2846`).
  - Per `AGENTS.md`, Strata does not locally patch or vendor Rune. Once `anomalyco/rune#2857` and `anomalyco/rune#2846` land in a pinned Rune update, wire per-element `.help_delay(0.9)` on entry elements and add timing and drift-reset tests.
