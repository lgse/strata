---
id: QA2-APP-05
title: "Repeated backdrop clicks during dialog close animation leak through and activate underlying controls"
status: fixed
severity: P2
area: app
source_pass: pass2
category: "Rune Bug"
feature_nodes: [app/dialogs]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-APP-05: Repeated backdrop clicks during dialog close animation leak through and activate underlying controls

## Summary

When animations are enabled (`animations: true, reduced_motion: false`), clicking the modal backdrop once begins the dialog's ~200 ms exit transition, and any subsequent click on the fading backdrop during that transition passes straight through to underlying UI controls (e.g., clicking Sidebar `Home` and navigating the active tab away). This violates the modal close-animation safety contract (`features/app/dialogs.md` `#112`, `qa/sweeps/app.md`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live on `ver-app` (Rune `81d3d067`): opening `Permanently delete 1 item?` with animations on, clicking backdrop at `(50, 50)` (positioned over Sidebar `Home`), advancing `20 ms`, and clicking `(50, 50)` again causes the tab to navigate away from the fixture directory:
    `QA2-APP-05 dir: home dialog: None`
  - Source verified in `crates/strata-components/src/dialog/shell.rs:68,142-170`.

## Reproduction Steps

1. Run via `qa-drive.sh`:
   ```json
   {"env":{"animations":true,"reduced_motion":false}}
   {"select":{"entry":"todo.txt"}}
   {"key":"shift+Delete"}
   {"step_ms":{"ms":300,"frames":15}}
   {"click":{"window":true},"at":[50,50]}
   {"step_ms":20}
   {"click":{"window":true},"at":[50,50]}
   {"step_ms":{"ms":300,"frames":15}}
   {"query":"state"}
   ```
2. Observe that `directory` changed from the fixture folder to `"home"` because the second backdrop click leaked through the closing scrim onto Sidebar `Home`.

## Expected vs Actual

- **Expected** (`features/app/dialogs.md` `#112`, `qa/sweeps/app.md`): Clicking the backdrop repeatedly during the dialog's close animation must swallow all pointer events until the close animation completes — nothing underneath may activate or navigate.
- **Actual**: The first click flips `self.open` to `false`, causing `DialogShell::build` to return early and drop the interactive modal scrim immediately while Rune plays the inert exit transition; clicks arriving during the 200 ms fade hit underlying controls.

## Root Cause

- `crates/strata-components/src/dialog/shell.rs:68,142-170`:
  ```rust
  pub fn build(self, look: &Look, layer: &mut Vec<El>) {
      if !self.open {
          return;
      }
      ...
  ```
  As documented at line 68 (`"Closing plays the exit motion; the dialog is inert as it leaves."`), removing the modal element on the frame `self.open` turns `false` turns the fading backdrop into a Rune exiting ghost that does not intercept pointer hits, leaking clicks straight to the window underneath.

## Proposed Fix

- While a dialog's exit animation is in progress (or using a timed/transition-tracked closing shield on `DialogShell`), keep a full-window pointer-swallowing scrim mounted (without firing `on_dismiss` again) until the close animation finishes so rapid clicks on the fading backdrop cannot hit underlying controls.
- Add a regression test in `crates/strata-components/src/dialog/` with `animations = true` clicking the backdrop twice `20 ms` apart over an underlying button and asserting the underlying button receives zero presses.

## Resolution

- Added `ClosingShield` to `DialogShell` (wired around `Slot::Dialogs` in `crates/strata-app/src/shell/chrome.rs`, polled from `shell::poll`, and nested around stacked animated sub-dialogs inside `crates/strata-app/src/settings_dialog/mod.rs` so stacked sub-dialogs closing over instant `Settings` also shield Settings controls and outside clicks).
- Nothing is mounted at startup or for closed standalone dialogs (per-runtime tracking in `strata-components` only arms a shield once an animated dialog actually opens). While an animated dialog (`Scale` or `FadeOnly`) is open, the shield sits inert behind it (`opacity = 1.0`). On close, the modal unmounts immediately (restoring focus without delay) while the shield fades `1.0 -> 0.0` on the same `Spring::new(MOTION_SECONDS, 0.0)` curve as the backdrop, swallowing primary, secondary, middle, extra-button, and wheel input with `keeps_text_selection()` and `tx.live_only()`. Once `ClosingShield::poll` observes the presented shield drop to or below Rune's hit-test cutoff (`<= 0.001`) via `Tx::read_presented`, the shield disarms and unmounts cleanly from `Runtime::elements()`.
- Wrapped mounted closing shields in `strata_platform::dnd::pass_through` so in-window and external drag-and-drop hit-testing (`Pick::new().transparent(true)`) is never blocked while open modals remain opaque via their own `backdrop` and `<key>-layer`.
- Instant dialogs (`DialogShell::instant()`), disabled animations (`look.animations == false`), and reduced-motion frames (`!look.animations || frame.cx.is_reduced_motion()`) omit and disarm any closing shield immediately.
- Added behavioral regression tests in `crates/strata-components/src/dialog/tests.rs`, `crates/strata-app/src/dnd/tests.rs`, `crates/strata-app/src/trash/dialog/tests.rs`, and `crates/strata-app/src/settings_dialog/tests.rs`.
