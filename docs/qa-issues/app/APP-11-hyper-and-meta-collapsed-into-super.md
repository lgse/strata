---
id: APP-11
title: "Hyper and Meta modifiers are collapsed into Super and break shortcuts"
status: blocked-upstream
severity: P2
area: app
source_pass: pass1
category: "Parity Gap"
feature_nodes: [app/keyboard-shortcuts]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: ["anomalyco/rune#2852"]
consolidated_ids: []
---

# APP-11: Hyper and Meta modifiers are collapsed into Super and break shortcuts

## Summary

Holding `Hyper` or `Meta` while pressing a Strata shortcut (such as `Ctrl+1` or `Page Down`) prevents the shortcut from matching on `strata-next`. Rune collapses `Super`, `Hyper`, and `Meta` into a single `Mods::logo` bit, which Strata translates to `Modifiers::SUPER_MASK`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/commands/press.rs:155-162` sets `held.set(Modifiers::SUPER_MASK, mods.logo)`.
  - `crates/strata-app/src/commands/press/tests.rs:300-301` explicitly documents: `// Rune's one flag for Super, Hyper and Meta is read as Super, which no binding ignores`.
  - Upstream Rune `anomalyco/rune#2852` verified headless: `Mods` only exposes `{shift, cmd, alt, ctrl, logo}`, `Chord::parse("meta+a") == Chord::parse("super+a")`, `Chord::parse("hyper+a")` returns `Err`, and vendored winit's `xkb/state.rs` collapses `Mod4` into `ModifiersState::SUPER` while dropping `Mod3`.

## Reproduction Steps

1. Configure a Linux X11/Wayland layout mapping `Hyper` or `Meta` (e.g., `xmodmap` / `caps:hyper` or `Mod4` Hyper/Meta).
2. Hold `Hyper` or `Meta` and press `Ctrl+1` or `Page Down` inside Strata.
3. Observe that `Mods::logo` is set (on `Mod4`), causing `press.rs:160` to set `Modifiers::SUPER_MASK`, so the shortcut fails to match (or `Hyper` on `Mod3` cannot be distinguished/bound).

## Expected vs Actual

- **Expected** (`main` `src/ui/keys.rs`, `lgse/strata#1576`): `SHORTCUT_MODIFIERS` compares `Control | Alt | Shift | Super` and excludes `HYPER_MASK` and `META_MASK`, so holding `Hyper` or `Meta` does not break plain shortcuts.
- **Actual**: Rune's single `Mods::logo` bit conflates `Super`, `Hyper`, and `Meta` into `Modifiers::SUPER_MASK`, breaking shortcuts pressed with `Hyper` or `Meta` held.

## Root Cause

- **Upstream Rune (`anomalyco/rune#2852`)**: `crates/rune-edit/src/keys.rs:58-67` (`Mods`) has no separate `hyper`/`meta` bits, and vendored winit (`vendor/winit/src/platform_impl/linux/common/xkb/state.rs:127-134`) only reads `XKB_MOD_NAME_LOGO` (`Mod4`).
- **Strata**: `crates/strata-app/src/commands/press.rs:155-162` (`held`) has no choice but to map `mods.logo` to `Modifiers::SUPER_MASK`.

## Proposed Fix

- Blocked on `anomalyco/rune#2852` exposing distinct `Super`, `Hyper`, and `Meta` modifier state on Linux (reading XKB virtual modifiers / `Mod3` vs `Mod4`).
- Once `anomalyco/rune#2852` lands, update `crates/strata-app/src/commands/press.rs:155-162` so `Modifiers::SUPER_MASK` is set only for `Super` (not `Hyper`/`Meta`), and remove the caveat in `commands/press/tests.rs:300-301`.
- Verify with the `app/keyboard-shortcuts` `xmodmap` Hyper/Meta probe.
