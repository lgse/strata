---
id: BRW-VIEW-09
title: "Navigating to another folder in Icons or List does not stop an active middle-click autoscroll"
status: blocked-upstream
severity: P2
area: browser
source_pass: pass1
category: "Rune Bug"
feature_nodes: [browser/scrolling]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: ["anomalyco/rune#2853"]
consolidated_ids: []
---

# BRW-VIEW-09: Navigating to another folder in Icons or List does not stop an active middle-click autoscroll

## Summary

In `main`, navigating away from a directory while middle-click autoscroll is running immediately stops autoscroll and hides its anchor indicator. In `strata-next`, `Pointer` only stops autoscroll on view-mode switch (`Part::switched`), tab switch (`Part::tab_hidden`), or filter toggle — leaving the autoscroll shield and anchor active over the new folder when navigating via history (`Alt+Left`/`Alt+Right`), parent (`Alt+Up`), or reload in Icons or List view. *(Related upstream cursor gap: `anomalyco/rune#2853` for missing `Cursor::AllScroll` on the autoscroll shield, which currently falls back to `Cursor::Move`.)*

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified at `8c235cb5c`:
  - `crates/strata-app/src/pointer.rs:37-42, 69-77`: `stop_all_autoscroll(app)` is called only inside `Part::switched` and `Part::tab_hidden` (and `filter` calls `stop_gone` on filter enter/exit; `columns/state.rs:497-498` stops autoscroll on column removal).
  - `crates/strata-app/src/single/mod.rs:434-451` (`apply`): handles `Applied::Entered | Applied::Returned` without ever calling `single.autoscroll.stop_gone(None)`.
  - Upstream Rune `81d3d067` (`crates/rune/src/input/cursor.rs`) still has no `Cursor::AllScroll` (`anomalyco/rune#2853`).

## Reproduction Steps

1. Open a tall scrollable folder (e.g., `tall/` with 70 entries) in **Icons** (`Ctrl+2`) or **List** (`Ctrl+3`) view.
2. Middle-click inside the listing viewport to engage autoscroll (anchor and `autoscroll-shield` appear).
3. Press `Alt+Left` (or `Alt+Up`) to navigate to another folder while autoscroll is active.
4. Observe that the autoscroll shield and anchor remain active over the newly navigated folder (even if it is empty or unreadable).

## Expected vs Actual

- **Expected** (`main` `src/ui/scrolling.rs:93-100`): Navigating away from a folder in Icons or List stops any active autoscroll immediately and hides the anchor/shield.
- **Actual**: `single::apply()` leaves `app.icons.autoscroll()` / `app.list.autoscroll()` running across folder navigations.

## Root Cause

- `crates/strata-app/src/single/mod.rs:434-451`: `apply()` transitions between folders (`Applied::Entered | Applied::Returned`) and load states (`Load::Failed` / empty `Load::Loading`) without calling `V::single_mut(app).autoscroll.stop_gone(None)`.
- `crates/strata-app/src/pointer.rs:59-83`: only hooks `Part::switched` and `Part::tab_hidden`, not folder navigation within the same single-pane view.
- Secondary upstream Rune cursor gap: `anomalyco/rune#2853` (`Cursor::AllScroll` missing in Rune `81d3d067`).

## Proposed Fix

- In `crates/strata-app/src/single/mod.rs:apply()`, stop the view's `Autoscroll` (`single.autoscroll.stop_gone(None)`) whenever `matches!(applied, Applied::Entered | Applied::Returned)` or when the shown listing enters `Load::Failed(_)` or an empty listing.
- Add a regression test in `crates/strata-app/src/pointer/tests.rs` verifying that navigating via `Alt+Left`/`Alt+Up` in Icons and List stops autoscroll and removes `autoscroll-shield`.
- Once `anomalyco/rune#2853` lands, switch the autoscroll shield cursor from `Cursor::Move` to `Cursor::AllScroll`.

## Resolution

The Strata-side navigation and listing-loss fix is implemented:

- Added `SinglePane::autoscroll` (`crates/strata-app/src/single/mod.rs`, `icons/part.rs`, `list/part.rs`) and called `V::autoscroll(app).stop_now(tx)` on `BrowserEvent::NavigationStarting` and in `single::apply()` whenever the view transitions folders (`Applied::Entered | Applied::Returned`) or the shown listing enters `Load::Failed(_)` or becomes empty, while keeping autoscroll alive during harmless in-place updates on the same non-empty folder.
- Updated `Situation::nowhere` (`crates/strata-app/src/commands/owners.rs`) to treat the unfocusable `autoscroll-shield` modal layer as having no focused element so window-level shortcuts (`Alt+Left`, `Alt+Right`, `Alt+Up`, etc.) reach the command dispatcher while autoscroll is active, and stopped any active autoscroll via `pointer::stop_autoscroll(app, tx)` whenever a dispatched command runs (`Outcome::Ran`) so opened editors/dialogs are never trapped behind `autoscroll-shield` or glided underneath.
- Added behavioral regression tests in `crates/strata-app/src/pointer/tests.rs` covering Icons and List views across `Alt+Left`, `Alt+Right`, `Alt+Up`, empty folders, `Load::Failed`, in-place listing emptying, harmless in-place busy updates, and `Ctrl+L` / `F2` / `Shift+Delete` / `Delete` while actively gliding.

Only the secondary `Cursor::AllScroll` icon remains blocked upstream on `anomalyco/rune#2853` (`crates/rune/src/input/cursor.rs` at `81d3d067` still has no `Cursor::AllScroll` variant).
