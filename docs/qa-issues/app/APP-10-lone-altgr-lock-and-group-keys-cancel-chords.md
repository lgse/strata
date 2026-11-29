---
id: APP-10
title: "Lone AltGr, CapsLock, NumLock, and ISO_Next_Group presses cancel armed 10xer chords"
status: open
severity: P1
area: app
source_pass: pass1
category: "Rune Bug"
feature_nodes: [app/keyboard-shortcuts, app/window/key-dispatch]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: ["anomalyco/rune#2844"]
consolidated_ids: []
---

# APP-10: Lone AltGr, CapsLock, NumLock, and ISO_Next_Group presses cancel armed 10xer chords

## Summary

Pressing a lone `AltGr` (`ISO_Level3_Shift`), `CapsLock`, `NumLock`, or layout-switch key (`ISO_Next_Group`) while a 10xer chord (`g`, `c`, `,`, `;`, `t`, `m`, `'`) is armed cancels the chord and flashes `"Unknown chord"`. On Strata's side, unknown modifiers map to `Key::VoidSymbol` (`is_modifier() == false`), and upstream Rune (`anomalyco/rune#2844`) currently drops `CapsLock`/`NumLock`/`AltGraph`/`GroupNext` from logical `KeyEvent`s while misreporting Linux `AltGr` as `Modifier::AltRight` with `mods.alt = true`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/commands/press.rs:217-229,244-258`: `modifier_key()` maps only 8 variants (`ShiftLeft..SuperRight`); anything else returns `of_nothing(held)` with `key: Key::VoidSymbol` and `typed: Typed::Nothing`, for which `press.is_modifier()` is `false`.
  - `crates/strata-app/src/tenxer/keys.rs:45-49`: `tenxer-keys` matches `Reads::Press(|press| !press.is_modifier())`, forwarding `VoidSymbol` into `chords::handle_armed_chord` (`tenxer/chords.rs:27-53`).
  - Upstream Rune `anomalyco/rune#2844` confirmed headless: `CapsLock`/`NumLock`/`AltGraph`/`GroupNext` are absent from `Key`/`Modifier`/`Mods`, and physical `AltRight` is misreported as `Modifier::AltRight` with `mods.alt = true`.

## Reproduction Steps

1. Enable 10xer mode (e.g., on a German/Swiss layout using `AltGr`, or any layout with `CapsLock`/`NumLock`/`ISO_Next_Group`).
2. Press a chord prefix such as `g` or `,` to arm a 10xer chord.
3. Press lone `AltGr`, `CapsLock`, `NumLock`, or `ISO_Next_Group` before pressing the chord step.
4. Observe the armed chord cancelling with `"Unknown chord"` (or `AltGr` being misreported with `mods.alt = true`).

## Expected vs Actual

- **Expected** (`main` `src/ui/keys.rs`, `lgse/strata#1885`): Lone modifier, lock, and group-switch presses (`ISO_Level3_Shift`, `ISO_Next_Group`, `Caps_Lock`, `Num_Lock`) are recognized as modifiers/non-steps and leave armed 10xer chords intact.
- **Actual**: Unknown modifiers become `Key::VoidSymbol` (`is_modifier() == false`), entering `handle_armed_chord` and cancelling the chord; upstream Rune also omits these keys from `Key`/`Modifier`/`Mods` and misreports Linux `AltGr` as `AltRight` (`anomalyco/rune#2844`).

## Root Cause

- **Strata side**: `crates/strata-app/src/commands/press.rs:217-229,244-258` (`modifier_key` / `of_nothing` / `of_modifier`) emits `Key::VoidSymbol` (`Typed::Nothing`) for unmapped modifiers, and `crates/strata-app/src/tenxer/keys.rs:45-49` only filters `!press.is_modifier()` without ignoring `Key::VoidSymbol` / `Typed::Nothing`.
- **Upstream Rune side (`anomalyco/rune#2844`)**: `crates/rune/src/input/key_table.rs:84-113` omits `NamedKey::{CapsLock, NumLock, AltGraph, ModeChange, GroupNext}`, and `crates/rune/src/runtime/input/modifier_keys.rs:33-46,75-97` maps physical `AltRight` unconditionally to `Modifier::AltRight` + `mods.alt = true`.

## Proposed Fix

- **Immediate Strata-side guard**: In `crates/strata-app/src/tenxer/keys.rs:47` (and `tenxer/chords.rs`), ignore `Key::VoidSymbol` / `Typed::Nothing` presses so unmapped modifier/group keys never cancel armed chords.
- **Full fix (depends on `anomalyco/rune#2844`)**: Once Rune exposes `AltGraph`/`CapsLock`/`NumLock`/`GroupNext` and stops fabricating `AltRight` + `mods.alt` for `AltGr`, map them in `commands/press.rs::modifier_key` so `press.is_modifier()` returns `true`.
- Add unit tests in `crates/strata-app/src/commands/press/tests.rs` and `crates/strata-app/src/tenxer/tests.rs` verifying `VoidSymbol`, `AltGr`, and `ISO_Next_Group` preserve armed chords.
