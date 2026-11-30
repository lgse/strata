---
id: OPS-XFR-05
title: "Slow-destination paste preparation UI (\"Preparing items…\") and cancellation are missing"
status: fixed
severity: P1
area: operations
source_pass: pass1
category: "Parity Gap"
feature_nodes: [operations/clipboard]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-XFR-05: Slow-destination paste preparation UI (`"Preparing items…"`) and cancellation are missing

## Summary

When pasting, moving (`Move to…`), or copying (`Copy to…`) into a slow or stalled destination (such as a hung NFS, SMB, or FUSE mount), `strata-next` displays no `"Preparing items…"` progress UI while probing destination targets and provides no way to cancel the pending probe. Users receive zero feedback and cannot abort a hung preparation until it times out or the window is closed.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/transfer.rs:658-753`. Lines `693-711` spawn `transfer_targets(&destination, &sources, move_sources, &cancellable)` using a local, unretained `let cancellable = gio::Cancellable::new();` with zero UI card or dialog registered in `transfer::dock`.

## Reproduction Steps

1. Mount or simulate a slow/stalled destination directory where `gio::File::query_info_future` / `transfer_targets` blocks for several seconds (e.g., an unresponsive SMB/NFS/FUSE mount or a unit test with a delayed target probe).
2. Copy (`Ctrl+C`) or Cut (`Ctrl+X`) one or more items from a local folder.
3. Paste (`Ctrl+V`) into the slow destination (or target it via **Copy to…** / **Move to…**).
4. Observe the window and Progress Dock while `transfer_targets` is pending.

## Expected vs Actual

- **Expected**: In `main` (`src/ui/browser/transfer.rs:318-352`, `src/ui/browser/progress/presentation.rs:94-95`, tested in `src/ui/browser/transfer/tests/plain_transfers.rs:445-490`), `begin_transfer` calls `self.show_transfer_preparation(move_sources, row, &cancellable)`. Copies show a `"Preparing items…"` card (with no count) and working Cancel button in the Progress Dock; moves show it in a modal progress dialog; cancelling abandons preparation with no conflict prompt; closing the view dismisses the UI and cancels the probe.
- **Actual**: `begin_transfer_request_for` creates a detached local `gio::Cancellable` inside the spawned future, shows neither a dock card nor a modal dialog, and provides no Cancel button or tab/window-close cancellation hook.

## Root Cause

- `crates/strata-app/src/transfer.rs:686-711` tracks only `PreparingKey` inside `transfer.push_preparing(key.clone())` (for duplicate-request deduplication) and creates `let cancellable = gio::Cancellable::new();` locally at line `694` inside `glib::MainContext::default().spawn_local(...)`.
- Because `cancellable` is never stored on `Transfer` or linked to a dock card / progress dialog, neither user cancellation nor tab/window teardown can cancel `transfer_targets(...)`, and no `"Preparing items…"` status is rendered.

## Proposed Fix

- Store the `gio::Cancellable` alongside a preparation entry in `transfer::dock` (docked card for copies, modal progress dialog for moves, showing `"Preparing items…"` with indeterminate state and no item count).
- Wire the card/dialog's Cancel action — and tab/window close cleanup — to `cancellable.cancel()` and drop the pending `PreparingKey` so `finish_preparing` (`crates/strata-app/src/transfer.rs:714-753`) exits quietly on cancellation without opening a conflict or error dialog.
- Hand off the preparation surface smoothly into the active transfer card/dialog once `collisions::resolve` starts the operation, and dismiss it on conflict prompt, cancellation, or error.
- Port `main`'s `src/ui/browser/transfer/tests/plain_transfers.rs:445-490` preparation tests to `crates/strata-app/src/transfer/tests.rs`.

## Resolution

- Stored each in-flight preparation's `gio::Cancellable` and `OpId` in `Transfer::preparing` (`crates/strata-app/src/transfer.rs`) and passed `&cancellable` through `prepare_transfer_targets` / `transfer_targets`.
- Registered delayed preparation progress (`REVEAL_DELAY` = 350 ms) in `transfer::dock` (`crates/strata-app/src/transfer/dock.rs`): copies show an indeterminate `"Preparing items…"` card (with no item count, destination label/description, and Cancel button) in the Progress Dock; moves show `"Preparing items…"` in a modal `ProgressDialog` (with Cancel button and Escape support).
- Wired Cancel (dock card button, modal dialog Cancel button, and Escape) and `Drop for Transfer` (tab/window close) to cancel the `gio::Cancellable`, remove the preparation task, and dismiss its UI so `finish_preparing` exits quietly without opening a conflict or error dialog.
- Handed revealed preparation entries off to `on_transfer_started` via `OperationRequestId` so the active transfer reuses the `OpId` without re-delaying or flickering, and dismissed preparation entries before conflict prompts, errors, or refused starts.
- Added behavioral offscreen tests in `crates/strata-app/src/transfer/tests/preparing.rs`.
