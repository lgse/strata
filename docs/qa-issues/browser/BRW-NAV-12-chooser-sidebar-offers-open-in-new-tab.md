---
id: BRW-NAV-12
title: "File chooser sidebar context menus erroneously offer \"Open in New Tab\" on places and pins"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Rune Bug"
feature_nodes: [browser/sidebar]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-12: File chooser sidebar context menus erroneously offer "Open in New Tab" on places and pins

## Summary

In the portal file chooser, right-clicking any built-in place (`Home`, `Documents`, `Desktop`, etc.) or pinned folder in the sidebar erroneously shows an `"Open in New Tab"` menu item (and section divider) that does nothing when clicked. Although `device_rows()` checks `!chooser`, `rows()` for places and pins unconditionally prepends `OPEN_IN_TAB`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/sidebar/menu.rs:90-108` (`rows`) and `:191-203` (`open`):
  - `device_rows(info, chooser)` at lines `110-128` checks `if !chooser && info.root.is_some()` before adding `OPEN_IN_TAB`.
  - `rows(row, trash)` at lines `90-108` takes no `chooser: bool` parameter and unconditionally returns `vec![vec![OPEN_IN_TAB], actions]` (and `vec![vec![OPEN_IN_TAB], vec![UNPIN, PROPERTIES]]` for Trash).

## Reproduction Steps

1. Open Strata in portal file chooser mode (`strata --portal` or chooser test host).
2. Right-click `Home`, `Documents`, or any pinned folder in the sidebar.
3. Observe `"Open in New Tab"` at the top of the context menu and click it.

## Expected vs Actual

- **Expected**: Per `browser/sidebar` (`lgse/strata#1831`), sidebar rows in the file chooser offer no `"Open in New Tab"` action (and no stray leading separator).
- **Actual**: Built-in places and pinned folders show `"Open in New Tab"` in the file chooser, which silently does nothing when activated.

## Root Cause

- `strata-next`: `crates/strata-app/src/sidebar/menu.rs:90-108` (`rows`) lacks a `chooser: bool` parameter and unconditionally prepends `vec![OPEN_IN_TAB]`, and `open()` at `sidebar/menu.rs:191-203` does not pass `app.browser.is_chooser_mode()` to `rows()`.
- `main` reference: `src/ui/window/sidebar_context_menu.rs` (`lgse/strata#1831`).

## Proposed Fix

1. Add `chooser: bool` to `rows()` (and `model()` if applicable) in `crates/strata-app/src/sidebar/menu.rs:90-108`, prepending `vec![OPEN_IN_TAB]` only when `!chooser`.
2. Pass `app.browser.is_chooser_mode()` from `open()` (`sidebar/menu.rs:191-203`).
3. Add a unit test in `crates/strata-app/src/sidebar/tests.rs` asserting `rows(..., chooser = true)` omits `OPEN_IN_TAB` for places and pins while `chooser = false` includes it.

## Resolution

Updated `rows()` and `model()` in `crates/strata-app/src/sidebar/menu.rs` to accept `chooser: bool`, prepending the `OPEN_IN_TAB` section only when `!chooser` (avoiding any stray leading section/separator), and passed `app.browser.is_chooser_mode()` from both `open()` and `contents_changed()`. Added unit and offscreen behavioral tests in `crates/strata-app/src/sidebar/tests.rs` and `crates/strata-app/src/sidebar/menu/tests.rs` covering places, Trash, pins, and devices in both browser mode and file chooser mode.
