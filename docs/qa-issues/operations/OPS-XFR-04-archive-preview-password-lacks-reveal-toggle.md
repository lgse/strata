---
id: OPS-XFR-04
title: "Archive preview password field lacks show/hide password visibility toggle"
status: fixed
severity: P3
area: operations
source_pass: pass1
category: "Parity Gap"
feature_nodes: [operations/archives/preview]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-XFR-04: Archive preview password field lacks show/hide password visibility toggle

## Summary

The encrypted-archive password prompt inside the Archive Preview drawer renders a masked password input with no Show/Hide password reveal button. This regresses parity with `main` and is inconsistent with Strata's Extract, Compress, and Mount password fields, which all provide an explicit reveal toggle.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**: Reproduced live in `ver-ops-xfr` on Rune `81d3d067` by compressing `archives_test/secret.txt` into a header-encrypted `secret.txt.7z` and pressing `Return` in Columns view. AccessKit tree under `group#preview-archive-prompt`:
  ```text
  group#preview-archive-prompt-field role="panel" (867,446 192x28)
    group#value role="panel" (867,446 184x28)
      password-input#input role="password text" name="Password" [focused] (875,452 176x16)
  button#preview-archive-prompt-unlock role="button" name="Unlock" (1065,448 71x24)
  ```
  No show/hide toggle button exists. Verified in `crates/strata-components/src/viewers/archive/prompt.rs:12-27, 179-209`.

## Reproduction Steps

1. Place a header-encrypted `.7z` archive (e.g. `secret.txt.7z` created via **Compress…** → **7Z** → **Password protected**) in a folder.
2. In Columns view, select `secret.txt.7z` and press `Return` (or `Space`) to open the Archive Preview drawer:
   ```json
   {"select":{"entry":"secret.txt.7z","dir":"archives_test"}}
   {"key":"Return"}
   {"wait":{"preview":true},"message":"locked 7z preview"}
   {"query":"tree"}
   ```
3. Inspect the password input inside `group#preview-archive-prompt`.

## Expected vs Actual

- **Expected**: In `main` (`src/ui/preview/archive_view.rs:39-40`), the archive preview password field calls `password.set_show_peek_icon(true)` so users can toggle plaintext password visibility (matching Rune's Extract password dialog at `crates/strata-app/src/archive/view.rs:118-132`, Compress dialog at `crates/strata-app/src/compress/view.rs:236-256`, and Mount prompts at `crates/strata-components/src/mount_prompts/view.rs:315-334`).
- **Actual**: `ArchivePrompt` renders `TextInput::new(&self.state.edit).secure()` with no `revealed` toggle button.

## Root Cause

- `crates/strata-components/src/viewers/archive/prompt.rs:12-27` (`PromptState`) has no `revealed: bool` field and always initializes `TextEdit::new("").secure()`.
- `crates/strata-components/src/viewers/archive/prompt.rs:179-209` (`ArchivePrompt::controls`) unconditionally passes `.secure()` to `TextInput` and never renders an `Eye` / `EyeOff` reveal `IconButton` (and `PromptLabels` at lines `51-67` defines no localized `show_password` / `hide_password` labels).

## Proposed Fix

- Add `revealed: bool` to `PromptState` (syncing `self.edit.secure = !self.revealed`) and localized `show_password` / `hide_password` fields to `PromptLabels` in `crates/strata-components/src/viewers/archive/prompt.rs` (wired from `crates/strata-app/src/preview/labels.rs`).
- Render a focusable `IconButton` toggling `IconName::Eye` / `IconName::EyeOff` inside the password field container (matching `crates/strata-app/src/archive/view.rs:118-132`), and add a unit test in `crates/strata-components/src/viewers/archive/tests.rs`.

## Resolution

Added plaintext visibility toggle state (`revealed: bool`, syncing `TextEdit::set_revealed` while keeping `secure` protections enabled) and `show_password` / `hide_password` fields on `PromptLabels` in `crates/strata-components/src/viewers/archive/prompt.rs`, wired to the existing `"Show password"` / `"Hide password"` i18n keys in `crates/strata-app/src/preview/labels.rs`. Rendered a focusable trailing `IconButton` (`IconName::Eye` / `IconName::EyeOff`, `IconButton::help` for tooltip and accessible name without duplicate description, `.press_on_return()`) inside the password `TextInput`, and added behavioral tests in `crates/strata-components/src/viewers/archive/tests.rs` and `crates/strata-app/src/preview/archive/tests.rs`.
