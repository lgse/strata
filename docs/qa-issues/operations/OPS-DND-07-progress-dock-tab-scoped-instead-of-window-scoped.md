---
id: OPS-DND-07
title: "Progress dock is tab-scoped instead of window-scoped"
status: fixed
severity: P1
area: operations
source_pass: pass1
category: "Parity Gap"
feature_nodes: [operations/progress/dock, operations/trash/delete-errors]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-DND-07: Progress dock is tab-scoped instead of window-scoped

## Summary

The Progress Dock (`Transfer` part) is declared with `Scope::Tab` instead of `Scope::Window`. Switching to another tab parks the originating tab's `Transfer` state and immediately hides all running, completed, and pinned progress cards; operations started across multiple tabs never stack together in one window dock; and background completion or delete-blocker error dialogs from an inactive tab are parked until the user switches back.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-ops-dnd`, Rune `81d3d067`): started a docked 24 MB `Compress…` operation in Tab 1 (`region#dock name="Operations"` present), pressed `Ctrl+T` to switch to Tab 2, queried the accessibility tree → `Tab2 has Operations: False dock-card: False`; pressed `Ctrl+W` → dock immediately reappeared on Tab 1.
  - Source verified at `crates/strata-app/src/transfer.rs:95-98` (`const SCOPE: Scope = Scope::Tab;`), `crates/strata-app/src/transfer/dock.rs:205-214`, and `crates/strata-app/src/shell/tabs.rs:403-414` (tab switching parks tab-scoped parts and holds their listeners).

## Reproduction Steps

1. Create a ~24 MB folder in the active tab so `Compress…` runs for several seconds.
2. Right-click the folder → **Compress…** → press `Return`, and wait for the Progress Dock card (`region#dock`, `name="Operations"`) to appear:
   ```json
   {"wait":{"present":{"role":"grouping","name":"Operations"}},"timeout_ms":10000}
   ```
3. Open or switch to a second tab (`{"key":"ctrl+t"}`) and inspect the UI / accessibility tree (`{"query":"tree"}`).
4. Observe that `region#dock` vanishes completely while Tab 2 is active, and reappears only when returning to Tab 1 (`{"key":"ctrl+w"}`).

## Expected vs Actual

- **Expected**: On `main` (`src/ui/progress_dock.rs:38-71`, `src/ui/browser/progress.rs:160`, `src/ui/browser/progress/view.rs:68-72,120`, `src/ui/notice.rs:40-41`), the Progress Dock and status notices attach to the window overlay. Running, completed, and pinned cards remain visible across tab switches, stack across tabs, and deliver background completion/error dialogs (such as `DeleteBlocker` + `Show in Folder`) immediately while another tab is active.
- **Actual**: `Transfer` is `Scope::Tab`, so switching tabs hides the dock, prevents cross-tab card stacking, and defers inactive-tab background errors until the user switches back.

## Root Cause

- `crates/strata-app/src/transfer.rs:56-63,95-98`: `Transfer` owns `ops: dock::Ops` and declares `const SCOPE: Scope = Scope::Tab;`.
- `crates/strata-app/src/shell/tabs.rs:403-414`: Parking a tab moves its `Scope::Tab` parts out of `App` and queues their background events in `parked.held` instead of delivering them to a window-level dock/dialog host.

## Proposed Fix

1. Split window-level dock presentation and background `TrackedOp` tracking out of `Scope::Tab` `Transfer` into a `Scope::Window` part (keying background operations by `(TabKey, OperationRequestId)` so Cancel, completion, and `Show in Folder` / reveal route to the right tab or active tab).
2. Keep foreground modal progress / tab-local reveal state tab-aware while delivering background `BackgroundOperationEvent` progress, completions, and errors directly to the window dock even while the originating tab is parked.
3. Add offscreen multi-tab tests verifying: (a) running and pinned cards stay visible across `Ctrl+T` / tab switches, (b) cards from two tabs stack in one dock, and (c) a docked deletion error with `Show in Folder` opens immediately while another tab is active.

## Resolution

Split window-level progress dock and dialog presentation (`ProgressDock` and `TransferDialog` with `Scope::Window`) out of tab-scoped `Transfer`, keyed tracked background/preparing/foreground operations by `TabKey` and `(TabKey, OperationRequestId)`, and wired tab browsers to route operation progress, completions, notices, and errors directly to the window dock and dialog host while keeping reveal state tab-scoped. Added multi-tab offscreen tests in `crates/strata-app/src/transfer/tests/window_dock.rs`.
