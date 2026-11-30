---
id: QA2-REM-01
title: "Mount authentication and passphrase dialogs make the Show/Hide password toggle unreachable by keyboard"
status: fixed
severity: P2
area: remote
source_pass: pass2
category: "Accessibility Bug"
feature_nodes: [remote/file-providers/network-locations, devices/volumes/encrypted, app/accessibility]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-REM-01: Mount authentication and passphrase dialogs make the Show/Hide password toggle unreachable by keyboard

## Summary

In `Authentication required` and `Passphrase required` mount dialogs (used for SFTP/SMB credentials and encrypted volume passphrases), the eye visibility toggle (`button#mount-password-reveal`) explicitly sets `.focusable(false).no_focus_ring()`. Pressing `Tab` from the secret input skips the toggle completely, preventing keyboard-only and screen-reader users from revealing or checking a typed password or passphrase.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-rem` session over GVfs SFTP (`Authentication required` dialog):
    - Initial focus:
      ```text
      focus: password-input role="password text" name="Password"
        group#mount-password-secret-frame role="panel" (356,412 488x26)
          password-input#mount-password-secret role="password text" name="Password" [focused] (362,414 452x22)
          button#mount-password-reveal role="button" name="Show password" (818,416 20x20)
        radio-group#mount-password-remember role="filler" name="Password storage" (356,468 488x32)
          radio-button#segment0 role="radio button" name="Don't remember" (358,470 161x28)
      ```
    - Immediately after `{"key":"Tab"}`:
      ```text
      focus: radio-button role="radio button" name="Don't remember"
        button#mount-password-reveal role="button" name="Show password" (818,416 20x20)
        radio-button#segment0 role="radio button" name="Don't remember" [focused] (358,470 161x28)
      ```

## Reproduction Steps

1. Trigger any `MountRequest::Password` prompt (e.g., connect to an SFTP server via `Ctrl+L` → `sftp://<user>@<host>:2222/<path>` with `GIO_USE_VFS=gvfs`, or unlock an encrypted volume).
2. Confirm initial focus is on `password-input#mount-password-secret`.
3. Send `{"key":"Tab"}` and query the tree via `{"query":"tree"}`.
4. Observe that focus skips `button#mount-password-reveal` and lands directly on `radio-button#segment0` (`"Don't remember"`).

## Expected vs Actual

- **Expected**: `button#mount-password-reveal` is keyboard-focusable in the dialog's `Tab` / `Shift+Tab` cycle with a visible focus ring, and pressing `Space`/`Return` toggles visibility while keeping the button usable without a pointer.
- **Actual**: `button#mount-password-reveal` is completely unreachable via keyboard navigation (`Tab` jumps straight from the password field to the `"Don't remember"` radio button).

## Root Cause

- `crates/strata-components/src/mount_prompts/view.rs:317-336`: `MountPrompts::field` constructs the reveal `IconButton` and explicitly strips keyboard focusability and focus ring:
  ```rust
  .build(&look.accent_icon_kit())
  .focusable(false)
  .no_focus_ring()
  .key(format!("{dk}-reveal"))
  ```

## Proposed Fix

1. Remove `.focusable(false)` and `.no_focus_ring()` from `crates/strata-components/src/mount_prompts/view.rs:333-334` (preserving disabled non-focusability via `.disabled(disabled)` already set on line `326`), and ensure the reveal toggle renders an appropriate visible focus ring and activates on `Space` (while keeping `Return` submitting the default button or activating the focused reveal button cleanly per dialog key routing).
2. Add a keyboard-tabbing test in `crates/strata-components/src/mount_prompts/` verifying `Tab` moves from `{dk}-secret` to `{dk}-reveal` and toggling reveals/hides the secret.

## Resolution

- Removed `.focusable(false)` and `.no_focus_ring()` from `{dk}-reveal` in `crates/strata-components/src/mount_prompts/view.rs`, adding a keyboard-only `.focus_ring(2.0, 0.0, kit.c.border_focus)` and `.press_on_return()` so `Tab` / `Shift+Tab` reaches the toggle (while disabled state still excludes it when Anonymous is selected) and `Space` / `Return` toggle visibility without submitting the dialog.
- Applied the same keyboard focusability, focus ring, and Return activation (`buttons::on_return`) to the archive Extract password reveal button (`crates/strata-app/src/archive/view.rs`) and Compress password reveal buttons (`crates/strata-app/src/compress/view.rs`).
- Added behavioral keyboard tests in `crates/strata-components/src/mount_prompts/tests.rs`, `crates/strata-app/src/archive/tests.rs`, and `crates/strata-app/src/compress/tests.rs` verifying `Tab` focus with visible focus ring, `Space` / `Return` toggling without dialog submission, and `Return` in the secret field still submitting cleanly.
