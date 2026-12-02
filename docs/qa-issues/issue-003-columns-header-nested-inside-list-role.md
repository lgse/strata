# ISSUE-003: Columns header toolbar nested inside `role="list"`, breaking `Shift+Tab` out of empty columns

- **Status:** Open
- **Severity:** P1
- **Category:** Product bug
- **Area / Feature node(s):** `app/accessibility`, `browser/view-modes/columns`
- **Reproduced at:** `strata-next` @ `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`
- **Reproduction tools:** `./scripts/qa.sh`, `./scripts/qa-drive.sh`
- **Origin QA sweep:** `01-app`

## Summary

In Columns view, each column's header toolbar (`Refresh`, `Sort direction`, `Choose sort field`, `Filter this pane`, `Close this pane`) and its optional `header_band` (the `Ctrl+F` filter input and listing notices) are mounted inside `Collection::header(...)`, which `Collection::build()` attaches as a child of the `role="listbox"` (AT-SPI `role="list"`) entry container (`list-box#columns-col-N`). This violates ARIA/AccessKit container semantics (placing interactive toolbar buttons and text inputs inside a file list container) and causes `Shift+Tab` from an empty column to move focus to a descendant of that column's `list` node (`button#columns-col-2-close`, `"Close this pane"`), deterministically failing both `empty-directory-focus-and-tab-order/columns-keyboard` and `empty-directory-focus-and-tab-order/columns-pointer`. By contrast, List and Icons mount their pane headers, filter bands, and notices outside `list#list` and `grid#icons` via `single::group()`, though `ListTable` also mounts its non-focusable column sort headings inside `Collection::header(...)`.

## Reproduction

### Preconditions & Setup

- Clean `strata-next` checkout at `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0` with pinned QA container image.
- Default preferences (`view_mode = Columns`, `tenxer_mode = false`, `close_buttons = true`).
- Fixture directory containing an empty subdirectory `empty/`.

### Exact Commands

1. **Automated QA scenario reproduction (Columns fails; List and Icons pass):**

```sh
./scripts/qa.sh \
  empty-directory-focus-and-tab-order/columns-keyboard \
  empty-directory-focus-and-tab-order/columns-pointer

./scripts/qa.sh \
  empty-directory-focus-and-tab-order/list-keyboard \
  empty-directory-focus-and-tab-order/icons-keyboard
```

2. **Interactive AccessKit tree inspection comparing Columns, List, and Icons (`./scripts/qa-drive.sh`):**

```sh
./scripts/qa-drive.sh start
./scripts/qa-drive.sh exec 'mkdir -p "$FIXTURE/empty"'

# Navigate into empty/ in Columns view and inspect focus + Shift+Tab sequence
./scripts/qa-drive.sh send \
  '{"key":"F5"}' \
  '{"wait":{"entry":"empty"}}' \
  '{"select_with_keyboard":"empty"}' \
  '{"key":"Return"}' \
  '{"wait":{"directory":"empty"}}' \
  '{"settle":{"pane":"empty"}}' \
  '{"wait":{"focused_widget":"empty"}}'

./scripts/qa-drive.sh send '{"query":"tree"}'
./scripts/qa-drive.sh send '{"key":"Tab"}' '{"query":"tree"}'
./scripts/qa-drive.sh send '{"key":"shift+Tab"}' '{"query":"tree"}'
./scripts/qa-drive.sh send '{"key":"shift+Tab"}' '{"query":"tree"}'

# Also verify Ctrl+F filter band nesting inside list-box#columns-col-2
./scripts/qa-drive.sh send '{"key":"ctrl+f"}' '{"query":"tree"}'
./scripts/qa-drive.sh send '{"key":"Escape"}'

# Compare against List (Ctrl+3) and Icons (Ctrl+2)
./scripts/qa-drive.sh send '{"key":"ctrl+3"}' '{"wait":{"view_mode":"List"}}' '{"settle":{"pane":"empty"}}'
./scripts/qa-drive.sh send '{"query":"tree"}'
./scripts/qa-drive.sh send '{"key":"Tab"}' '{"key":"shift+Tab"}' '{"key":"shift+Tab"}' '{"query":"tree"}'

./scripts/qa-drive.sh send '{"key":"ctrl+2"}' '{"wait":{"view_mode":"Icons"}}' '{"settle":{"pane":"empty"}}'
./scripts/qa-drive.sh send '{"query":"tree"}'

./scripts/qa-drive.sh stop
```

### Observed Output (Actual)

1. **`./scripts/qa.sh` output (Columns fails 2/2; List and Icons pass 2/2):**

```text
running 2 tests
RUN empty-directory-focus-and-tab-order/columns-pointer
RUN empty-directory-focus-and-tab-order/columns-keyboard
test empty-directory-focus-and-tab-order/columns-keyboard ... FAILED <6.924s>
test empty-directory-focus-and-tab-order/columns-pointer ... FAILED <7.620s>

failures:

---- empty-directory-focus-and-tab-order/columns-keyboard stdout ----
empty-directory-focus-and-tab-order/columns-keyboard failed:
  line 17 {"message":"Shift+Tab to reach the control before the empty pane","timeout_ms":5000,"wait":{"focus_outside":{"remembered":"surface"}}}: timed out after 5000 ms: Shift+Tab to reach the control before the empty pane expected {"focus_outside":{"remembered":"surface"}}, actual "Close this pane"

---- empty-directory-focus-and-tab-order/columns-pointer stdout ----
empty-directory-focus-and-tab-order/columns-pointer failed:
  line 35 {"message":"Shift+Tab to reach the control before the empty pane","timeout_ms":5000,"wait":{"focus_outside":{"remembered":"surface"}}}: timed out after 5000 ms: Shift+Tab to reach the control before the empty pane expected {"focus_outside":{"remembered":"surface"}}, actual "Close this pane"

test result: FAILED. 0 passed; 2 failed; 0 ignored
```

List and Icons on the same scenario:

```text
test empty-directory-focus-and-tab-order/icons-keyboard ... ok <0.692s>
test empty-directory-focus-and-tab-order/list-keyboard ... ok <0.834s>
test result: ok. 2 passed; 0 failed; 0 ignored
```

2. **`./scripts/qa-drive.sh` AccessKit tree comparison (`{"query":"tree"}`):**

- **Columns (focused on empty directory, then `Tab` → `Shift+Tab` → `Shift+Tab`):**
  - Initial focus: `focus: list-box role="list" name="empty"`
  - After `Tab`: `focus: button role="toggle button" name="F1 Shortcuts"`
  - After 1st `Shift+Tab`: `focus: list-box role="list" name="empty"`
  - After 2nd `Shift+Tab`: `focus: button role="button" name="Close this pane"` — **nested inside `list-box#columns-col-2`**:

```text
group#columns-slot-2 role="grouping" name="empty" description="Columns view" (501,36 300x692)
  group#columns-col-2-body role="panel" (501,36 300x692)
    list-box#columns-col-2 role="list" name="empty" description="This directory is empty" (501,36 300x692)
      group#columns-col-2-header role="panel" (501,36 300x36)
        label#columns-col-2-title role="label" name="empty" description="/tmp/strata-qa-fixture-7ReYs6/empty" (513,44 39x20)
        button#columns-refresh-1 role="button" name="Refresh (F5)" (677,42 24x24)
        button#columns-sort-direction-1 role="button" name="Ascending — click to reverse" (701,42 24x24)
        button#columns-sort-1 role="button" name="Choose sort field" (725,42 24x24)
        button#columns-filter-1 role="toggle button" name="Filter this pane (Ctrl+F)" (749,42 24x24)
        button#columns-col-2-close role="button" name="Close this pane" [focused] (773,42 24x24)
      scroll-view#viewport role="scroll pane" (501,72 300x656)
        group#rows role="panel" (501,72 300x0)
      label role="label" name="This directory is empty" (513,84 276x20)
```

- **Columns with `Ctrl+F` open:** `group#filter-1` / `text-input#filter-1-field` (`role="text"`) is also nested inside `list-box#columns-col-2` alongside `group#columns-col-2-header`:

```text
list-box#columns-col-2 role="list" name="empty" description="This directory is empty" (501,36 300x692)
  group#columns-col-2-header role="panel" (501,36 300x36)
    ...
  group#filter-1 role="panel" (501,72 300x32)
    group#filter-1-box role="panel" (507,76 288x24)
      text-input#filter-1-field role="text" name="Filter this pane (Ctrl+F)" text="" [focused] (529,80 260x16)
  scroll-view#viewport role="scroll pane" (501,104 300x624)
    group#rows role="panel" (501,104 300x0)
  label role="label" name="This directory is empty" (513,116 276x20)
```

- **List (after `Tab` → `Shift+Tab` → `Shift+Tab`):** `group#list-header` is a **sibling** outside `list#list`, so `button#list-filter` (`"Filter list (Ctrl+F)"`) is outside `list#list`. Note however that `group#list-headings` (non-focusable table column sort headings) is still nested inside `list#list` because `ListTable` also uses `Collection::header(...)`:

```text
group#list-pane role="grouping" name="empty" description="List view" (201,36 999x692)
  group#list-header role="panel" (201,36 999x36)
    button#list-back role="button" name="Back (Alt+←)" ... (207,42 24x24)
    button#list-forward role="button" name="Forward (Alt+→)" (231,42 24x24)
    button#list-up role="button" name="Parent folder (Alt+↑)" (255,42 24x24)
    label role="label" name="empty" description="empty" (291,44 39x20)
    group#list-header-actions role="panel" (1098,42 96x24)
      button#list-sort role="button" name="Choose sort field" (1098,42 24x24)
      button#list-refresh role="button" name="Refresh (F5)" (1122,42 24x24)
      group#list-columns-menu-trigger role="panel" (1146,42 24x24)
        button#list-columns-button role="button" name="Columns" (1146,42 24x24)
      button#list-filter role="toggle button" name="Filter list (Ctrl+F)" [focused] (1170,42 24x24)
  scroll-view#list-scroll role="scroll pane" (201,72 999x656)
    list#list role="list" name="empty" description="This directory is empty" (201,72 999x656)
      group#list-headings-menu-trigger role="panel" (201,72 999x26)
        group#list-headings role="panel" (201,72 999x26)
          group#head-name-cell role="panel" (210,72 461x26)
            button#head-name role="button" name="Name" description="Sorted ascending" (210,72 461x26)
          ...
      scroll-view#viewport role="scroll pane" (201,98 999x630)
        group#rows role="panel" (201,98 999x0)
      label role="label" name="This directory is empty" (213,110 975x20)
```

- **Icons:** `group#icons-header` is a **sibling** outside `grid#icons`, and `grid#icons` contains only `scroll-view#viewport` and the empty label:

```text
group#icons-pane role="grouping" name="empty" description="Icons view" (201,36 999x692)
  group#icons-header role="panel" (201,36 999x36)
    ...
    group#icons-header-actions role="panel" (1074,42 120x24)
      button#icons-refresh ...
      button#icons-thumbnail-size ...
      button#icons-sort-direction ...
      button#icons-sort ...
      button#icons-filter role="toggle button" name="Filter icons (Ctrl+F)" (1170,42 24x24)
  grid#icons role="table" name="empty" description="This directory is empty" [focused] (201,72 999x656)
    scroll-view#viewport role="scroll pane" (201,72 999x656)
      group#rows role="panel" (201,72 999x0)
    label role="label" name="This directory is empty" (213,84 975x20)
```

### Expected Behavior

- Per `docs/keyboard-navigation.md:433-435`:
  - *"In Columns the whole strip is one stop: **Tab** into it lands on the active column's cursor without changing the active column, **Tab** from any column leaves the strip, and **Shift+Tab** reaches the active column's open filter, then its header actions, then the control before the strip."*
  - *"An empty, unreadable or still-loading directory has no rows to focus, so the pane itself takes focus. It draws the accent focus ring, is named after the directory, and is described by what it shows ("This directory is empty", the error, or "Loading"). **Tab** and **Shift+Tab** leave it as they leave a listing."*
- Per `app/accessibility` Behavior (`docs/testing.md:463-477`):
  - Each pane is a `group` named after its directory and described as `"Columns view"` / `"Icons view"` / `"List view"` (`group#columns-slot-N`).
  - The entry list inside the pane (`list-box#columns-col-N`, `role="list"`) holds only the entry listing (or its empty/loading/error placeholder, including `Retry` for unreadable folders).
  - Column header toolbars (`group#columns-col-N-header`: `Refresh`, `Sort direction`, `Choose sort field`, `Filter this pane`, `Close this pane`) and `header_band` (the filter text field and listing notices) must be **siblings** of `list-box#columns-col-N` inside the column's pane group (`group#columns-slot-N`), never descendants of `role="list"`.
  - Consequently, pressing `Shift+Tab` from an empty column moves focus to `Close this pane` (or the open filter field) **outside** `list-box#columns-col-N`, satisfying `{"focus_outside":{"remembered":"surface"}}` and giving screen readers a valid ARIA `listbox`/`list` subtree.

## Root Cause Analysis

### Primary Code Locations

- `crates/strata-components/src/collection/element/mod.rs:701-767` (`Collection::build`) — attaches `.role(cfg.roles.container)`, `.label(...)`, and `.description(...)` directly to `root`, and then appends `cfg.header` as a child of that same `root` container (`mod.rs:753-763`).
- `crates/strata-components/src/columns/view.rs:516-523` (`collection`) — passes `column::header(...)` (which bundles the header bar and `header_band` via `column::with_band`) into `Collection::header(...)` so it can reuse `Collection::header_defers_press` and `Collection::on_header_click`.
- `crates/strata-components/src/columns/column.rs:37-44, 384-450, 464-494, 519-524` (`shell`, `header`, `header_controls`, `with_band`) — builds the column's header toolbar buttons (`Close this pane` with `.tab_index(-1)` at `:488`, plus host `header_actions` from `crates/strata-app/src/pane_header/actions.rs:80-111` all with `.tab_index(-1)`) and stacks `header_band` beneath it inside the element returned to `Collection::header(...)`.
- `crates/strata-components/src/columns/strip.rs:56-83` (`build`) — makes `group#columns` the single focus stop and sets `.active_descendant(keys::column(&st.key, active.serial))` (`columns-col-N`, i.e., `list-box#columns-col-N`) whenever the active column has no cursor entry (empty/loading/failed directory).
- `crates/strata-app/src/pane_header/nav.rs:341-355` (`columns_tab_prev`) — intentionally routes `Shift+Tab` from `"columns"` to the active column's open filter field or rightmost header control (`focus_column_header(app, depth, true, tx)` → `button#columns-col-2-close`).
- `crates/strata-app/src/qa/tree.rs:282-294` (`Snapshot::keyboard_focus`) & `crates/strata-qa/src/engine/check.rs:583-596` (`Check::FocusOutside`) — resolves focused `"columns"` via `activeDescendant` to `list-box#columns-col-2` (remembered as `surface`), and checks `node != surface && !is_ancestor(backend, surface, node)`.
- `crates/strata-components/src/list_table/mod.rs:421` (`ListTable::build`) — secondary caller of `Collection::header(...)`, nesting `group#list-headings` (`Name`, `Mode`, `Size`, `Type`, `Modified`) inside `list#list`.

### Causal Chain

1. `ColumnsView`'s `column::shell` (`columns/column.rs:28-64`) builds `group#columns-slot-2` (`role="group"`, `name="empty"`, `description="Columns view"`), containing `group#columns-col-2-body`, containing `c.bar.area(collection(sh, s, c.serial).build(s))`.
2. `columns/view.rs:516-523` configures that column's `Collection` with `.keys_by_host()`, `.header(|s| Some(column::header(...)))`, `.header_defers_press(threshold)`, and `.on_header_click(...)`.
3. Inside `Collection::build()` (`collection/element/mod.rs:701-767`), a single `root` element receives **both**:
   - the semantic container identity (`.key(cfg.key)`, `.role(cfg.roles.container)` = `"listbox"` → AT-SPI `"list"`, `.label("empty")`, `.description("This directory is empty")`), and
   - the interactive/layout container role wrapping both `cfg.header` and `over` (`viewport`, `empty`, `marquee`, `edge`, `on_drag`, `drop_zone_keyed`):
   ```rust
   let mut root = col()
       .key(cfg.key.to_string())
       .role(cfg.roles.container)
       ...
   if let Some(header) = cfg.header.as_ref().and_then(|f| f(s)) {
       let header_cfg = cfg.clone();
       root = root.child(
           col()
               .w_full()
               .on_layout_tx(move |s: &mut S, r, tx| {
                   (header_cfg.get_mut)(s).1.header.set(Rect::from(r));
                   tx.live_only();
               })
               .child(header),
       );
   }
   ```
   As a result, `group#columns-col-2-header` (including `label#columns-col-2-title`, `Refresh`, `Sort direction`, `Choose sort field`, `Filter this pane`, `Close this pane`) and `header_band` (`group#filter-1` / `text-input#filter-1-field` and listing notices) become **children of `list-box#columns-col-2`**.
4. When the user navigates into `empty/`, `empty/` has 0 rows, so `collection.cursor_path(s)` is `None`. `strip.rs:78-81` sets `group#columns`'s `active_descendant` to `"columns-col-2"` (`list-box#columns-col-2`).
5. `Snapshot::keyboard_focus()` (`qa/tree.rs:282-294`) resolves `group#columns`'s `activeDescendant` to `list-box#columns-col-2`. In `empty-directory-focus-and-tab-order.jsonl` (lines 10 / 28), `remember {"focused_widget":true} as "surface"` records `list-box#columns-col-2`.
6. Pressing `Tab` (`columns_tab_next` declines because `focused == Some("columns")`; all header buttons carry `.tab_index(-1)`) moves Rune focus forward to `button#footer-shortcuts` (`"F1 Shortcuts"`), outside `surface`. Pressing `Shift+Tab` once returns focus to `group#columns` (`active_descendant` → `surface`).
7. Pressing `Shift+Tab` a second time invokes `pane_header::nav::columns_tab_prev` (`pane_header/nav.rs:341-355`), which intentionally focuses the rightmost control of the active column's header (`button#columns-col-2-close`, `"Close this pane"`), matching `docs/keyboard-navigation.md:433`.
8. `Check::FocusOutside` (`crates/strata-qa/src/engine/check.rs:583-595`) checks:
   ```rust
   surface.as_ref().is_none_or(|surface| {
       node != surface && !is_ancestor(backend, surface, node)
   })
   ```
   Because `button#columns-col-2-close` is a **descendant** of `surface` (`list-box#columns-col-2`), `is_ancestor(backend, surface, node)` returns `true`, so `focus_outside` evaluates to `false` and times out reporting `actual "Close this pane"`.

### Contrasting Working Code Paths & Related Callers

- **Icons (`crates/strata-app/src/icons/view.rs:143-152` + `crates/strata-app/src/single/mod.rs:378-422`):** `single::group()` mounts `pane_header::bar(...)` (`group#icons-header`), `filter::pane::band(app)`, `filter::pane_partial_notice(app)`, and `surface::notices(...)` as **siblings above** `body(app).child(component)` inside `group#icons-pane`. `IconsGrid` never calls `Collection::header(...)`, so `grid#icons` contains only `scroll-view#viewport` and the empty label. `Shift+Tab` from `grid#icons` lands on `button#icons-filter`, which is outside `grid#icons`.
- **List (`crates/strata-app/src/list/view.rs:147-160` + `crates/strata-app/src/single/mod.rs:378-422` + `crates/strata-components/src/list_table/mod.rs:421`):**
  - The pane header (`group#list-header`), filter bar, and notices are mounted outside `list#list` by `single::group()`, just like Icons.
  - However, `ListTable::build()` (`list_table/mod.rs:421`) **does** call `Collection::header(...)` for `group#list-headings` (`head-name`, `head-mode`, `head-size`, `head-type`, `head-modified`), nesting those `role="button"` headings inside `list#list` (`role="list"`). The only reason `empty-directory-focus-and-tab-order/list-*` still passes is that `list_table/header.rs:127-138` creates heading rows **without `.focusable(true)`**, so `Shift+Tab` skips `group#list-headings` and lands directly on `button#list-filter` in `group#list-header` (outside `list#list`). Fixing `Collection::build()` itself also fixes `ListTable`'s ARIA nesting cleanly while preserving `sideways_scroll` synchronization (`scroll-view#list-scroll` wraps `Collection::build()`).
- **All other `Collection::header` callers across the workspace:**
  - `crates/strata-components/src/columns/view.rs:516` (`ColumnsView`, production — affected)
  - `crates/strata-components/src/list_table/mod.rs:421` (`ListTable`, production — also nests headings inside `role="list"`)
  - `crates/strata-components/src/collection/element/tests.rs:97` (unit test exercising header button + deferred blank-header marquee drag)
  - `crates/strata-gallery/src/scenes/{c9,c10,c11,c11b,c12,c14b}.rs` (gallery scenes)
  - Note: `preview_drawer` and `preview/sheet.rs` have their own `.header(...)` methods unrelated to `Collection::header`.

### Why Existing Tests Missed It

- `crates/strata-app/src/pane_header/nav/tests.rs:182-210` (`header_arrow_tab_filter_and_empty_folder_navigation_across_views`) and `:238-241` (`header_nav_respects_scoped_arrows_hjkl_and_tenxer_mode`) assert only the focused element's **key** (`fkey(&mut host) == Some(close1)` / `Some("columns-filter-0")`), never inspecting the AccessKit parent/ancestor hierarchy to verify that header buttons and filter fields sit outside `list-box#columns-col-N`.
- `crates/strata-components/src/collection/element/tests.rs:588-628` (`sync_restore_reflow_header_status_and_grouped_rest`) verifies clicking `head-btn` and dragging a marquee from blank header space, and checks the `STATUS` live region node, but never asserts that the `header` element is **not** a descendant of the `role="listbox"` / `role="list"` container in `rt.accessibility_tree()`.
- `crates/strata-components/src/columns/tests/drawn.rs` and `scrollbar.rs` inspect element rects (`keys::header(&col0)`) and focus rings, not ARIA parent-child containment.
- `tests/qa/scenarios/accessibility/empty-directory-focus-and-tab-order.jsonl` caught the bug precisely because `Check::FocusOutside` inspects ancestor containment in the AccessKit snapshot (`!is_ancestor(backend, surface, node)`).

## Suggested Fix Direction

### Recommended Design: Separate the outer layout/pointer wrapper from the semantic `role(cfg.roles.container)` element inside `Collection::build()`

Modify `Collection::build()` in `crates/strata-components/src/collection/element/mod.rs:701-832` so that `cfg.header` is mounted as a **sibling above** the `role(cfg.roles.container)` list/listbox/grid element rather than a child of it:

1. **When `cfg.header` produces `Some(header)`:**
   - Build the **semantic listing container** (`over` / `list`) as the `grow(1.0).min_h(0.0).clip_soft(0.0)` child below the header, carrying:
     - `.key(cfg.key.to_string())` (preserves `columns-col-N` and `list` keys, `viewport_path(key)` = `"{key}/viewport"`, `row_path` / `entry_path`, `active_descendant` fallback in `columns/strip.rs:80`, `qa/tree.rs:308` `mark_column` matching, and `columns/tests/dnd.rs:206-210` `drop_zone_for_test` lookup)
     - `.role(cfg.roles.container)` (`"listbox"` / `"list"` / `"grid"`)
     - `.label(name)` and `.description(description)`
     - `.focusable(true)`, `.on_focus_change(...)`, `.on_key(...)`, `.active_descendant(...)` when `!cfg.keys_by_host`
     - `.on_a11y_action(...)`
     - `viewport_fill`, `viewport_bottom_pad`, `viewport`, `empty` (keeps unreadable-directory `Retry` inside the listing, matching `docs/keyboard-navigation.md:435`), `stuck_part`, `marquee`, `overlay`, `edge` (vertical scrollbar), and `drop_zone_keyed(..., cfg.key.to_string(), background_zone(...))`
   - Wrap `[header_box, list]` (and optional `a11y::status` live region) in a **non-semantic outer `col()`** (`w_full().h_full().min_h(0.0).clip_soft(0.0)` with **no** `role("listbox")` / `role("list")`, no `label`, no `description`) that carries:
     - `pointer_buttons([PointerButton::Middle])`
     - `on_drag`, `on_secondary_press_local`, `on_pointer_move_local` (so blank-header deferred drags, `header_defers_press`, `on_header_click`, column peek-reveal, and header-initiated marquee selection in `route.rs:369-519` keep working identically without duplicating drag logic in `ColumnsView`)
     - `on_hover_change` when `cfg.rest.is_some()`
2. **When `cfg.header` returns `None`:** keep the single-element build path (no extra wrapper node for `IconsGrid`, archive preview, or icon picker).
3. Update the doc comment in `crates/strata-components/src/columns/keys.rs:23` (`header`) to reflect that `{column}-header` is a sibling of `{column}` inside `{column}-body`, not a child of `{column}`.

**Why fixing `Collection::build()` is preferable to hoisting `column::header` only in `columns/column.rs`:**
- Hoisting in `columns/column.rs` would force re-implementing `header_defers_press`, `on_header_click`, peek-click coordination (`classify_peek_press` / `HeaderPeek`), and blank-header marquee drags outside `Collection`, while leaving `ListTable`'s `group#list-headings` nested inside `list#list`.
- Fixing `Collection::build()` keeps all header drag/click/marquee/scroll plumbing intact in one place and fixes both `ColumnsView` and `ListTable` (and all gallery callers) simultaneously.

### Invariants & Edge Cases to Preserve

- **Layout & scroll:**
  - `viewport_path(&cfg.key)` (`"{key}/viewport"`) and `entry_path` (`"{key}/viewport/rows/row-N"`) remain unchanged because `viewport` stays a direct child of `.key(cfg.key)`.
  - `list-box#columns-col-N`'s bounds shrink from `(x, 36, w, 692)` to `(x, 72, w, 656)` (below the 36 px header, or below `header_band` when filter/notices are open), matching `grid#icons` `(201, 72, 999x656)` and `list#list` below its header.
  - `ListTable`'s `sideways_scroll` (`scroll-view#list-scroll`), `backdrop` (`heading_h` over `bg_deep`, body over `bg_base`), and `Bar::follow_across` continue wrapping the outer `Collection` element unchanged.
  - `columns/column.rs:44` `c.bar.area(list)` continues wrapping both header and list; `columns/tests/scrollbar.rs` (`viewport_bottom_pad`, `vertical_bar_clearance`) remains unaffected.
- **Focus & Tab/Shift+Tab:**
  - `Columns` strip focus (`group#columns`, `.active_descendant("columns-col-N")` when empty) still resolves to `list-box#columns-col-N` (`role="list"`, `name="<dir>"`, `description="This directory is empty"` / error / `"Loading"`).
  - `Shift+Tab` from an empty column moves focus to `filter-N-field` (when open) or `Close this pane` (when closed) — now a **sibling** of `list-box#columns-col-N` inside `group#columns-slot-N` (`Mark::Pane("Columns")`), so `within: {"pane": "..."}` still finds header labels/controls while `focus_outside` on `list-box#columns-col-N` succeeds.
  - Unreadable directory `Retry` / `Open as Administrator` buttons mounted via `Collection::empty(...)` remain inside `list-box#columns-col-N` per `docs/keyboard-navigation.md:435`.
  - In `ListTable` (`!cfg.keys_by_host`), verify pointer click inside `viewport` still focuses `list#list` (nearest `.focusable(true)` ancestor of `viewport`) while `on_drag` on the outer wrapper still receives pointer events bubbling from both `list-headings` and `list#list`.
- **Transparency & `reduce_motion`:**
  - `viewport_fill` stays on the inner `list` element below `header`, preserving the no-double-compositing guarantee documented on `Collection::viewport_fill` (`collection/element/mod.rs:343`).
  - `column::shell` entrance transitions (`body_motion`, `shell_motion`) stay on `columns-col-N-body` and `columns-slot-N`.

### Pitfalls / Trade-offs to Watch Out For

- **`Dnd::drop_zone_keyed` key ownership (`crates/strata-components/src/contract/dnd/binder.rs:140-144`):** `drop_zone_keyed` calls `.key(key.key())` on the element it wraps. Do **not** attach `drop_zone_keyed(..., cfg.key, ...)` to the outer wrapper if the inner `list` also uses `.key(cfg.key)` (that would create duplicate keys in the same path). Keeping `drop_zone_keyed` on the inner `list` element preserves `cfg.key` (required by `crates/strata-app/src/columns/tests/dnd.rs:206-210` which queries `drop_zone_for_test(app, column_key)`), while drops over a column's header in `strata-app` are already routed to `(depth, None)` by `columns-host`'s `PointZone` (`crates/strata-app/src/columns/part.rs:52-53` + `ColumnsView::drop_target_at` at `columns/view.rs:424-444`). If component-only tests using `Dnd::rune()` ever need file drops on `Collection::header` directly, the outer wrapper can instead hold a distinct key (e.g. `format!("{}-frame", cfg.key)`) and `columns/tests/dnd.rs:206` would be updated accordingly—prefer keeping `cfg.key` on `list` unless header-drop under `Dnd::rune()` is explicitly needed.
- **`InWindowDrag::view_source_mounted` (`crates/strata-app/src/dnd/drag.rs:123`):** `on_drag_phase` must continue passing `&cfg.key` (not an outer wrapper key) so `"columns-col-*"` and `"list"` source-mounted checks stay valid.
- **Empty-column focus ring:** verify visually (and in `columns/tests/drawn.rs`) that an empty column with keyboard focus draws its focus indicator cleanly with `list-box#columns-col-N` sized below the header.

## Recommended Verification & Regression Tests

- **Unit / integration Rust tests:**
  - Extend `crates/strata-components/src/collection/element/tests.rs` (`sync_restore_reflow_header_status_and_grouped_rest` or a focused assertion alongside the existing `h.o.parts = true` block at `:588-628`): inspect `rt.accessibility_tree()` and assert that the `head` / `head-btn` nodes are **not** descendants of the `Role::ListBox` (or `Role::List`) node, while header clicks (`head_clicks == 1`) and blank-header marquee drags (`sel == [id(0), id(1), id(2)]`) continue to pass.
  - Extend `crates/strata-components/src/list_table/tests/runtime.rs`: assert that `list-headings` / `head-name` are not descendants of `list#list` in the accessibility tree and that clicking a row in `ListTable` still focuses `list`.
  - Extend `crates/strata-app/src/pane_header/nav/tests.rs` (`header_arrow_tab_filter_and_empty_folder_navigation_across_views`): assert in `host.tree()` that `columns-col-*-header`, `columns-col-*-close`, and `filter-*-field` are descendants of `columns-slot-*` (`role="group"`) and **not** descendants of `columns-col-*` (`role="list-box"`).
  - Run:
    ```sh
    mise run test collection::element::tests
    mise run test list_table::tests
    mise run test columns::tests
    mise run test pane_header::nav::tests
    ```
- **QA scenarios:**
  ```sh
  ./scripts/qa.sh \
    empty-directory-focus-and-tab-order \
    column-background-click-focuses-parent \
    context-menu-keeps-column-target \
    focus-order-reaches-files
  ```
- **Interactive AccessKit tree check (`./scripts/qa-drive.sh`):**
  Re-run the `qa-drive.sh` sequence in `Exact Commands` above and verify in `{"query":"tree"}` that:
  - `group#columns-col-2-header` (with `Close this pane` `[focused]` after the second `Shift+Tab`) and `group#filter-1` (when `Ctrl+F` is open) appear as **siblings above** `list-box#columns-col-2` inside `group#columns-slot-2` / `group#columns-col-2-body`, and
  - `group#list-headings` appears as a **sibling above** `list#list` inside `scroll-view#list-scroll`.
