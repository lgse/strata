---
id: INT-DSK-18
title: "Settings `Complete setup` silently discards portal/D-Bus reload warnings (`lgse/strata#1876`)"
status: fixed
severity: P2
area: integration
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [integration/portal-file-chooser/setup]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# INT-DSK-18: Settings `Complete setup` silently discards portal/D-Bus reload warnings (`lgse/strata#1876`)

## Summary

When clicking **Complete setup** in Settings → General → **System file manager**, any portal/D-Bus reload warning returned by `portal_setup::install()` (such as when `xdg-desktop-portal` cannot be reloaded or the bus times out) is silently discarded instead of displaying a restart/logout notice. This known bug from `main` (`lgse/strata#1876`) remains present on `strata-next` even though `strata-desktop` now provides `PortalInstallOutcome { config, restart_needed }`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Verified in `crates/strata-app/src/settings_dialog/desktop_integration/mod.rs:237-260`: `PortalPair::apply_work` still has `ApplyOutput = ()` and executes `portal_setup::install()?;` at line `245`, discarding the returned report, while `PortalPair::apply_notice` (lines `255-259`) only emits a message on `Err`. Meanwhile, `crates/strata-desktop/src/portal_setup.rs:45-100` already exposes `portal_setup::install_outcome()` returning `PortalInstallOutcome { config, restart_needed }` (used in `portal_offer.rs:235`), and `UdiskieStatus::apply_notice` right below (`desktop_integration/mod.rs:297-304`) already models `MessageKind::RestartNotice`.
  - Confirmed live in QA session `ver-int-dsk` (`--bus`, private session bus without `xdg-desktop-portal` running) on Rune `81d3d067` (and in Pass 2 `qa2-int-dsk`): clicking **Complete setup** updated `status#settings-desktop-indicator-dialogs` to `"Open and Save dialogs: Configured"` with zero portal-reload / log-out notice, whereas CLI `strata --install-portal` prints `"Could not reload every portal service. Ensure xdg-desktop-portal is installed, then log out and back in before testing."`.

## Reproduction Steps

1. Start Strata on a session where `xdg-desktop-portal` is not running or cannot be reloaded (`"$QA" ver-int-dsk start --bus`).
2. Open Settings (`Ctrl+,`), stay on **General**, and scroll to **DESKTOP INTEGRATION** → **System file manager**.
3. Click **Complete setup** (`button#settings-desktop-complete`).
4. Inspect `group#settings-search-row-desktop` after the operation completes.
5. Observe that **Open and Save dialogs** transitions to `Configured` with no restart/logout warning about portal reload failure.

## Expected vs Actual

- **Expected**: When portal service reload fails or times out during **Complete setup**, Settings displays an inline `MessageKind::RestartNotice` warning instructing the user to ensure `xdg-desktop-portal` is installed and log out and back in before testing (matching `--install-portal` CLI behavior and fixing `lgse/strata#1876`).
- **Actual**: `PortalPair::apply_work` (`desktop_integration/mod.rs:245`) calls `portal_setup::install()?;` and discards the `Ok` report, so Settings never surfaces the restart notice.

## Root Cause

- `crates/strata-app/src/settings_dialog/desktop_integration/mod.rs:237-260`:
  ```rust
  fn apply_work(state: &DesktopIntegrationState, enable: bool) -> BlockingWork<()> {
      ...
      Box::new(move || {
          if enable {
              portal_setup::install()?;
              portal_setup::install_file_manager()?;
          } else {
              portal_setup::uninstall_file_manager()?;
              portal_setup::uninstall()?;
          }
          Ok(())
      })
  }
  ```
- `crates/strata-desktop/src/portal_setup.rs:45-106` already implements `portal_setup::install_outcome()` returning `PortalInstallOutcome { config, restart_needed }`, which `PortalPair` ignores.
- `main` reference: `src/ui/portal_preferences.rs:258-267` (upstream `lgse/strata#1876`).

## Proposed Fix

- Change `PortalPair::ApplyOutput` in `crates/strata-app/src/settings_dialog/desktop_integration/mod.rs` from `()` to `bool` (`restart_needed`, or a small `PortalChange` struct).
- In `PortalPair::apply_work`, call `let outcome = portal_setup::install_outcome()?;` when `enable` is true (and capture reload failure on `uninstall` if applicable), returning `Ok(outcome.restart_needed)`.
- In `PortalPair::apply_notice`, emit `Some(InlineMessage::new(tr(PORTAL_RESTART_WARNING), MessageKind::RestartNotice))` when `Ok(true)` (mirroring `UdiskieStatus::apply_notice` at lines `297-304`).
- Add a unit test in `crates/strata-app/src/settings_dialog/desktop_integration/tests.rs` simulating `restart_needed == true` and asserting the inline `RestartNotice` message is rendered.

## Resolution

- Exposed `portal_setup::PORTAL_RESTART_WARNING` and `portal_setup::uninstall_outcome()` (`PortalUninstallOutcome`) alongside `portal_setup::install_outcome()` in `crates/strata-desktop/src/portal_setup.rs`.
- Changed `PortalPair::ApplyOutput` in `crates/strata-app/src/settings_dialog/desktop_integration/mod.rs` from `()` to `bool` (`restart_needed`), calling `install_outcome()` / `uninstall_outcome()` in `PortalPair::apply_work` and emitting `InlineMessage::new(tr(portal_setup::PORTAL_RESTART_WARNING), MessageKind::RestartNotice)` in `PortalPair::apply_notice` when `Ok(true)`.
- Added unit and hosted Settings tests in `crates/strata-app/src/settings_dialog/desktop_integration/tests.rs` and `crates/strata-desktop/src/portal_setup/tests.rs`.
