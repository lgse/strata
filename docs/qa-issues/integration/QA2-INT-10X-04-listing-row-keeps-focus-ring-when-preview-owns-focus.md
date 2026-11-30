---
id: QA2-INT-10X-04
title: "Listing row retains bright keyboard focus ring simultaneously while a 10xer preview drawer owns keyboard focus"
status: fixed
severity: P2
area: integration
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [integration/10xer-mode/preview-keys]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-INT-10X-04: Listing row retains bright keyboard focus ring simultaneously while a 10xer preview drawer owns keyboard focus

## Summary

When a 10xer preview drawer owns keyboard focus (e.g. after pressing `l` on a text file or archive), the unfocused listing row keeps drawing its full-brightness cyan keyboard focus ring (`kit.c.border_focus`) as though the listing still owned keyboard focus. On interactive previews such as archives, this renders two competing full-brightness cyan focus rings on screen simultaneously (one on `sample.zip` in the listing and another on `inner/` + the archive border inside the preview).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-int-10x`, Rune `81d3d067`, Columns view, `tenxer_mode = true`):
    - On `alpha.txt` after `{"key":"l"}`: AccessKit focus is `document role="text" name="Source code"` and the preview header displays its top cyan ownership bar, yet screenshot `04-preview-owned-alpha.png` shows `alpha.txt` in the unfocused listing still drawing its full-brightness cyan focus outline.
    - On `sample.zip` after `{"key":"l"}`: AccessKit focus is `list-box-option role="list item" name="inner/"`, yet screenshot `04-preview-owned-zip.png` shows both `sample.zip` in the listing AND `inner/` + the archive pane in the preview drawing bright cyan focus outlines simultaneously.
  - Source verified at `crates/strata-components/src/collection/element/mod.rs:578` and `crates/strata-components/src/collection/element/row.rs:584-585`.

## Reproduction Steps

1. Start `strata --qa` with `--pref tenxer_mode=true --pref view_mode=columns` in a folder containing `alpha.txt` and `sample.zip`.
2. Move cursor to `alpha.txt` (with no selection fill) and press `{"key":"l"}` to open the preview and hand keyboard ownership to it.
3. Capture a screenshot (`04-preview-owned-alpha.png`) and observe `alpha.txt` in the unfocused listing column still renders a bright cyan keyboard focus ring.
4. Return (`{"key":"h"}`), move to `sample.zip`, press `{"key":"l"}`, capture a screenshot (`04-preview-owned-zip.png`), and observe competing bright cyan focus rings on both `sample.zip` and `inner/`.

## Expected vs Actual

- **Expected**: When keyboard focus leaves the file listing (e.g. to the preview drawer, sidebar, header, or a modal/prompt), the listing cursor row does not draw an active keyboard focus ring (it should hide the active focus ring or switch to a muted unfocused-cursor indicator so keyboard focus ownership is visually unambiguous).
- **Actual**: The listing cursor row keeps painting its active `kit.c.border_focus` outline even while the preview drawer owns keyboard focus.

## Root Cause

- `crates/strata-components/src/collection/element/mod.rs:578` computes `cursor_shown: st.keyboard && st.active`, and `crates/strata-components/src/collection/element/row.rs:584-585` paints `.outline(OUTLINE, -OUTLINE, kit.c.border_focus)` whenever `state.cursor_shown` is true (similarly `icons_grid/tile.rs:62, 188`).
- `st.active` (`collection/element/state.rs:248-250`) only tracks which column in a Columns strip is the active column (and is always `true` in single-pane List/Icons).
- `Collection` has no `on_blur` / Rune focus-ownership check (`cx.is_focused()` / `Situation::in_view()`) to suppress `cursor_shown` (or downgrade it to an unfocused cursor style) when keyboard focus moves to another pane such as the preview drawer.

## Proposed Fix

- Gate the active keyboard focus ring in `crates/strata-components/src/collection/element/mod.rs:578` (or pass a `has_focus: bool` flag from `Cx::is_focused` / `on_focus`+`on_blur` on the collection element) so `cursor_shown` renders the bright `kit.c.border_focus` outline **only** when the collection itself actually owns keyboard focus (or optionally render a subtle muted border/fill when unfocused so the previewed item remains identifiable without competing with the focused preview).
- Ensure returning from preview (`h`, `Shift+Tab`, `Escape`) immediately restores focus to the collection and re-enables the bright focus ring on the cursor row.
- Add an offscreen visual/state test verifying that entering a preview (`l`) clears the listing's active focus-ring state and returning (`h`) restores it.

## Resolution

- Added focus tracking (`focused` / `set_focused`) to `CollectionState` and gated `CollectionState::cursor_shown()` on `self.keyboard && self.active && self.focused`, wired via `El::on_focus_change` on self-focusable `Collection` roots (List, Icons, Archive preview, IconPicker) and on the `Columns` strip root (propagating to all column collections including newly pushed columns).
- Synchronized collection focus in `strata-app`'s `shell::poll` (after part polls including `Preview::poll` and `Filter::poll`) and `preview::viewer::Viewer::poll` so same-key state swaps (such as filter results <-> directory listing or replaced archive previews) and expired preview focus handoffs never leave stale focus rings painted or suppressed.
- Added component and full-app offscreen behavioral regression tests verifying painted focus-ring visibility across Columns, List, Icons, text preview, archive preview, and sidebar/header focus transitions.
