---
id: QA2-REM-02
title: "Every mutating action in Settings → Integrations yanks keyboard focus back to the 'General' nav button"
status: fixed
severity: P1
area: remote
source_pass: pass2
category: "Accessibility Bug"
feature_nodes: [remote/file-providers/integrations, settings/preferences, app/accessibility]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-REM-02: Every mutating action in Settings → Integrations yanks keyboard focus back to the 'General' nav button

## Summary

Every mutating action on Settings → Integrations—clicking `Install`, toggling an `Enabled` switch, clicking `Update` or `Remove` (including when opening an inline confirmation bar), or confirming a removal/replacement—evicts keyboard focus from the Integrations page and yanks it back to `button#settings-nav-general` (`"General"`) at the top of the left sidebar. For keyboard users, pressing `Enter` on `Remove` or `Update` opens the inline confirmation bar while silently focusing `"General"`, so pressing `Enter` again switches away from Integrations to General instead of interacting with the confirmation.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-rem` session on Settings → Integrations (`STRATA_INTEGRATION_CATALOG=/tmp/strata-qa-catalog`):
    - After `{"click":{"role":"toggle button","name":"Enable strayfile"}}`:
      ```text
      focus: button role="button" name="General"
      ```
    - After `{"click":{"role":"button","name":"Remove strayfile"}}` (inline confirmation bar `group#integration-strayfile-confirmation` visible):
      ```text
      focus: button role="button" name="General"
        group#integration-strayfile-confirmation role="panel" (330,412 780x52)
          button#integration-strayfile-cancel role="button" name="Cancel" (960,436 71x28)
          button#integration-strayfile-confirm role="button" name="Confirm removing strayfile" (1039,436 71x28)
      ```
    - After `{"click":{"role":"button","name":"Install KDE Connect"}}`:
      ```text
      focus: button role="button" name="General"
      ```

## Reproduction Steps

1. Launch Strata, open Settings (`{"key":"ctrl+comma"}`), and switch to `Integrations` (`{"click":{"role":"button","name":"Integrations"}}`).
2. Trigger any mutating control and query focus via `{"query":"tree"}`:
   - `{"click":{"role":"button","name":"Install KDE Connect"}}`
   - `{"click":{"role":"toggle button","name":"Enable KDE Connect"}}`
   - `{"click":{"role":"button","name":"Remove KDE Connect"}}`
   - Or click `Remove` on a manually installed / modified integration so the inline confirmation bar opens.
3. Observe `focus:` in the accessibility tree after each action.

## Expected vs Actual

- **Expected**:
  - Toggling an `Enabled` switch preserves or restores focus on that switch once the mutation finishes.
  - Opening an inline confirmation bar (`Remove` / `Update`) moves focus to the confirmation bar's safe control (`Cancel` or `Confirm`).
  - Completing `Install`, `Remove`, or `Cancel` keeps focus on a sensible in-page control (e.g., the newly installed row's switch, the row's `Remove`/`Update` button, a sibling row, or `Refresh`), never yanking focus out to `"General"` in the left navigation rail.
- **Actual**: Every single mutating action (and opening an inline confirmation bar) immediately jumps focus to `button#settings-nav-general` (`name="General"`).

## Root Cause

Two interacting mechanisms cause this focus eviction:

1. **Permanent `.autofocus()` on `opened_page` in Settings nav rail** (`crates/strata-app/src/settings_dialog/mod.rs:922-924`):
   ```rust
   if entry.id == app.settings_dialog.opened_page {
       btn = btn.autofocus();
   }
   ```
   When Settings opens on `PageId::General`, `button#settings-nav-general` retains `.autofocus()` on every subsequent frame even after navigating to `Integrations`. Whenever the currently focused element inside the Settings modal becomes disabled (`focusable(false)`) or unmounts, Rune's modal focus-recovery falls back to the modal's `.autofocus()` target—`settings-nav-general`.
2. **Integrations mutations disable/unmount the focused control without managing focus**:
   - `crates/strata-app/src/settings_dialog/integrations/installed.rs:128,201,226,244,289` and `catalog.rs:255`: Setting `state.busy.insert(id, token)` or `state.confirmations.insert(id, ...)` sets `locked = true`, disabling the clicked switch/button (`focusable(false)`) on the very next frame.
   - `crates/strata-app/src/settings_dialog/integrations/mod.rs:252-320` and `probe.rs:234-295`: None of `install_entry`, `set_enabled`, `request_update`, `request_remove`, `cancel_confirm`, `accept_confirm`, `finish_mutation`, or `apply_scan` calls `tx.focus(...)` or `tx.focus_when_shown(...)` to move focus to the confirmation bar or restore focus after the async mutation/rescan settles.

## Proposed Fix

1. **Inline confirmations (`request_update`, `request_remove`, `cancel_confirm`)**: Pass `tx: &mut Tx` into `request_update`, `request_remove`, and `cancel_confirm` (`crates/strata-app/src/settings_dialog/integrations/mod.rs` and `installed.rs`):
   - When opening a confirmation bar, call `tx.focus_when_shown(format!("integration-{id}-cancel"), true)`.
   - When cancelling a confirmation bar, call `tx.focus_when_shown(format!("integration-{id}-remove"), true)` (or `-update`).
2. **Async mutations (`install_entry`, `set_enabled`, `remove_entry`, `finish_mutation`, `apply_scan`)**: Track a pending post-mutation focus target in `IntegrationsState` (e.g., `integration-{id}-enabled` after toggle or install; sibling installed row or `integrations-refresh` after removal) and apply `tx.focus_when_shown(target, true)` in `finish_mutation` / `apply_scan` (passing `tx` via `later.then(|app, tx| ...)`).
3. **Settings nav `.autofocus()`** (`crates/strata-app/src/settings_dialog/mod.rs:922-924`): Avoid keeping `.autofocus()` pinned to `General` after the user switches pages (e.g., bind `.autofocus()` to `app.settings_dialog.page` or clear initial autofocus once opened) so transient disables on any Settings page never yank focus across pages to `"General"`.
4. Add keyboard-focus tests in `crates/strata-app/src/settings_dialog/integrations/tests.rs` asserting focus after toggle, install, opening confirmation, cancelling confirmation, and confirming removal.

## Resolution

- Bound Settings nav `.autofocus()` to the active `app.settings_dialog.page` (removing the stale `opened_page` field) so transient control disables never yank modal fallback focus across pages to `"General"`.
- Updated Integrations inline confirmations (`request_update`, `request_remove`, `cancel_confirm`) to move focus to `integration-{id}-cancel` on open and restore focus to `integration-{id}-update` / `integration-{id}-remove` on cancel while preserving keyboard focus-ring visibility.
- Tracked pending post-mutation focus targets in `IntegrationsState` across async install, toggle, update, and remove mutations so focus settles on `integration-{id}-enabled`, a remaining installed row's switch, the catalog `Install` button, or `integrations-refresh` (or the originating row control on error) without stealing focus if the user navigated away or focused another control in the meantime.
- Added offscreen focus regression tests in `crates/strata-app/src/settings_dialog/integrations/tests.rs`.
