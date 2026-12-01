---
id: QA2-SET-13
title: "Updates page displays duplicate `\"Checking for updates…\"` text in both title and subtitle while checking"
status: fixed
severity: P3
area: settings
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [app/updates, settings/preferences]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-SET-13: Updates page displays duplicate `"Checking for updates…"` text in both title and subtitle while checking

## Summary

While Settings → Updates is in `UpdatePhase::Checking`, the status row renders `"Checking for updates…"` verbatim as both the primary heading (`settings-update-status-title`) and the secondary detail line directly beneath it (`settings-update-status-text`), producing awkward stacked duplicate copy.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-set` Accessibility tree on Settings → Updates after toggling `Check for updates automatically` ON:
    ```text
    label#settings-update-status-title role="label" name="Checking for updates…" (356,116 164x20)
    label#settings-update-status-text role="label" name="Checking for updates…" (330,142 670x12)
    ```
  - Verified in `crates/strata-app/src/settings_dialog/updates/view.rs:300-303, 369`.

## Reproduction Steps

1. Launch Strata via `qa-drive.sh` or `qa-agent.sh`:
   ```json
   {"key":"ctrl+comma"}
   {"wait":{"dialog":"Settings"}}
   {"click":{"role":"button","name":"Updates"}}
   {"click":{"role":"toggle button","name":"Check for updates automatically"}}
   {"query":"tree"}
   ```
2. Observe `settings-update-status-title` and `settings-update-status-text` both read `"Checking for updates…"`.

## Expected vs Actual

- **Expected**: While checking for updates, the subtitle keeps the installed version string (`installed_version_status(...)`, e.g., `"Version 1.2.2"`) or a distinct secondary detail instead of repeating `"Checking for updates…"` verbatim below the identical heading.
- **Actual**: Both `status_presentation()` and `status_detail()` return `tr("Checking for updates…")`, displaying the exact same string twice stacked vertically.

## Root Cause

- `crates/strata-app/src/settings_dialog/updates/view.rs:300-303` (`status_presentation`): sets `title = tr("Checking for updates…")` for `UpdatePhase::Checking { .. }`.
- `crates/strata-app/src/settings_dialog/updates/view.rs:369` (`status_detail`): also returns `plain_status(look, tr("Checking for updates…"))` for `UpdatePhase::Checking { .. }` instead of `installed_version_status(...)`.

## Proposed Fix

1. In `status_detail()` (`crates/strata-app/src/settings_dialog/updates/view.rs:369`), render `installed_version_status(&installed_version(), build_kind(), method, managed)` (matching `UpdatePhase::Idle`) while `UpdatePhase::Checking { .. }` is active — or keep the title `"Check for updates"` and show `"Checking for updates…"` only in the detail line.
2. Add a unit test in `settings_dialog::updates` asserting that `status_presentation.title != status_detail` in `UpdatePhase::Checking`.

## Resolution

- Updated `status_detail()` in `crates/strata-app/src/settings_dialog/updates/view.rs` so `UpdatePhase::ResolvingMethod` and `UpdatePhase::Checking` render `installed_version_status(...)` (matching `UpdatePhase::Idle`) while `status_presentation()` displays `"Checking for updates…"`, eliminating the duplicate stacked copy.
- Added regression test `status_title_and_subtitle_stay_distinct_across_update_phases` in `crates/strata-app/src/settings_dialog/updates/tests.rs` verifying that `settings-update-status-title` and `settings-update-status-text` stay distinct across `UpdatePhase::Checking` (triggered via "Check now") and all other `UpdatePhase` variants.
