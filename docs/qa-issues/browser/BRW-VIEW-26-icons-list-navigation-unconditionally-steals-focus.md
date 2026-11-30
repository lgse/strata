---
id: BRW-VIEW-26
title: "Navigating or returning in Icons and List unconditionally steals focus to the listing"
status: fixed
severity: P1
area: browser
source_pass: pass1
category: "Rune Bug"
feature_nodes: [browser/view-modes/position-restore]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-26: Navigating or returning in Icons and List unconditionally steals focus to the listing

## Summary

In `main`, Back, Forward, and `Alt+Up` in Icons and List move keyboard focus to the restored listing only when focus was already inside the pane left (including its `Ctrl+F` field) or nowhere — pressing Back on the pane header's Back button keeps focus on that button, focusing the sidebar keeps focus in the sidebar, and a hidden tab or active rename never steals focus. In `strata-next`, `single/mod.rs` unconditionally calls `tx.focus(V::KEY, false)` on every `Applied::Entered | Applied::Returned`, breaking keyboard-button navigation, sidebar focus preservation, and background-tab isolation.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-brw-views` on Rune `81d3d067`): In List view, entered `tall/`, then clicked `list-back` (`{"click":{"x":219,"y":54}}`) and queried focused elements:
    `BRW-VIEW-26 after clicking list-back, focused: ['list']` — focus was unconditionally moved onto `#list`.
  - Source verified at `crates/strata-app/src/single/mod.rs:447-449`:
    ```rust
    if matches!(applied, Applied::Entered | Applied::Returned) {
        tx.focus(V::KEY, false);
    }
    ```
    No check on navigation route (explicit visit vs history/parent), current focus owner (Back button, sidebar, rename field), or whether this tab is even the active visible tab.

## Reproduction Steps

1. Switch to **List** (`Ctrl+3`) or **Icons** (`Ctrl+2`) view and enter a subfolder (`tall/`).
2. Focus the pane header's **Back** button (`list-back` / `icons-back`) via keyboard (`Shift+Tab` / `Tab`) and press `Space` (or click it) to go back.
3. Observe that focus immediately jumps away from the **Back** button onto `#list` / `#icons` (preventing repeated `Space` presses to step back multiple folders).
4. Repeat with focus in the **Sidebar** (e.g., on `Home`) and press `Alt+Left`: focus is stolen out of the sidebar into `#list` / `#icons`.

## Expected vs Actual

- **Expected** (`main` `src/ui/browser_modes/navigation.rs:45-62` — `FocusOwner` / `RestoreFocus` / `ModeViews::listing_may_take_focus`):
  - Explicit visits (sidebar click, breadcrumb click, location bar Enter) focus the listing.
  - History/parent navigation (`Back`, `Forward`, `Alt+Up`) focuses the listing only if focus was inside the pane/filter or nowhere; activating the **Back** button keeps focus on the **Back** button, and sidebar focus stays in the sidebar.
  - Hidden/background tabs and active inline renames never steal focus.
- **Actual**: `single/mod.rs:447-449` unconditionally calls `tx.focus(V::KEY, false)` on every `Entered | Returned`.

## Root Cause

- `crates/strata-app/src/single/mod.rs:434-451`: `apply()` blindly calls `tx.focus(V::KEY, false)` whenever `matches!(applied, Applied::Entered | Applied::Returned)` without inspecting route kind, prior focus owner, active-tab visibility, or rename state.
- Reference in `main`: `src/ui/browser_modes/navigation.rs:45-62`.

## Proposed Fix

- Port `main`'s `FocusOwner` / `listing_may_take_focus` gating to `crates/strata-app/src/single/mod.rs`:
  - Track whether navigation originated from an explicit visit vs history/parent step and capture the current focus owner before applying.
  - Only call `tx.focus(V::KEY, false)` when the tab is visible, no rename is active, and either the route is an explicit visit or focus was inside the pane/filter or `None`.
- Add offscreen regression tests covering: (1) activating the Back button via keyboard keeps focus on Back, (2) `Alt+Left` with sidebar focused preserves sidebar focus, and (3) background-tab navigation never steals focus from the active tab.

## Resolution

Gated focus handoff in `crates/strata-app/src/single/` (`focus.rs` and `mod.rs`) so Icons and List views track `BrowserEvent::NavigationStarting { history }` and only call `tx.focus(V::KEY, false)` on arrival when:

- `V::KEY` is the active shown view,
- no modal dialog, popover, menu, prompt, location edit, or inline rename currently holds the keyboard, and
- either the navigation was an explicit visit (`history: false`), or a history/parent step (`history: true`) started while focus was inside the pane (listing, pane error surface, or pane `Ctrl+F` filter field via `filter::pane_field_has_focus`) or nowhere (`None`).

Added offscreen behavioral regression tests for both Icons and List in `crates/strata-app/src/single/tests/focus.rs` covering Back/Forward/Up keyboard and pointer activation (including clean sibling handoff when Back disables), sidebar and header focus preservation on `Alt+Left`/`Alt+Right`/`Alt+Up`, listing focus on pane filter / nowhere / explicit visits (subfolder Enter, sidebar click, breadcrumb click, location bar Enter), and focus preservation across parked-tab navigation, open modals, and active inline renames.
