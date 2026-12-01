---
id: OPS-XFR-03
title: "archive_stem omits .skill, causing multi-root .skill extraction to collide with itself"
status: fixed
severity: P3
area: operations
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [operations/archives/extraction-safety, operations/archives]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-XFR-03: `archive_stem` omits `.skill`, causing multi-root `.skill` extraction to collide with itself

## Summary

Extracting a multi-root `.skill` archive via **Extract here** fails to strip the `.skill` suffix when choosing the destination folder name. The extraction attempts to create a folder named `<name>.skill`, collides immediately with the archive file itself, and produces `<name>.skill (1)/` instead of `<name>/`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**: Reproduced live in `ver-ops-xfr` on Rune `81d3d067`: right-clicking multi-root `archives_test/helper.skill` (containing `alpha.txt` and `beta.txt`) and clicking `Extract here` produced `"focused":"helper.skill (1)"` in `matches: ["helper.skill (1)","helper.skill","secret.txt","valid.zip"]`. Verified in `crates/strata-fs/src/adapters/local_operations/archive/destination.rs:198-213`.

## Reproduction Steps

1. Create a multi-root ZIP archive named `helper.skill` containing two top-level files (`alpha.txt` and `beta.txt`).
2. Start a QA session in its parent directory and run:
   ```json
   {"select":{"entry":"helper.skill"}}
   {"click":{"entry":"helper.skill"},"button":3}
   {"wait":{"menu_items":{"contains":["Extract here"]}},"message":"skill menu"}
   {"click":{"menu_item":"Extract here"}}
   {"sleep":500}
   {"query":"state"}
   ```
3. Inspect the newly created folder name in the directory listing.

## Expected vs Actual

- **Expected**: Extracting multi-root `helper.skill` beside itself strips `.skill` and creates `helper/`.
- **Actual**: `archive_stem("helper.skill")` returns `"helper.skill"`, which collides with the archive file itself and creates `helper.skill (1)/`. This bug exists identically in both `main` (`53fbf4034`) and `strata-next` (`8c235cb5c`).

## Root Cause

- `crates/strata-core/src/model/archive.rs:35` registers `.skill` as a ZIP archive extension (`lgse/strata#2856`), so Strata treats `.skill` as an extractable archive.
- `crates/strata-fs/src/adapters/local_operations/archive/destination.rs:198-213` (`archive_stem`) checks only `[".tar.gz", ".tgz", ".tar", ".zip", ".7z", ".rar"]` at line `200`, omitting `".skill"`.

## Proposed Fix

- Add `".skill"` to the suffix array in `archive_stem` at `crates/strata-fs/src/adapters/local_operations/archive/destination.rs:200`.
- Add `("helper.skill", "helper")` and `("helper.SKILL", "helper")` cases to `archive_stem_strips_known_extensions` in `crates/strata-fs/src/adapters/local_operations/archive/destination/tests.rs`.

## Resolution

- Consolidated recognized archive suffixes (`.tar.gz`, `.tgz`, `.tar`, `.zip`, `.skill`, `.7z`, `.rar`) into `ArchiveFormat::SUFFIXES` in `crates/strata-core/src/model/archive.rs`, added `ArchiveFormat::stem`, and delegated `archive_stem` in `crates/strata-fs/src/adapters/local_operations/archive/destination.rs` to it so format detection and stem stripping stay in sync.
- Added unit tests covering case-insensitive `.skill` stripping, bare/dot-only suffix edge cases, parity across all registered suffixes, and end-to-end multi-root `.skill` extraction beside the archive without self-collision.
