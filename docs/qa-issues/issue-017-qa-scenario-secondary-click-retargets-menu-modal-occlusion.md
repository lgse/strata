# ISSUE-017: Reorder post-retarget selection wait after menu dismissal in `secondary-click-retargets-menu`

- **Status:** Open
- **Severity:** P2
- **Category:** Test bug
- **Area / Feature node(s):** `app/dialogs`, `browser/context-menu`
- **Reproduced at:** `strata-next` @ `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`
- **Reproduction tools:** `./scripts/qa.sh`
- **Origin QA sweep:** `01-app`

## Summary

The QA scenario `tests/qa/scenarios/dialogs_and_menus/secondary-click-retargets-menu.jsonl` (`secondary-click-retargets-menu/list`) fails deterministically at line 10 by asserting `{"wait":{"selected":["archive"],"dir":"$root"}}` while the retargeted modal context menu is still open. Product retargeting works as designed (the menu immediately retargets to `archive`, gaining `Rename` and folder actions, and `archive` becomes the sole selected row), but Rune's modal AccessKit occlusion hides background panes (`panes: []`) until the menu closes. Commit `e0c8c0430` dropped the scenario's `known_bug` annotation after enabling `El::modal_secondary_repost(true)` without moving line 10 after `Escape` + `{"wait":{"menu_items":null}}`.

## Reproduction

### Preconditions & Setup

- Repository at `strata-next` commit `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`.
- Pinned QA container image available for `./scripts/qa.sh` (runs inside container with `STRATA_QA_CONTAINER=1`; scenario has one run: `list`).

### Exact Commands

```sh
./scripts/qa.sh secondary-click-retargets-menu
```

### Observed Output (Actual)

`./scripts/qa.sh secondary-click-retargets-menu` fails deterministically (1/1 runs failed):

```text
running 1 test
RUN secondary-click-retargets-menu/list
test secondary-click-retargets-menu/list ... FAILED <18.111s>

failures:

---- secondary-click-retargets-menu/list stdout ----
secondary-click-retargets-menu/list failed:
  line 10 {"message":"the selection to become ['archive']","wait":{"dir":"strata-qa-fixture-7oHtnr","selected":["archive"]}}: timed out after 15000 ms: the selection to become ['archive'] expected {"dir":"strata-qa-fixture-7oHtnr","selected":["archive"]}, actual []
  artifacts: /workspace/target/qa-artifacts/secondary-click-retargets-menu/list

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 796 filtered out; finished in 18.11s
```

Inspecting `target/qa-artifacts/secondary-click-retargets-menu/list/`:

- **`transcript.jsonl`:**
  - Step 6 (`{"button":3,"click":{"dir":"strata-qa-fixture-7oHtnr","entry":"todo.txt"}}`): opens the grouped multi-selection menu (`["New Folder","New File","New Folder with Selection","Open With…","Cut","Copy","Duplicate","Move to…","Copy to…","Compress…","Copy paths","Copy names","Properties","Move to Trash","Permanently delete"]`, no `Rename`) and immediately sets `app.panes` to `[]`, `app.directory` to `null`, `app.view_mode` to `null`.
  - Step 8 (`{"expect":{"menu_items":{"excludes":["Rename"]}}}`): passes.
  - Step 9 (`{"button":3,"click":{"kept":"archive"}}`): succeeds and reports `"changed":["menu"]`. `app.menu` immediately switches to the single-folder menu for `archive` (`["New Folder","New File","New Folder with Selection","Open","Open With…","Open in Terminal","Open in…","Cut","Copy","Duplicate","Rename","Move to…","Copy to…","Compress…","Pin to sidebar","Customize…","Copy path","Copy name","Properties","Move to Trash","Permanently delete"]`). `app.panes` remains `[]`.
  - Step 10 (`{"wait":{"dir":"strata-qa-fixture-7oHtnr","selected":["archive"]}}`): times out after 15,000 ms with `"actual":[]`.
- **`tree.txt`:** The entire AccessKit tree consists only of the modal menu surface:
  ```text
  focus: menu-item role="menu item" name="New Folder"
  window role="frame" name="strata-qa-fixture-7oHtnr — Strata" (0,0 1200x760)
    group#kit-root role="panel" (0,0 1200x760)
      menu#menu-menu role="menu" name="archive" description="archive\n/tmp/strata-qa-fixture-7oHtnr/archive" (700,64 310x688)
        ... (21 menu-item nodes; menu-item#menu-item-new-folder [focused])
  ```
  No sidebar, header, or List pane nodes appear while `menu#menu-menu` is open.
- **`screenshot.png`:** Visually confirms the product retargeting succeeded completely: in the List view behind the menu, `archive` is the sole highlighted/selected row (`readme.md` and `todo.txt` are unselected), the bottom-right footer status displays `archive`, and the open context menu is titled `archive` / `/tmp/strata-qa…-7oHtnr/archive` with single-folder actions (`Open`, `Open in Terminal`, `Open in…`, `Rename`, `Pin to sidebar`, `Customize…`, `Copy path`, `Copy name`).

### Expected Behavior

- **Product behavior (`browser/context-menu`):** Right-clicking another entry while a context menu is open dismisses the existing menu, selects that entry alone, and opens its context menu in one click. This already works.
- **Scenario contract (`docs/testing.md:473`, `.agents/skills/qa-scenarios/reference.md:321-326`):** Modal dialogs and menus intentionally occlude background surfaces in Rune's AccessKit tree while open. Scenarios must check open menu contents first, dismiss the menu (`Escape` + `{"wait":{"menu_items":null}}`), and then check background panes or selection (`{"wait":{"selected":["archive"],"dir":"$root"}}`).

## Root Cause Analysis

### Primary Code Locations

- `tests/qa/scenarios/dialogs_and_menus/secondary-click-retargets-menu.jsonl:9-13` — asserts `{"wait":{"selected":["archive"],"dir":"$root"}}` at line 10 while the retargeted modal menu is still open, before `Escape` (line 12) and `{"wait":{"menu_items":null}}` (line 13).
- `crates/strata-app/src/menus.rs:491-506` (`build`) — mounts the browser context menu via `ContextMenu::new("menu", ...)` with `keeps_text_selection = false` and no `wheel_handoff`.
- `crates/strata-components/src/context_menu/view.rs:305-307,367-374` (`Render::non_modal`, `Render::build`) — attaches `.modal_tx(true, ...)` and `.modal_secondary_repost(true)` to the top-level menu surface (`menu#menu-menu`).
- `crates/strata-app/src/host/offscreen.rs:219-221` (`Offscreen::tree`) and `crates/strata-app/src/qa/stage.rs:253-263` (`Stage::snapshot`) — read `runtime.accessibility_json()`, where Rune omits background surfaces behind an active modal element.
- `crates/strata-app/src/qa/tree.rs:188-202,307-332` (`Snapshot::read_named`, `Snapshot::mark_column`) — marks panes (`Mark::Pane`) only when the list container exists in the AccessKit snapshot; returns early when the list is occluded.
- `crates/strata-qa/src/engine/scan.rs:62-86` (`scan`) — builds `Observation.panes` exclusively from `Mark::Pane` nodes in the snapshot, producing `panes: []` while a modal menu is open.
- `crates/strata-qa/src/snapshot.rs:131-136,184-192,370-373` (`Observation::pane`, `Observation::selected_names`, `Observation::evaluate` for `Check::Selected`) — resolves `{"selected":["archive"],"dir":"$root"}` to `Vec::new()` when `self.pane(Some("$root"))` is `None`.

### Causal Chain

1. Lines 2–4 of `secondary-click-retargets-menu.jsonl` multi-select `readme.md` and `todo.txt` in List view, and line 5 records `archive`'s screen rect via `{"remember":{"entry":"archive","dir":"$root"},"as":"archive"}`.
2. Line 6 right-clicks `todo.txt`, opening the modal browser context menu (`crates/strata-app/src/menus.rs:493-505` -> `crates/strata-components/src/context_menu/view.rs:371-373` with `.modal_tx(true, ...)` and `.modal_secondary_repost(true)`).
3. Line 9 executes `{"click":{"kept":"archive"},"button":3}`. This succeeds despite modal occlusion because `crates/strata-qa/src/engine/locate.rs:230-239` resolves `Target::Kept` directly from the cached screen rect saved at line 5 without querying the AccessKit tree.
4. Rune's `modal_secondary_repost(true)` dismisses the grouped menu and reposts the secondary press to the underlying List row `archive`, which updates the selection to `["archive"]` and immediately opens a new modal `menu#menu-menu` for `archive` (confirmed by `transcript.jsonl` step 9 and `screenshot.png`).
5. Line 10 polls `{"wait":{"selected":["archive"],"dir":"$root"}}`. On every poll:
   - `Stage::snapshot` (`crates/strata-app/src/qa/stage.rs:258-260`) reads `Offscreen::tree()` (`runtime.accessibility_json()`), which contains only `menu#menu-menu` because the new menu is modal.
   - `Snapshot::mark_column` (`crates/strata-app/src/qa/tree.rs:308-311`) finds no matching list container in `self.nodes` and returns early, marking zero panes.
   - `scan` (`crates/strata-qa/src/engine/scan.rs:67-84`) collects `Observation.panes = []`.
   - `Observation::evaluate` (`crates/strata-qa/src/snapshot.rs:370-373`) calls `self.selected_names(Some("$root"))` -> `self.pane(Some("$root"))` -> `None` -> `[]`.
6. Because the menu is never dismissed before line 10, `actual` remains `[]` until the 15,000 ms timeout expires.

### Contrasting Working Code Paths & Related Callers

- **`tests/qa/scenarios/selection/right-click-selects-entry.jsonl:4-8`:** Migrated in commit `76306b6ab` (`test(qa): migrate scenarios and QA docs to native Rune AccessKit tree`) by explicitly moving `{"wait":{"selected":["$target"],"dir":"$root"}}` after `Escape` and `{"wait":{"menu_items":null}}`:
  ```json
  {"click":{"entry":"$target","dir":"$root"},"button":3}
  {"wait":{"menu_items":{}},"message":"the context menu for '$target'"}
  {"key":"Escape"}
  {"wait":{"menu_items":null},"message":"the menu to close"}
  {"wait":{"selected":["$target"],"dir":"$root"},"message":"the selection to become ['$target']"}
  ```
- **`tests/qa/scenarios/column_background/context-menu-keeps-column-target.jsonl:31-35`:** Also migrated in `76306b6ab` by using `{"kept":"other"}` while the menu is open and moving `panes_with` after `Escape` + `{"wait":{"menu_items":null}}`.
- **`tests/qa/scenarios/quick_preview/space-previews-filtered-result-pointer.jsonl:9-14`:** Checks `menu_items` and `absent` menu items while open, sends `Escape`, and checks `selected: true` on the search result afterward.
- **Full scenario audit:** Scanning all `.jsonl` files under `tests/qa/scenarios/` for background `selected`, `panes`, `entries`, or `focused` assertions while `menu_items` is open confirms `secondary-click-retargets-menu.jsonl` is the **only** scenario with this defect.
- **Mutation patches:** No mutation patch exists under `tests/qa/mutations/` for `secondary-click-retargets-menu` (or `right-click-selects-entry`).

### Why Existing Tests Missed It

1. In commit `76306b6ab`, `secondary-click-retargets-menu.jsonl` carried `"known_bug":"docs/rune/upstream/rune/49-secondary-press-scrim.md: secondary press outside an open menu reaches no handler"` with `"known_bug_step":10`. The migration updated step 9 to `{"click":{"kept":"archive"}}` so execution reached step 10, where timing out was still treated as an expected `known_bug` failure—masking the modal-occlusion ordering bug at line 10.
2. Commit `e0c8c0430` (`feat(ui): adopt Rune 657ec3e9 focus, modal, and window APIs (#3253)`) enabled `El::modal_secondary_repost(true)` and cleared `known_bug` to `null` in `secondary-click-retargets-menu.jsonl` without reordering line 10.
3. PR CI runs `./scripts/qa.sh --smoke` (`tests/qa/smoke.txt`), which does not include `secondary-click-retargets-menu`, so the un-skipped scenario did not run on PR #3253.
4. The headless Rust tests added in `e0c8c0430` (`crates/strata-components/src/context_menu/tests.rs:632-645` and `crates/strata-app/src/menus/tests.rs:433-443`) verify retargeting by reading `host.app().browser().selected_entries()` and `host.runtime().find(...)` directly on internal Rust state rather than reading selection from the AccessKit tree while the menu is open.

## Suggested Fix Direction

- **Reorder steps 10–13 in `tests/qa/scenarios/dialogs_and_menus/secondary-click-retargets-menu.jsonl`:** Check the retargeted menu contents while open, dismiss the menu with `Escape`, wait for `menu_items: null`, and then assert the retargeted selection (matching `selection/right-click-selects-entry.jsonl` and `.agents/skills/qa-scenarios/reference.md:321-326`):
  ```json
  {"click":{"kept":"archive"},"button":3}
  {"wait":{"menu_items":{"contains":["Rename"]}},"message":"the retargeted item menu"}
  {"key":"Escape"}
  {"wait":{"menu_items":null},"message":"the menu to close"}
  {"wait":{"selected":["archive"],"dir":"$root"},"message":"the selection to become ['archive']"}
  ```
- **Do not weaken AccessKit modal occlusion** in `crates/strata-app/src/qa/` or `strata-components`: modal occlusion of background panes is intentional accessibility behavior (`docs/testing.md:473`), and `crates/strata-qa` commands remain frozen at 35.
- **No `cost` or `known_bug` regressions:** Keep `known_bug: null`; optionally check whether `cost.list` (`0.9`) stays accurate after the fix.
- **Optional hardening:** Consider adding a mutation patch `tests/qa/mutations/secondary-click-retargets-menu.patch` (e.g., removing `.modal_secondary_repost(true)` in `crates/strata-components/src/context_menu/view.rs:373`) verified with `./scripts/qa-mutation.sh secondary-click-retargets-menu`, though note `secondary-click-retargets-menu` currently has no mutation patch and is not required to pass `every_scenario_file_is_planned_and_well_formed`.

## Recommended Verification & Regression Tests

- **QA scenario:** Run the fixed scenario and its sibling right-click scenario in the pinned container:
  ```sh
  ./scripts/qa.sh secondary-click-retargets-menu right-click-selects-entry
  ```
  Confirm `secondary-click-retargets-menu/list` passes (and verify all 6 runs of `right-click-selects-entry` still pass).
- **Scenario well-formedness & Rust unit tests:**
  ```sh
  mise run test every_scenario_file_is_planned_and_well_formed
  mise run test browser_retargeting_submenu_filter_and_field_context_menus
  mise run test field_menu_clamping_hover_submenus_handoff_and_repost
  ```
- **Visual / interactive check:** Re-run with `STRATA_QA_KEEP_ARTIFACTS=1 ./scripts/qa.sh secondary-click-retargets-menu` and inspect `target/qa-artifacts/secondary-click-retargets-menu/list/transcript.jsonl` to confirm step 9 retargets `menu` to include `Rename`, `Escape` clears `menu` and restores `panes`, and the final `wait` observes `selected: ["archive"]`.
