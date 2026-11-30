---
id: INT-10X-13
title: "Over s recursive search hits, Ctrl+U/Ctrl+D/Ctrl+B/Ctrl+F page and Ctrl+R inverts selection instead of being swallowed"
status: fixed
severity: P2
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/10xer-mode/search]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-13: Over `s` recursive search hits, `Ctrl+U`/`Ctrl+D`/`Ctrl+B`/`Ctrl+F` page and `Ctrl+R` inverts selection instead of being swallowed

## Summary

In `main`, while 10xer recursive `s` search hits are displayed, all paging commands (`Ctrl+U`, `Ctrl+D`, `Ctrl+B`, `Ctrl+F`, `PageUp`, `PageDown`) and `Ctrl+R` (`INVERT_SELECTION`) are swallowed without moving the cursor or changing selection. In `strata-next`, `swallowed_on_hits` omits `HALF_PAGE_UP`, `HALF_PAGE_DOWN`, `PAGE_UP`, `PAGE_DOWN`, and `INVERT_SELECTION`, allowing all five commands to run over `s` search hits.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-int-10x`, Columns view, `tenxer_mode = true`): after `s` → `txt` → `Return` (5 hits, focused `alpha.txt`, selected `[]`), sending `{"key":"ctrl+d"}` paged focus down to `notes.txt`, and sending `{"key":"ctrl+r"}` inverted selection to all 5 items (`['alpha.txt', 'beta.txt', 'deep.txt', 'leaf.txt', 'notes.txt']`).
  - Source verified at `crates/strata-app/src/tenxer/keys.rs:413-448`.

## Reproduction Steps

1. Start `strata --qa` in 10xer mode (`--pref tenxer_mode=true --pref view_mode=columns`) in a directory tree with multiple `.txt` files.
2. Press `{"key":"s"}`, type `{"type":"txt"}`, wait 300 ms, and press `{"key":"Return"}`.
3. Send `{"key":"ctrl+d"}` (or `ctrl+u`, `ctrl+b`, `ctrl+f`) and observe `app.focused` moves across search hits instead of remaining unchanged.
4. Send `{"key":"ctrl+r"}` and observe `app.panes[0].selected` inverts to select all hits instead of remaining empty.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/window/keyboard/items/tenxer_cursor.rs:101-106`, `src/ui/browser/listing_filter.rs:790-804`), over `s` search hits `Ctrl+U`, `Ctrl+D`, `Ctrl+B`, `Ctrl+F`, `PageUp`, `PageDown`, and `Ctrl+R` are claimed and swallowed, leaving cursor position and selection unchanged.
- **Actual**: `Ctrl+U`/`Ctrl+D`/`Ctrl+B`/`Ctrl+F` page the search-hit list and `Ctrl+R` inverts selection across all search hits.

## Root Cause

- `crates/strata-app/src/tenxer/keys.rs:413-419` (`swallowed_on_hits`):
  ```rust
  fn swallowed_on_hits(app: &App, press: &KeyPress) -> bool {
      filter::search_active(app)
          && (press.is(FIRST_ITEM)
              || press.is(END_KEY)
              || press.is(PAGE_UP_KEY)
              || press.is(PAGE_DOWN_KEY))
  }
  ```
- Because `HALF_PAGE_UP`, `HALF_PAGE_DOWN`, `PAGE_UP`, `PAGE_DOWN`, and `INVERT_SELECTION` are absent from `swallowed_on_hits`, they proceed to `mapped_collection_command` (`tenxer/keys.rs:421-448`) and execute against the search-hit collection.
- Reference `main`: `src/ui/window/keyboard/items/tenxer_items.rs:200-214`, `src/ui/window/keyboard/items/tenxer_cursor.rs:101-106`, `src/ui/browser/listing_filter.rs:790-804`.

## Proposed Fix

- Expand `swallowed_on_hits` in `crates/strata-app/src/tenxer/keys.rs:413-419` to also check `HALF_PAGE_UP`, `HALF_PAGE_DOWN`, `PAGE_UP`, `PAGE_DOWN`, and `INVERT_SELECTION`.
- Add an offscreen test over `s` search hits pressing `Ctrl+U`, `Ctrl+D`, `Ctrl+B`, `Ctrl+F`, and `Ctrl+R` and asserting that both cursor and selection remain unchanged.

## Resolution

- Expanded `swallowed_on_hits` in `crates/strata-app/src/tenxer/keys.rs` to swallow `PAGE_UP`, `PAGE_DOWN`, `HALF_PAGE_UP`, `HALF_PAGE_DOWN`, and `INVERT_SELECTION` (alongside `FIRST_ITEM`, `END_KEY`, `PAGE_UP_KEY`, and `PAGE_DOWN_KEY`) whenever `filter::search_active(app)` is true, leaving `f` filter hits and normal listings unaffected.
- Added offscreen regression tests in `crates/strata-app/src/tenxer/keys/tests.rs` across Columns, List, and Icons views verifying paging and invert selection are swallowed over `s` search hits while continuing to work over `f` filter hits and normal listings.
