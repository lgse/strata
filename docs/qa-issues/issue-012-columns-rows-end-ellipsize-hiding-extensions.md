# ISSUE-012: Middle-ellipsize Columns view row labels so file extensions stay visible

- **Status:** Open
- **Severity:** P2
- **Category:** Product bug
- **Area / Feature node(s):** `browser/view-modes`, `browser/view-modes/columns`
- **Reproduced at:** `strata-next` @ `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`
- **Reproduction tools:** `./scripts/rune-tool.sh`
- **Origin QA sweep:** `03-browser-2`

## Summary

Columns view rows end-ellipsize long filenames (e.g., `very_long_filename_xxxxxxxxxxxxx…`) instead of middle-ellipsizing them, hiding file extensions and trailing disambiguators at the default 300 px column width. Columns headers, Icons captions, and the List Name column all middle-ellipsize as specified, leaving Columns rows (including Columns filter/search results and the file chooser in Columns mode) and Archive preview rows out of parity. The defect is a single-method discrepancy in `Collection`'s shared `default_label` builder (`crates/strata-components/src/collection/element/row.rs:803-815`), which calls `.truncate()` (`Elide::End`) instead of `.truncate_middle()` (`Elide::Middle`).

## Reproduction

### Preconditions & Setup

- Default `strata-next` preferences, dark theme, `1200x760` viewport at `2x` scale (`--size 1200x760 --scale 2 --settle`), running inside the pinned QA container via `./scripts/rune-tool.sh`.
- Fixture directory containing:
  - `very_long_subdirectory_name_xxxxxxxxxxxxxxxxxxxx_archive_2026/` (with `nested.txt`)
  - `extremely_long_document_name_for_list_and_columns_middle_elision_check_final_2026.tar.gz`
  - `very_long_filename_xxxxxxxxxxxxxxxxxxxx_final_report_2026.txt`
  - `short.txt` (untruncated control)

### Exact Commands

```sh
TREE='{"very_long_filename_xxxxxxxxxxxxxxxxxxxx_final_report_2026.txt":"hello\n","extremely_long_document_name_for_list_and_columns_middle_elision_check_final_2026.tar.gz":"archive\n","very_long_subdirectory_name_xxxxxxxxxxxxxxxxxxxx_archive_2026":{"nested.txt":"x\n"},"short.txt":"ok\n"}'

./scripts/rune-tool.sh --tree "$TREE" --pref browser_mode=columns -- \
  --snap target/rune-tool/repro12-columns.png \
  --tree target/rune-tool/repro12-columns.json \
  --size 1200x760 --scale 2 --settle

./scripts/rune-tool.sh --tree "$TREE" --pref browser_mode=icons -- \
  --snap target/rune-tool/repro12-icons.png \
  --tree target/rune-tool/repro12-icons.json \
  --size 1200x760 --scale 2 --settle

./scripts/rune-tool.sh --tree "$TREE" --pref browser_mode=list -- \
  --snap target/rune-tool/repro12-list.png \
  --tree target/rune-tool/repro12-list.json \
  --size 1200x760 --scale 2 --settle
```

### Observed Output (Actual)

Visual inspection of the three rendered 2x PNGs (`1200x760` logical, `JetBrains Mono` 13 px) confirms Columns rows end-ellipsize while Columns headers, Icons captions, and List Name cells middle-ellipsize:

- **Columns (`browser_mode=columns`, 300 px column width):**
  - Column header (`.../columns-col-1-title`, `rect: [213.0, 44.0, 180.0, 20.0]`): **middle-ellipsized** as `strata-rune…ture-MdXApX` (source `strata-rune-fixture-MdXApX`).
  - Row 1 (`.../rows/row-1/#0/#0/#1/label`, `rect: [233.0, 77.0, 241.0, 16.0]`): **end-ellipsized** as `very_long_subdirectory_name_x…` (`_archive_2026` hidden).
  - Row 2 (`.../rows/row-2/#0/#0/#1/label`, `rect: [233.0, 103.0, 259.0, 16.0]`): **end-ellipsized** as `extremely_long_document_name_for…` (`_final_2026.tar.gz` hidden).
  - Row 3 (`.../rows/row-3/#0/#0/#1/label`, `rect: [233.0, 129.0, 70.2, 16.0]`): untruncated `short.txt`.
  - Row 4 (`.../rows/row-4/#0/#0/#1/label`, `rect: [233.0, 155.0, 259.0, 16.0]`): **end-ellipsized** as `very_long_filename_xxxxxxxxxxxxx…` (`_final_report_2026.txt` hidden).
- **Icons (`browser_mode=icons`, contrasting working view):**
  - Row 1 (`.../line-1/row-1/label`, `rect: [208.73, 155.0, 109.41, 36.0]`): **middle-ellipsized** across 2 lines as `very_long_su…` / `archive_2026`.
  - Row 2 (`.../line-1/row-2/label`, `rect: [333.61, 155.0, 109.41, 36.0]`): **middle-ellipsized** across 2 lines as `extremely_lo…` / `_2026.tar.gz`.
  - Row 4 (`.../line-1/row-4/label`, `rect: [583.36, 155.0, 109.41, 36.0]`): **middle-ellipsized** across 2 lines as `very_long_fi…` / `ort_2026.txt`.
- **List (`browser_mode=list`, contrasting working view):**
  - Row 1 (`.../rows/row-1/#0/#0/cell-name/label`, `rect: [234.0, 103.0, 431.0, 16.0]`): **middle-ellipsized** as `very_long_subdirectory_name…xxxxxxxxxxxx_archive_2026`.
  - Row 2 (`.../rows/row-2/#0/#0/cell-name/label`, `rect: [234.0, 129.0, 431.0, 16.0]`): **middle-ellipsized** as `extremely_long_document_nam…ion_check_final_2026.tar.gz`.
  - Row 4 (`.../rows/row-4/#0/#0/cell-name/label`, `rect: [234.0, 181.0, 431.0, 16.0]`): **middle-ellipsized** as `very_long_filename_xxxxxxxx…xxxxx_final_report_2026.txt`.
  - Non-name metadata cells (e.g., `Type`) end-ellipsize as intended (`Tar archive…`, `Plain text d…`).

Note that in the `--tree` JSON output for Columns and List, the `"text"` property of each row `label` carries the full un-elided string (e.g., `"very_long_filename_xxxxxxxxxxxxxxxxxxxx_final_report_2026.txt"`), because Rune applies `El::truncate` / `El::truncate_middle` during shaping while keeping the full source text for accessibility and inspection. (In contrast, Icons pre-cuts its display text in `CaptionCache`, so its JSON `"text"` already contains `\u2026`.)

### Expected Behavior

Per feature map `browser/view-modes` (*Loading and names*):

> Long filenames are middle-ellipsized in Columns rows and headings, Icons captions, and the List Name column, so the extension stays visible. (`lgse/strata#1143`)

All three long entries in Columns view must middle-ellipsize so the trailing suffix and extension (`.txt`, `.tar.gz`, `_archive_2026`) remain visible, matching Columns headers, Icons captions, and the List Name column.

## Root Cause Analysis

### Primary Code Locations

- `crates/strata-components/src/collection/element/row.rs:802-815` (`default_label`) — builds the default `Collection` row label using `.truncate()` (end-elision) instead of `.truncate_middle()`.
- `crates/strata-components/src/collection/element/row.rs:588-592` (`item`) — falls back to `default_label(rcx)` whenever `cfg.label` is `None` and the row is not renaming.
- `crates/strata-components/src/columns/view.rs:477-543, 605-636` (`collection`, `new_column_collection`) — builds each Columns pane's `Collection` without calling `.label(...)`, inheriting `default_label`.
- `crates/strata-app/src/columns/view.rs:183-213` (`column_collection`) — host customization callback for Columns `Collection`; configures `.icon(...)` and `.rename(...)` but does not override `.label(...)`.
- `crates/strata-components/src/columns/badge.rs:197-215` (`content`) — wraps the `label` element produced by `default_label` inside `with_detail` and a `row().grow(1.0).h_full().min_w(0.0)` container, so the label truncates directly via `default_label`'s elision mode.

### Causal Chain

1. `crates/strata-app/src/columns/view.rs:96-140` constructs `ColumnsView::new(...)` with `.collection(column_collection)`.
2. For each visible column, `crates/strata-components/src/columns/view.rs:477-543` calls `new_column_collection(sh, serial, key)` (`view.rs:605-636`) and passes it through `hosted(...)` -> `column_collection(...)` (`crates/strata-app/src/columns/view.rs:183-213`). Neither `ColumnsView` nor `column_collection` sets `.label(...)`, so `cfg.label` stays `None`.
3. When `Collection` renders each row in `crates/strata-components/src/collection/element/row.rs:588-592`:
   ```rust
   let label_el = match (&cfg.rename, &cfg.label) {
       (Some((_, slot)), _) if state.renaming => (slot.build)(s, rcx),
       (_, Some(slot)) => (slot.build)(s, rcx),
       _ => default_label(rcx),
   };
   ```
4. `default_label` (`crates/strata-components/src/collection/element/row.rs:802-815`) constructs the row's text element with `.truncate()`:
   ```rust
   /// The entry's name, cut short with an ellipsis.
   fn default_label(rcx: &RowCx<'_>) -> El {
       let kit = &rcx.look.kit;
       let spans = rcx.state.marks.name_matches.spans(rcx.look);
       text(rcx.entry.shown_name().to_owned())
           .spans(spans)
           .key(LABEL)
           .a11y_hidden()
           .font(kit.ty.ui_compact)
           .color(kit.c.text_base)
           .truncate()
           .shrink()
           .min_w(0.0)
   }
   ```
5. In Rune (`crates/rune/src/el/text/wrap.rs:135-153` at rev `657ec3e`), `.truncate()` sets `Elide::End` (replacing the trailing characters with `"…"`), whereas `.truncate_middle()` sets `Elide::Middle` (keeping both prefix and suffix around `"…"`).
6. `columns/badge.rs:197-215` places that `label_el` into `with_detail(...)` and `row().grow(1.0).h_full().min_w(0.0).center_y().child(label)`, constraining its width to the column width minus icon, insets, and (for folders) disclosure chevron. Any filename wider than ~259 px (file) or ~241 px (folder) at default 300 px column width is therefore end-elided, cutting off the extension.

### Contrasting Working Code Paths & Related Callers

Every other browser filename surface already uses middle-elision:

- **List Name column (`crates/strata-components/src/list_table/rows.rs:21-35`):** `ListTable::collection_with` (`list_table/mod.rs:385`) overrides `.label(self.shared.label.clone().unwrap_or_else(rows::label))`. `rows::label` is line-for-line identical to `default_label`, except line 31 calls `.truncate_middle()`:
  ```rust
  pub(super) fn label<S: 'static>() -> Slot<S> {
      Slot::pure(|_: &S, rcx: &RowCx<'_>| {
          let kit = &rcx.look.kit;
          let spans = rcx.state.marks.name_matches.spans(rcx.look);
          text(rcx.entry.shown_name().to_owned())
              .spans(spans)
              .key(LABEL)
              .a11y_hidden()
              .font(kit.ty.ui_compact)
              .color(kit.c.text_base)
              .truncate_middle()
              .shrink()
              .min_w(0.0)
      })
  }
  ```
- **List filtered/search results (`crates/strata-app/src/list/view.rs:60-145`):** overrides `.label(Slot::new(results_label_version, results_label))`, where `results_label` calls `.truncate_middle()` at line 104 on both the entry name and its relative path.
- **Columns column headers (`crates/strata-components/src/columns/column.rs:346-364`):** `title_label` calls `.truncate_middle()` at line 357.
- **Icons captions (`crates/strata-components/src/icons_grid/mod.rs:379`, `tile.rs:214-251`, `caption.rs:152-200`):** `IconsGrid` overrides `.label(tile::label_slot(shared, b))` for both normal listings and search results, pre-cutting multi-line captions around a middle `"…"` in `CaptionCache::get_drawn`.

Complete audit of all other `Collection::new` callers and sibling row components to confirm whether any caller wants end-truncation from `default_label`:

- **Columns filtered/search results (`crates/strata-app/src/columns/view.rs`, `crates/strata-components/src/columns/badge.rs:78-99`):** rendered through the same `ColumnsView` / `default_label` (`with_detail` stacks a 2-line wrapped path below `label`). Changing `default_label` to `.truncate_middle()` fixes Columns search/filter hits as well.
- **Portal file chooser (`crates/strata-app/src/chooser/`):** embeds the active browser view (`Columns`, `Icons`, or `List`) directly. Fixing `default_label` fixes chooser rows in Columns mode automatically.
- **Archive preview rows (`crates/strata-components/src/viewers/archive/mod.rs:326-384`):** calls `Collection::new(...)` with `.content(...)` and no `.label(...)`, so it also uses `default_label`. Archive members are file/folder names, so middle-ellipsizing them keeps member extensions visible too.
- **IconPicker (`crates/strata-components/src/controls/icon_picker/view.rs:347-376`):** overrides `.label(Slot::pure(|_, _| el().a11y_hidden()))`; unaffected.
- **Sidebar (`crates/strata-components/src/sidebar/rows.rs:94-119`):** does not use `Collection`; renders `full_row` directly with `.truncate()` for place/device labels (unaffected).
- **`Collection` group headers (`crates/strata-components/src/collection/element/row.rs:755-760`, `mod.rs:649`):** use `text(group.label.to_string()).truncate()` separately from `default_label`; type group headers continue to end-truncate.
- **Gallery scenes (`crates/strata-gallery/src/scenes/c{1,3,4,5,18,21,22,23,24,25}.rs`, `examples/{dnd_wiring,clipboard_wiring}`):** all showcase file-entry collections; none rely on end-truncation of filenames.

No production caller of `Collection::default_label` wants end-truncation.

### Why Existing Tests Missed It

1. **Rune inspection API blind spot:** `rune::runtime::ElementInfo` (`crates/rune/src/runtime/elements.rs:70-75, 474-475`) exposes only `truncate: bool` and `text_cut: bool`, not `Elide` mode (`End` vs `Middle` vs `Head`) or the elided string (`Node::elided` is crate-private in `rune`). `ElementInfo::text` and accessibility labels intentionally carry the full un-elided filename, so any test inspecting `ElementInfo::text`, `truncate`, or `text_cut` passes identically for `.truncate()` and `.truncate_middle()`.
2. **Existing `Collection` / `Columns` unit tests bypass or don't check elision mode:**
   - `crates/strata-components/src/collection/element/tests.rs:86-89` and `crates/strata-components/src/columns/tests/drawn.rs:83-86` override `.label(Slot::pure(...))` with bare `rune::text(...)`, bypassing `default_label`.
   - `crates/strata-components/src/columns/tests/tooltip.rs:15-254` exercises `default_label` on `LONG_NAME = "extremely-long-column-filename-that-must-truncate-in-standard-width.txt"`, but only asserts hover tooltip activation (`name_truncated`, which compares `rune::text::advance` against available width regardless of elision position).
3. **QA scenarios (`tests/qa/scenarios/view_switching/`):** verify column autofit (`column-autofit-stays-inside.jsonl`), focus, and view switching via AT-SPI/accessibility state, which always exposes the full un-elided filename.

## Suggested Fix Direction

- **Primary change (`crates/strata-components/src/collection/element/row.rs:802-815`):**
  Change `.truncate()` to `.truncate_middle()` in `default_label` (and update its doc comment to note middle-ellipsization, matching `list_table/mod.rs:228` and `collection/element/mod.rs:303`):
  ```rust
  /// The entry's name, middle-ellipsized so the extension stays visible.
  fn default_label(rcx: &RowCx<'_>) -> El {
      let kit = &rcx.look.kit;
      let spans = rcx.state.marks.name_matches.spans(rcx.look);
      text(rcx.entry.shown_name().to_owned())
          .spans(spans)
          .key(LABEL)
          .a11y_hidden()
          .font(kit.ty.ui_compact)
          .color(kit.c.text_base)
          .truncate_middle()
          .shrink()
          .min_w(0.0)
  }
  ```
- **Optional cleanup (`crates/strata-components/src/list_table/rows.rs:21-35` and `crates/strata-components/src/list_table/mod.rs:385`):**
  Once `default_label` uses `.truncate_middle()`, `list_table/rows.rs::label` is an exact duplicate of `default_label`. `ListTable::collection_with` can either leave `.label(...)` unset when `self.shared.label` is `None` (applying `.label(slot)` only if `Some(slot)`) and delete `rows::label`, eliminating duplicate code across `strata-components`.
- **Invariants & edge cases to preserve:**
  - `NameMatches` highlight spans (filter / 10xer `f` and `s` search hits): Rune's `Elision::mark` (`crates/rune/src/runtime/commit/text_layout.rs:168-177`) maps `Span` byte ranges across `Elide::Middle`, highlighting matches in both prefix and suffix, matching List rows.
  - Columns filter/search detail rows (`columns/badge.rs:78-99`, `with_detail`): `.truncate_middle()` invokes the exact same `set_one_line` flex rules (`flex-shrink: 1`, automatic `min-width: 0`) as `.truncate()`, so layout inside `with_detail` is unchanged.
  - Inline rename (`row.rs:588-592`): `cfg.rename` still replaces `default_label` while `state.renaming` is true.
  - Entry hover tooltips (`columns/badge.rs:140-154`, `name_truncated`) and column double-click autofit (`columns/fit.rs:24-57`, `content_width`): both measure the full `shown_name` advance and remain unaffected.
  - Columns size badges (`columns_show_sizes`) and folder disclosure chevrons: width constraints are unchanged; the suffix/extension stays visible up to the badge/chevron boundary.
  - Accessibility, transparency, and `reduce_motion`: row accessible labels remain the full `entry.name` (`row.rs:615, 669`), and static text shaping is unaffected by transparency or motion settings.
- **Pitfalls / trade-offs:**
  - Do not change `header_line` (`row.rs:756`) or `collection/element/mod.rs:649` (type-group headings) or `sidebar/rows.rs:99` (sidebar places/devices) to `.truncate_middle()`; only file/entry names should middle-ellipsize.
  - Keep the fix inside `strata-components` (`default_label`) rather than adding a Columns-only override in `strata-app/src/columns/view.rs`, so Columns, Columns search hits, file chooser Columns mode, and Archive preview rows all stay consistent by default.

## Recommended Verification & Regression Tests

- **Unit / integration Rust test(s):**
  - Own the regression test in `crates/strata-components/src/columns/tests/drawn.rs` (or `crates/strata-components/src/columns/tests/tooltip.rs` / `crates/strata-components/src/collection/element/tests.rs`), using `Collection`'s default label (do **not** override `.label(...)`).
  - Because `ElementInfo` does not expose `Elide`, verify observable middle-elision behavior via Rune's public `Runtime::text_offset_at(label_path, x, y)` API (which maps hit points through `Elision::content` in `crates/rune/src/runtime/selection/selectable.rs:624`):
    - Render a `ColumnsView` (default 300 px column) containing `LONG_NAME` (e.g., `"very_long_filename_xxxxxxxxxxxxxxxxxxxx_final_report_2026.txt"`).
    - Find the row's `label` `ElementInfo`, confirm `info.text_cut` is `true`, and sample `rt.text_offset_at(&info.path, x, y)` across `x` inside the label's `rect` (e.g., 16 evenly spaced points from left to right).
    - Assert that sampled content byte offsets include both prefix bytes (`< 16`) and interior trailing/extension bytes (`LONG_NAME.len() - ".txt".len() .. LONG_NAME.len()`). Under `Elide::End`, `Elision::content` jumps from `head` directly to `LONG_NAME.len()` and never returns any interior tail offset, so this test fails reliably before the fix and passes after without brittle pixel-geometry assertions.
  - Run targeted headless tests:
    ```sh
    mise run test columns::
    mise run test list_table::
    mise run test collection::element::
    mise run test viewers::archive::
    ```
- **QA scenarios:**
  ```sh
  ./scripts/qa.sh column-autofit-stays-inside
  ./scripts/qa.sh switching-keeps-directory-and-sort
  ```
- **Visual / interactive check:**
  Re-run the `./scripts/rune-tool.sh` Columns command from *Exact Commands* above and inspect `target/rune-tool/repro12-columns.png` to verify that:
  - `very_long_filename_xxxxxxxxxxxxxxxxxxxx_final_report_2026.txt` renders with `…` in the middle and `.txt` visible at the right end.
  - `extremely_long_document_name_for_list_and_columns_middle_elision_check_final_2026.tar.gz` renders with `.tar.gz` visible at the right end.
  - `very_long_subdirectory_name_xxxxxxxxxxxxxxxxxxxx_archive_2026` renders with `_2026` (or `_archive_2026`) visible before the folder disclosure chevron.
