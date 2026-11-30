---
id: BRW-NAV-09
title: "Back-history menu does not close on `Backspace` or support vim focus keys (`j`/`k`)"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/navigation/back-history]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-09: Back-history menu does not close on `Backspace` or support vim focus keys (`j`/`k`)

## Summary

When the Back-history menu is open in List or Icons view, pressing `Backspace` does not dismiss it and pressing `j`/`k` does not move keyboard focus between history entries. `main` installs a capture-phase key controller on the back-history popover supporting both behaviors (`lgse/strata#1977`), whereas `strata-next`'s generic `ContextMenu` key handler ignores them.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-nav` run on Rune `81d3d067`: after right-clicking `Back (Alt+←)`, focus landed on `menu-item#pane-history-item-back-0` (`d17`). Pressing `j` left focus unchanged on `pane-history-item-back-0`, and pressing `BackSpace` left `menu#pane-history-menu` open.
  - Source check: `crates/strata-app/src/pane_header/mod.rs:244-255` builds a standard `ContextMenu`, whose `menu_key` (`crates/strata-components/src/context_menu/view.rs:703-752`) handles only `Tab`/`Shift+Tab`/`Left`/`Right`/`Enter`/`Space` (plus Rune modal `Escape` and arrows).

## Reproduction Steps

1. In List (`Ctrl+3`) or Icons (`Ctrl+2`) view, visit several folders so Back has multiple entries.
2. Right-click `Back (Alt+←)` (or focus Back and press `Shift+F10` / `Menu`).
3. Send `{"key":"j"}` and query focus — focus stays on item 0.
4. Send `{"key":"BackSpace"}` and query tree — `menu#pane-history-menu` remains open.

## Expected vs Actual

- **Expected**: Pressing `j` / `k` moves focus down / up through back-history entries (respecting focus navigation rules, matching `SORT BY`), and pressing `Backspace` closes the back-history menu and returns focus (`lgse/strata#1977`).
- **Actual**: Both `j`/`k` and `Backspace` are ignored while the back-history menu is open.

## Root Cause

- `strata-next`: `crates/strata-app/src/pane_header/mod.rs:245-253` renders the back-history popup with `strata_components::ContextMenu`, and `menu_key` in `crates/strata-components/src/context_menu/view.rs:703-752` has no `Key::Backspace` dismissal and no `j`/`k` vim focus movement.
- `main` reference: `src/ui/browser/pane_header.rs:82-100, 163` (`install_menu_keys`).

## Proposed Fix

1. Add an opt-in key handler or builder option on `ContextMenu` (or wrap the back-history menu key handling in `crates/strata-app/src/pane_header/mod.rs`) so:
   - `Key::Backspace` (no modifiers) dismisses the back-history menu cleanly and restores focus.
   - `j` / `k` move focus to the next / previous menu item (respecting `tenxer_mode` / focus-navigation rules as in `main`'s `install_menu_keys`).
2. Add tests in `crates/strata-app/src/pane_header/tests.rs` opening the back-history menu, moving with `j`/`k`, and closing with `Backspace`.

## Resolution

- Added an opt-in `ContextMenu::before_keys` hook in `crates/strata-components/src/context_menu/` (`menu.rs`, `view.rs`) so callers can intercept keys before the menu's default key handler without leaking application keymap policy into `strata-components`.
- Wired `history_menu_key` via `ContextMenu::before_keys` in `crates/strata-app/src/pane_header/mod.rs`:
  - `BACKSPACE` (tolerating `Shift` and `Super`, matching `main`'s `install_menu_keys`) dismisses the back-history menu cleanly, clears held-press swallow state, returns focus via Rune's modal focus return, and consumes the key so it never triggers Back or Parent navigation.
  - `DOWN.alternates()` (`j`) and `UP.alternates()` (`k`) dispatch synthetic `Key::Down` / `Key::Up` events for focus navigation through history entries (and `LEFT.alternates()` / `RIGHT.alternates()` are consumed as no-ops), following the active keymap's structural arrow alternates.
- Added behavioral offscreen tests in `crates/strata-app/src/pane_header/tests.rs` (both List and Icons views, keyboard- and pointer-opened menus) and `crates/strata-components/src/context_menu/tests.rs`.
