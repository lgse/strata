---
id: INT-DSK-07
title: "Default-map `OPEN_WITH` keybinding swallows refusals silently"
status: fixed
severity: P2
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/open-with]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# INT-DSK-07: Default-map `OPEN_WITH` keybinding swallows refusals silently

## Summary

When a user binds a keyboard shortcut to `OPEN_WITH` in the default keymap (`Map::Default`), pressing that shortcut on an unopenable target (empty selection, broken symbolic link, `admin://` location, or incompatible multi-selection) silently does nothing instead of showing the refusal reason in the footer flash. In contrast, 10xer mode's `O` shortcut properly flashes the refusal message.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/open_with.rs:135-142` and `crates/strata-app/src/open_with/menu.rs:287-303`. `On::Focus` in `menu::command` calls `open_targets(app, tx, None)` (line `298`), passing `report = None`, whereas 10xer mode (`crates/strata-app/src/tenxer/verbs.rs:117-121`) supplies `Some(report)` to display refusals via `crate::tenxer::show_flash`.

## Reproduction Steps

1. Open Settings → **Keyboard** (in Default keymap mode) and bind a shortcut (e.g. `Ctrl+Shift+O`) to **Open With**.
2. Focus a broken symbolic link, an empty folder, or an `admin://` entry in the file list.
3. Press the bound **Open With** shortcut.
4. Observe that no dialog opens and no footer flash message explains why the request was refused.

## Expected vs Actual

- **Expected**: On `main` (`src/ui/window/keyboard/direct.rs:76-77`, `src/ui/window/keyboard/files.rs:107-108`), pressing a key bound to `open_with` in the default keymap calls the same `open_with_targets()` handler as 10xer `O`, surfacing refusals (`"Nothing to open"`, `ADMINISTRATOR_OPEN_REFUSAL`, `"Broken symbolic links cannot be opened..."`, `"No compatible applications were found"`) in the footer flash.
- **Actual**: `open_with/menu.rs:297-300` executes `On::Focus => open_targets(app, tx, None)`, discarding every refusal silently.

## Root Cause

- `crates/strata-app/src/open_with/menu.rs:297-300`:
  ```rust
  On::Focus => {
      open_targets(app, tx, None);
      Outcome::Ran
  }
  ```
- Because `open_targets` only reports refusals when `report: Option<RefusalReport>` is `Some(...)`, passing `None` suppresses all user-facing feedback for keyboard-invoked `OPEN_WITH` in `Map::Default`.
- `main` reference: `src/ui/window/keyboard/direct.rs:76-77`, `src/ui/window/keyboard/files.rs:107-108`.

## Proposed Fix

- In `crates/strata-app/src/open_with/menu.rs:297-300`, pass a `RefusalReport` callback that flashes the translated refusal via `crate::tenxer::show_flash(app, tr(reason), tx)` (matching `crates/strata-app/src/tenxer/verbs.rs:117-121`).
- Add a unit test in `crates/strata-app/src/open_with/tests.rs` binding `OPEN_WITH` in `Map::Default`, pressing it over a broken symlink and an `admin://` entry, and asserting the expected refusal flash text is displayed.

## Resolution

Wired a `RefusalReport` callback (`flash_refusal()`) into `On::Focus` in `crates/strata-app/src/open_with/menu.rs` so keyboard-invoked `OPEN_WITH` in `Map::Default` surfaces translated refusal messages via `crate::tenxer::show_flash`, matching 10xer mode and `main`. Added an offscreen regression test in `crates/strata-app/src/open_with/tests.rs` verifying that empty selection (`"Nothing to open"`), broken symbolic links, and `admin://` entries render the expected `footer-flash` status text in Default mode (and clear after `FLASH_FOR`), while a valid file opens the chooser normally without flashing a refusal.
