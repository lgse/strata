---
id: QA2-BRW-VIEW-06
title: "List Columns popover is unnamed in accessibility tree, trigger duplicates name/description, and idle listings expose an unnamed 8x1 label#status node"
status: fixed
severity: P3
area: browser
source_pass: pass2
category: "Accessibility Bug"
feature_nodes: [browser/view-modes/list/column-layout, app/accessibility]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-BRW-VIEW-06: List Columns popover is unnamed in accessibility tree, trigger duplicates name/description, and idle listings expose an unnamed 8×1 `label#status` node

## Summary

Inspecting the AccessKit accessibility tree in List view (and idle Columns/Icons/List panes) reveals three accessibility hygiene defects: (1) the opened **List Columns** menu (`menu#list-columns-menu-menu`) has no accessible name, (2) its trigger button (`button#list-columns-button`) duplicates `"Columns"` in both `name` and `description`, and (3) every idle Columns, Icons, and List pane exposes an empty unnamed `8×1` `label#status` node.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-brw-views` on Rune `81d3d067`): In List view (`Ctrl+3`), queried `{"query":"tree"}` before and after clicking `{"role":"button","name":"Columns"}`:
    ```text
    TREE-IDLE: button#list-columns-button role="button" name="Columns" description="Columns" [focused] (1146,42 24x24)
    TREE-IDLE: label#status role="label" (201,72 8x1)
    TREE-MENU: menu#list-columns-menu-menu role="menu" (905,72 265x303)
    ```
    Note the contrast with `menu#sort-menu role="menu" name="Choose sort field"`.
  - Source verified at `crates/strata-components/src/list_table/menu.rs:121-133`.

## Reproduction Steps

1. Launch Strata and switch to **List** view (`{"key":"ctrl+3"}`).
2. Run `{"query":"tree"}` and inspect `button#list-columns-button` and `label#status`.
3. Click the Columns button (`{"click":{"role":"button","name":"Columns"}}`) and run `{"query":"tree"}` again.
4. Observe:
   - `menu#list-columns-menu-menu` has `role="menu"` with no `name=...`.
   - `button#list-columns-button` has both `name="Columns"` and identical `description="Columns"`.
   - `label#status` appears with `role="label"` and empty text (`8x1`).

## Expected vs Actual

- **Expected**:
  - `menu#list-columns-menu-menu` exposes a translated accessible name (e.g., `name="Columns"`).
  - `button#list-columns-button` does not duplicate its exact `name` string into `description` (screen readers announce `"Columns, button, Columns"`).
  - Empty status labels are omitted or marked `.a11y_hidden()` when blank.
- **Actual**: The menu is unnamed, the button repeats `"Columns"` in `name` and `description`, and an empty `8×1` `label#status` node pollutes every idle listing tree.

## Root Cause

- `crates/strata-components/src/list_table/menu.rs:123-124`: passes the identical `shared.labels.button.clone()` to both `.label(...)` and `.help(...)` on `IconButton`, which Rune maps to both AccessKit `name` and `description`.
- `crates/strata-components/src/list_table/menu.rs:130-133`: constructs `rune_kit::Menu::new(button_menu_key(&shared.key))` without supplying a menu `.label(...)` / accessible name.
- Idle listing status live region (`label#status`): renders an empty `label` node unconditionally rather than hiding it from the accessibility tree when its text is empty (or using an empty-omitted live region).

## Proposed Fix

- In `crates/strata-components/src/list_table/menu.rs:130-133`, set the accessible name on the Columns menu (via `Menu::label(...)` or when migrating to `popover::Plain` / `ContextMenu` for `BRW-VIEW-10`).
- Remove redundant identical `.help(...)` description from `button#list-columns-button` (or suppress duplicate `description == name` in AccessKit/IconButton tooltips).
- Avoid emitting an unnamed `label#status` node in the accessibility tree when no status announcement is present (or mark it `.a11y_hidden()` while blank).
- Add AccessKit tree assertions in `crates/strata-app/src/list/` verifying `menu#list-columns-menu-menu` has `name="Columns"`, `button#list-columns-button` does not duplicate `name == description`, and idle panes contain no unnamed empty `label#status`.

## Resolution

- Removed the duplicate `.label(shared.labels.button.clone())` call on `button#list-columns-button` in `crates/strata-components/src/list_table/menu.rs`, leaving `IconButton::help(shared.labels.button.clone())` to supply both the accessible name (`"Columns"`) and hover tooltip without repeating it into AccessKit `description`.
- Verified that PR #3172 (`BRW-VIEW-10`) migrated the List Columns menu surface to a custom popover with `.role("menu").label(shared.labels.button.clone())` on both the button-anchored (`list-columns-menu-menu`) and heading-anchored (`list-headings-menu-menu`) menus.
- Verified that PR #3226 (`QA2-APP-09`) omitted idle empty `status` live regions from `crates/strata-components/src/collection/element/a11y.rs`.
- Added AccessKit and hover-tooltip regression tests in `crates/strata-components/src/list_table/tests/runtime.rs` and `crates/strata-app/src/list/tests/menu.rs` covering all three items.
