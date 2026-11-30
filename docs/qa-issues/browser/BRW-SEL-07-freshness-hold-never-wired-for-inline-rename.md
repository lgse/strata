---
id: BRW-SEL-07
title: "Browser::set_freshness_hold is never wired in strata-app, allowing network re-lists during inline rename"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/directory-monitoring/network-checks]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-SEL-07: `Browser::set_freshness_hold` is never wired in `strata-app`, allowing network re-lists during inline rename

## Summary

`strata-fs` exposes `Browser::set_freshness_hold` so periodic network-folder re-lists wait while an inline rename or new-item editor is open. In `strata-next`, `strata-app` never calls `set_freshness_hold`, allowing a 3-second network freshness re-list on NFS, SMB, sshfs, or 9p mounts to fire mid-rename and disrupt active editing.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `grep -rn "set_freshness_hold" crates/` finds only the definition in `crates/strata-fs/src/app/browser/freshness.rs:203` and one `strata-fs` unit test fixture (`crates/strata-fs/src/app/browser/freshness/tests/fixtures.rs:134`) — zero callers in `crates/strata-app`.

## Reproduction Steps

1. Open an NFS, SMB, sshfs, or 9p directory in Strata where periodic network freshness polling is active.
2. Start an inline rename (`F2`) or inline new-item creation on an entry and pause while typing for >3 seconds while another client modifies the folder's mtime.
3. Observe a freshness re-list fires while the inline editor is still open instead of deferring until rename completes or cancels.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/browser/view_setup.rs:622-627`), each tab's `Browser` installs a freshness hold returning `true` while an inline rename/new-item editor is open or a rename commit is in flight, deferring network re-lists until editing ends.
- **Actual**: `Browser::set_freshness_hold` is never called in `strata-app`, so the freshness poller never knows an inline rename is active.

## Root Cause

- `crates/strata-fs/src/app/browser/freshness.rs:203` implements `Browser::set_freshness_hold(&self, hold: impl Fn() -> bool + 'static)`, but `crates/strata-app` omits wiring it during initial `Browser` setup and new-tab `Browser` creation.
- Reference in `main`: `src/ui/browser/view_setup.rs:622-627`.

## Proposed Fix

1. Maintain a shared `Rc<Cell<bool>>` hold flag per window (or per tab) synced whenever `app.rename.state.is_open()` or a pending inline rename commit changes, and register `browser.set_freshness_hold(move || hold.get())` whenever a tab's `Browser` is constructed (initial tab and new tabs in `shell/tabs.rs`).
2. Add a hosted test in `crates/strata-app` confirming a freshness re-list defers while inline rename is open and runs once the rename closes.

## Resolution

- Added a per-tab `Rc<Cell<bool>>` `freshness_hold` flag on `shell::tabs::Here`, wired to `Browser::set_freshness_hold` inside `shell::attach` so every initial, new, restored, and chooser tab registers it.
- Added `shell::sync_freshness_hold` syncing the active tab's hold from `app.rename.holds_freshness() || app.new_item.is_pending()` (inline rename editor open, active editing session, pending rename commit in flight, or pending new-item creation), invoked across rename/new-item state transitions, tab switches, presence updates, and shell poll/settle.
- Added hosted regression tests in `crates/strata-app/src/rename/tests/freshness.rs` covering initial and newly created tabs, cancel and pending-commit completion paths, pending new-item creation, and per-tab hold isolation.
