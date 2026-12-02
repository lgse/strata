# ISSUE-013: Show paths relative to the filtered folder in Columns recursive pane-filter results

- **Status:** Open
- **Severity:** P2
- **Category:** Product bug
- **Area / Feature node(s):** `browser/search/filter`
- **Reproduced at:** `strata-next` @ `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`
- **Reproduction tools:** `./scripts/qa-drive.sh`
- **Origin QA sweep:** `04-browser-3`

## Summary

In Columns view, recursive pane-filter results (`Ctrl+F` / type-to-search with **Include subfolders** enabled, and 10xer mode `s` forced recursive search) render each hit's full absolute filesystem path beneath its filename and expose that full path in its AccessKit description, instead of the path relative to the filtered folder. List and Icons views correctly strip the filtered folder prefix and display relative paths (e.g. `alpha/report.md`), while switching back to Columns immediately reverts every row to the full absolute path (e.g. `/tmp/strata-qa-fixture-aJNOfT/alpha/report.md`), causing unnecessary two-line wrapping inside the 300 px column.

## Reproduction

### Preconditions & Setup

- Default local folder fixture with nested files:
  - `report-root.md` (direct child of `$root`)
  - `duck.md` (direct child of `$root`)
  - `alpha/report.md` (1 level deep)
  - `alpha/nested/deep-report.md` (2 levels deep)
- Preferences: `browser_mode = "columns"`, `filter_include_subfolders = true` (the default).
- Viewport: default `1200x760`, scale `2x`, default dark theme (Tokyo Night).

### Exact Commands

```sh
cd /home/wmfeht/dev/strata-worktrees/repro-13

FIXTURE='{"alpha":{"report.md":"alpha report","nested":{"deep-report.md":"deep"}},"duck.md":"root duck","report-root.md":"root report"}'

./scripts/qa-drive.sh start --tree "$FIXTURE" \
  --pref browser_mode=columns \
  --pref filter_include_subfolders=true

# 1. Columns recursive Ctrl+F filter (BUG: shows absolute /tmp/... paths)
./scripts/qa-drive.sh send \
  '{"key":"ctrl+f"}' \
  '{"type":"report"}' \
  '{"wait":{"matches":["report-root.md","report.md","deep-report.md"],"dir":"$root"}}'
./scripts/qa-drive.sh send '{"query":"tree"}'
./scripts/qa-drive.sh send '{"query":"elements"}'
./scripts/qa-drive.sh screenshot columns-filter.png --scale 2

# 2. Switch to List (Ctrl+3): shows relative paths
./scripts/qa-drive.sh send '{"key":"ctrl+3"}' '{"step_ms":200}' '{"query":"tree"}'
./scripts/qa-drive.sh screenshot list-filter.png --scale 2

# 3. Switch to Icons (Ctrl+2): shows relative paths
./scripts/qa-drive.sh send '{"key":"ctrl+2"}' '{"step_ms":200}' '{"query":"tree"}'
./scripts/qa-drive.sh screenshot icons-filter.png --scale 2

# 4. Switch back to Columns (Ctrl+1): reverts to absolute paths
./scripts/qa-drive.sh send '{"key":"ctrl+1"}' '{"step_ms":200}' '{"query":"tree"}'

# 5. Control check: Columns with filter_include_subfolders=false (no detail path shown)
./scripts/qa-drive.sh restart --pref browser_mode=columns --pref filter_include_subfolders=false
./scripts/qa-drive.sh send \
  '{"key":"ctrl+f"}' \
  '{"type":"report"}' \
  '{"wait":{"matches":["report-root.md"],"dir":"$root"}}' \
  '{"query":"tree"}'

# 6. 10xer mode `s` forced recursive search in Columns (same bug; footer shows relative path)
./scripts/qa-drive.sh restart --pref browser_mode=columns --pref tenxer_mode=true
./scripts/qa-drive.sh send \
  '{"key":"s"}' \
  '{"type":"report"}' \
  '{"key":"Return"}' \
  '{"wait":{"matches":["report-root.md","report.md","deep-report.md"],"dir":"$root"}}' \
  '{"query":"tree"}'
./scripts/qa-drive.sh screenshot columns-tenxer-s.png --scale 2

./scripts/qa-drive.sh stop
```

### Observed Output (Actual)

Fixture root created by `qa-drive.sh`: `/tmp/strata-qa-fixture-aJNOfT`.

**1. Columns recursive `Ctrl+F` (`{"query":"tree"}`):**

```text
list-box#columns-col-1 role="list" name="strata-qa-fixture-aJNOfT" description="Files" (201,36 300x692)
  text-input#filter-1-field role="text" name="Filter this pane (Ctrl+F)" text="report" [focused] (229,80 260x16)
  list-box-option#row-3 role="list item" name="report-root.md" description="File, /tmp/strata-qa-fixture-aJNOfT/report-root.md" (201,104 300x52)
  list-box-option#row-4 role="list item" name="report.md" description="File, /tmp/strata-qa-fixture-aJNOfT/alpha/report.md" (201,156 300x52)
  list-box-option#row-5 role="list item" name="deep-report.md" description="File, /tmp/strata-qa-fixture-aJNOfT/alpha/nested/deep-report.md" (201,208 300x52)
```

**Columns `{"query":"elements"}` (`detail/label` nodes):**

```json
{"key": "label", "path": ".../rows/row-3/#0/#0/#1/#0/detail/label", "rect": [233.0, 127.0, 259.0, 24.0], "text": "/tmp/strata-qa-fixture-aJNOfT/report-root.md"}
{"key": "label", "path": ".../rows/row-4/#0/#0/#1/#0/detail/label", "rect": [233.0, 179.0, 259.0, 24.0], "text": "/tmp/strata-qa-fixture-aJNOfT/alpha/report.md"}
{"key": "label", "path": ".../rows/row-5/#0/#0/#1/#0/detail/label", "rect": [233.0, 231.0, 259.0, 24.0], "text": "/tmp/strata-qa-fixture-aJNOfT/alpha/nested/deep-report.md"}
```

Visual inspection of `columns-filter.png` (`2400x1520` at 2x scale): inside the 300 px column, every result row renders its full absolute path in muted small text wrapped across two lines (`24 px` tall inside `52 px` rows):
- `report-root.md` -> `/tmp/strata-qa-fixture-aJNOfT/report-` / `root.md`
- `report.md` -> `/tmp/strata-qa-fixture-` / `aJNOfT/alpha/report.md`
- `deep-report.md` -> `/tmp/strata-qa-fixture-` / `aJNOfT/alpha/nested/deep-report.md`

**2. Same query switched to List (`Ctrl+3`) and Icons (`Ctrl+2`):**

```text
# List
list#list role="list" name="Search results" (201,104 999x624)
  list-item#row-3 role="list item" name="report-root.md" description="report-root.md" (201,104 999x40)
  list-item#row-4 role="list item" name="report.md" description="alpha/report.md" (201,144 999x40)
  list-item#row-5 role="list item" name="deep-report.md" description="alpha/nested/deep-report.md" (201,184 999x40)

# Icons
grid#icons role="table" name="Search results" (201,104 999x624)
  grid-cell#row-3 role="table cell" name="report-root.md" description="report-root.md" (201,104 125x138)
    label#details role="label" name="report-root.md" (213,223 100x14)
  grid-cell#row-4 role="table cell" name="report.md" description="alpha/report.md" (326,104 125x138)
    label#details role="label" name="alpha/report.md" (335,207 107x14)
  grid-cell#row-5 role="table cell" name="deep-report.md" description="alpha/nested/deep-report.md" (451,104 125x138)
    label#details role="label" name="alpha/nested/deep-report.md" (456,223 115x14)
```

Visual inspection of `list-filter.png` and `icons-filter.png`: both cleanly display single-line relative paths (`report-root.md`, `alpha/report.md`, `alpha/nested/deep-report.md`; truncated to `alpha/nested/de…` on the narrow Icons tile).

**3. Switching back to Columns (`Ctrl+1`):**

```text
list-box-option#row-3 role="list item" name="report-root.md" description="File, /tmp/strata-qa-fixture-aJNOfT/report-root.md" (201,104 300x52)
list-box-option#row-4 role="list item" name="report.md" description="File, /tmp/strata-qa-fixture-aJNOfT/alpha/report.md" (201,156 300x52)
list-box-option#row-5 role="list item" name="deep-report.md" description="File, /tmp/strata-qa-fixture-aJNOfT/alpha/nested/deep-report.md" (201,208 300x52)
```

**4. Columns with `filter_include_subfolders = false` (control):**

```text
list-box-option#row-3 role="list item" name="report-root.md" description="File" (201,104 300x26)
```

**5. Columns in 10xer mode (`s` forced recursive search):**

```text
list-box-option#row-3 role="list item" name="report-root.md" description="File, /tmp/strata-qa-fixture-aJNOfT/report-root.md" [focused] (201,72 300x52)
list-box-option#row-4 role="list item" name="report.md" description="File, /tmp/strata-qa-fixture-aJNOfT/alpha/report.md" (201,124 300x52)
list-box-option#row-5 role="list item" name="deep-report.md" description="File, /tmp/strata-qa-fixture-aJNOfT/alpha/nested/deep-report.md" (201,176 300x52)
label#footer-hit role="label" name="report-root.md" (107,738 92x12)
```

Visual inspection of `columns-tenxer-s.png` confirms the direct contradiction within the same frame: the focused row displays `/tmp/strata-qa-fixture-aJNOfT/report-` / `root.md` while the footer at the bottom-left simultaneously renders the relative path `report-root.md`.

### Expected Behavior

Per `browser/search/filter` (`features/browser/search/filter/index.md:61`, `lgse/strata#345`):
- *"Recursive results show their path relative to the filtered folder below the name."*
- *"With **Include subfolders** off, only immediate files and folders match, without path subtitles."*

In Columns view, recursive filter results (`Ctrl+F` with **Include subfolders** enabled, and 10xer `s` recursive search) must display and announce paths relative to the filtered folder (`report-root.md`, `alpha/report.md`, `alpha/nested/deep-report.md`), matching List and Icons views.

## Root Cause Analysis

### Primary Code Locations

- `crates/strata-app/src/filter/mod.rs:102-110` (`OpenIn::show_hits`) — in the `Where::Columns` arm, calls `hits::paths(&app.filter.found)` without passing `self.folder` (the filtered folder root).
- `crates/strata-app/src/filter/hits.rs:60-65` (`paths`) — builds `HashMap<EntryId, String>` by calling `entry.location.display_path()` verbatim instead of stripping the filtered folder prefix.
- `crates/strata-core/src/model/mod.rs:545-556` (`Location::display_path`) — returns the full native filesystem path string for `LocationKind::Native(path)`.
- `crates/strata-app/src/columns/listings.rs:206-215, 292-302` (`Listings::describe_hits`, `Listings::hit_path`, `ColumnSources::has_details`, `ColumnSources::detail`) — stores `hit_paths` verbatim and returns `self.hit_path(depth, index)` directly as `ColumnSources::detail`.
- `crates/strata-components/src/columns/badge.rs:52-62, 78-99, 295-337` (`detail_text_in`, `with_detail`, `describe`) — renders `ColumnSources::detail` beneath the row filename (wrapped up to 2 lines via `wrap_anywhere().max_lines(2)`) and appends it to the row's AccessKit `description`.
- `crates/strata-app/src/filter/switch.rs:49-51` (`follow`) — on view switch into Columns, calls `next.show_hits(app, HitsUpdate::plain(hits, false), tx)`, which re-enters `OpenIn::show_hits` and overwrites List/Icons relative paths with Columns absolute paths.

### Causal Chain

1. User opens a local folder (`open.folder = Location::Native("/tmp/strata-qa-fixture-aJNOfT")`) in Columns view and triggers recursive filtering (`Ctrl+F` with `filter_include_subfolders = true`, or 10xer `s` setting `forced_recursive = true`).
2. `filter::search()` (`crates/strata-app/src/filter/mod.rs:543-570`) resolves `search_scope(...)` (`L515-L540`), sets `app.filter.pane.recursive = true` (`L559`), and launches the background `DirectorySearch` over `root`.
3. When results arrive in `filter::delivered()` (`L644-L666`), `build_hits()` (`L598-L616`) converts each `SearchItem` via `hits::entry_of(item)` (`crates/strata-app/src/filter/hits.rs:39-58`), storing `Location::local(item.path.clone())` in `app.filter.found`, and invokes `open.show_hits(app, update, tx)` (`L655`). The same `open.show_hits` call also runs on result pruning (`apply_pruned_results`, `L809`) and view switching into Columns (`filter::switch::follow`, `crates/strata-app/src/filter/switch.rs:50`).
4. `OpenIn::show_hits` (`crates/strata-app/src/filter/mod.rs:102-110`) executes:
   ```rust
   Where::Columns => {
       let paths = hits::paths(&app.filter.found);
       let details = app.filter.pane.recursive;
       app.columns.describe_hits(paths, details);
       app.columns.show_hits(self.depth, update, tx);
   }
   ```
   Although `self: &OpenIn` already holds `self.folder: Location` (`L94-L98`), it is never passed to `hits::paths`.
5. `hits::paths` (`crates/strata-app/src/filter/hits.rs:60-65`) unconditionally maps every hit to `entry.location.display_path()`:
   ```rust
   pub(super) fn paths(found: &HashMap<EntryId, FileEntry>) -> HashMap<EntryId, String> {
       found
           .iter()
           .map(|(id, entry)| (*id, entry.location.display_path()))
           .collect()
   }
   ```
   `Location::display_path()` (`crates/strata-core/src/model/mod.rs:545-556`) returns the full native path (`"/tmp/strata-qa-fixture-aJNOfT/alpha/report.md"`).
6. `Columns::describe_hits` (`crates/strata-app/src/columns/filtered.rs:90-92`) forwards `(paths, details)` into `Listings::describe_hits` (`crates/strata-app/src/columns/listings.rs:206-209`).
7. During rendering and accessibility tree construction, `ColumnSources::detail` (`crates/strata-app/src/columns/listings.rs:297-302`) returns `self.hit_paths.get(&hits.id_at(index))` unchanged. `badge::with_detail` (`crates/strata-components/src/columns/badge.rs:78-99`) renders that full path as the row subtitle, and `badge::describe` (`L323-L325`) appends it to the AccessKit row `description`.

### Contrasting Working Code Paths & Related Callers

- **List & Icons views (working):** Both read paths via `crate::filter::pane::relative_path_of` and `path_of` (`crates/strata-app/src/filter/pane.rs:396-409`):
  ```rust
  pub(crate) fn relative_path_of(app: &App, id: EntryId) -> Option<&std::path::Path> {
      if !app.filter.pane.recursive {
          return None;
      }
      let open = app.filter.open_in.as_ref()?;
      let root = open.folder.native_path()?;
      let entry = app.filter.found.get(&id)?;
      let path = entry.location.native_path()?;
      Some(path.strip_prefix(root).unwrap_or(path))
  }

  pub(crate) fn path_of(app: &App, id: EntryId) -> Option<String> {
      relative_path_of(app, id).map(|path| path.to_string_lossy().into_owned())
  }
  ```
  Callers:
  - `crates/strata-app/src/list/view.rs:135-138` (List row subtitle)
  - `crates/strata-app/src/icons/view.rs:129, 132` (Icons tile detail)
  - `crates/strata-app/src/single/mod.rs:350, 356` (List & Icons AccessKit row description)
- **10xer mode footer hit path (working):** `crates/strata-app/src/filter/tenxer.rs:97-114` (`current_hit_path`) independently strips `open.folder.native_path()` via `path.strip_prefix(root).unwrap_or(path)`.
- **Non-native / URI locations (`sftp://`, `trash:///`, `recent:///`):**
  - `prepare_open()` (`crates/strata-app/src/filter/mod.rs:263-267`) sets `Shows::InPlace` whenever `opening.folder.native_path()` is `None`.
  - `queried()` (`L413-L420`) routes `Shows::InPlace` directly to `apply_in_place()`, bypassing `searching()`, `search()`, `delivered()`, `show_hits()`, and `describe_hits()`. Both `searching()` (`L460`) and `search()` (`L547`) also explicitly return early when `open.folder.native_path().is_none()`, and `tenxer::begin_listing_search()` (`crates/strata-app/src/filter/tenxer.rs:275`) rejects non-native folders.
  - Consequently, non-native / URI locations always filter the already-loaded folder entries in place with no recursion and no path subtitle in any view (Columns, List, or Icons).
  - If `hits::paths` is ever passed a non-native `Location` in unit tests or future code, note that `pane::relative_path_of` returns `None` when either `root.native_path()` or `entry.location.native_path()` is `None`, whereas `Location::display_path()` returns the sanitized URI (credentials stripped). Sharing one helper ensures Columns, List, and Icons remain identical for both native and non-native locations.
- **Other `hits::paths` callers:** None—`crates/strata-app/src/filter/mod.rs:106` is the sole caller in the workspace.

### Why Existing Tests Missed It

- `crates/strata-app/src/columns/listings/tests.rs:1-31` only tests `column_spinner_waits_for_grace_period_unless_explicitly_busy`; it has no test for `describe_hits` or `ColumnSources::detail`.
- `crates/strata-app/src/columns/tests/filter.rs:57-150` asserts only entry filenames (`names()`), filter field state (`fields()`), and selection (`selected()`), never row `description` or `detail`.
- `crates/strata-app/src/filter/tests.rs:132-408` checks `shown_names`, `found.len()`, and `status_nodes` across Columns/List/Icons, never verifying the detail text or AccessKit row description.
- `crates/strata-app/src/filter/tests/in_place.rs:132-314` tests non-local URI filtering (`trash:///`, `recent:///`, `sftp://...`), which uses `Shows::InPlace` and never invokes `show_hits()` or `describe_hits()`.
- All QA scenarios under `tests/qa/scenarios/search_filter_sort/` (including `type-to-search-finds-nested.jsonl`) and `tests/qa/scenarios/filter_results/` assert `matches` (filenames only) and never inspect row descriptions or rendered detail paths.

## Suggested Fix Direction

- **Unify relative-path formatting in `crates/strata-app/src/filter/hits.rs` (owned by `strata-app`, zero `strata-components` changes needed):**
  - Extract a small pure helper (e.g. `pub(super) fn relative_path<'a>(root: &Location, location: &'a Location) -> Option<&'a std::path::Path>` or `relative_display_path(root: &Location, location: &Location) -> Option<String>`) implementing the exact `strip_prefix` rule currently in `pane::relative_path_of`:
    ```rust
    pub(super) fn relative_path<'a>(root: &Location, location: &'a Location) -> Option<&'a Path> {
        let root = root.native_path()?;
        let path = location.native_path()?;
        Some(path.strip_prefix(root).unwrap_or(path))
    }
    ```
  - Update `hits::paths(root: &Location, found: &HashMap<EntryId, FileEntry>) -> HashMap<EntryId, String>` to use `relative_path(root, &entry.location)` (converting with `.to_string_lossy().into_owned()`), omitting entries where `relative_path` is `None` (or falling back to `entry.location.display_path()` only if intentional for hypothetical non-native hits—matching `pane::relative_path_of` by returning `None` guarantees exact Columns/List/Icons parity).
  - Pass `&self.folder` from `OpenIn::show_hits` (`crates/strata-app/src/filter/mod.rs:106`):
    ```rust
    Where::Columns => {
        let paths = hits::paths(&self.folder, &app.filter.found);
        let details = app.filter.pane.recursive;
        app.columns.describe_hits(paths, details);
        app.columns.show_hits(self.depth, update, tx);
    }
    ```
  - Reuse the same `hits::relative_path` helper in `pane::relative_path_of` (`crates/strata-app/src/filter/pane.rs:396-405`) and `tenxer::current_hit_path` (`crates/strata-app/src/filter/tenxer.rs:97-114`) so all three sites share a single source of truth and cannot drift again.
- **Invariants & edge cases to preserve:**
  - **Columns / Icons / List parity:** Direct children of the filtered folder show `report-root.md`; nested hits show `alpha/report.md` and `alpha/nested/deep-report.md` identically in all three views, including across `Ctrl+1`/`Ctrl+2`/`Ctrl+3` view switches and live result pruning.
  - **Non-recursive filter (`filter_include_subfolders = false` or 10xer `f`):** `details` (`app.filter.pane.recursive`) is `false`, so `has_details(depth)` remains `false`, rows stay `look.row.columns` (`26 px`) tall, and no path subtitle or path description is shown.
  - **10xer `s` forced recursive search:** `app.filter.pane.recursive` is `true`, so Columns rows and the `footer-hit` label both show the same relative path.
  - **Non-native / URI locations (`sftp://`, `trash:///`, `recent:///`):** Remain `Shows::InPlace` with no path subtitle.
  - **Multi-column Columns view (filtering a non-root column at `depth > 0`):** `self.folder` is column `self.depth`'s folder (`opening_in` reads `app.browser.location_at(depth)`), so stripping `&self.folder` produces paths relative to the filtered column's folder—not column 0.
  - **Hit outside `root` (defensive fallback):** `path.strip_prefix(root).unwrap_or(path)` falls back to the full path rather than panicking or hiding the path.
  - **Non-UTF-8 paths:** `to_string_lossy()` matches existing `pane::path_of` and `Location::display_path`.
  - **No i18n / `strata-components` / theme / animation changes required:** File paths are never localized, and `badge::with_detail` / `badge::describe` already consume `ColumnSources::detail` with semantic `Kit` tokens (`kit.ty.small`, `kit.c.text_muted`).
- **Pitfalls to watch out for:**
  - Do **not** strip against `self.columns[0].location()` inside `Listings`; a user can filter column `depth > 0` in Columns view, where the filtered folder is `self.folder` (column `depth`'s location). Passing `&self.folder` from `OpenIn::show_hits` handles arbitrary column depths automatically.
  - Because `hits::paths` is recomputed inside `OpenIn::show_hits`, check that `apply_pruned_results` (`filter/mod.rs:809`) and `switch::follow` (`filter/switch.rs:50`) both pass through `show_hits` (verified: both already do).

## Recommended Verification & Regression Tests

- **Unit / integration Rust tests:**
  1. Pure unit test in `crates/strata-app/src/filter/tests.rs` (or a new `crates/strata-app/src/filter/hits/tests.rs` declared via `#[cfg(test)] mod tests;`) verifying `hits::paths(&root, &found)`:
     - direct child (`root/report-root.md` -> `"report-root.md"`),
     - nested descendant (`root/alpha/nested/deep-report.md` -> `"alpha/nested/deep-report.md"`),
     - path outside `root` falls back to full path,
     - non-native `Location::uri(...)` root/entry returns no relative path (matching `pane::relative_path_of`).
  2. Extend `crates/strata-app/src/filter/tests.rs` (`hosted::live_tenxer_and_subfolder_toggles_and_partial_coverage_lifecycle` or `crates/strata-app/src/columns/tests/filter.rs`) to assert that:
     - In Columns with `filter_include_subfolders = true`, the AccessKit row `description` for `note-b.md` ends with `"alpha-folder/note-b.md"` and does **not** contain `dir.path().to_string_lossy()`, matching List and Icons (`"alpha-folder/note-b.md"`).
     - Filtering a nested open column (`depth = 1`) in Columns reports paths relative to column 1's folder, not column 0.
     - With `filter_include_subfolders = false`, the Columns row description has no path subtitle.
     - Switching Columns -> List -> Columns (`Ctrl+3` then `Ctrl+1`) preserves the relative path in Columns.
     - 10xer `s` recursive search in Columns shows relative paths matching the footer hit path.
  3. Run:
     ```sh
     mise run test filter::
     mise run test columns::
     ```
- **QA scenarios:**
  - Run targeted filter scenarios in the pinned container:
    ```sh
    ./scripts/qa.sh type-to-search-finds-nested
    ./scripts/qa.sh recursive-filtered-result-opens-once
    ./scripts/qa.sh filter-results-follow-external-changes
    ```
- **Visual / interactive check:**
  - Re-run the `./scripts/qa-drive.sh` reproduction commands above and confirm:
    - `columns-tree.json` reports `description="File, report-root.md"`, `description="File, alpha/report.md"`, and `description="File, alpha/nested/deep-report.md"` (matching List and Icons),
    - `columns-elements.json` `detail/label` nodes show relative paths on a single line (`rect` height `12.0` instead of `24.0`),
    - `columns-filter.png` and `columns-tenxer-s.png` visually render clean single-line relative paths beneath filenames in the 300 px column.
