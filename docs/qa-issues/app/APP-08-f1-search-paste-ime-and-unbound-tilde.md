---
id: APP-08
title: "Ctrl+V paste and Ctrl+Space IME switch are blocked in F1 search, and unbound ~ still closes panel"
status: fixed
severity: P1
area: app
source_pass: pass1
category: "Rune Bug"
feature_nodes: [app/shortcut-reference, app/keyboard-shortcuts]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# APP-08: Ctrl+V paste and Ctrl+Space IME switch are blocked in F1 search, and unbound ~ still closes panel

## Summary

The F1 Shortcut Reference search field blocks `Ctrl+V` (making clipboard paste impossible) and `Ctrl+Space` (blocking IME switching, regressing `lgse/strata#1714`) because its `edits()` allow-list omits `'v'` and rejects `Ctrl+Space`. Additionally, `panel_keys` unconditionally appends `~` to the F1 toggle keys in 10xer mode even when the user has unbound `~` from `shortcut_reference`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live on `ver-app` (Rune `81d3d067`): after `{"clipboard_set":"pasted_text"}`, opening F1 and sending `{"key":"ctrl+v"}` leaves `text-input#shortcuts-search` completely empty:
    `text-input#shortcuts-search role="text" name="Search actions or keys…" text="" [focused] (41,83 1118x20)`
  - Source verified in `crates/strata-components/src/footer/reference/keys.rs:215-228` (`"acxy".contains(*c)` omits `'v'`; `!(m.cmd || m.ctrl || m.logo)` rejects `Ctrl+Space`) and `crates/strata-app/src/shortcuts/data.rs:147-155` (unconditionally appends `ReferenceKeys::tenxer().toggle`).

## Reproduction Steps

1. Run via `qa-drive.sh`:
   ```json
   {"clipboard_set":"pasted_text"}
   {"key":"F1"}
   {"key":"ctrl+v"}
   {"query":"tree"}
   ```
2. Observe `text-input#shortcuts-search` remains `text=""` instead of `"pasted_text"`.
3. Press `Ctrl+Space` in the F1 search box with an IME configured; observe the key is swallowed instead of switching IME.
4. Enable 10xer mode, unbind `~` from `shortcut_reference` in Settings → Keyboard, open F1, and press `~`; observe F1 still closes.

## Expected vs Actual

- **Expected** (`main` `src/ui/shortcut_footer/reference_keys.rs:175-195`, `lgse/strata#1714`):
  - `Ctrl+V` pastes clipboard text into the F1 search field, and `Ctrl+Space` / IME-switch chords reach the input method.
  - Unbinding `~` from `shortcut_reference` stops `~` from closing F1 in 10xer mode.
- **Actual**:
  - `edits(ev)` returns `false` for `Ctrl+V` and `Ctrl+Space`, so `field_key` returns `!edits(ev) == true` and swallows them before `TextInput` sees them.
  - `panel_keys(true)` hardcodes `ReferenceKeys::tenxer().toggle` (`~`) regardless of user unbinds.

## Root Cause

- `crates/strata-components/src/footer/reference/keys.rs:106-119,215-228`:
  ```rust
  Key::Text(t) => !(m.cmd || m.ctrl || m.logo) && !(m.alt && t == " "),
  Key::Command(c) => !m.alt && !m.logo && (*c == 'z' || (!m.shift && "acxy".contains(*c))),
  ```
  `'v'` is omitted from `"acxy"`, and `Ctrl+Space` is rejected by `!(m.cmd || m.ctrl || m.logo)`.
- `crates/strata-app/src/shortcuts/data.rs:147-155`: `if tenxer` unconditionally appends `ReferenceKeys::tenxer().toggle` into `toggle` instead of deriving `toggle` strictly from `chords(REFERENCE)`.

## Proposed Fix

- In `crates/strata-components/src/footer/reference/keys.rs:215-228`, include `'v'` in `Key::Command` (and allow `Ctrl+Shift+V` / `Ctrl+Space` / IME-switching chords to pass through to `TextInput`, matching `lgse/strata#1714`'s block-leakage-only policy rather than a narrow allow-list).
- In `crates/strata-app/src/shortcuts/data.rs:147-155`, derive `toggle` strictly from `chords(REFERENCE)` (which already includes `~` in `Map::Tenxer` unless explicitly unbound).
- Add regression tests in `crates/strata-components/src/footer/tests.rs` and `crates/strata-app/src/shortcuts/tests.rs` for `Ctrl+V` paste, `Ctrl+Space`, and unbound `~`.

## Resolution

- Updated `crates/strata-components/src/footer/reference/keys.rs` so `edits()` allows `Ctrl+V` (`"acvxy"`), `Shift+Insert` (off macOS), and `Ctrl+Space` / `Ctrl+Shift+Space` IME switch chords through to the search `TextInput` (while still blocking `Alt+Space`, `Ctrl+Alt+Space`, `Super+Space`, and window shortcuts), and `field_key()` yields while IME composition is active.
- Updated `crates/strata-app/src/shortcuts/data.rs` so `panel_keys()` derives `toggle` strictly from `REFERENCE` bindings in the active map (only attaching the US `Shift+\`` layout fallback when `~` is still bound).
- Added behavioral regression tests in `crates/strata-components/src/footer/reference/tests.rs`, `crates/strata-app/src/shortcuts/data/tests.rs`, and `crates/strata-app/src/shortcuts/tests.rs`.
