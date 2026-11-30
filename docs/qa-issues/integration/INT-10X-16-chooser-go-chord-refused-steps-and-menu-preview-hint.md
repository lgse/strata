---
id: INT-10X-16
title: "Chooser g chord panel lists refused steps (g t, g n, g +/g -) and chooser context menu shows i on Quick preview"
status: fixed
severity: P2
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/10xer-mode/file-chooser, integration/10xer-mode]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-16: Chooser `g` chord panel lists refused steps (`g t`, `g n`, `g +`/`g -`) and chooser context menu shows `i` on Quick preview

## Summary

In portal file chooser windows under 10xer mode, two UI surfaces still advertise shortcuts that the chooser explicitly refuses: (1) pressing `g` renders `t: Trash`, `n: Network`, and `+ / −: Pin / unpin folder` in the chord panel even though the chooser blocks those steps; and (2) right-clicking a file in the chooser attaches the `i` (`PREVIEW`) shortcut hint to **Quick preview** even though the chooser refuses `i`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/tenxer.rs:71-126, 247-250`: `ChordKind::options(self)` takes no `chooser: bool` parameter, so `go_options` unconditionally emits `GO_TRASH`, `GO_NETWORK`, and `GO_PIN`/`GO_UNPIN` in both browser and chooser windows.
  - `crates/strata-app/src/menus.rs:104-106, 620-621`: `chooser_entry_menu` pushes `PREVIEW.item(typing)` where `PREVIEW` sets `.hint(key::PREVIEW.shown())` with no `.no_tenxer_hint()` override for chooser menus, even while `chooser/keys.rs` refuses `PREVIEW` (`i`) in 10xer mode.

## Reproduction Steps

1. Open a portal file chooser window with `tenxer_mode = true`.
2. Press `g` to arm the `g-` chord and inspect `list#footer-chord-panel`. Observe `t: Trash`, `n: Network`, and `+ / −: Pin / unpin folder` are listed even though pressing `t`, `n`, `+`, or `-` is refused by the chooser.
3. Right-click a previewable file inside the chooser and inspect the **Quick preview** context menu row. Observe it displays the `i` shortcut hint even though pressing `i` is refused in the chooser.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/tenxer_mode.rs:149-158`, `src/ui/shortcut_reference.rs:1564`), chooser `g` chord panels filter out `CHOOSER_REFUSES` (`Trash`, `Network`, `Pin / unpin folder`), and the chooser's **Quick preview** context menu row hides its shortcut hint in 10xer mode.
- **Actual**: Chooser `g` chord panels display `Trash`, `Network`, and `Pin / unpin folder`, and chooser context menus show `i` next to **Quick preview**.

## Root Cause

- `crates/strata-app/src/tenxer.rs:71-126, 247-250`: `ChordKind::options(self)` / `go_options` and `arm_default_chord` do not inspect `app.chooser.is_active()` / `app.browser.is_chooser_mode()`.
- `crates/strata-app/src/menus.rs:104-106, 620-621`: `chooser_entry_menu` reuses the browser's `PREVIEW` row definition (`hint(key::PREVIEW.shown())`) without suppressing the 10xer hint.
- Reference `main`: `src/ui/tenxer_mode.rs:149-158`, `src/ui/shortcut_reference.rs:1564`.

## Proposed Fix

- Pass `chooser: bool` (`app.browser.is_chooser_mode()`) into `ChordKind::options(self, chooser)` and omit `GO_TRASH`, `GO_NETWORK`, and `GO_PIN`/`GO_UNPIN` in `go_options` when `chooser` is true.
- In `crates/strata-app/src/menus.rs:104-106`, use `PREVIEW.no_tenxer_hint()` (or a dedicated `CHOOSER_PREVIEW` `Row` constant with `.no_tenxer_hint()`) inside `chooser_entry_menu`.
- Add chooser offscreen tests asserting that `g` chord options omit Trash/Network/Pin/unpin and that the chooser's Quick preview menu item has no shortcut hint when `tenxer_mode = true`.

## Resolution

- Updated `ChordKind::options(self, chooser)` and `go_options(first, chooser)` in `crates/strata-app/src/tenxer.rs` (called from `arm_default_chord` with `app.browser.is_chooser_mode()`) to omit `GO_TRASH`, `GO_NETWORK`, and `GO_PIN`/`GO_UNPIN` in chooser windows for both `ChordKind::Go` and `ChordKind::PreviewTop`.
- Added `CHOOSER_PREVIEW` (`PREVIEW.no_tenxer_hint()`) in `crates/strata-app/src/menus.rs` and used it in `chooser_entry`, hiding the 10xer `i` hint in chooser menus while preserving the default-mode `Space` hint and browser 10xer `i` hint.
- Added offscreen regression tests in `crates/strata-app/src/chooser/tests/tenxer_hints.rs`, `crates/strata-app/src/tenxer/tests.rs`, and `crates/strata-app/src/menus/tests.rs`.
