---
id: QA2-INT-10X-01
title: "10xer chord panel overflows and hard-clips horizontally past panel border and window edge"
status: fixed
severity: P1
area: integration
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [integration/10xer-mode, integration/10xer-mode/places/letter-bookmarks]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-INT-10X-01: 10xer chord panel overflows and hard-clips horizontally past panel border and window edge

## Summary

The 10xer chord overlay panel (`list#footer-chord-panel`) unconditionally lays out options in two unshrunk side-by-side columns with untruncated labels. When showing realistic deep bookmark paths in `'` at standard `1200×760` default font size—or standard chords like `g` on narrow windows / large text sizes (`640×480` @ `text_size=33`)—the second column overflows far past both the panel border and the right edge of the window, hard-clipping options off-screen.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-int-10x`, Rune `81d3d067`):
    - **`640×480` @ `text_size=33` (`g-` chord panel)**:
      ```text
      list#footer-chord-panel role="list" name="g-" (8,131 624x280)
        list-item#footer-chord-option-0 role="list item" name="g: First item" (14,137 366x30)
        list-item#footer-chord-option-8 role="list item" name="k: Documents" (392,137 399x30)
        list-item#footer-chord-option-13 role="list item" name="+ / −: Pin / unpin folder" (392,307 399x30)
        list-item#footer-chord-option-14 role="list item" name="Space: Type a path" (392,341 399x30)
      ```
      Column 2 extends to `x = 392 + 399 = 791px` on a `640px` window (151 px past the right edge).
    - **`1200×760` (`'-` bookmark panel with 4 bookmarks including a deep directory)**:
      - At default text size (Pass 2 `qa2-int-10x`): `list#footer-chord-panel (8,684 1184x44)` laid out left column `951px` wide, pushing column 2 to `(977,690 344x14)` → right edge `1321px > 1200px`.
      - Re-verified on `81d3d067` (`ver-int-10x`, `text_size=33`): `list#footer-chord-panel (8,615 1184x76)` placed column 1 at `2393px` wide and column 2 at `(2419,621 734x30)` — completely off-screen (`x = 2419` on a `1200px` window).
  - Source verified at `crates/strata-components/src/filter_bar/chord/view.rs:37-80`.

## Reproduction Steps

1. **Standard `1200×760` @ default text size (`'` bookmarks panel)**:
   1. Start `strata --qa` with `--pref tenxer_mode=true` in a fixture containing a deep path (e.g. `very-deep-directory-name-01/very-deep-directory-name-02/very-deep-directory-name-03/very-deep-directory-name-04`) plus 3 other folders.
   2. Save 4 letter bookmarks (`m a`, `m b`, `m c`, `m d`) with `b` on the deep folder.
   3. Send `{"key":"apostrophe"}` and `{"query":"tree"}`. Observe `footer-chord-option-2` and `-3` overflow past `x = 1200`.
2. **Narrow `640×480` @ large text (`g` chord panel)**:
   1. Send `{"resize":{"width":640,"height":480}}`, `{"key":"ctrl+plus","repeat":20}`, `{"key":"g"}`, and `{"query":"tree"}`.
   2. Observe column 2 options extend to `x = 791` past the `624px` panel and `640px` window.

## Expected vs Actual

- **Expected**: The chord panel stays strictly within the viewport width: it bounds its maximum width to the available window width, falls back to a single column when two columns do not fit (or splits available width equally with `min_w(0.0)`), and ellipsizes long labels (especially middle-truncated bookmark paths) so no option overflows or clips off-screen.
- **Actual**: Column 1 takes its full natural width with no truncation, pushing column 2 past the panel border and off the right edge of the window.

## Root Cause

- `crates/strata-components/src/filter_bar/chord/view.rs:40-70` (`panel`):
  - Line `41`: `let rows = n.div_ceil(2).max(1);` unconditionally constructs two side-by-side columns regardless of viewport width or label length.
  - Lines `44, 48-67`: neither the column `col()` nor the option `row()` sets `.shrink().min_w(0.0)` or a max width, and `text(o.label.clone())` (`lines 62-65`) omits `.truncate()` / `.truncate_middle()` (note `o.label` for bookmarks is a full un-abbreviated path from `crates/strata-app/src/tenxer/bookmarks.rs:69`).

## Proposed Fix

- In `crates/strata-components/src/filter_bar/chord/view.rs::panel`:
  - Constrain the panel and columns within the available viewport width (`max_w`), giving each column `.shrink().min_w(0.0)` and each option's `text(...)` `.truncate_middle().shrink().min_w(0.0)` (or `.truncate()` for short action names and `.truncate_middle()` for path options).
  - Fall back to a single-column layout (and vertical scroll if needed) when two columns cannot fit comfortably within the viewport width (e.g. narrow windows or large `text_size`).
- Add layout tests in `strata-components` asserting that every `footer-chord-option-*` rect stays inside `footer-chord-panel` and within window bounds for (a) long bookmark paths at `1200×760` and (b) `g-` options at `640×480` with `text_size = 33`.

## Resolution

- Added viewport-aware responsive layout in `crates/strata-components/src/filter_bar/chord/view.rs` (`panel_in`, with `panel` delegating to it):
  - Caps the panel and each column to the available viewport width (with Rune's 8 px margin), falling back to a single column when two columns cannot fit comfortably at the active text size, and using equal-width grid columns when no viewport hint is provided.
  - Wraps options in `popover::fit_scroll` (`footer-chord-scroll`) with `.min_w(0.0).min_h(0.0)` so tall single-column lists clamp above the footer and scroll vertically inside short windows.
  - Keeps keycap badges unshrunk (`flex-shrink: 0`) and middle-truncates long option labels (`.truncate_middle()`) while preserving full untruncated labels in AccessKit.
- Wired `app.window_size()` from `crates/strata-app/src/tenxer.rs` into `chord::panel_in`.
- Added offscreen Rune containment, single-column fallback, wheel-scrolling, and live-resize tests in `crates/strata-components/src/filter_bar/tests/chord.rs` and `crates/strata-app/src/tenxer/tests.rs`.
