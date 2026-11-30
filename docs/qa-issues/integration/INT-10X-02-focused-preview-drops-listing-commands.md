---
id: INT-10X-02
title: "Listing commands from a focused preview are dropped instead of handing keys back to the file list"
status: fixed
severity: P1
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/10xer-mode/preview-keys]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-02: Listing commands from a focused preview are dropped instead of handing keys back to the file list

## Summary

When a preview drawer owns keyboard focus in 10xer mode, pressing file-listing commands (`d`, `D`, `y`, `x`, `Y`, `X`, `p`, `P`, `M`, `C`, `r`, `R`, `a`, `z`, `Z`, `f`, `s`, `?`, `n`, `N`, `o`, `Enter`, `Backspace`, `H`, `L`, `c`, `,`, `;`, `O`, `.`, `g` on non-scrollable viewers, and `/` on non-searchable previews) is silently dropped instead of returning focus to the listing and immediately executing the command while keeping the preview open.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-int-10x`, Columns view, `tenxer_mode = true`): pressing `l` on `alpha.txt` focused `document role="text" name="Source code"`; pressing `d` produced `dialog: None, field: None` with focus stuck in the preview. Pressing `l` on `pic.png` focused `image role="image" name="pic.png"`; pressing `/` produced `field: None` instead of returning focus to the listing and opening the find prompt.
  - Verified in `crates/strata-app/src/tenxer/preview_keys.rs:37-61`, `crates/strata-app/src/tenxer/keys.rs:213-239`, and `crates/strata-components/src/preview_drawer/mod.rs:603`.

## Reproduction Steps

1. Start `strata --qa` in 10xer mode (`--pref tenxer_mode=true --pref view_mode=columns`) in a directory containing `alpha.txt` and `pic.png`.
2. Move cursor to `alpha.txt` and press `{"key":"l"}` so the preview drawer opens and focuses `document#preview-code`.
3. Send `{"key":"d"}` (or `y`, `r`, `f`, `s`, `,`, `;`, `O`). Observe that nothing happens and focus remains in the preview.
4. Return to the listing (`{"key":"h"}`), move to `pic.png`, press `{"key":"l"}` to focus the image preview, and send `{"key":"slash"}`. Observe that no listing find prompt opens.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/window/keyboard/preview.rs:116-137, 316-386`), listing commands (`passes_through_preview` / `reaches_listing`) return keyboard focus to the listing and execute immediately while keeping the preview drawer open, including `/` on non-searchable previews (images, archives, media, loading).
- **Actual**: Every listing verb, prompt, chord, filter, search, sort, and non-searchable `/` key is dropped whenever `at.within("preview")` is true.

## Root Cause

- `crates/strata-app/src/tenxer/preview_keys.rs:37-61` (`in_preview`) only handles `SCROLL_PREVIEW_DOWN`/`SCROLL_PREVIEW_UP` (`J`/`K`), `GO` (`g` when `preview::has_top(app)`), and `LEFT.or_alternates()` / `document_motion` (when `preview::in_document_body(app, at)`). All other keys return `None`.
- `crates/strata-app/src/tenxer/keys.rs:213-239` (`listing_or_unbound` / `routes_typing_to_listing`) explicitly checks `!at.within("preview")` at line `238`, so `in_view` remains `false` and `listing_keys` is never invoked.
- On non-searchable previews, `crates/strata-components/src/preview_drawer/mod.rs:603` checks `if searchable && find_keys(ev)` and returns `false`, so `/` is never handed back to the listing to open `find ›`.
- Reference `main`: `src/ui/window/keyboard/preview.rs:116-137, 316-386`.

## Proposed Fix

- Port `main`'s `passes_through_preview` and `reaches_listing` handoff logic into `crates/strata-app/src/tenxer/preview_keys.rs` (including routing `/` to the listing whenever `!preview::is_searchable(app)`, and `g` whenever `!preview::has_top(app)`).
- When a listing command is matched while focused in a non-text-input preview surface, call `preview::return_to_files(app)` (leaving the preview drawer open), focus `shell::view_focus(app)`, and dispatch into `listing_keys(app, press, tx)`.
- Preserve preview text-entry isolation: never hand off keys while Preview Find, archive password prompt, or PDF page-number input has focus, and preserve `Enter` on focused preview controls/buttons.
- Add offscreen tests covering `d`, `y`, `r`, `f`, `s`, `,`, `;`, `O`, `.`, and `/` from focused code/document, image, archive, and media previews.

## Resolution

Ported `main`'s `passes_through_preview` and `reaches_listing` handoff logic into `crates/strata-app/src/tenxer/preview_keys.rs`:

- Listing commands (verbs, prompts, chords, sort/actions, hidden toggle, navigation, and `Enter` on preview bodies) now return keyboard focus immediately to the listing view via `preview::return_to_files_now` while keeping the preview drawer open, and execute via `listing_keys` / `commands::run` (respecting active keymap overrides and chooser refusals).
- `/` hands off to listing `find ›` whenever `!preview::is_searchable(app)` while keeping Preview Find on searchable previews; `g` hands off to listing `Go` whenever `!preview::has_top(app)` or focus is on a preview control while keeping `PreviewTop` on scrollable document/archive bodies.
- Preserved preview text-input isolation (Preview Find, archive password prompt, and PDF page-number input, including guarding `/` from opening Preview Find while a viewer text input is focused) and preserved `Enter` on focused preview controls/buttons.
- Updated `open_with::open_targets_in_view` so `O` handed off from a focused preview guards against leaving the listing view rather than the pre-handoff preview focus.
- Added offscreen behavioral tests in `crates/strata-app/src/tenxer/preview_keys/tests.rs`.
