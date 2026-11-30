---
id: QA2-INT-10X-02
title: "10xer footer bar overflows horizontally at narrow widths / large text sizes, pushing VISUAL, chord pill, item count, and 10X pill off-screen"
status: fixed
severity: P1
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

# QA2-INT-10X-02: 10xer footer bar overflows horizontally at narrow widths / large text sizes, pushing `VISUAL`, chord pill, item count, and `10X` pill off-screen

## Summary

At narrow window widths and/or large text sizes (`640×480` at `text_size = 24px` or `33px`), the 10xer footer bar (`group#footer`) overflows horizontally because only `footer-count` is shrinkable while `F1 Shortcuts`, `"Files on clipboard"`, `VISUAL`/`UNSET`, armed chord pill (`g-`), and `10X` all keep fixed natural widths. Critical modal indicators (`VISUAL`, `g-`, `10X`) are clipped or pushed completely off the right edge of the window.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-int-10x`, Rune `81d3d067`, `640×480`, `text_size=33`, with yanked item + visual mode + `g-` chord):
    ```text
    group#footer role="panel" (0,411 640x69)
      button#footer-shortcuts role="toggle button" name="F1 Shortcuts" (4,415 213x61)
      status#footer-clipboard role="status bar" name="Files on clipboard" (241,415 327x61)
      status#footer-range role="status bar" name="Visual select" (580,430 100x30)
      status#footer-count role="status bar" name="2 folders selected" (692,430 0x30)
      status#footer-chord-pill role="status bar" name="g-" (704,415 50x61)
      status#footer-tenxer role="status bar" name="10xer mode ..." (767,415 68x61)
    ```
    `footer-range` (`VISUAL`) overflows `580..680` (clipped mid-word), `footer-count` collapses to `0px` wide at `x=692`, and both `g-` (`x=704`) and `10X` (`x=767`) are pushed completely off-screen (`> 640px`).
  - Source verified at `crates/strata-components/src/footer/bar.rs:179-273` and `crates/strata-components/src/footer/marks.rs:14-72`.

## Reproduction Steps

1. Start `strata --qa` with `--pref tenxer_mode=true --pref view_mode=columns`.
2. Resize to `{"resize":{"width":640,"height":480}}` and increase text size (`{"key":"ctrl+plus","repeat":20}` for `33px`, or `repeat: 11` for `24px`).
3. Yank an item (`{"key":"y"}`), start visual mode (`{"key":"v"}`, `{"key":"j"}`), and arm a chord (`{"key":"g"}`).
4. Run `{"query":"tree"}` and capture a screenshot. Observe `footer-range`, `footer-count`, `footer-chord-pill`, and `footer-tenxer` overflowing past `x = 640`.

## Expected vs Actual

- **Expected**: Active 10xer modal state indicators (`10X`, armed chord pill `g-`, `VISUAL`/`UNSET`) remain visible inside `group#footer` bounds at all supported window widths and text scales; lower-priority items (`Files on clipboard`, `F1 Shortcuts` text label, `footer-count`) shrink, ellipsize, or collapse cleanly before pushing modal badges off-screen.
- **Actual**: `F1 Shortcuts` (`213px`) and `Files on clipboard` (`327px`) consume `568px` of a `640px` bar, collapsing `footer-count` to `0px` and pushing `VISUAL`, `g-`, and `10X` past the right edge of the window.

## Root Cause

- `crates/strata-components/src/footer/bar.rs:179-273` (`Bar::build`) lays out `button`, `hit`, `el().grow(1.0).min_w(0.0)`, and `right` (`clipboard`, `mark`, `range`, `flash`, `count`, `jobs`, `chord`, `tenxer`) in a single horizontal `row().w_full().gap(look.space.lg)`.
- Only `footer-count` (`lines 244-246`) and `footer-hit` (`marks.rs:102-103`) set `.shrink().min_w(0.0)` with truncation.
- `button` (`F1 Shortcuts`, `bar.rs:286-315`) and `marks::clipboard` (`marks.rs:66-72` via `pill`) never shrink or ellipsize, so their combined intrinsic widths exceed narrow viewports at larger font sizes and overflow `group#footer` rightward.

## Proposed Fix

- In `crates/strata-components/src/footer/bar.rs` and `marks.rs`:
  - Allow lower-priority badges (`footer-clipboard` and `footer-shortcuts`) to shrink and truncate (`.shrink().min_w(0.0)` + `.truncate()` on their text labels, or switch `footer-shortcuts` to compact `"F1"` / icon-only and `footer-clipboard` to compact icon/truncated pill when space is tight).
  - Keep high-priority modal indicators (`footer-tenxer`, `footer-chord-pill`, `footer-range`) non-shrinking so they remain anchored and readable inside `group#footer`.
  - Use tighter responsive horizontal gaps/padding when the footer is constrained.
- Add a component layout test at `640×480` with `text_size = 24` and `text_size = 33` (with `shortcuts`, `clipboard`, `range`, `count`, `chord`, and `tenxer` all active) asserting that every footer child's right edge stays `<= 640.0`.

## Resolution

- Made lower-priority footer items shrink and truncate cleanly when constrained: `footer-shortcuts` (`bar.rs`), `footer-clipboard` (`marks.rs`), `footer-flash` (`filter_bar/flash.rs`), and the filename portion of `footer-hit` (`marks.rs`), while preserving full accessible labels, clickability, and unshrunk widths for high-priority modal indicators (`footer-range`, `footer-jobs`, `footer-chord-pill`, `footer-tenxer`).
- Replaced the container-level `gap` in `Footer::build` with inter-item leading margins so the collapsible spacer adds no double gap when constrained while keeping the default `1200×760` layout unchanged.
- Added offscreen layout and interaction tests in `crates/strata-components/src/footer/tests.rs` and `crates/strata-app/src/tenxer/tests.rs` covering `640×480` at `text_size = 24`, `33`, and `48` as well as `1200×760` at `text_size = 13`.
