---
id: QA2-OPS-DND-04
title: "Progress Dock cards overflow long item names across and outside the card right border"
status: fixed
severity: P2
area: operations
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [operations/progress/dock]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-OPS-DND-04: Progress Dock cards overflow long item names across and outside the card right border

## Summary

When a docked operation processes an item with a long unbroken name (such as a 75-character folder or archive name), the item-name text inside the Progress Dock card fails to wrap or truncate within the card's inner width, visibly painting across the right padding and right vertical card border and hard-clipping outside the card in both running and completed/pinned states.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-ops-dnd`, Rune `81d3d067`, screenshots `ver-dock-running.png` and `ver-dock-complete.png`): compressing `very_long_folder_name_for_progress_dock_overflow_truncation_test_0123456789` shows `very_long_folder_name_for_progress_dock_ov` visibly crossing directly over the vertical right border of `group#dock-card-1 (892,580 280x116)` and extending outside the card before clipping with no ellipsis — even at `1200×760` default font size.
  - Source verified at `crates/strata-components/src/progress_dock/view.rs:185-193,207-240`.

## Reproduction Steps

1. Create a ~24 MB folder with a long unbroken name:
   ```bash
   LONG="very_long_folder_name_for_progress_dock_overflow_truncation_test_0123456789"
   mkdir -p "$FIXTURE/$LONG"
   dd if=/dev/urandom of="$FIXTURE/$LONG/blob.bin" bs=1M count=24
   ```
2. Right-click the folder, choose **Compress…**, and press `Return`:
   ```json
   {"click":{"entry":"very_long_folder_name_for_progress_dock_overflow_truncation_test_0123456789"},"button":3}
   {"wait":{"present":{"menu_item":"Compress…"}}}
   {"click":{"menu_item":"Compress…"}}
   {"wait":{"dialog":true}}
   {"key":"Return"}
   {"wait":{"present":{"role":"grouping","name":"Operations"}},"timeout_ms":10000}
   ```
3. Capture screenshots while running and after completion (`Compression complete`), at both `1200×760` and `360×360`.
4. Observe the folder name painting past the card's right padding and directly over/outside the right card border with no ellipsis.

## Expected vs Actual

- **Expected**: Long item names (and destination labels) inside Progress Dock cards truncate cleanly with an ellipsis (`.truncate_middle()` or `.truncate()`) strictly inside the card's inner width, and never paint across or outside the card border.
- **Actual**: `shown.info` uses word-only `.wrap()` with no truncation or break-anywhere wrapping, and `card` has no `.clip()`, so unbroken long filenames bleed right across the card's border.

## Root Cause

- `crates/strata-components/src/progress_dock/view.rs:185-193`:
  ```rust
  let mut details = row().w_full().gap(space.md).items_start().child(
      text(shown.info.clone())
          .key(format!("{key}-info"))
          .font(small)
          .color(c.text_base)
          .wrap()
          .grow(1.0)
          .min_w(0.0),
  );
  ```
  `.wrap()` only wraps at word boundaries, so a single unbroken filename exceeds the 248 px content column with no truncation or character wrap.
- `crates/strata-components/src/progress_dock/view.rs:207-240`: `card` omits `.clip()`, and the destination line (`view.rs:230-239`) similarly uses word-only `.wrap()` without `.truncate_middle()` / `.clip()`.

## Proposed Fix

1. In `crates/strata-components/src/progress_dock/view.rs:186-193`, replace `.wrap()` on `shown.info` with `.truncate_middle()` (or `.truncate()` / `.wrap_anywhere()` if multi-line is intended, with `.clip()` on its container) so long item names ellipsize cleanly before `shown.count` and never cross the card padding or border.
2. Apply the same `.truncate_middle()` (or `.truncate()`) guard to the `op.spec.destination` line (`view.rs:230-239`) and add `.clip()` on the card container as a safety net.
3. Add a `strata-components` headless layout/render test for a 100-character unspaced `OpSpec::info` and destination string verifying the rendered text stays strictly within `CARD_MIN_WIDTH..CARD_MAX_WIDTH` minus padding.

## Resolution

- Middle-truncated Progress Dock card item names (`shown.info` on file-operation cards) and destination labels (`op.spec.destination`) with `.truncate_middle()`, kept multi-line `.wrap_anywhere()` for prose and safety-warning cards (action notice cards, `EndKind::Notice` cards from `close_as_notice`, cancelling-transfer `still_writing` warnings, and non-cancellable drive-formatting warnings) as well as card titles and dock notices, bounded status notices to `CARD_MAX_WIDTH`, and clipped card/notice containers with `.clip_soft(0.0)` while preserving outer glow/shadows.
- Audited `ProgressDialog` and `Jobs` rows: truncated `ProgressDialog` rate/meta live text within `RATE_WIDTH`, bounded `Jobs` row metadata with `.w_full().min_w(0.0).truncate()`, switched job detail output and created-path labels to `.wrap_anywhere()`, and clipped job rows with `.clip_soft(0.0)`.
- Added headless Rune render regression tests in `crates/strata-components/src/progress_dock/tests.rs` covering 100-character unspaced names across running and completed/pinned dock cards, notices, `ProgressDialog` (including overflowing live meta), expanded `Jobs` rows, and wrapped safety/prose notice cards.
