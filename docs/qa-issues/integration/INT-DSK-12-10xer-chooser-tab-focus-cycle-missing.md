---
id: INT-DSK-12
title: "10xer-mode chooser `Tab` / `Shift+Tab` focus cycle (and stem selection on Tab into `Name`) is unimplemented"
status: fixed
severity: P1
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/portal-file-chooser]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# INT-DSK-12: 10xer-mode chooser `Tab` / `Shift+Tab` focus cycle (and stem selection on Tab into `Name`) is unimplemented

## Summary

In 10xer mode inside a file chooser, `Tab` and `Shift+Tab` have no custom chooser focus-cycle handler. Instead, Rune's default DOM Tab traversal runs, stepping onto the **Cancel** and **Accept** buttons and failing to select only the filename stem when `Tab` moves from the header into the `Name` field on SaveFile requests.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/chooser/keys.rs:221-245`: `COMMANDS` registers only `chooser-escape-name`, `chooser-escape`, `choose-folder`, `chooser-save-enter`, and `chooser-edit-name` (`r`). There is no `Tab` or `Shift+Tab` command or key handler anywhere in `crates/strata-app/src/chooser/`.

## Reproduction Steps

1. Enable 10xer mode (`tenxer_mode = true`) and open a portal **SaveFile** chooser request with a file-type filter dropdown and caller choices (or an **Open** chooser with `Open files read-only`).
2. Press `Tab` repeatedly starting from the file list.
3. Observe that focus walks through Rune's default Tab order, landing on **Cancel** and **Accept**, and when entering `Name` does not select only the filename stem before the last dot.
4. Press `Shift+Tab` from options or `Name` and observe it does not follow the 10xer chooser reverse cycle.

## Expected vs Actual

- **Expected**: Per `features/integration/portal-file-chooser/index.md` (`lgse/strata#1311`, `#1898`, `#2027`) and `main` (`src/ui/chooser/shortcuts/focus.rs:33-135, 237-240`):
  - In 10xer mode, `Tab` cycles: files → header → `Name` (selecting only the stem before the last dot in SaveFile requests) → options in layout order (file-type dropdown, caller choices, `Open files read-only`) → back to files, **never reaching Cancel or Accept**.
  - `Shift+Tab` steps backward through options → `Name` → files (or directly to files when no `Name` field exists).
- **Actual**: `crates/strata-app/src/chooser/keys.rs` defines no 10xer `Tab` / `Shift+Tab` handlers, so default DOM Tab traversal visits `chooser-cancel` and `chooser-accept` and never runs `select_name_stem()` on Tab into `Name`.

## Root Cause

- `crates/strata-app/src/chooser/keys.rs:221-245`: `main`'s `src/ui/chooser/shortcuts/focus.rs:33-135` was not ported to `strata-next`.
- `chooser/state.rs` already provides `select_name_stem()` (used by `edit_name` at `keys.rs:137`), and `chooser/view.rs` gives deterministic keys to `NAME_KEY` and option controls, so all focus targets exist but no `Tab` / `Shift+Tab` stage intercepts focus traversal in 10xer mode.
- `main` reference: `src/ui/chooser/shortcuts/focus.rs:33-135, 237-240`.

## Proposed Fix

- Implement the 10xer chooser `Tab` and `Shift+Tab` focus cycle in `crates/strata-app/src/chooser/keys.rs` (wired for `app.chooser.is_active() && shell::preferences(app).tenxer_mode`):
  - Build the ordered ring: file listing → header controls → `NAME_KEY` (when `active.has_name`, calling `active.select_name_stem()` on SaveFile entry) → visible option controls in layout order (filter dropdown, caller choices, read-only checkbox) → back to file listing.
  - Explicitly exclude `chooser-cancel` and `chooser-accept`.
  - Handle requests without `Name` (e.g., folder pickers) and requests without options cleanly in both forward (`Tab`) and reverse (`Shift+Tab`) directions.
- Add unit tests in `crates/strata-app/src/chooser/tests.rs` covering SaveFile with filters/choices, Open with read-only only, and folder requests with no options.

## Resolution

Implemented the 10xer-mode chooser `Tab` / `Shift+Tab` focus cycle at `Stage::FocusNavigation` in `crates/strata-app/src/chooser/keys.rs` (and in `on_name_key` in `crates/strata-app/src/chooser/view.rs` while `Name` holds `Holds::Field`), matching `main` (`src/ui/chooser/shortcuts/focus.rs`):

- Forward `Tab` steps from files → header (`header-sidebar-toggle`, or first location/header control in confined choosers) → `Name` (selecting only the filename stem before the last dot via `select_name_stem()`) → visible option controls in layout order (file-type filter dropdown, caller choices, `Open files read-only`) → back to files, never landing on `chooser-cancel` or `chooser-accept`.
- Reverse `Shift+Tab` steps backward through options → `Name` (with stem selection) → files (or directly to files when no `Name` field exists), stays in files when already in the listing, and returns to files from the header, sidebar, or preview.
- Yields whenever a modal, popover, menu/dropdown, prompt, inline edit, filter field, or Location Bar edit holds keyboard focus, and leaves default mode (`tenxer_mode = false`) untouched.
- Added behavioral offscreen tests in `crates/strata-app/src/chooser/tests/tenxer_tab.rs`.
