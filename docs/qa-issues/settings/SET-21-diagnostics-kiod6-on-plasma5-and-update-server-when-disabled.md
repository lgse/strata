---
id: SET-21
title: "Diagnostics carries over two `main` bugs: `pkill -x kiod6` on Plasma 5 and Update server check when updater is disabled"
status: fixed
severity: P2
area: settings
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [settings/diagnostics]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# SET-21: Diagnostics carries over two `main` bugs: `pkill -x kiod6` on Plasma 5 and Update server check when updater is disabled

## Summary

Two documented `main` bugs in Settings → Diagnostics exist verbatim in `strata-next`:
1. When KDE's MTP daemon (`org.kde.kmtpd5`) conflicts with GVfs, Diagnostics always instructs the user to run `pkill -x kiod6`, even on KDE Plasma 5 sessions where the daemon binary is `kiod5`.
2. Diagnostics unconditionally contacts `api.github.com/rate_limit` (`UpdateServer` check) and reports a Problem on failure even when Strata is built with `STRATA_UPDATER=disabled` (`!updater_enabled()`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/settings_dialog/diagnostics/format.rs:151-153`: `Finding::KdeMtpConflict` hardcodes `"run pkill -x kiod6"` regardless of Plasma version or owning process name.
  - `crates/strata-app/src/settings_dialog/diagnostics/runner.rs:225-227`: `network_checks()` unconditionally calls `update_server(update_check::test_connection())` without checking `updater_enabled()`.

## Reproduction Steps

1. **Plasma 5 `kiod6` advice**: On a KDE Plasma 5 session (`KDE_SESSION_VERSION=5`) with `org.kde.kmtpd5` owned/activatable by `kiod5`, open Settings → Diagnostics and run checks. Inspect the `Phones (MTP)` finding text — it says `run pkill -x kiod6`, which kills nothing on Plasma 5.
2. **Updater disabled network check**: Build Strata with `STRATA_UPDATER=disabled` (e.g., distro package build), disconnect network access, open Settings → Diagnostics, and run checks. Observe that Diagnostics still probes `api.github.com/rate_limit` and flags `Update server` as a Problem even though in-app updates are disabled in that build.

## Expected vs Actual

- **Expected**:
  1. `Finding::KdeMtpConflict` recommends `pkill -x kiod5` on Plasma 5 (or dynamically names the process owning `org.kde.kmtpd5`) and `pkill -x kiod6` on Plasma 6 (`lgse/strata#2523`).
  2. When `!updater_enabled()`, Diagnostics skips or marks `UpdateServer` informational/omitted instead of probing GitHub and raising a Problem (`lgse/strata#1934`).
- **Actual**: `kiod6` is hardcoded for all Plasma sessions, and `UpdateServer` always contacts GitHub regardless of `updater_enabled()`.

## Root Cause

- `crates/strata-app/src/settings_dialog/diagnostics/format.rs:151-153`: static string `"run pkill -x kiod6"` in `Finding::KdeMtpConflict`.
- `crates/strata-app/src/settings_dialog/diagnostics/runner.rs:225-227`: `network_checks()` calls `update_server(update_check::test_connection())` unconditionally.
- `main` reference: `src/services/diagnostics.rs`, `src/ui/settings/diagnostics.rs` (`lgse/strata#2523`, `lgse/strata#1934`).

## Proposed Fix

1. Detect `KDE_SESSION_VERSION == "5"` (or inspect the owning process of `org.kde.kmtpd5` via D-Bus `GetConnectionUnixProcessID` / `/proc/<pid>/comm`) and carry the daemon name (`"kiod5"` vs `"kiod6"`) in `Finding::KdeMtpConflict`.
2. Guard `network_checks()` (`crates/strata-app/src/settings_dialog/diagnostics/runner.rs:225-227`) on `updater_enabled()`, omitting the `UpdateServer` check (or marking it informational/not-applicable) when compiled with `STRATA_UPDATER=disabled`.
3. Add unit tests for Plasma 5 vs Plasma 6 MTP conflict formatting and `!updater_enabled()` diagnostics execution.

## Resolution

- Resolved the KDE MTP daemon process name dynamically via D-Bus `GetConnectionUnixProcessID` + `/proc/<pid>/comm` when `org.kde.kmtpd5` is active, falling back to `kiod5` when `KDE_SESSION_VERSION == "5"` and `kiod6` otherwise. Parameterized `Finding::KdeMtpConflict { daemon }` and localized `pkill -x %{daemon}` across all 13 `data/locales/messages/*.json` catalogs.
- Guarded `CheckId::UpdateServer` on `updater_enabled()` across `runner.rs`, `diagnostics.rs`, `checks.rs`, and `view.rs` so builds with `STRATA_UPDATER=disabled` never contact `api.github.com/rate_limit` and omit `UpdateServer` cleanly from results, UI rows, the header description, and copied reports.
- Added behavioral tests in `crates/strata-app/src/settings_dialog/diagnostics/tests.rs` covering Plasma 5/6/active-owner daemon resolution and formatting across all locales, skipped network probing, and end-to-end omission of `UpdateServer` when the updater is disabled.
