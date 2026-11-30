---
id: OPS-DND-01
title: "Manual Restore from Trash UI is completely missing and 10xer R is a silent no-op"
status: fixed
severity: P0
area: operations
source_pass: pass1
category: "Parity Gap"
feature_nodes: [operations/trash/restore, operations/trash, integration/10xer-mode/file-verbs]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: [INT-10X-01]
---

# OPS-DND-01: Manual Restore from Trash UI is completely missing and 10xer R is a silent no-op

## Summary

The entire manual Restore from Trash user interface is missing on `strata-next`. Users browsing `trash:///` have no `"Restore"` / `"Restore items"` context-menu action, and pressing 10xer's `R` (`RESTORE`) verb on valid Trash items silently hits `else { return; }` without opening a lookup modal, confirmation dialog, or restoring anything. Only `Ctrl+Z` undo restore works through `strata-fs`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source` (partial live check in container without `gvfsd`)
- **Evidence**:
  - `crates/strata-app/src/tenxer/verbs.rs:96-109` (`restore_targets`) validates `paths::is_trash_item(&entry.location)` and then returns immediately at line `106` (`else { return; }`) with zero restore dispatch.
  - `rg "restore_destinations_for_locations|\.restore\(" crates/strata-app/src/` returns zero Trash restore callers (only selection-position restores).
  - `crates/strata-app/src/menus.rs` contains no `"Restore"` or `"Restore items"` entry for Trash items.
  - Live QA (`ver-ops-dnd`, Rune `81d3d067`) confirmed 10xer `shift+R` is wired into `restore_targets` (flashing `status#footer-flash name="Only items in Trash can be restored"` outside Trash; `trash:///` browsing requires host `gvfsd` per `qa/sweeps/operations.md`).

## Reproduction Steps

1. Run `strata` in a desktop session with `gvfsd` running (so `trash:///` is browsable) and trash one or more files.
2. Open `Trash` (`trash:///`) from the sidebar.
3. Right-click a trashed top-level item: observe that neither `"Restore"` nor `"Restore items"` appears in the context menu.
4. Enable 10xer mode (`Ctrl+Shift+M`), focus/select a trashed top-level item, and press `R` (`RESTORE`).
5. Observe that nothing happens: no `"Finding restore destinations…"` modal, no `"Restore N items?"` confirmation dialog, no flash message, and the item remains in Trash.

## Expected vs Actual

- **Expected**: On `main` (`src/ui/browser/trash/restore.rs:1-250`, `src/ui/browser/context_menu/item_options.rs:185,211,353`), invoking `"Restore"` / `"Restore items"` from the Trash context menu or 10xer's `R` verb opens a cancellable `"Finding restore destinations…"` modal, calls `restore_destinations_for_locations(...)`, presents `"Restore N items?"` with validated destination paths and any skipped-item reasons (or `"Unable to restore"` if none pass), and on confirm runs `browser.restore(items)` with a `"Restoring items"` blocking progress dialog.
- **Actual**: Zero manual Restore UI exists in `strata-app`; Trash context menus omit `"Restore"` / `"Restore items"` and 10xer `R` silently returns on valid Trash entries.

## Root Cause

- `crates/strata-app/src/tenxer/verbs.rs:96-109`: `restore_targets` checks empty/non-Trash refusal cases and then executes `else { return; }` at line `106` instead of launching the restore flow.
- `crates/strata-app/src/menus.rs:780-894`: Item context menus have no Trash-specific `"Restore"` / `"Restore items"` action (see also `BRW-SEL-01` for full Trash menu gating).
- `crates/strata-app/src/trash.rs`: No `restore` submodule was ported from `main`'s `src/ui/browser/trash/restore.rs`, leaving `strata_fs::adapters::trash_restore::restore_destinations_for_locations` and `Browser::restore(...)` completely uncalled in `strata-app`.

## Proposed Fix

1. Port `main`'s `src/ui/browser/trash/restore.rs` into `crates/strata-app/src/trash/restore.rs` using `StrataDialog`:
   - Cancellable `"Finding restore destinations…"` loading modal backed by `restore_destinations_for_locations(...)`.
   - `"Restore N items?"` confirmation dialog listing each item's full destination path and any skipped-item reasons (or `"Unable to restore"` error dialog if all fail).
   - Confirmation handler dispatching `app.browser.restore(items)` (reusing the existing `RestorationStarted`/`RestorationProgress`/`RestorationFinished` handlers in `transfer/dock.rs`).
2. Register a `"restore"` action in `trash.rs`, wire `"Restore"` / `"Restore items"` in `menus.rs` for top-level `trash:///` items, and invoke it from `tenxer/verbs.rs::restore_targets` (replacing `else { return; }`).
3. Add offscreen unit/integration tests covering valid restore, skipped-destination items, all-skipped `"Unable to restore"`, cancel during lookup, and 10xer `R`.

## Resolution

Ported the manual Restore from Trash UI (`crates/strata-app/src/trash/restore.rs`) using `StrataDialog`:

- Cancellable `"Finding restore destinations…"` loading modal resolving destinations off the UI thread via `strata_fs::adapters::trash_restore::restore_destinations_for_locations`.
- `"Restore %{value1}?"` confirmation dialog listing each item's display name and validated destination path, plus any skipped-item reasons, or an `"Unable to restore"` error dialog when zero items can be restored.
- Confirming dispatches `Browser::restore(items)` and integrates with the existing `RestorationStarted` / `RestorationProgress` / `RestorationFinished` progress dialog handling in `transfer/dock.rs`.
- Registered the `"restore"` action in `trash.rs`, added `"Restore"` / `"Restore items"` to `menus.rs` for top-level `trash:///` items (hidden outside Trash, for nested Trash items, mixed selections, and chooser mode, with the `R` hint in 10xer mode), and wired `tenxer/verbs.rs::restore_targets` to launch the restore flow.
- Restored the localized restore UI strings across all 13 catalogs under `data/locales/` and added offscreen behavioral tests in `trash::restore::tests`, `menus::tests`, and `tenxer::prompts::tests`.
