---
id: OPS-XFR-19
title: "Slow-destination undo/redo presence-check preparation dialog and cancellation are missing"
status: fixed
severity: P2
area: operations
source_pass: pass1
category: "Parity Gap"
feature_nodes: [operations/undo]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-XFR-19: Slow-destination undo/redo presence-check preparation dialog and cancellation are missing

## Summary

When undoing (`Ctrl+Z`) or redoing (`Ctrl+Shift+Z`) an operation whose endpoints live on a slow or stalled destination (e.g., an unresponsive SMB/NFS/FUSE mount), `strata-next` runs `probes::presence(...)` silently with an unretained `gio::Cancellable` and displays no `"Preparing items…"` modal dialog. Users get zero visual feedback and cannot cancel a hung undo/redo probe.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/undo.rs:127-148`: `undo::check` passes `&gio::Cancellable::new()` inline into `probes::presence(&locations, &gio::Cancellable::new()).await` at line `140` with no preparation dialog, no Cancel button, and no window/tab-close cancellation.

## Reproduction Steps

1. Perform a move, copy, or trash operation involving a slow or stalled network mount where `probes::presence` blocks for several seconds.
2. Press `Ctrl+Z` (or `Ctrl+Shift+Z`).
3. Observe that no `"Preparing items…"` dialog appears and there is no way to cancel the presence check.

## Expected vs Actual

- **Expected**: In `main` (`src/ui/browser/transfer/replay.rs:259-295`), `ViewState::check_replay` displays a `"Preparing items…"` modal progress dialog with a Cancel button wired to `cancellable` while `probes::presence(&locations, &cancellable)` checks undo/redo endpoints, aborting cleanly if cancelled or if the view closes.
- **Actual**: `undo::check` (`crates/strata-app/src/undo.rs:127-148`) creates a temporary `gio::Cancellable::new()` that nothing can cancel, shows no preparation dialog, and leaves `replay` parked in `app.undo.checking` until the probe finishes or times out.

## Root Cause

- `crates/strata-app/src/undo.rs:133-147` records only `replay: Replay` in `app.undo.checking` (to avoid duplicate checks) and calls `probes::presence(&locations, &gio::Cancellable::new()).await` directly inside `spawn_local`, without creating a preparation dialog or storing the `gio::Cancellable`.

## Proposed Fix

- Share the cancellable `"Preparing items…"` modal preparation dialog lifecycle proposed in `OPS-XFR-05` with `undo::check` (`crates/strata-app/src/undo.rs:127-148`).
- Store the `gio::Cancellable` alongside the active `Replay` entry in `app.undo.checking`, cancel it when the user clicks Cancel or closes the tab/window, remove the cancelled entry from `app.undo.checking`, and skip invoking `resume` when cancelled.
- Add a slow-probe cancellation test in `crates/strata-app/src/undo/tests.rs`.

## Resolution

Shared the modal `"Preparing items…"` progress dialog lifecycle from `transfer` (`transfer::start_preparing_dialog`, `transfer::handoff_preparing`, `transfer::dismiss_preparing`) with `undo::check` across undo and redo presence checks. Each in-flight check now stores its `OpId` and `gio::Cancellable` in `Undo::checking`, marks the tab busy, cancels cleanly on **Cancel**, **Escape**, tab close, or window drop (removing the entry from `checking`, restoring listing focus, and skipping `resume`), and hands off seamlessly to move replays without flashing on fast local checks. Added behavioral regression tests in `crates/strata-app/src/undo/tests.rs`.
