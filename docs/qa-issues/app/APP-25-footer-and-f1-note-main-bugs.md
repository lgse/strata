---
id: APP-25
title: "Footer double em-dash on unknown date, sole-item selected count, and keyless F1 bottom note remain from main"
status: fixed
severity: P3
area: app
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [app/shortcut-reference]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# APP-25: Footer double em-dash on unknown date, sole-item selected count, and keyless F1 bottom note remain from main

## Summary

Three of the four `main` bugs on `app/shortcut-reference` remain present on `strata-next`: selecting the sole item in a 1-item folder displays `"1 file selected"` instead of its name/size/date, entries with an unknown modified date render a double em-dash (`"{name} ({size}) — —"`), and unbinding an F1 navigation command leaves blank key prefixes in the F1 bottom note (`" categories · …"`). *(Note: the fourth `main` bug — stale footer modified date across format/relative-time changes — is **fixed** in Rune via `PollKey` in `strata-app/src/footer/count.rs:79-85`.)*

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live on `ver-app` (Rune `81d3d067`): entering `sole_dir` (containing only `only_one.txt`) and querying `tree` shows:
    `status#footer-count role="status bar" name="1 file selected" description="1 of 1 item selected. Size includes selected files only; folder contents are not counted."`
  - Source verified:
    1. `crates/strata-components/src/footer/count.rs:196-206` checks `if listing.total > 0 && selected.count == listing.total` (line 196) before `if selected.count == 1` (line 202).
    2. `crates/strata-app/src/footer/count.rs:204` calls `strata_core::util::modified_date(&entry)` (which returns `"—"` when unknown) and `crates/strata-components/src/footer/count.rs:221-223` appends `" — {date}"` whenever `!d.is_empty()`, yielding `" — —"`.
    3. `crates/strata-app/src/shortcuts/data.rs:126-145` overrides `ReferenceLabels::note()` with a fixed localized `"%{category_keys} categories · ..."` template, producing blank prefixes when any reference command is unbound.

## Reproduction Steps

1. Create a folder `sole_dir` with a single file `only_one.txt` and open it via `qa-drive.sh`:
   ```json
   {"select":{"entry":"sole_dir"}}
   {"key":"Right"}
   {"query":"tree"}
   ```
   Observe `status#footer-count` reads `"1 file selected"` instead of `"only_one.txt (5 B) — <date>"`.
2. Select a file whose `modified_unix_seconds` is unavailable/unknown (e.g., virtual/remote entry) and observe `footer-count` renders `"<name> (<size>) — —"`.
3. Unbind `REFERENCE_CATEGORIES` in Settings → Keyboard, press `F1`, and observe the bottom hint bar renders `" categories · …"` with a blank leading prefix.

## Expected vs Actual

- **Expected**:
  1. Selecting 1 item always shows its name, size (for files), and modified date — even when `listing.total == 1`.
  2. When an entry's modified timestamp is unknown (`!matches!(entry.modified_unix_seconds, MetadataValue::Known(_))`), the `" — {date}"` suffix is omitted rather than printing `" — —"`.
  3. Unbound F1 reference navigation commands are omitted from the F1 bottom hint bar (matching `strata-components`'s own `ReferenceLabels::note()` helper).
- **Actual**: All three bugs from `main` (`lgse/strata#2533`, `#1885`) remain in `strata-next`.

## Root Cause

- `crates/strata-components/src/footer/count.rs:196-206`: `selected.count == listing.total` branch precedes `selected.count == 1`.
- `crates/strata-app/src/footer/count.rs:204` + `crates/strata-components/src/footer/count.rs:221-223`: unconditionally formats unknown modified timestamps as `"—"` and treats non-empty `"—"` as a valid date.
- `crates/strata-app/src/shortcuts/data.rs:126-145`: formats all six hint segments unconditionally with empty `label(...)` strings instead of omitting segments with no bound keys.

## Proposed Fix

- Move the `if selected.count == 1` branch above `if listing.total > 0 && selected.count == listing.total` in `crates/strata-components/src/footer/count.rs:196-206`.
- In `crates/strata-app/src/footer/count.rs:204`, set `modified: None` unless `entry.modified_unix_seconds` is `MetadataValue::Known(_)`.
- In `crates/strata-app/src/shortcuts/data.rs:126-145`, build each hint segment individually and skip segments whose key label is empty (mirroring `crates/strata-components/src/footer/reference/mod.rs:81-95`).
- Add regression tests in `crates/strata-components/src/footer/tests.rs` and `crates/strata-app/src/shortcuts/tests.rs`.

## Resolution

- Moved `selected.count == 1` ahead of `listing.total > 0 && selected.count == listing.total` in `crates/strata-components/src/footer/count.rs` so selecting the sole item in a 1-item folder displays its name, size (for files), and modified date while preserving multi-item whole-listing summaries.
- Guarded unknown/unavailable modified timestamps in `crates/strata-app/src/footer/count.rs` (`MetadataValue::Known(_)` check) and em-dash placeholders in `crates/strata-components/src/footer/count.rs` so unknown dates omit the `" — {date}"` suffix instead of rendering `" — —"`.
- Replaced the fixed six-segment F1 bottom-note template with per-segment localized hints in `crates/strata-app/src/shortcuts/data.rs` and all 13 `data/locales/*.json` catalogs, skipping unbound commands and omitting the bottom note bar in `crates/strata-components/src/footer/reference/view.rs` when empty.
- Added behavioral regression tests in `crates/strata-components/src/footer/tests.rs`, `crates/strata-components/src/footer/reference/tests.rs`, `crates/strata-app/src/footer/tests.rs`, `crates/strata-app/src/shortcuts/data/tests.rs`, and `crates/strata-app/src/shortcuts/tests.rs`.
