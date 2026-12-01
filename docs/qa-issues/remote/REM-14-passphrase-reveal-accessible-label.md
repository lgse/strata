---
id: REM-14
title: "Passphrase reveal toggle accessible label says 'Show password'/'Hide password' instead of 'Show passphrase'/'Hide passphrase'"
status: fixed
severity: P3
area: remote
source_pass: pass1
category: "Parity Gap"
feature_nodes: [remote/file-providers/network-locations]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# REM-14: Passphrase reveal toggle accessible label says 'Show password'/'Hide password' instead of 'Show passphrase'/'Hide passphrase'

## Summary

On `"Passphrase required"` dialogs (such as SSH private key passphrase prompts when mounting SFTP locations), the visibility toggle button announces `"Show password"` / `"Hide password"` instead of `"Show passphrase"` / `"Hide passphrase"`. Although `strata-components`'s `MountLabels` already separates `show_passphrase` and `hide_passphrase`, `strata-app` overwrites both fields with the password strings.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-rem` session connecting over GVfs SFTP (`GIO_USE_VFS=gvfs`) to a disposable OpenSSH `sshd` with an encrypted `id_ed25519` client key (`Passphrase required` dialog):
    ```text
    dialog#mount-password-dialog role="dialog" name="Passphrase required" description="Authenticate to access this volume or location" (340,227 520x306)
      group#mount-password-secret-frame role="panel" (356,398 488x26)
        password-input#mount-password-secret role="password text" name="Passphrase" [focused] (362,400 452x22)
        button#mount-password-reveal role="button" name="Show password" (818,401 20x20)
    ```

## Reproduction Steps

1. Start `gvfsd` on a session bus and run an OpenSSH server accepting pubkey authentication with an encrypted local SSH client key (e.g. `ssh-keygen -t ed25519 -N "strata"`).
2. Launch Strata with `GIO_USE_VFS=gvfs` and navigate via `Ctrl+L` to `sftp://<user>@<host>:2222/<path>` so GVfs emits an `ask-password` prompt for the SSH key passphrase.
3. Inspect the accessibility tree via `{"query":"tree"}` on the `Passphrase required` dialog and check `button#mount-password-reveal`'s `name`.

## Expected vs Actual

- **Expected**: Matching `main` and `MountLabels::default()`, `button#mount-password-reveal` on a `Secret::Passphrase` dialog has accessible name `"Show passphrase"` (when masked) and `"Hide passphrase"` (when revealed).
- **Actual**: `button#mount-password-reveal` has accessible name `"Show password"` (and `"Hide password"` when revealed), disagreeing with the `"Passphrase required"` title and `"Passphrase"` field label.

## Root Cause

- `crates/strata-components/src/mount_prompts/labels.rs:68-69`: `MountLabels::default()` defines distinct `show_passphrase: "Show passphrase"` and `hide_passphrase: "Hide passphrase"`, and `MountPrompts` selects them for `Secret::Passphrase`.
- `crates/strata-app/src/mount_prompts/view.rs:67-70`: `translated_labels()` mistakenly overwrites both passphrase fields with the password translations:
  ```rust
  show_password: tr("Show password"),
  hide_password: tr("Hide password"),
  show_passphrase: tr("Show password"),
  hide_passphrase: tr("Hide password"),
  ```
- **Main reference**: `src/ui/browser/location/dialogs.rs:106-112,340-344`.

## Proposed Fix

1. Update `crates/strata-app/src/mount_prompts/view.rs:69-70` to:
   ```rust
   show_passphrase: tr("Show passphrase"),
   hide_passphrase: tr("Hide passphrase"),
   ```
   and ensure `"Show passphrase"` and `"Hide passphrase"` exist in the locale message catalogs.
2. Add an accessibility-tree assertion in `crates/strata-app/src/mount_prompts/tests.rs` on a `Secret::Passphrase` prompt verifying `button#mount-password-reveal` reports `"Show passphrase"` before toggling and `"Hide passphrase"` after toggling.

## Resolution

- Updated `translated_labels()` in `crates/strata-app/src/mount_prompts/view.rs` to pass `tr("Show passphrase")` and `tr("Hide passphrase")` for `show_passphrase` and `hide_passphrase` while keeping `show_password` / `hide_password` for password prompts.
- Added `"Show passphrase"` and `"Hide passphrase"` translations to all 13 locale catalogs under `data/locales/`.
- Added a behavioral accessibility regression test (`reveal_toggle_accessible_name_matches_passphrase_and_password_prompts`) in `crates/strata-app/src/mount_prompts/tests.rs` covering toggle labels for both `Secret::Passphrase` and `Secret::Password`.
