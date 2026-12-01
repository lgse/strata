---
id: BRW-NAV-24
title: "Minor tab interaction divergences: `Ctrl+Shift+Enter` opens a tab in 10xer mode and modal image drop on tabs is rejected"
status: fixed
severity: P3
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/tabs]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-24: Minor tab interaction divergences: `Ctrl+Shift+Enter` opens a tab in 10xer mode and modal image drop on tabs is rejected

## Summary

Two minor tab interaction behaviors diverge from `main`: (1) in 10xer mode, pressing `Ctrl+Shift+Enter` on a focused folder opens a new tab instead of doing nothing (`lgse/strata#1543`); and (2) dropping an image onto a tab while a modal dialog is open is rejected instead of saving without selecting the tab (`lgse/strata#1547`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-nav` run on Rune `81d3d067` with `--pref tenxer_mode=true`: focusing `archive` and pressing `Ctrl+Shift+Return` opened a second tab (`tab#t-tabs-2 role="page tab" name="archive" [selected] (236,0 119x36)`).
  - Source check:
    1. `crates/strata-app/src/tab_strip/open.rs:72-78` registers `OPEN_IN_NEW_TAB.ignoring(Modifiers::SHIFT_MASK)` unconditionally across both keymaps.
    2. `crates/strata-app/src/dnd/policy.rs:110-116, 255-268` calls `refuses_file_drop` (which checks `shell::modal_open(app)`) before `content::read(dropped)`, rejecting image drops onto tabs while a modal is open.

## Reproduction Steps

1. `Ctrl+Shift+Enter` in 10xer mode:
   ```bash
   "$QA" ver-brw-nav restart --pref tenxer_mode=true
   "$QA" ver-brw-nav send '{"click":{"entry":"archive"}}' '{"key":"Left"}' '{"key":"ctrl+shift+Return"}' '{"wait_ms":200}'
   "$QA" ver-brw-nav send '{"query":"tree"}' | jq -r .result | grep "tab-list"
   ```
2. Modal image drop on a tab: open any modal dialog (e.g., Settings or Properties) and drop an external image payload onto a tab in the tab strip.

## Expected vs Actual

- **Expected**:
  1. In 10xer mode, `Ctrl+Shift+Enter` does not open a new tab (`main`'s `tenxer_open_focused_in_new` does not ignore Shift, `lgse/strata#1543`).
  2. Dropping an image onto a tab while a modal is open saves the image without switching to that tab (`lgse/strata#1547`) — unless blocking modal drops is explicitly confirmed as an intentional safety tightening.
- **Actual**:
  1. `Ctrl+Shift+Enter` opens a new tab in 10xer mode too.
  2. Modal image drops onto tabs are rejected by `refuses_file_drop` before `content::read(dropped)`.

## Root Cause

- `strata-next`:
  - `crates/strata-app/src/tab_strip/open.rs:72-78` applies `.ignoring(Modifiers::SHIFT_MASK)` unconditionally instead of only in `Map::Default`.
  - `crates/strata-app/src/dnd/policy.rs:260` checks `refuses_file_drop(app, &destination)` (which checks `shell::modal_open(app)` via `drops_blocked` at line `111`) before checking `content::read(dropped)` at line `263`.
- `main` reference: `src/ui/window/keyboard/items.rs:69-77` and `src/ui/window/composition/tabs/`.

## Proposed Fix

1. In `crates/strata-app/src/tab_strip/open.rs:72-78`, split the `Keys::at` list so `OPEN_IN_NEW_TAB.in_map(Map::Default).ignoring(Modifiers::SHIFT_MASK)` applies in Default mode while 10xer mode matches exact `OPEN_IN_NEW_TAB.in_map(Map::Tenxer)`.
2. For `dnd/policy.rs:255-268`, confirm with maintainers whether blocking image drops while a modal is open is an intentional safety improvement; if parity with `main` is desired, allow `content::read(dropped)` when `modal_open` is true while skipping `before` (tab selection).
3. Add a unit test in `crates/strata-app/src/tab_strip/` asserting `Ctrl+Shift+Enter` is a no-op on a focused folder when `tenxer_mode = true`.

## Resolution

1. **`Ctrl+Shift+Enter` in 10xer mode (`crates/strata-app/src/tab_strip/open.rs`)**: Split `OPEN_IN_TAB`'s `Keys::at(Stage::ItemNavigation, ...)` registration into separate Default and 10xer entries guarded by `tenxer_mode`: Default mode keeps `OPEN_IN_NEW_TAB.in_map(Map::Default).ignoring(Modifiers::SHIFT_MASK)` (Ctrl wins over Shift), while 10xer mode matches exact `OPEN_IN_NEW_TAB.in_map(Map::Tenxer)` so `Ctrl+Shift+Enter` is a no-op and `Ctrl+Enter` still opens the focused folder in a new tab (`lgse/strata#1543`).
2. **Modal image drop on tabs (`crates/strata-app/src/dnd/policy.rs`, `crates/strata-app/src/dnd/content.rs`, `crates/strata-app/src/tab_strip/drops.rs`)**: Added `tab_drop_action` and `FileDrop::allow_modal_image()` so external image drops onto local folder tabs are accepted and saved via `content::commit_without_reveal` when `shell::modal_open(app)` is true, skipping the `before` tab-selection callback and `open_folder_after_drop` navigation so the active tab is untouched (`lgse/strata#1547`). Regular file-list drops (including file lists paired with image MIME types), plain text/web-link drops without image MIME types, in-app local drags, non-tab targets, and non-local/Trash destinations remain blocked while a modal is open.
   - **UI layer note**: Unlike GTK4 `main` (where per-tab modals lived below the tab strip inside `content.overlay`), Rune's `dialog::Shell` mounts all open modals in `rune_kit::root(window, layer)` with a full-window backdrop above the tab strip, so live pointer/DnD hit-testing (`strata_platform::dnd::top_target`) remains intentionally shielded while a modal is visibly open; the aligned tab drop policy preserves `main` parity whenever a drop reaches the tab drop handler (including async image drops already in flight when a modal opens).
3. Added behavioral unit tests in `crates/strata-app/src/tab_strip/tests.rs`, `crates/strata-app/src/tab_strip/tests/drops.rs`, and `crates/strata-app/src/dnd/tests.rs`.
