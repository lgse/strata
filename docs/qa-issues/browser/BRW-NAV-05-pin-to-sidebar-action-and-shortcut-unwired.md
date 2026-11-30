---
id: BRW-NAV-05
title: "Pinning folders via context menu (\"Pin to sidebar\") and default-keymap `p` shortcut is completely unwired"
status: fixed
severity: P1
area: browser
source_pass: pass1
category: "Rune Bug"
feature_nodes: [browser/sidebar/pins, browser/context-menu]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-05: Pinning folders via context menu ("Pin to sidebar") and default-keymap `p` shortcut is completely unwired

## Summary

Both the `"Pin to sidebar"` folder context-menu entry and the default-keymap `p` (`PIN`) shortcut are complete silent no-ops. Although the command ID `"pin"`, default binding, shortcut reference entry, keyboard remapping label, and context-menu row all exist, no part registers `Action::new("pin", ...)` anywhere in `crates/strata-app`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-nav` run on Rune `81d3d067`: right-clicking `archive` showed `"Pin to sidebar"` in the context menu; clicking `{"role":"menu item","name":"Pin to sidebar"}` produced zero `sidebar-pin-*` entries. Focusing `archive` and pressing `p` also produced zero `sidebar-pin-*` entries.
  - Source check: `rg -n 'Action::new\("pin"' crates/strata-app/src/` returns zero matches, while `crates/strata-desktop/src/keys/bindings/window.rs:90` defines `PIN: Command "pin" = Binding::plain(Key::p)` and `crates/strata-app/src/menus.rs:650, 833` renders `PIN` unconditionally on every folder row (without checking whether the folder is already pinned, a standard place, or inside Trash).

## Reproduction Steps

1. Start a live QA session:
   ```bash
   STRATA_QA_REPO=/home/wmfeht/dev/strata-next "$QA" ver-brw-nav start --tree '{"archive":{"old.txt":"old\n"}}'
   ```
2. Right-click `archive` and click `"Pin to sidebar"`:
   ```bash
   "$QA" ver-brw-nav send '{"click":{"entry":"archive"},"button":3}'
   "$QA" ver-brw-nav send '{"click":{"role":"menu item","name":"Pin to sidebar"}}' '{"wait_ms":200}'
   "$QA" ver-brw-nav send '{"query":"tree"}' | jq -r .result | grep "sidebar-pin-"
   ```
3. Focus `archive` in the file listing (Default keymap, Type to search off) and press `p`:
   ```bash
   "$QA" ver-brw-nav send '{"click":{"entry":"archive"}}' '{"key":"p"}' '{"wait_ms":200}'
   "$QA" ver-brw-nav send '{"query":"tree"}' | jq -r .result | grep "sidebar-pin-"
   ```

## Expected vs Actual

- **Expected**: Clicking `"Pin to sidebar"` or pressing `p` on an unpinned non-standard folder outside Trash appends it to `$XDG_CONFIG_HOME/gtk-3.0/bookmarks` and adds a `PINNED` row in the sidebar; the context menu hides `"Pin to sidebar"` when the folder is already pinned, a standard place, or in Trash (`lgse/strata#230`, `#457`, `#1576`, `#1885`).
- **Actual**: Both `"Pin to sidebar"` and `p` silently do nothing, and `"Pin to sidebar"` is shown unconditionally on all folders regardless of pin state.

## Root Cause

- `strata-next`:
  - `crates/strata-desktop/src/keys/bindings/window.rs:90` declares `PIN: Command "pin"`.
  - `crates/strata-app/src/menus.rs:650, 833` emits `Row("pin", "Pin to sidebar", ...)` unconditionally for folders and dispatches `commands::run(app, "pin", ...)` (`menus.rs:387`).
  - No `Part` in `crates/strata-app/src/` registers `Action::new("pin", ...)`, so `commands::run` is a silent no-op and `p` is unhandled.
- `main` reference: `src/ui/window/bookmarks.rs`, `src/ui/window/keyboard/items.rs`, `src/ui/browser/context_menu/item_menu.rs`.

## Proposed Fix

1. Register `Action::new("pin", ...)` on `Sidebar` (or browser commands), bound to `PIN` in `Map::Default` when the file list is focused and Type to search is off.
2. In the action handler, ignore files, Trash, already-pinned folders, and standard places; otherwise update `gtk-3.0/bookmarks` via a shared helper that displays `"Unable to update pinned folders"` on I/O failure (coordinated with `BRW-NAV-15`).
3. Gate `menus.rs:833` on `app.sidebar.pin_state(&entry.location)` so `"Pin to sidebar"` is hidden when unavailable/already pinned (or matches `main`'s pin/unpin behavior per `lgse/strata#457`).
4. Add offscreen tests covering both context-menu `"Pin to sidebar"` and default-keymap `p`, plus already-pinned/standard/Trash exclusion.

## Resolution

- Registered `Action::new("pin", ...)` on `Sidebar` (`crates/strata-app/src/sidebar/pin.rs`), bound to `PIN` at `Stage::ItemNavigation` in `Map::Default` (plain `p` requires file-list focus and Type to search off) and at `Stage::DirectCommands` in `Map::Tenxer` for rebound 10xer keys.
- Merged bookmark additions through `bookmarks::update` so concurrent/multi-window pins are preserved and broadcast to all open sidebars, presenting the `"Unable to update pinned folders"` error dialog on save failure.
- Added `PIN` to `chooser::keys::NOT_IN_CHOOSER` and declined `"pin"` in chooser mode.
- Gated `"Pin to sidebar"` in `crates/strata-app/src/menus.rs` so it is hidden for files, Trash, and `recent:///` locations, and enabled only when `app.sidebar.pin_state(&entry.location) == PinState::Available`.
- Added unit and offscreen behavioral tests in `crates/strata-app/src/menus/tests.rs` and `crates/strata-app/src/sidebar/pin/tests.rs`.
