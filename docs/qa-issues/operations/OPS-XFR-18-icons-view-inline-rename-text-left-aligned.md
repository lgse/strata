---
id: OPS-XFR-18
title: "Inline rename editor text in Icons view is left-aligned instead of centered"
status: fixed
severity: P3
area: operations
source_pass: pass1
category: "Parity Gap"
feature_nodes: [operations/rename]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-XFR-18: Inline rename editor text in Icons view is left-aligned instead of centered

## Summary

In Icons view, file captions under each tile are centered, but opening inline rename (`F2`) renders the text inside the rename input left-aligned instead of centered. `strata-components` already supports `.align(Align::Center)` on `RenameEditor`, but `strata-app` never passes it for Icons view.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Reproduced live in `ver-ops-xfr` on Rune `81d3d067`: switched to Icons view (`Ctrl+2`), selected `notes.txt`, pressed `F2`, and captured screenshot `ver-ops-xfr-18-icons-rename-real.png` showing `notes.txt` flush-left inside the active rename box while every sibling tile caption (`a_file.txt`, `l_file.txt`, etc.) is centered under its icon.
  - Verified in `crates/strata-components/src/rename/editor.rs:63, 82-86`, `crates/strata-app/src/rename.rs:174-187`, and `crates/strata-app/src/single/mod.rs:273-276, 317-320`.

## Reproduction Steps

1. Start Strata in any directory containing `notes.txt`.
2. Switch to Icons view, select `notes.txt`, and press `F2`:
   ```json
   {"key":"ctrl+2"}
   {"wait":{"view_mode":"Icons"},"message":"icons mode"}
   {"select":{"entry":"notes.txt"}}
   {"key":"F2"}
   {"wait":{"field":{"focused":true}},"message":"icons rename"}
   ```
3. Capture a screenshot and inspect the text alignment inside the rename field compared to adjacent tile captions.

## Expected vs Actual

- **Expected**: Per `operations/rename` (`lgse/strata#1155`), inline rename text is centered in Icons view (matching each icon tile's centered caption) and left-aligned in List and Columns views.
- **Actual**: Inline rename text is left-aligned in Icons view, visually shifting the filename to the left edge of the caption box when entering rename.

## Root Cause

- `crates/strata-components/src/rename/editor.rs:63, 82-86` provides `RenameEditor::align(mut self, align: Align)` defaulting to `Align::Start`.
- `crates/strata-app/src/rename.rs:174-187` (`rename::editor`) never calls `.align(...)`.
- `crates/strata-app/src/single/mod.rs:273-276, 317-320` shares `rename::editor(app).slot()` between `List` and `Icons` without passing `Align::Center` for Icons.

## Proposed Fix

- Add `const RENAME_ALIGN: Align` (or a method) to `SinglePane` in `crates/strata-app/src/single/mod.rs` (`Align::Center` for Icons, `Align::Start` for List) and call `rename::editor(app).align(V::RENAME_ALIGN).slot()` at `single/mod.rs:275` and `single/mod.rs:319` (keeping `Align::Start` in Columns).
- Add a unit test in `crates/strata-app/src/single/tests.rs` verifying Icons view configures `Align::Center` on the rename editor while List keeps `Align::Start`.

## Resolution

Added `SinglePane::rename_align(&App, f32) -> Align` (`List` returns `Align::Start`; `Icons` computes the tile's rename field content width via shared `TileMetrics::card_inner_width` and `rename::field_content_width` helpers and returns `Align::Center` while the text and caret fit, falling back to `Align::Start` when overflowing because Rune `81d3d067`'s `text_x` does not clamp `Align::Center` to `x0` under `single_line_scroll`). Wired `rename::editor(app).align(align)` in both `single::collection` and `single::results` (keeping `Align::Start` in Columns view), and added headless behavioral regression tests in `crates/strata-app/src/rename/tests.rs` covering short and overflowing filenames across normal and filtered Icons, List, and Columns views.
