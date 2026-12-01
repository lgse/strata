---
id: BRW-SEL-09
title: "Shared strata-fs directory-monitoring bugs remain present in Rune"
status: fixed
severity: P3
area: browser
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [browser/directory-monitoring]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-SEL-09: Shared `strata-fs` directory-monitoring bugs remain present in Rune

## Summary

Because `strata-next` shares `crates/strata-fs` with `main`, three known `main` directory-monitoring limitations remain present unchanged:
1. External removal of an open folder lands the cursor on row 0 instead of a neighboring entry (`lgse/strata#1874`).
2. Media sort batches probe only the first 256 unknown entries in column order and stop after a batch that resolves none (e.g. 300 leading broken `.mp4` symlinks stall probing of valid videos behind them), while each batch rescans and re-sorts the entire column (`lgse/strata#2603`).
3. Metadata fills on visible `admin://` rows still go through GIO and can raise an unrequested polkit prompt after a grant expires (`lgse/strata#1837`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - Verified identical shared `strata-fs` logic across `crates/strata-fs/src/app/browser/directory_changes.rs`, `crates/strata-fs/src/app/browser/loading/metadata.rs`, and `crates/strata-fs/src/app/browser/metadata_fills.rs` relative to `upstream/main` (`53fbf4034`).

## Reproduction Steps

1. **Cursor landing (`lgse/strata#1874`)**: Open a folder in Columns with focus on a subfolder in column 1 (not row 0), remove that subfolder externally via `rm -rf`, and observe the parent column's cursor jumps to row 0 instead of the adjacent entry.
2. **Media sort batch stall (`lgse/strata#2603`)**: Create a directory with 300 broken `.mp4` symlinks sorting alphabetically before valid `.mp4` files, sort by Duration or Dimensions, and observe probing stops after the first 256 broken entries without probing the valid videos behind them.
3. **`admin://` metadata fill prompt (`lgse/strata#1837`)**: Browse an `admin://` directory, let the polkit authorization expire, scroll to reveal unprobed rows, and observe GIO metadata fill requests can trigger an unrequested polkit prompt.

## Expected vs Actual

- **Expected**: External removal of an open folder moves cursor to its nearest surviving neighbor; media sort probing skips unresolvable entries rather than stalling behind 256 broken files; visible `admin://` metadata fills avoid unrequested polkit prompts after grant expiry.
- **Actual**: All three `main` limitations in `crates/strata-fs` remain present in `strata-next`.

## Root Cause

- `crates/strata-fs/src/app/browser/directory_changes.rs`: open-folder removal fallback resets focus to index 0 rather than preserving neighbor index (`lgse/strata#1874`).
- `crates/strata-fs/src/app/browser/loading/metadata.rs`: media sort batching takes the first 256 unknown entries and halts on a zero-resolution batch, re-sorting the whole column each batch (`lgse/strata#2603`).
- `crates/strata-fs/src/app/browser/metadata_fills.rs`: visible-row metadata fills invoke GIO queries directly on `admin://` entries without suppressing post-expiry polkit prompts (`lgse/strata#1837`).

## Proposed Fix

Track and resolve in shared `crates/strata-fs`:
1. Preserve the removed folder's prior index in its parent column and clamp to `len - 1` when landing focus (`directory_changes.rs`).
2. Mark failed/unresolvable media probes as attempted so subsequent batches advance past broken symlinks (`loading/metadata.rs`).
3. Gate or bypass interactive GIO metadata fills on `admin://` locations when the admin session is no longer active (`metadata_fills.rs`).
4. Add targeted `strata-fs` unit tests for each scenario.

## Resolution

Resolved all three shared `strata-fs` issues:
1. **Open-folder removal cursor landing (`lgse/strata#1874`)**: Preserved the removed child folder's prior index in its parent column across `Browser::restore_path` and landed focus on the nearest surviving visible neighbor (`visible_neighbor(previous.min(len - 1))`, or `None` when empty) instead of resetting to row 0.
2. **Media sort batch probing (`lgse/strata#2603`)**: Tracked attempted media sort probes per `(depth, directory_request, sort_key)` (cleared for spliced entries on live updates), advanced past unresolvable/failed media batches instead of re-probing the leading 256 entries or stalling, and skipped redundant full-column re-sorts when a media batch resolves no values under unchanged sort preferences.
3. **`admin://` metadata fills (`lgse/strata#1837`)**: Requested `FULL_ATTRIBUTES` during initial `admin://` enumeration and gated background/visible metadata fills for `admin://` locations in both `Browser::queue_metadata_fill` and `LocalFileSource` (`supports_metadata_fill` / `fill_queried`) so scrolling never triggers unrequested post-expiry polkit prompts.
4. Added unit tests covering all three scenarios in `directory_changes/tests.rs`, `tests/metadata.rs`, and `local_files/tests/metadata_fill.rs`.
