---
id: BRW-SEL-12
title: "Recursive folder and multi-selection size measurement still bypasses mount request lanes"
status: open
severity: P3
area: browser
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [browser/properties/size]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-SEL-12: Recursive folder and multi-selection size measurement still bypasses mount request lanes

## Summary

The recursive folder and multi-selection size walker in `crates/strata-fs/src/adapters/directory_summary.rs` is unchanged from `main` and still bypasses per-mount request lanes (`lgse/strata#1729`). When a Properties size calculation encounters a dead or stalled network mount, the walk waits directly on the unresponsive filesystem instead of routing through the mount's request lane and stall timeout.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-fs/src/adapters/directory_summary.rs` has zero behavioral diff against `upstream/main` (`53fbf4034`); it performs raw recursive filesystem/GIO walks without routing through `mount_lanes`.

## Reproduction Steps

1. Mount a network share (NFS/SMB/sshfs) that hangs/blackholes I/O (or contains a mount point that stops answering).
2. Open **Properties** (`Alt+Enter`) on a folder or multi-selection covering that mount.
3. Observe the background size worker blocks until the OS/mount server responds instead of honoring mount-lane concurrency and stall limits.

## Expected vs Actual

- **Expected**: Size calculation for folders/selections on network mounts routes through `strata-fs`'s mount request lanes so dead/stalled mounts are bounded and cannot pile up unbounded blocked workers.
- **Actual**: `directory_summary.rs` bypasses mount request lanes and blocks directly on the stalled mount (known `main` bug `lgse/strata#1729`, still present in Rune).

## Root Cause

- `crates/strata-fs/src/adapters/directory_summary.rs` performs recursive enumeration directly without acquiring/routing through `mount_lanes` (shared with `main`, `lgse/strata#1729`).

## Proposed Fix

Route remote/network directory-summary walks in `crates/strata-fs/src/adapters/directory_summary.rs` through `mount_lanes` (with cooperative cancellation/timeout handling) so stalled mounts surface as incomplete warnings rather than hanging worker threads indefinitely, and add a `strata-fs` unit test with a stalling mock mount.
