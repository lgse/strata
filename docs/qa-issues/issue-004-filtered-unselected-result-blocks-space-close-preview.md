# ISSUE-004: Pressing Space on a focused-but-unselected filtered result cannot close an open preview

- **Status:** Open
- **Severity:** P1
- **Category:** Product bug
- **Area / Feature node(s):** `preview/quick-preview`, `browser/search/filter`
- **Reproduced at:** `strata-next` @ `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`
- **Reproduction tools:** `./scripts/qa-drive.sh`, `./scripts/qa.sh`
- **Origin QA sweep:** `09-preview`

## Summary

When a local **Ctrl+F** pane filter is showing replacement search results and a preview drawer is open, pressing `Space` (or `Shift+Space`) while a result holds keyboard focus but is not selected (`selected: []`, `focused: "<result>"`) does nothing—the preview remains stuck open across **Columns**, **List**, and **Icons**. This state is reachable both deterministically via `Ctrl+Space` (toggle-unselect cursor item) and organically via a search-batch timing race in which a late-arriving debounced batch for a newly edited query clears the selection (`update.clear == true`) after the user already pressed `Down` and `Space`, breaking `tests/qa/scenarios/quick_preview/space-previews-filtered-result.jsonl` under load. By contrast, in unfiltered browsing (and in non-local in-place filters), `Ctrl+Space` followed by `Space` closes the preview cleanly.

## Reproduction

### Preconditions & Setup

- Built debug QA container image in `strata-next` @ `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`.
- Default preferences (`filter_include_subfolders = true`, `tenxer_mode = false`), tested identically across `browser_mode = "columns"`, `"list"`, and `"icons"`.
- Local fixture directory matching `tests/qa/scenarios/quick_preview/space-previews-filtered-result.jsonl`, containing `notes.txt` and `folder/nested-notes.txt`.

### Exact Commands

```sh
TREE='{"notes.txt":"the quick brown fox\n","page.md":"# Heading\n\nBody text.\n","third.txt":"third preview fixture\n","data.csv":"name,value\nalpha,1\n","folder":{"inner.txt":"inner\n","nested-notes.txt":"nested preview fixture\n"}}'

# Repeat for browser_mode=columns, list, and icons:
./scripts/qa-drive.sh start --tree "$TREE" --pref browser_mode=columns

# 1. Filtered result + Space open + Ctrl+Space (clear selection, keep cursor) + Space (BUG: stays open)
./scripts/qa-drive.sh send \
  '{"select":{"entry":"notes.txt"}}' \
  '{"key":"ctrl+f"}' \
  '{"wait":{"field":{}}}' \
  '{"type":"nested-notes"}' \
  '{"wait":{"matches":["nested-notes.txt"]}}'
sleep 0.15
./scripts/qa-drive.sh send \
  '{"key":"Down"}' \
  '{"key":"space"}' \
  '{"wait":{"preview":"nested preview fixture"}}'
./scripts/qa-drive.sh send '{"key":"ctrl+space"}'
./scripts/qa-drive.sh send '{"key":"space"}'
./scripts/qa-drive.sh send '{"key":"shift+space"}'

# 2. Contrast — unfiltered listing + Space open + Ctrl+Space + Space (WORKS: closes cleanly)
./scripts/qa-drive.sh send '{"key":"Escape"}' '{"key":"Escape"}'
./scripts/qa-drive.sh send \
  '{"select":{"entry":"notes.txt"}}' \
  '{"key":"space"}' \
  '{"wait":{"preview":"the quick brown fox"}}'
./scripts/qa-drive.sh send '{"key":"ctrl+space"}'
./scripts/qa-drive.sh send '{"key":"space"}'

./scripts/qa-drive.sh stop
```

### Observed Output (Actual)

Verified live across all three views (**Columns**, **List**, **Icons**) with zero GLib criticals:

1. **Filtered result — Columns, List, and Icons (identical failure in all three views):**
   - After `Down` + `space` + `wait`:
     ```json
     {"ok":true,"app":{"focused":"nested-notes.txt","matches":["nested-notes.txt"],"panes":[{"focused":"nested-notes.txt","selected":["nested-notes.txt"]}],"preview":["Preview","nested-notes.txt",...,"Close preview (Space)","Source code","nested preview fixture","nested preview fixture"],"view_mode":"Columns"}}
     ```
   - After `{"key":"ctrl+space"}` (clears selection, keeps cursor on `nested-notes.txt`, preview stays open):
     ```json
     {"ok":true,"app":{"focused":"nested-notes.txt","matches":["nested-notes.txt"],"panes":[{"focused":"nested-notes.txt","selected":[]}],"preview":["Preview","nested-notes.txt",...,"nested preview fixture"],"view_mode":"Columns"},"changed":["panes"]}
     ```
   - After `{"key":"space"}`:
     ```json
     {"ok":true,"app":{"focused":"nested-notes.txt","matches":["nested-notes.txt"],"panes":[{"focused":"nested-notes.txt","selected":[]}],"preview":["Preview","nested-notes.txt",...,"nested preview fixture"],"view_mode":"Columns"},"changed":[]}
     ```
   - After `{"key":"shift+space"}`: same `"changed":[]`; preview remains open indefinitely.
   - Identical `"changed":[]` stuck-preview replies observed with `"view_mode":"List"` and `"view_mode":"Icons"`.
   - With the preview **closed**, `Down` + `Ctrl+Space` (`focused: "nested-notes.txt"`, `selected: []`) + `Space` also produces `"changed":[]` (`preview: null`) in all three views, whereas unfiltered browsing opens the preview on the focused-but-unselected file.
   - Pressing `Escape` once closes the filter (retargeting the still-open preview to `notes.txt`); a second `Escape` closes the preview.

2. **Unfiltered browsing contrast — Columns, List, and Icons (all three work):**
   - After `select notes.txt` + `space` + `ctrl+space`:
     ```json
     {"ok":true,"app":{"focused":"notes.txt","panes":[{"focused":"notes.txt","selected":[]}],"preview":["Preview","notes.txt",...,"the quick brown fox"],"view_mode":"Columns"},"changed":["panes"]}
     ```
   - After `{"key":"space"}`:
     ```json
     {"ok":true,"app":{"focused":"notes.txt","panes":[{"focused":"notes.txt","selected":[]}],"preview":null,"view_mode":"Columns"},"changed":["preview"]}
     ```
   - A subsequent `{"key":"space"}` (with `focused: "notes.txt"`, `selected: []`) reopens the preview (`"changed":["preview"]`).

3. **Organic timing-race failure in `tests/qa/scenarios/quick_preview/space-previews-filtered-result.jsonl` (Columns):**
   - During the full `09-preview` sweep under parallel load (`~/.cache/strata-qa/fa1f933b/evidence/09-preview/space-previews-filtered-result-run1/columns/transcript.jsonl`), line 6 (`{"type":"nested-notes"}`) returned with `matches: ["nested-notes.txt"]` **already populated** by an earlier prefix batch whose 40 ms debounce elapsed mid-typing, so line 7 (`wait: {matches: ["nested-notes.txt"]}`) returned immediately (`"changed":[]`).
   - Line 8 (`Down`) focused and selected `nested-notes.txt` (`selected: ["nested-notes.txt"]`).
   - Line 9 (`space`) opened the preview AND during its settle the pending debounced batch for `"nested-notes"` arrived, flipping `panes[0].selected` from `["nested-notes.txt"]` to `[]` while keeping `focused: "nested-notes.txt"` (`"changed":["panes","preview"]`).
   - Line 12 (`space`) then hit the deterministic bug (`"changed":[]`), and line 13 (`wait: {preview: null}`) failed with `"error":"timed out after 15000 ms"`.

### Expected Behavior

- Pressing `Space` (or `Shift+Space` / `Super+Space`) while focus is in the filtered results view and the preview drawer is open must close the preview, matching unfiltered browsing (`features/preview/quick-preview/index.md`: *"With a supported file focused, Space opens its preview in the drawer and a second Space closes it, in Columns, Icons, and List"*; *"With nothing focused... and the drawer open, Space closes the drawer"*; `docs/keyboard-navigation.md:289-291`).
- Typing into the filter field and immediately moving down (`Down`) to pick a result and open its preview must not have a late-arriving batch for that same query silently wipe the user's post-edit selection (`docs/keyboard-navigation.md:285`: *"Changing the query drops that choice and the results' selection"* — meaning a query change drops a *prior* pick, not a pick made after the edit).
- Space pressed while focus is inside the **filter text input** (`field_focused() == true`) with no result selected must continue to type a literal space (`docs/keyboard-navigation.md:291`).

## Root Cause Analysis

Two distinct defects compound to cause both the deterministic failure and the intermittent QA scenario failure:

### Primary Code Locations

**Bug 1 — Filtered-result `Space` key routing and target resolution:**
- `crates/strata-app/src/filter/targets.rs:45-58` (`preview_result`) — requires the result to be in `selection` (`selection.contains(source, *id)` or another selected index), returning `None` whenever `selected` is empty even if `selection.cursor()` points to a focused result.
- `crates/strata-app/src/preview/keys.rs:57-70` (`COMMANDS` `"preview"` action) — registers the filtered-result route at `Stage::FilterAndLocationCommands` matching only `PREVIEW.in_map(Map::Default)` (omitting `PREVIEW_IGNORED`) and guarded by `on_filtered_result`, while the general listing route (`in_listing_for_preview`) sits at `Stage::ItemNavigation`.
- `crates/strata-app/src/preview/keys.rs:138-142` (`on_filtered_result`) — returns `false` when `filter::targets::preview_result(app)` is `None`.
- `crates/strata-app/src/preview/keys.rs:264-282` (`space_preview`) — falls through to `toggle_focused_from_space` (which inspects the hidden underlying `app.browser.focused_item()`) whenever `preview_result(app)` is `None`.
- `crates/strata-app/src/filter/mod.rs:1297-1302, 1316-1325, 1460-1464` (`on_results`, `search_rows_own_key`, `leave_result_key`, `"filter-result-keys"`) — at `Stage::SearchResultKeys` (before `Stage::ItemNavigation`), intercepts `Space` whenever search results are shown and returns `Outcome::Left`.
- `crates/strata-app/src/commands.rs:53-79, 365-390` (`Stage`, `walk`) and `crates/strata-app/src/commands/heard.rs:28-37, 47-59, 97-104` (`Span::has`, `span`, `Asked::note`) — converts `Outcome::Left` during `Heard::BeforeView` into `Early::Left` -> `Span::AfterLeft` (`stage >= Stage::AfterYield`), permanently skipping `Stage::ItemNavigation`.

**Bug 2 — Late-arriving debounced filter batch clears post-edit user selection:**
- `crates/strata-app/src/filter/mod.rs:90, 456-467, 476-498` (`DEBOUNCE`, `searching`, `schedule`) — debounces each keystroke by 40 ms while leaving earlier prefix hits mounted in the column/pane (`searching` returns early if `shows_hits` is already true).
- `crates/strata-components/src/filter_bar/filter/state.rs:201-205, 221-237, 282-299` (`FilterState::shown`, `target`, `landing`, `text_changed`) — `text_changed` sets `tracker.edited = true` without resetting `tracker.picked`; `landing` (used by `Down`) does not check `outdated` (unlike `target`, used by `Enter`).
- `crates/strata-components/src/filter_bar/filter/view.rs:267-293` (`key`, `Key::Down` arm) — allows `Down` to pick (`st.pick()`) and focus/select a result while a debounced edit is still pending, without flushing or marking the edit consumed.
- `crates/strata-components/src/filter_bar/filter/target.rs:44-59` (`Tracker::show_query`) — when the debounced batch finally arrives, sees `edited == true || self.query.as_deref() != Some(query)`, unconditionally resets `self.picked = false`, and returns `true`, making `FilterState::shown` return `clear = true` for `Shows::Replace`.
- `crates/strata-app/src/filter/mod.rs:619-642, 644-666` (`hits_for_batch`, `delivered`) — passes `clear = filter.state.shown(&batch.query)` inside `HitsUpdate`.
- `crates/strata-app/src/columns/filtered.rs:94-111` (`Columns::show_hits`, specifically `L102-L104`) and `crates/strata-app/src/filter/pane.rs:170-209` (`PaneHits::show`, specifically `L198-L200`) — execute `selection.clear()` when `update.clear` is true.
- `crates/strata-components/src/collection/selection/mod.rs:522-534` (`Selection::clear`) — clears `self.members` (`selected = []`) while intentionally keeping `self.cursor` and `self.anchor`, leaving the exact focused-but-unselected state that triggers Bug 1.

### Causal Chain

#### Chain A: Key-routing failure when a filtered result is focused but unselected

1. Focus is in the results view (`at.in_view() == true`), search results replace the listing (`shows_hits == true`), `app.preview.enabled == true`, `selection.cursor() == Some(id)`, and `selection.is_empty() == true` (via `Ctrl+Space` -> `Selection::toggle` at `collection/selection/mod.rs:373-388`, or via Chain B below).
2. User presses `Space`. Rune invokes the collection's `before_keys` hook (`commands::in_view` -> `hear(..., Heard::BeforeView)`), which runs `Span::BeforeView` (`stage < Stage::ItemNavigation`).
3. At `Stage::FilterAndLocationCommands`, `"preview"` (`preview/keys.rs:57-64`) checks `on_filtered_result(app, at)` (`preview/keys.rs:138-142`), which calls `filter::targets::preview_result(app)` (`filter/targets.rs:45-58`):
   ```rust
   let id = selection
       .cursor()
       .filter(|id| selection.contains(source, *id))
       .or_else(|| {
           (0..source.len())
               .find(|index| selection.is_selected_at(source, *index))
               .map(|index| source.id_at(index))
       })?;
   ```
   Because `selection` is empty, `selection.contains(source, *id)` is `false` and the scan finds nothing. `preview_result` returns `None`, so `on_filtered_result` is `false` and `"preview"` is skipped.
4. At `Stage::SearchResultKeys`, `"filter-result-keys"` (`filter/mod.rs:1460-1464`) runs:
   - `on_results(app, at)` (`filter/mod.rs:1297-1302`) is `true` (`at.in_view() && shows_hits && !text.is_empty()`).
   - `search_rows_own_key(press)` (`filter/mod.rs:1316-1321`) is `true` (`Space` is not Copy/Cut/Paste/Undo/Redo/Trash).
   - `leave_result_key` (`filter/mod.rs:1323-1325`) returns `Outcome::Left`.
5. `walk` (`commands.rs:384-386`) aborts early with `Outcome::Left`. `Asked::note` (`commands/heard.rs:97-104`) records `Early::Left`, and `before_view` returns `false` so the collection tries the key.
6. The collection's default keymap does not bind plain `Space` (only `Ctrl+Space` is `Command::Toggle`), so the collection leaves it unhandled.
7. Rune bubbles the key to `commands::from_element` (`Heard::Element`). `heard::span` (`commands/heard.rs:52-55`) maps `Some(Early::Left)` to `Span::AfterLeft`, which only evaluates `stage >= Stage::AfterYield`.
8. `Stage::ItemNavigation` (where `"preview"`'s fallback binding `in_listing_for_preview` sits at `preview/keys.rs:65-69`) is `< Stage::AfterYield` and never runs. Even if it did, `space_preview` (`preview/keys.rs:277-280`) would fall through to `toggle_focused_from_space`, which reads the *hidden* directory's `app.browser.focused_item()` instead of the search results (potentially entering a hidden directory on plain `Space`).
9. Result: `Space` is silently dropped and the preview stays open.

#### Chain B: Late-arriving filter batch clearing the user's selection

1. User types `"nested-notes"` (`Command::Type` in `crates/strata-qa/src/engine/dispatch.rs:80-87` sends one `text_input` per character). Under load (or normal human typing speed), >40 ms elapses after an earlier prefix `Q1` (e.g., `"nested-note"`).
2. `Q1`'s 40 ms `DEBOUNCE` timer (`filter/mod.rs:90, 486`) fires, runs `search`, and delivers `["nested-notes.txt"]`. `Tracker::show_query(Q1, false)` sets `tracker.query = Some(Q1)` and clears `tracker.edited = false`.
3. The final character `'s'` arrives (`Q2 = "nested-notes"`): `FilterState::text_changed` (`filter_bar/filter/state.rs:284`) sets `tracker.edited = true`; `queried` -> `searching` (`filter/mod.rs:460`) returns early because hits are already displayed; `schedule` arms a new 40 ms timer for `Q2`.
4. Before `Q2`'s 40 ms timer + 16 ms session poll (`filter/session.rs:22`) finishes, the user (or `wait: {matches: ["nested-notes.txt"]}` in the QA scenario, which passes immediately against `Q1`'s hits) presses `Down` then `Space`:
   - `FilterBar`'s `Key::Down` handler (`filter_bar/filter/view.rs:267-293`) calls `st.landing(r)` (unlike `target`, `landing` does not reject `outdated` queries), calls `st.pick()` (`tracker.picked = true`), and emits `FocusResults { id }` -> `land` focuses and selects `nested-notes.txt`.
   - `Space` opens the preview (`app.preview.enabled = true`).
5. `Q2`'s debounced batch now arrives at `delivered()` (`filter/mod.rs:644-666`):
   - `state.text().trim() == batch.query` passes (`"nested-notes" == "nested-notes"`).
   - `hits_for_batch` calls `let clear = filter.state.shown(&batch.query);` (`filter/mod.rs:632`).
   - `Tracker::show_query("nested-notes", false)` (`filter_bar/filter/target.rs:44-59`) sees `edited == true` and `self.query (Some(Q1)) != Some("nested-notes")`, resets `self.picked = false`, and returns `true` -> `update.clear = true`.
6. `Columns::show_hits` (`columns/filtered.rs:102-104`) — and identically `PaneHits::show` (`filter/pane.rs:198-200`) for List and Icons — runs `selection.clear()`.
7. `Selection::clear()` (`collection/selection/mod.rs:522-534`) clears `selected` to `[]` while leaving `cursor` on `nested-notes.txt`. The next `Space` immediately hits Chain A and fails to close the preview.

### Contrasting Working Code Paths & Related Callers

- **Unfiltered listing (`preview/keys.rs:284-300`, `toggle_focused_from_space`):** Reads `app.browser.focused_item()` (the cursor entry regardless of whether it is in `selected`), and when `focused_item()` is `None` still checks `if app.preview.enabled { session::close(app, tx); }`. Also matches `PREVIEW.in_map(Map::Default).ignoring(PREVIEW_IGNORED)` so `Shift+Space` / `Super+Space` close an open preview even on a folder.
- **In-place filter (`Shows::InPlace` — Trash, Recent, SFTP/network):** `shows_hits` is `false`, so `"filter-result-keys"` (`on_results`) does not intercept `Space` and `FilterState::shown` returns `false` (`changed && self.shows == Shows::Replace` at `state.rs:204`), avoiding both bugs.
- **10xer mode (`crates/strata-app/src/tenxer/keys.rs:508-515`, `cursor_for_preview`):** Uses `filter::targets::under_cursor(app)` directly when results replace the listing, and `Tracker::show_query` (`target.rs:53`) returns `false` when `tenxer == true`.
- **Other `filter::targets::preview_result` callers (audit for consistency):**
  - `crates/strata-app/src/filter/targets.rs:66-73` (`cursor_at`), `crates/strata-app/src/tenxer.rs:372-380` (`focused_target`), and `crates/strata-app/src/tenxer/prompts.rs:165-173` (`focused_target_with_depth`) **already** use `preview_result(app).or_else(|| under_cursor(app))`.
  - `crates/strata-app/src/preview/session.rs:48-56` (`selected_entry`) calls `preview_result(app)` and, on `None`, **falls through to `app.browser.focused_item()`** (the stale hidden directory entry!). That affects `can_enter_preview` (`Right` into open preview at `preview/keys.rs:228-241`), `toggle_panel` (`Appearance -> Preview panel`), and `show_empty_slot_after_switch` whenever a filtered result is focused-but-unselected.
  - `crates/strata-app/src/preview/follow.rs:127-138` (`follow_filter_pick`) uses `preview_result(app)` alone; when selection is empty it returns `false` (leaving the open preview on the previous file instead of following an unselected cursor move, e.g. `Ctrl+Down`).
  - `crates/strata-app/src/filter/mod.rs:357-376` (`field_preview_entry`) calls `preview_result(app)` for Space inside the **filter input field**. That caller **must** continue requiring an actual selection so Space types into the query when nothing is selected.
  - `crates/strata-app/src/filter/pane.rs:198-200` (`PaneHits::show`) has the exact same `if update.clear { let _ = self.collection.selection.clear(); }` as `crates/strata-app/src/columns/filtered.rs:102-104`, so List and Icons share the exact same Chain B race as Columns.

### Why Existing Tests Missed It

- `tests/qa/scenarios/quick_preview/space-previews-filtered-result.jsonl` (lines 6–13) types `nested-notes`, waits for `matches: ["nested-notes.txt"]`, presses `Down`, `Space`, and `Space`. Under light load, typing finishes within 40 ms so `matches` stays empty until `"nested-notes"` itself delivers, `selected` stays `["nested-notes.txt"]`, and the scenario passes (6/6 in isolation). It never exercises `Ctrl+Space` on a filtered result and only catches Chain B under heavy scheduling jitter.
- `crates/strata-app/src/preview/tests/follow.rs:113-128` (`preview_follows_views_columns_filters_and_context_clicks`) sleeps 300 ms after typing `"readme"`, never clears selection with `Ctrl+Space`, and dismisses with `Escape` rather than `Space`.
- `crates/strata-app/src/filter/tests/in_place.rs:204-212` tests `Space` open/close only on an in-place SFTP filter (`Shows::InPlace`), which bypasses `shows_hits`, `on_results`, and `update.clear`.
- `crates/strata-components/src/filter_bar/tests/filter.rs:54-68` tests `st.pick()` -> `st.shown("x")` and `st.restart()` -> `st.shown("x")`, but never tests `text_changed()` -> `pick()` -> `shown(new_query)`.

## Suggested Fix Direction

Fix **both** defects cleanly while preserving crate boundaries (`strata-components` owns `FilterState`/`Tracker` policy without I/O; `strata-app` owns command routing and preview policy):

1. **Fix Bug 1 (filtered-result `Space` routing & target resolution in `strata-app`):**
   - Keep `filter::targets::preview_result(app)` strict (selected result only) for `filter::field_preview_entry` (`filter/mod.rs:358`) so pressing `Space` in the **filter input field** with no selection still inserts a space.
   - Add a small helper in `crates/strata-app/src/filter/targets.rs`, e.g. `pub(crate) fn showing_results(app: &App) -> bool` (`showing(app).is_some()`) and/or `view_preview_result(app)` (`preview_result(app).or_else(|| under_cursor(app))`).
   - In `crates/strata-app/src/preview/keys.rs`:
     - Update the `Stage::FilterAndLocationCommands` binding of `"preview"` (`L60-L64`) to match `PREVIEW.in_map(Map::Default).ignoring(PREVIEW_IGNORED)` (parity with `Stage::ItemNavigation` at `L67`) and guard it with `on_filtered_result` checking `!tenxer_mode && at.in_view() && filter::targets::showing_results(app)` (so any `Space`/`Shift+Space`/`Super+Space` in the results view is owned by `"preview"` before `Stage::SearchResultKeys` `"filter-result-keys"` can return `Outcome::Left`).
     - In `space_preview` (`L264-L282`), branch on `filter::targets::showing_results(app)` before calling `toggle_focused_from_space`:
       - If `filter::targets::preview_result(app).or_else(|| filter::targets::under_cursor(app))` returns `Some(target)` -> run `preview_or_enter_filtered(app, target, plain_space, tx)` (which closes an open preview on a file, enters a folder on plain `Space`, or closes an open preview on `Shift+Space`/`Super+Space`).
       - Otherwise (no result focused or selected, e.g. empty search results or no cursor) -> if `app.preview.enabled { session::close(app, tx); }` and return `Outcome::Ran`—never fall through to `toggle_focused_from_space` on the hidden directory listing!
   - Also update `crates/strata-app/src/preview/session.rs:48-56` (`selected_entry`) so when `filter::targets::showing_results(app)` is true, it returns `preview_result(app).or_else(|| under_cursor(app))` (or `(showing(app), None)`) instead of falling through to the hidden directory's `app.browser.focused_item()`.

2. **Fix Bug 2 (late-arriving filter batch clearing post-edit pick in `strata-components` / `strata-app`):**
   - In `crates/strata-components/src/filter_bar/filter/state.rs:282-299` (`FilterState::text_changed`), reset `self.tracker.picked = false;` and `self.tracker.scrolled = false;` at edit time (and in `FilterState::restart` at `L213-L215`, also reset `self.tracker.picked = false;`).
   - In `crates/strata-components/src/filter_bar/filter/target.rs:44-59` (`Tracker::show_query`), if `self.picked` is already `true` when the batch arrives (meaning the user explicitly picked a result *after* the latest edit—via `Down` or pointer click—before the debounced batch delivered), update `self.query = Some(query.to_owned())` and return `false` (`clear = false`) instead of resetting `self.picked` and clearing the selection. If the picked entry no longer matches the new batch, `Selection::sync` with `Listing::Complete` removes it naturally; if it still matches, selection and preview stay intact across Columns, List, and Icons (`columns/filtered.rs` and `filter/pane.rs` both consume `update.clear`).
   - Alternatively (or additionally), consider flushing any pending debounced search on `FilterIntent::FocusResults` (`Down`), while still preserving the `self.picked` guard above so an in-flight worker query cannot clear a post-edit pick either.

3. **Invariants & edge cases to preserve:**
   - **Columns / List / Icons parity:** Verify both `Columns::show_hits` and `PaneHits::show`, plus `Space` and `Shift+Space` in all three views.
   - **Filter input field `Space`:** With focus in the filter text box and `selected: []`, plain `Space` must still type `" "` into the query (including after `Ctrl+Space` + `Up` returns to the field, when `cursor` may still be set on a result while `selected` is empty!).
   - **Enter-target outline contract (`docs/keyboard-navigation.md:285`):** Editing a query after picking a result must still drop the prior pick/selection when no post-edit pick occurred, returning the outline and `Enter` to the new top result.
   - **10xer mode & file chooser:** Ensure `tenxer_mode = true` keeps its existing `Space` (mark/advance) and `i` (preview) semantics, and chooser mode keeps filtered preview working cleanly.
   - **Hidden listing isolation:** Pressing `Space` on an empty search-results list (`matches: []`) with preview closed must open no preview (must never fall through to the hidden directory's focused item).

4. **Pitfalls to watch out for:**
   - Do **not** relax `filter::targets::preview_result` itself to include `under_cursor` without auditing `filter::field_preview_entry`: if `field_preview_entry` accepted an unselected cursor, returning to the filter input via `Up` after `Ctrl+Space` would hijack `Space` instead of typing a space.
   - Do **not** remove `"filter-result-keys"` at `Stage::SearchResultKeys`—it intentionally prevents other listing-only keys from acting on the hidden directory behind search results.

## Recommended Verification & Regression Tests

- **Unit / integration Rust tests:**
  1. `crates/strata-components/src/filter_bar/tests/filter.rs`: extend `filter_targeting_pick_modes_reveal_close_and_focus_handoff` to assert:
     - `text_changed` -> `shown(new_query)` (no post-edit pick) returns `true` (`clear = true`) and clears prior pick.
     - `text_changed` -> `pick()` -> `shown(new_query)` (post-edit pick before batch arrives) returns `false` (`clear = false`) and preserves `tracker.picked == true` and updates `tracker.query`.
  2. `crates/strata-app/src/preview/tests/follow.rs` (or `crates/strata-app/src/preview/tests/filter_listing.rs`): add hosted regression coverage across `"columns"`, `"list"`, and `"icons"` verifying:
     - Filtered result -> `Down` -> `Space` (opens preview) -> `Ctrl+Space` (clears selection, keeps cursor) -> `Space` closes preview; and `Shift+Space` also closes preview.
     - Filtered result -> `Down` -> `Ctrl+Space` -> `Up` (back to filter input) -> `Space` inserts `" "` into the filter field rather than toggling preview.
     - Empty search results (`matches: []`) with preview open -> `Space` closes preview; with preview closed -> `Space` does not open a preview of the hidden directory's focused file.
     - Simulated late-batch race: deliver prefix `"nested-note"` batch -> type `'s'` -> `Down` -> `Space` -> deliver `"nested-notes"` batch (`delivered(...)`) -> assert `selected` stays `["nested-notes.txt"]` and `Space` closes preview.
  3. Run:
     ```sh
     mise run test filter_bar::tests::filter
     mise run test preview::tests::follow
     mise run test filter::tests
     ```
- **QA scenarios:**
  ```sh
  ./scripts/qa.sh space-previews-filtered-result
  ./scripts/qa.sh space-previews-filtered-result-pointer
  ./scripts/qa.sh filter-updates-retain-state
  ```
- **Interactive verification (`./scripts/qa-drive.sh`):**
  - Re-run the exact commands in **Reproduction** across `columns`, `list`, and `icons`, confirming `{"key":"space"}` after `{"key":"ctrl+space"}` transitions `"preview"` to `null` (`"changed":["preview"]`) in all three views, and confirming `Up` -> `Space` in the filter field after `Ctrl+Space` still appends `" "` to `field.text`.
