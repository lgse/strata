---
id: OPS-DND-16
title: "Empty Trash lacks gio::Cancellable, refresh on cancel, blocking Measuring backdrop, and Confirm h/l keys"
status: fixed
severity: P2
area: operations
source_pass: pass1
category: "Main Bug (Mutated)"
feature_nodes: [operations/trash/empty]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-DND-16: Empty Trash lacks gio::Cancellable, refresh on cancel, blocking Measuring backdrop, and Confirm h/l keys

## Summary

A `main` bug in `strata-fs::adapters::trash::empty_trash` — deleting Trash children without passing a `gio::Cancellable` and aborting the async task on cancel without refreshing `trash:///` — remains unfixed in `strata-next` and mutated into additional regressions: the progress/cancel UI disappeared entirely (`OPS-DND-03`), `Phase::Measuring` omits `.blocking(true)` (allowing backdrop clicks to cancel measurement), and `Phase::Confirm` omits vim `h`/`l` button-focus shortcuts.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-fs/src/adapters/trash.rs:59-116`: `empty_trash` / `empty_releasing` allocates an unexposed `&gio::Cancellable::new()` only for `release_lexically` (line `87`) and calls `enumerate_children_future`, `next_files_future`, and `file.delete_future(glib::Priority::DEFAULT)` (line `110`) with no `gio::Cancellable` parameter.
  - `crates/strata-app/src/trash/empty.rs:281-290`: `Phase::Measuring` builds `StrataDialog` without `.blocking(true)` (so clicking outside calls `cancelled`, unlike `main/src/ui/browser/trash/empty.rs:178-183`).
  - `crates/strata-app/src/trash.rs:151-168`: Dialog `LEFT`/`RIGHT` alternate (`h`/`l`) actions guard on `.when(|app, _| app.trash.open)` and `focus_button` only targets `delete-confirm-{generation}-{suffix}`, excluding `app.trash.empty.open` (`empty-trash-{generation}-{suffix}`).

## Reproduction Steps

1. Inspect `crates/strata-fs/src/adapters/trash.rs:59-116`: `empty_trash` accepts no `gio::Cancellable`, so aborting the future mid-delete cannot cancel an in-flight `file.delete_future(...)`.
2. Open `"Empty Trash…"` on a large Trash while `"Measuring Trash…"` is visible, and click on the dimmed backdrop outside the dialog: observe measurement is cancelled instead of blocked.
3. Wait for `"Empty Trash?"` (`Phase::Confirm`) to appear and press `h` or `l` in 10xer mode: observe focus does not move between `Cancel` and `Empty Trash`.

## Expected vs Actual

- **Expected**:
  - `empty_trash` accepts a `&gio::Cancellable` threaded into `release_lexically`, `enumerate_children_future`, `next_files_future`, and `delete_future` (checking `is_cancelled()` between items), and cancellation refreshes `trash:///`.
  - `Phase::Measuring` blocks outside backdrop clicks (`.blocking(true)`), matching `main`.
  - `Phase::Confirm` supports `h`/`l` (and `LEFT`/`RIGHT` alternates) to move focus between `Cancel` and `Empty Trash`.
- **Actual**: `empty_trash` has no `Cancellable` parameter (carrying over `main`'s abort bug), `strata-app` lost cancellation altogether (`OPS-DND-03`), `Phase::Measuring` dismisses on backdrop click, and `Phase::Confirm` ignores `h`/`l`.

## Root Cause

- `crates/strata-fs/src/adapters/trash.rs:59-116`: Identical to `main` (`src/ui/browser/trash/empty.rs:322-341` called `task.abort()` without a `gio::Cancellable` or `refresh_columns_at`).
- `crates/strata-app/src/trash/empty.rs:281-300`: `Phase::Measuring` omits `.blocking(true)`.
- `crates/strata-app/src/trash.rs:151-168,204-213`: `trash-dialog-focus-cancel` / `trash-dialog-focus-confirm` only inspect `app.trash.open` and `app.trash.confirm`, ignoring `app.trash.empty.open` / `Phase::Confirm`.

## Proposed Fix

1. Add `cancellable: &gio::Cancellable` to `strata_fs::adapters::trash::empty_trash` (switching `enumerate_children_future` / `next_files_future` / `delete_future` to cancellable calls or `gio::CancellableFuture` and checking `cancellable.is_cancelled()` between items).
2. When cancelling `"Emptying Trash"` (wired in `OPS-DND-03`), trigger the `Cancellable` and call `app.browser.refresh_columns_at(&trash)` so already-deleted items disappear immediately.
3. Set `.blocking(true)` on `Phase::Measuring` in `crates/strata-app/src/trash/empty.rs:281-290`.
4. Extend `trash.rs:151-168,204-213` (or add matching Empty Trash confirm handlers) so `LEFT`/`RIGHT` alternates (`h`/`l`) move focus between `empty-trash-{gen}-secondary` and `empty-trash-{gen}-primary` during `Phase::Confirm`.
5. Add unit tests for cancellable `empty_trash`, backdrop blocking in `Phase::Measuring`, and `h`/`l` navigation in `Phase::Confirm`.

## Resolution

- Threaded `&gio::Cancellable` directly into GIO async calls (`next_files_async`, `delete_async`, and `already_removed`'s `query_info_async`, alongside `release_lexically` and `gio_close::enumerate_children`) in `crates/strata-fs/src/adapters/trash.rs`, checking cancellation between items and after error probes.
- Verified cancellation of `"Emptying Trash"` in `crates/strata-app/src/trash/empty.rs` triggers the `gio::Cancellable`, refreshes open `trash:///` columns via `refresh_columns_at`, and updates the sidebar Trash state.
- Added `.blocking(true)` to `Phase::Measuring` in `crates/strata-app/src/trash/empty.rs` so clicking the backdrop does not cancel measurement while explicit Cancel and Escape still do.
- Added `empty::confirm_key` and wired it into `confirm_dialog_key` in `crates/strata-app/src/trash.rs` so `LEFT`/`RIGHT` alternates (`h`/`l` in 10xer mode) move focus between `Cancel` and `Empty Trash` during `Phase::Confirm`.
- Added behavioral tests covering cancellable error probing, backdrop blocking during `Phase::Measuring`, `h`/`l` button focus in `Phase::Confirm`, and `trash:///` refresh on cancel.
