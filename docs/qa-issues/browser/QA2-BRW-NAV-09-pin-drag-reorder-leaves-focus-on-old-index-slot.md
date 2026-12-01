---
id: QA2-BRW-NAV-09
title: "Drag-reordering a pinned folder leaves keyboard focus on the old positional slot instead of the moved pin"
status: fixed
severity: P3
area: browser
source_pass: pass2
category: "Accessibility Bug"
feature_nodes: [browser/sidebar/pins]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-BRW-NAV-09: Drag-reordering a pinned folder leaves keyboard focus on the old positional slot instead of the moved pin

## Summary

After drag-reordering a pinned folder in the sidebar (for example, dragging `archive` above `documents`), keyboard focus stays on the old positional index key (`sidebar-pin-1`, which now holds `documents`) instead of following the moved pin (`archive`, now `sidebar-pin-0`). Because pinned rows use positional index strings as their `Pin` IDs rather than stable per-pin identifiers, Rune's key-based focus retention pins focus to the wrong item after reorder.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-nav` run on Rune `81d3d067` with pins `[documents (sidebar-pin-0), archive (sidebar-pin-1)]`:
    - Dragged `archive` above `documents`:
      ```text
      focus: button role="button" name="documents"
          button#sidebar-pin-0 role="button" name="archive" description="/tmp/strata-qa-fixture-EvVyC4/archive" (4,168 193x24)
          button#sidebar-pin-1 role="button" name="documents" description="/tmp/strata-qa-fixture-EvVyC4/documents" [focused] (4,194 193x24)
      ```
  - Source check: `crates/strata-app/src/sidebar/places.rs:166-172` (`build_pin`) constructs `Pin::new(index.to_string(), name.as_str())`, producing positional element keys `sidebar-pin-0`, `sidebar-pin-1`, etc. (Contrast built-in places at `places.rs:218-297`, which use stable IDs like `"home"`, `"trash"`, `"desktop"`, so reordering places preserves focus on the dragged place.)

## Reproduction Steps

1. Pin two folders so `PINNED` contains `[documents, archive]`.
2. Drag `archive` above `documents` and query keyboard focus:
   ```bash
   "$QA" ver-brw-nav send '{"drag":{"from":{"sidebar":"archive"},"to":{"sidebar":"documents"},"to_at":["50%","10%"]}}' '{"wait_ms":200}'
   "$QA" ver-brw-nav send '{"query":"tree"}' | jq -r .result | grep -E "focus:|sidebar-pin-"
   ```

## Expected vs Actual

- **Expected**: After drag-reordering `archive` above `documents`, keyboard focus follows the dragged pin (`archive`), matching built-in place reordering.
- **Actual**: Keyboard focus remains on `sidebar-pin-1`, which is now the displaced neighbour `documents`.

## Root Cause

- `strata-next`: `crates/strata-app/src/sidebar/places.rs:166-172` passes `index.to_string()` as the `Pin` ID (`ItemId::Pin(index.to_string())`), which `crates/strata-components/src/sidebar/data.rs:22-30` turns into positional element keys `sidebar-pin-{index}`. When the bookmark list reorders, `sidebar-pin-1` is reassigned to the displaced folder, so Rune keeps focus on the wrong row.

## Proposed Fix

1. Key pinned sidebar rows by a stable identity derived from the pin's canonical location/URI (disambiguated only if duplicate locations exist) instead of its list index `index.to_string()` in `crates/strata-app/src/sidebar/places.rs:166-172` (or explicitly move focus to the destination key in `sidebar/reorder.rs` when the dragged pin completes reorder).
2. Update any tests in `crates/strata-app/src/sidebar/tests.rs` and `places/tests.rs` that assert positional `sidebar-pin-0`/`sidebar-pin-1` keys if stable IDs are adopted, and add a regression test asserting that drag-reordering pin `archive` above `documents` keeps focus on `archive`.

## Resolution

- Keyed pinned sidebar rows in `crates/strata-app/src/sidebar/places.rs` by a stable 64-bit FNV-1a hex ID derived from each pin's `Location` (path bytes or URI bytes, with `#2`/`#3` disambiguation only for duplicate locations) instead of its list index `index.to_string()`.
- Updated existing unit tests that asserted positional `sidebar-pin-0`/`sidebar-pin-1` keys to derive the stable key from the pin's `Location`, and added behavioral tests covering upward and downward drag-reordering, post-reorder arrow/Enter navigation, external reorder focus retention, and duplicate/non-UTF-8/URI pin ID stability.
