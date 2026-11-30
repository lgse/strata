---
id: INT-DSK-14
title: "`portal_offer.rs` re-introduces the removed first-run portal offer popup (and only configures the portal)"
status: fixed
severity: P2
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/portal-file-chooser/setup]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# INT-DSK-14: `portal_offer.rs` re-introduces the removed first-run portal offer popup (and only configures the portal)

## Summary

`strata-next` re-introduces the first-run `"Use Strata as your file chooser?"` modal dialog that `main` intentionally removed in `lgse/strata#947` in favor of the unified Settings → General → **System file manager** status list. On every fresh normal launch where `$XDG_CONFIG_HOME/strata/portal-opt-in-v1` is absent, a modal dialog pops up 2 seconds after startup, and accepting it installs only the FileChooser portal while leaving `inode/directory`, `FileManager1`, and Omarchy shortcuts unconfigured.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/host/windowed.rs:216-222, 309-311` and `crates/strata-app/src/portal_offer.rs:116-250`: `host/windowed.rs:217` computes `offer_portal = crate::portal_offer::eligible_initial(&initial)` for `Plain`, `Present`, `Argument`, and `Reveal` launches, and `init_window` calls `crate::portal_offer::arm(&mut app)` at line `310`. Accepting the dialog (`portal_offer.rs:235`) invokes only `portal_setup::install_outcome()`, skipping `portal_setup::install_file_manager()`.

## Reproduction Steps

1. Start Strata normally (outside `--qa` / `--portal` / `--unlock-volume`, and without `STRATA_INTEGRATIONS=package`) in a fresh `$XDG_CONFIG_HOME` where `$XDG_CONFIG_HOME/strata/portal-opt-in-v1` does not exist and portal setup is not yet installed.
2. Wait 2 seconds after the browser window becomes active.
3. Observe that an unsolicited `"Use Strata as your file chooser?"` modal dialog appears.
4. Click to accept the dialog, then open Settings → General → **System file manager** and observe that **Open and Save dialogs** is configured while **Opening folders** and **Reveal in File Manager** remain unconfigured.

## Expected vs Actual

- **Expected**: On `main` (`lgse/strata#947`, `src/ui/portal_preferences.rs`, `crates/strata-desktop/src/portal_setup.rs:653` where `take_prompt_offer_at` is `#[cfg(test)]` only), no first-run portal offer popup interrupts launch; desktop integration setup lives in Settings → General → **System file manager** and configures portal dialogs, `inode/directory`, `FileManager1`, and Omarchy shortcuts together.
- **Actual**: `portal_offer.rs` arms a 2-second first-run popup on normal browser launches (`host/windowed.rs:217, 309-310`) and calls only `portal_setup::install_outcome()` (`portal_offer.rs:235`), leaving desktop integration half-configured.

## Root Cause

- `crates/strata-app/src/portal_offer.rs:116-250` was carried forward from pre-`#947` code and wired into `crates/strata-app/src/host/windowed.rs:217, 309-311`.
- `crates/strata-desktop/src/portal_setup.rs:684-690` still exposes `take_prompt_offer()` outside `#[cfg(test)]` to feed `portal_offer.rs:184`.
- `main` reference: `src/ui/portal_preferences.rs`, `crates/strata-desktop/src/portal_setup.rs:653` (`#[cfg(test)]`).

## Proposed Fix

- Confirm product intent with maintainers; to restore `main` (`lgse/strata#947`) parity, remove the first-run popup in `crates/strata-app/src/portal_offer.rs` (keeping only the shared `SetupLock` concurrency primitive used by Settings desktop integration) and remove the `offer_portal` / `portal_offer::arm` wiring from `crates/strata-app/src/host/windowed.rs`.
- If a first-run prompt is intentionally retained instead, update `portal_offer.rs:235` to run the full combined setup (`portal_setup::install_outcome()?` + `portal_setup::install_file_manager()?`) and document the behavior change explicitly.
- Add a startup test confirming fresh normal launches do not pop a modal dialog after 2 seconds (or, if retained, configure all three desktop integration indicators).

## Resolution

Restored `upstream/main` (`lgse/strata#947`) parity by removing the first-run portal offer popup and timer (`crates/strata-app/src/portal_offer.rs`, `PortalOffer` part registration in `crates/strata-app/src/lib.rs`, `offer_portal` / `portal_offer::arm` wiring in `crates/strata-app/src/host/windowed.rs`, and the 5 popup-only locale strings across all 13 `data/locales/*.json` catalogs). Moved the shared `SetupLock` concurrency primitive into `crates/strata-app/src/settings_dialog/desktop_integration/mod.rs`, removed `take_prompt_offer()` and restored `#[cfg(test)]` on `take_prompt_offer_at` in `crates/strata-desktop/src/portal_setup.rs`, and added a startup regression test in `crates/strata-app/src/host/windowed/tests.rs` verifying fresh normal launches do not open a modal dialog or write `portal-opt-in-v1`.
