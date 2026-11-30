---
id: OPS-XFR-17
title: "Committed inline rename does not display optimistically while the listing refreshes"
status: fixed
severity: P2
area: operations
source_pass: pass1
category: "Parity Gap"
feature_nodes: [operations/rename]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-XFR-17: Committed inline rename does not display optimistically while the listing refreshes

## Summary

After pressing `Enter` (or clicking away) to commit a valid inline rename, `strata-next` closes the editor immediately and flashes the row back to its old filename until the asynchronous filesystem rename completes and the directory listing reloads. On slower filesystems (NFS, SMB, sshfs, rclone), this causes a visible revert flicker that `main` avoids via an optimistic pending-name override.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-components/src/rename/state.rs:119-148` (`RenameState::commit` immediately calls `self.close()` at line `143`) and `crates/strata-app/src/rename.rs:319-353, 397-419, 444-505` (tracks `app.rename.asked` only for post-completion reveal/error handling, with no optimistic label override fed into Columns, List, or Icons row rendering).

## Reproduction Steps

1. Open a directory on a slow network mount (NFS/SMB/sshfs/rclone) or in an offscreen test with a delayed rename adapter.
2. Select a file, press `F2`, type a new valid filename, and press `Enter`.
3. Observe the row label during the window between pressing `Enter` and the rename completion + directory reload arriving.

## Expected vs Actual

- **Expected**: In `main` (`src/ui/browser/inline_edit/pending.rs:135-141`, `lgse/strata#619`), committing a plain inline rename records `pending_rename_name`, overriding the row's rendered label with the submitted name immediately until the refreshed listing displays the renamed location (and reverting cleanly to the old name if the rename fails or is abandoned).
- **Actual**: The inline rename editor closes on commit (`RenameState::commit`), exposing the unchanged listing entry's old `display_name` until the backend completes and refreshes the directory.

## Root Cause

- `crates/strata-components/src/rename/state.rs:143` clears `self.open` as soon as `RenameState::commit` runs.
- `crates/strata-app/src/rename.rs:319-353, 444-505` stores `Asked` for completion/failure/abandonment handling (`answered`), but neither `rename.rs` nor the listing row adapters (`columns`, `single`, `listing`) override the rendered row name for `asked.editing.id` while `asked` is pending.

## Proposed Fix

- Expose `rename::pending_name(app, depth, id) -> Option<&str>` for in-flight plain renames (`Wanted::Name`) on `app.rename.asked` (and `app.rename.shown` until the renamed entry replaces the old one), clearing on `Answer::Completed` (once the new row lands), `Answer::Failed`, `Answer::Abandoned`, or a new rename.
- Apply this override when projecting entry labels into Columns, List, and Icons row data (including bumping the listing version when `asked` starts/clears so views repaint immediately).
- Add an offscreen regression test in `crates/strata-app/src/rename/tests.rs` using a delayed rename operation asserting the row renders the submitted name immediately on `Enter` and reverts to the original name on `Answer::Failed`.

## Resolution

Added optimistic pending display-name tracking in `crates/strata-app/src/rename/optimistic.rs` wired through `Column` (`listing::PendingName`) and `strata_components::contract::Entry::display_name` so plain inline renames (`Wanted::Name`) immediately display the submitted name across Columns, List, Icons, and filtered views without revert flicker while the rename and listing refresh are in flight. The override stays visual (preserving the committed `Entry::name` accessible identity until the listing refreshes) and clears cleanly once the refreshed listing replaces the old entry, on `Answer::Failed` / `Answer::Abandoned`, on navigation away, or when another rename supersedes it. Added offscreen behavioral tests in `crates/strata-app/src/rename/tests/optimistic.rs`.
