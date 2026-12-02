# ISSUE-005: Pane filter (Ctrl+F), Folder jump (Ctrl+Shift+K), Global search (Ctrl+K), and 10xer prompt inputs fail to open text-editing context menus

- **Status:** Open
- **Severity:** P2
- **Category:** Product bug
- **Area / Feature node(s):** `browser/context-menu`, `browser/navigation/folder-jump`, `browser/search` (plus related caller in `integration/10xer-mode`)
- **Reproduced at:** `strata-next` @ `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`
- **Reproduction tools:** `./scripts/qa-drive.sh`
- **Origin QA sweep:** `02-browser-1` (+ `04-browser-3`)

## Summary

Right-clicking or pressing `Menu` / `Shift+F10` inside the Pane filter (`Ctrl+F` across Columns, Icons, and List), Folder jump (`Ctrl+Shift+K`), Global search (`Ctrl+K`), or 10xer footer prompt text inputs fails to open Strata's styled text-editing context menu (`Cut`, `Copy`, `Paste`, `Select All`). All four `strata-components` fields unconditionally attach `.on_secondary_press` handlers emitting `*Intent::FieldMenu` intents that `strata-app` silently discards, blocking Rune's `App::on_field_menu` fallback (`menus::open_field_menu`). In addition, when a result is highlighted in `SearchPalette` (`Ctrl+Shift+K` or `Ctrl+K`), Rune dispatches `Menu` / `Shift+F10` to the `active_descendant` option's `.on_secondary_press` first, opening `["Open containing folder"]` instead of the focused input's text-editing menu.

## Reproduction

### Preconditions & Setup

- Built `strata --qa` binary inside the pinned QA container via `./scripts/qa-drive.sh`.
- Fixture tree with at least two folders (`alpha/sub`, `beta`) and a file (`todo.txt`), plus one file under `$HOME/Documents/searchable-note.txt` so both Folder jump (visited folder history) and Global search (`$HOME` index) have matching results.
- Default preferences for Columns/Icons/List, Folder jump, and Global search; `tenxer_mode=true` for the related 10xer footer prompt check.

### Exact Commands

```sh
./scripts/qa-drive.sh start --tree '{"alpha":{"notes.txt":"hello","sub":{"deep.txt":"world"}},"beta":{"readme.md":"docs"},"todo.txt":"tasks"}'
./scripts/qa-drive.sh exec 'mkdir -p "$HOME/Documents" && printf "hello\n" > "$HOME/Documents/searchable-note.txt"'

# Populate Folder jump history by visiting alpha and alpha/sub, then return focus to root
./scripts/qa-drive.sh send \
  '{"click":{"entry":"alpha"}}' \
  '{"wait":{"pane":"alpha"},"message":"open alpha"}' \
  '{"click":{"entry":"sub","dir":"alpha"}}' \
  '{"wait":{"pane":"sub"},"message":"open sub"}' \
  '{"click":{"entry":"todo.txt"}}'

# Baseline 1 (working): Location bar (Ctrl+L)
./scripts/qa-drive.sh send '{"key":"ctrl+l"}' '{"wait":{"field":{}},"message":"location field"}'
./scripts/qa-drive.sh send '{"click":{"role":"text"},"button":3}'
./scripts/qa-drive.sh send '{"key":"Escape"}' '{"key":"Menu"}'
./scripts/qa-drive.sh send '{"key":"Escape"}' '{"key":"shift+F10"}'
./scripts/qa-drive.sh send '{"key":"Escape"}' '{"key":"Escape"}'

# Baseline 2 (working): Inline Rename (F2)
./scripts/qa-drive.sh send '{"click":{"entry":"todo.txt"}}' '{"key":"F2"}' '{"wait":{"field":{}},"message":"rename field"}'
./scripts/qa-drive.sh send '{"click":{"role":"text"},"button":3}'
./scripts/qa-drive.sh send '{"key":"Escape"}' '{"key":"Menu"}'
./scripts/qa-drive.sh send '{"key":"Escape"}' '{"key":"shift+F10"}'
./scripts/qa-drive.sh send '{"key":"Escape"}' '{"key":"Escape"}'

# Surface 1 (broken): Pane filter (Ctrl+F) across Columns (ctrl+1), Icons (ctrl+2), List (ctrl+3)
for view_key in ctrl+1 ctrl+2 ctrl+3; do
  ./scripts/qa-drive.sh send "{\"key\":\"$view_key\"}" '{"key":"ctrl+f"}' '{"wait":{"field":{}},"message":"filter field"}' '{"type":"notes"}'
  ./scripts/qa-drive.sh send '{"click":{"role":"text"},"button":3}'
  ./scripts/qa-drive.sh send '{"key":"Menu"}'
  ./scripts/qa-drive.sh send '{"key":"shift+F10"}'
  ./scripts/qa-drive.sh send '{"key":"Escape"}'
done

# Surface 2 (broken): Folder jump (Ctrl+Shift+K) — with results highlighted and with no matches
./scripts/qa-drive.sh send '{"key":"ctrl+1"}' '{"key":"ctrl+shift+k"}' '{"wait":{"field":{}},"message":"folder jump field"}'
./scripts/qa-drive.sh send '{"click":{"role":"text"},"button":3}'
./scripts/qa-drive.sh send '{"key":"Menu"}'
./scripts/qa-drive.sh send '{"key":"Escape"}' '{"key":"shift+F10"}'
./scripts/qa-drive.sh send '{"key":"Escape"}' '{"type":"zzzznotfound"}'
./scripts/qa-drive.sh send '{"click":{"role":"text"},"button":3}'
./scripts/qa-drive.sh send '{"key":"Menu"}'
./scripts/qa-drive.sh send '{"key":"shift+F10"}'
./scripts/qa-drive.sh send '{"key":"Escape"}'

# Surface 3 (broken): Global search (Ctrl+K) — empty query (no results) and matching query (result highlighted)
./scripts/qa-drive.sh send '{"key":"ctrl+k"}' '{"wait":{"field":{}},"message":"global search field"}'
./scripts/qa-drive.sh send '{"click":{"role":"text"},"button":3}'
./scripts/qa-drive.sh send '{"key":"Menu"}'
./scripts/qa-drive.sh send '{"key":"shift+F10"}'
./scripts/qa-drive.sh send '{"type":"searchable-note"}' '{"wait":{"present":{"role":"list item","name_ends_with":["searchable-note.txt"]}},"message":"search hit"}'
./scripts/qa-drive.sh send '{"click":{"role":"text"},"button":3}'
./scripts/qa-drive.sh send '{"key":"Menu"}'
./scripts/qa-drive.sh send '{"key":"Escape"}' '{"key":"shift+F10"}'
./scripts/qa-drive.sh send '{"key":"Escape"}' '{"key":"Escape"}'

# Surface 4 (related caller, broken): 10xer FooterPrompt (f)
./scripts/qa-drive.sh restart --pref tenxer_mode=true
./scripts/qa-drive.sh send '{"key":"f"}' '{"wait":{"field":{}},"message":"10xer prompt field"}' '{"type":"notes"}'
./scripts/qa-drive.sh send '{"click":{"role":"text"},"button":3}'
./scripts/qa-drive.sh send '{"key":"Menu"}'
./scripts/qa-drive.sh send '{"key":"shift+F10"}'
./scripts/qa-drive.sh send '{"key":"Escape"}'

./scripts/qa-drive.sh stop
```

### Observed Output (Actual)

Live JSON replies captured at `fa1f933b8` (0 GLib criticals throughout):

| Surface | Field accessible name | Right-click (`button: 3`) | `Menu` key | `Shift+F10` |
| --- | --- | --- | --- | --- |
| **Baseline: Location bar (`Ctrl+L`)** | `"Location (Ctrl+L)"` | `["Cut", "Copy", "Paste", "Select All"]` | `["Cut", "Copy", "Paste", "Select All"]` | `["Cut", "Copy", "Paste", "Select All"]` |
| **Baseline: Inline Rename (`F2`)** | `"Rename"` | `["Cut", "Copy", "Paste", "Select All"]` | `["Cut", "Copy", "Paste", "Select All"]` | `["Cut", "Copy", "Paste", "Select All"]` |
| **Pane filter — Columns (`Ctrl+F`)** | `"Filter this pane (Ctrl+F)"` | `menu: null` | `menu: null` | `menu: null` |
| **Pane filter — Icons (`Ctrl+F`)** | `"Filter icons (Ctrl+F)"` | `menu: null` | `menu: null` | `menu: null` |
| **Pane filter — List (`Ctrl+F`)** | `"Filter list (Ctrl+F)"` | `menu: null` | `menu: null` | `menu: null` |
| **Folder jump (`Ctrl+Shift+K`, results highlighted)** | `"Jump to a folder…"` | `menu: null` | `["Open containing folder"]` | `["Open containing folder"]` |
| **Folder jump (`Ctrl+Shift+K`, no matches)** | `"Jump to a folder…"` | `menu: null` | `menu: null` | `menu: null` |
| **Global search (`Ctrl+K`, empty query)** | `"Search files and folders…"` | `menu: null` | `menu: null` | `menu: null` |
| **Global search (`Ctrl+K`, results highlighted)** | `"Search files and folders…"` | `menu: null` | `["Open containing folder"]` | `["Open containing folder"]` |
| **10xer footer prompt (`f`)** | `"Filter this listing"` | `menu: null` | `menu: null` | `menu: null` |

Key excerpts from the live replies:

```json
// Baseline — Location bar (Ctrl+L) right-click / Menu / Shift+F10:
{"ok": true, "view_mode": null, "dialog": null, "field": null, "focused": null, "menu": ["Cut", "Copy", "Paste", "Select All"], "changed": ["directory", "field", "matches", "menu", "panes", "view_mode"], "error": null, "criticals": []}

// Baseline — Inline Rename (F2) right-click / Menu / Shift+F10:
{"ok": true, "view_mode": null, "dialog": null, "field": null, "focused": null, "menu": ["Cut", "Copy", "Paste", "Select All"], "changed": ["directory", "field", "focused_pane", "matches", "menu", "panes", "view_mode"], "error": null, "criticals": []}

// Pane filter (Columns) — right-click, Menu, Shift+F10 (identical null result in Icons and List):
{"ok": true, "view_mode": "Columns", "dialog": null, "field": {"caret": 5, "focused": true, "name": "Filter this pane (Ctrl+F)", "selection": null, "text": "notes"}, "focused": null, "menu": null, "changed": [], "error": null, "criticals": []}

// Folder jump (results highlighted) — right-click vs Menu / Shift+F10:
{"ok": true, "view_mode": null, "dialog": "Jump to a folder\u2026", "field": {"caret": 0, "focused": true, "name": "Jump to a folder\u2026", "selection": null, "text": ""}, "focused": null, "menu": null, "changed": [], "error": null, "criticals": []}
{"ok": true, "view_mode": null, "dialog": null, "field": null, "focused": null, "menu": ["Open containing folder"], "changed": ["dialog", "field", "menu"], "error": null, "criticals": []}

// Global search (empty query) — right-click / Menu / Shift+F10:
{"ok": true, "view_mode": null, "dialog": "Search files and folders\u2026", "field": {"caret": 0, "focused": true, "name": "Search files and folders\u2026", "selection": null, "text": ""}, "focused": null, "menu": null, "changed": [], "error": null, "criticals": []}

// Global search (results highlighted) — right-click vs Menu / Shift+F10:
{"ok": true, "view_mode": null, "dialog": "Search files and folders\u2026", "field": {"caret": 15, "focused": true, "name": "Search files and folders\u2026", "selection": null, "text": "searchable-note"}, "focused": null, "menu": null, "changed": [], "error": null, "criticals": []}
{"ok": true, "view_mode": null, "dialog": null, "field": null, "focused": null, "menu": ["Open containing folder"], "changed": ["dialog", "field", "menu"], "error": null, "criticals": []}

// 10xer FooterPrompt (f) — right-click / Menu / Shift+F10:
{"ok": true, "view_mode": "Columns", "dialog": null, "field": {"caret": 5, "focused": true, "name": "Filter this listing", "selection": null, "text": "notes"}, "focused": null, "menu": null, "changed": [], "error": null, "criticals": []}
```

### Expected Behavior

- While any editable text input has focus—including the Pane filter (`Ctrl+F`) across Columns/Icons/List, Folder jump (`Ctrl+Shift+K`), Global search (`Ctrl+K`), and 10xer footer prompts—right-clicking inside the input or pressing `Menu` / `Shift+F10` must open Strata's styled text-editing context menu (`["Cut", "Copy", "Paste", "Select All"]`), keeping the underlying filter bar, palette dialog, or footer prompt open and returning focus to the input on dismiss or pick.
- Specifications:
  - `docs/keyboard-navigation.md:289`: *"Menu/Shift+F10 on a focused result opens its file menu. While the input itself is focused, its text-editing menu remains available."*
  - Feature spec `browser/context-menu` (Opening & Appearance): *"While a text input has focus, Menu and Shift+F10 open the input's text-editing menu instead of a file menu"* and *"Text-input menu styling covers the filter and search fields, location entry, inline rename, dialog fields, settings fields, and text previews."*
  - Feature spec `browser/search` (Keyboard and activation): *"Alt+Enter, or right-click → Open containing folder, closes search and opens the result's parent with the result selected and focused."*

## Root Cause Analysis

### Primary Code Locations

- `crates/strata-components/src/filter_bar/field.rs:75-79` (`input`) — attaches `.on_secondary_press(...)` whenever `Handlers::menu` is `Some(...)`, which overrides Rune's native text-field menu fallback (`App::on_field_menu`).
- `crates/strata-components/src/filter_bar/filter/view.rs:229-233` (`handlers`) — unconditionally populates `Handlers::menu` with `Some(...)` emitting `FilterIntent::FieldMenu { at }`.
- `crates/strata-app/src/filter/mod.rs:307-343` (`heard`, specifically line `341`) — silently discards `FilterIntent::FieldMenu` in `_ => {}`.
- `crates/strata-components/src/search_palette/field.rs:21-24, 38, 61-69` (`field`) — unconditionally attaches `.on_secondary_press(...)` emitting `PaletteIntent::FieldMenu { at }` (lines `61-69`), and sets `.active_descendant(active)` to `palette-option-<i>` whenever a result is highlighted (lines `21-24, 38`).
- `crates/strata-components/src/search_palette/view.rs:569, 572-583` (`result_row`) — attaches `.on_secondary_press(menu_opt)` to the outer `role("option")` node (`palette-option-<i>`, line `581`) in addition to the inner pointer target `pressable` (line `569`), causing Rune's `context_menu_key` active-descendant precedence to fire `PaletteIntent::ResultMenu` on `Menu` / `Shift+F10` while `palette-field` is focused.
- `crates/strata-app/src/palette/mod.rs:374-384` (`heard`, specifically line `382`) — silently discards `PaletteIntent::FieldMenu` in `_ => {}`.
- `crates/strata-components/src/filter_bar/prompt/view.rs:386-390` (`handlers`) — unconditionally populates `Handlers::menu` with `Some(...)` emitting `PromptIntent::FieldMenu { at }`.
- `crates/strata-app/src/tenxer/prompts.rs:256-284` (`on_intent`, specifically line `282`) — silently discards `PromptIntent::FieldMenu` in `_ => {}`.
- `crates/strata-app/src/tenxer.rs:226-231` (`Tenxer::poll`) — calls `app.tenxer.prompt.hold_open(reference_open)` without `|| crate::menus::field_menu_open(app, tx)`, which would dismiss the 10xer prompt on blur (`PromptState::tick` in `crates/strata-components/src/filter_bar/prompt/state.rs:424-429`) once `menus::open_field_menu` moves focus to `"field-menu-menu"`.

### Causal Chain

There are two compounding mechanisms inside Rune (`rev = 657ec3e90ec15812630dc2107ba9dc0866eae9e1`) and `strata-components` / `strata-app`:

#### Mechanism A — Unconditional `.on_secondary_press` suppresses `App::on_field_menu` (all four surfaces)

1. All three Strata window hosts wire Rune's Linux fallback text-field menu to `menus::open_field_menu`:
   - `crates/strata-app/src/host/windowed.rs:338`
   - `crates/strata-app/src/host/offscreen.rs:31`
   - `crates/strata-app/src/host/chooser_window.rs:46`
   And `crates/strata-app/src/shell/chrome.rs:508-510` renders `menus::build_field_menu` above `Slot::Dialogs` (`crates/strata-app/src/menus/field.rs:43-68`).
2. In Rune's runtime (`rune/src/runtime/input/secondary.rs`):
   - On **right-click** (`secondary_target` at `secondary.rs:117-122`, `queue_field_menu` at `secondary.rs:461-466`), Rune checks `if self.tree.nodes[i].handlers.on_secondary_press.is_some() || !self.editable_field_menu(i) { return false; }`. When a `text_input` defines its own `.on_secondary_press`, Rune invokes that handler instead of queuing `Action::FieldMenu` → `App::on_field_menu`.
   - On **`Menu` or `Shift+F10`** (`context_menu_key` at `secondary.rs:511-526`), Rune likewise gates `self.field_menu(...)` on `self.tree.nodes[focused].handlers.on_secondary_press.is_none() && self.editable_field_menu(focused)`. When `on_secondary_press` is `Some(...)`, Rune skips `self.field_menu` and runs `on_secondary_press` on `focused`.
3. `FilterBar` (`filter_bar/filter/view.rs:229-233`), `SearchPalette` (`search_palette/field.rs:61-69`), and `FooterPrompt` (`filter_bar/prompt/view.rs:386-390`) all unconditionally attach `.on_secondary_press` emitting `FilterIntent::FieldMenu`, `PaletteIntent::FieldMenu`, and `PromptIntent::FieldMenu` respectively.
4. `strata-app` discards all three intents in wildcard arms:
   - `crates/strata-app/src/filter/mod.rs:341`: `_ => {}`
   - `crates/strata-app/src/palette/mod.rs:382`: `_ => {}`
   - `crates/strata-app/src/tenxer/prompts.rs:282`: `_ => {}`
5. Because Rune considers the secondary gesture handled by `on_secondary_press`, `menus::open_field_menu` is never called and no menu opens (`menu: null`).

#### Mechanism B — `SearchPalette` `active_descendant` intercepts `Menu` / `Shift+F10` ahead of `editable_field_menu`

1. In `crates/strata-components/src/search_palette/field.rs:21-24, 38`, the focused `text_input` (`palette-field`) sets `.active_descendant(active)` pointing to the highlighted result's `role("option")` key (`palette-option-<i>`).
2. In `crates/strata-components/src/search_palette/view.rs:569, 581`, each result row mounts `.on_secondary_press` on BOTH the inner `pressable` layout box (`role("none")`, line `569`) AND the outer `role("option")` element (`palette-option-<i>`, line `581`).
3. In Rune's `RuntimeCore::context_menu_key` (`rune/src/runtime/input/secondary.rs:484-508`), Rune resolves `self.a11y_active_descendant(focused)` **before** checking `editable_field_menu(focused)` (line `511`):
   ```rust
   if let Some(active) = self.a11y_active_descendant(focused) {
       ...
       if !disabled_input
           && (inside || self.tree.nodes[focused].input.is_some())
           && self.allowed(active)
       {
           if let Some(f) = self.tree.nodes[active].handlers.on_secondary_press.clone() {
               ...
               f(app.states(), point, tx);
               return true;
           }
       }
   }
   ```
4. Whenever `SearchPalette` has a highlighted result (immediately on `Ctrl+Shift+K` Folder jump with history, and on `Ctrl+K` Global search once a query matches), pressing `Menu` or `Shift+F10` hits `palette-option-<i>`'s `.on_secondary_press` → `PaletteIntent::ResultMenu` → `crates/strata-app/src/palette/menu.rs:42` → opens `["Open containing folder"]` instead of the text-editing menu.
5. When no result is highlighted (empty `Ctrl+K` query or unmatched query in either palette), `active_descendant` is empty (`""`), so `context_menu_key` falls through to Mechanism A (`palette-field`'s `.on_secondary_press`) and opens nothing (`menu: null`).

### Contrasting Working Code Paths & Related Callers

Every other text input in `strata-app` and `strata-components` was audited; all others either never attach `.on_secondary_press`, default their menu hook to `None`, or explicitly opt out:

- **Inline Rename (`F2`) — fixed precedent (`461fa82c9`):** `crates/strata-components/src/rename/editor.rs:36, 72, 119-122, 203-205` exposes `.field_menu(bool)` (default `true` for gallery scenes), and `crates/strata-app/src/rename.rs:190` explicitly passes `.field_menu(false)` while `rename.rs:537-539` passes `.hold(crate::menus::field_menu_open(app, tx))` so blur does not commit/close rename while `field-menu-menu` holds focus.
- **Location bar (`Ctrl+L`):** `crates/strata-components/src/location_bar/entry.rs:24-47` uses `rune_kit::TextInput` with no `.on_secondary_press`, its completion options (`location_bar/popup.rs:91-115`) have no `.on_secondary_press` (so `active_descendant` never steals `Menu` / `Shift+F10`), and `crates/strata-app/src/location/mod.rs:260-262` calls `.hold(crate::menus::field_menu_open(app, tx))`.
- **Optional-hook components (safe — default `None`):**
  - `SettingsSearch` (`crates/strata-components/src/controls/settings_search/view.rs:124, 331`) — `on_menu: None` by default.
  - `MountPrompts` (`crates/strata-components/src/mount_prompts/view.rs:74, 279`) — `on_field_menu: None` by default.
  - `NumberField` (`crates/strata-components/src/controls/number_field/view.rs:145-152`) — `menu: None` by default (`settings_dialog/mod.rs:637` holds on `field_menu_open`).
  - `ColorPicker` (`crates/strata-components/src/controls/color_picker/view/parts.rs:331-338`) — `menu: None` by default (`customize/custom.rs:109` holds on `field_menu_open`).
  - `IconPicker` (`crates/strata-components/src/controls/icon_picker/view.rs:107, 508`) — `on_menu: None` by default.
  - `CodeEditor` (`crates/strata-components/src/code_view/editor.rs:344-346`) — `menu: None` by default.
- **Plain `text_input` / `TextInput` callers (safe — no `.on_secondary_press`):** `connect_server/view.rs:98`, `compress/view.rs:131,258`, `archive/view.rs:81`, `chooser/view.rs:151`, `drive_dialogs/label.rs:112`, `drive_dialogs/format.rs:328`, `open_with/view.rs:279`, `pdf_view/page_nav.rs:218` (`preview/pdf.rs:259` holds on `field_menu_open`), `footer/reference/view.rs:122`, `viewers/archive/prompt.rs:207`, and `settings_dialog/{font_picker,exclusions,controls,actions/*,theme_editor/view}.rs`.
- **Gallery callers using the legacy `FieldMenu` intents (must keep working):** `crates/strata-gallery/src/scenes/c17.rs:334` (`PaletteIntent::FieldMenu`), `crates/strata-gallery/src/scenes/c18/mod.rs:206, 216` (`FilterIntent::FieldMenu`, `PromptIntent::FieldMenu`), and `crates/strata-gallery/src/scenes/c19/mod.rs:269` (`PromptIntent::FieldMenu`).
- **Focus-hold check on the four affected surfaces:**
  - `FilterBar`: `crates/strata-app/src/filter/blur.rs:25` already checks `app.menu.holds_focus(tx.clock())`, which already includes `self.field.holds_focus(clock)` (`crates/strata-app/src/menus.rs:571-573`).
  - `SearchPalette`: uses `DialogShell` (does not close on focus loss); `menus::build_field_menu` renders in `shell/chrome.rs:508` after `Slot::Dialogs`, above the palette modal; `Menu::keyboard` (`menus.rs:514`) returns `Some(Holds::Menu)` while `app.menu.field.is_open()`, which blocks `Ctrl+K` / `Ctrl+Shift+K` via `outside_menu` (`palette/mod.rs:164, 183, 248-250`).
  - `FooterPrompt` (10xer): **missing blur hold** — `crates/strata-app/src/tenxer.rs:226-227` currently passes only `reference_open` to `app.tenxer.prompt.hold_open(...)`.

### Why Existing Tests Missed It

- `crates/strata-app/src/menus/tests.rs:463-628` (`cut_paste` helper) exercises right-click and `Key::ContextMenu` field menus only on `location-field` (lines `494-503`), `settings-thumbnail-workers-input` (lines `505-532`), and `rename-field` (lines `540-566, 614-627`).
- Immediately afterward in the same test (lines `568-602`), it opens `Ctrl+F` (`filter-*-field`), types `"note-b"`, and verifies focus preservation across a menu—but instead of right-clicking the filter field or sending `Key::ContextMenu` / `Shift+F10`, lines `586-596` manually invoke `super::open(app, Request { depth: 0, entry: None, ... }, tx)` (a synthetic background pane menu).
- `crates/strata-app/src/palette/tests.rs:170` and `tests/qa/scenarios/search_filter_sort/global-search-reveal.jsonl:6` only right-click a result row (`palette-option-1` / `role: "list item"`); no unit test or QA scenario ever right-clicks `palette-field` or sends `Key::ContextMenu` / `Shift+F10` while `palette-field`, `filter-*-field`, or `prompt-field` is focused.

## Suggested Fix Direction

Follow the existing `RenameEditor::field_menu(false)` pattern (commit `461fa82c9`), keeping `strata-components` policy-free and preserving `strata-gallery` scenes `c17`–`c19`:

1. **`strata-components` — add `.field_menu(bool)` opt-out (default `true`, matching `RenameEditor`):**
   - `FilterBar` (`crates/strata-components/src/filter_bar/filter/view.rs`): add `field_menu: bool` (default `true`) and `pub fn field_menu(mut self, emit: bool) -> Self`; in `handlers()`, set `menu: bar.field_menu.then(...)`.
   - `FooterPrompt` (`crates/strata-components/src/filter_bar/prompt/view.rs`): add `field_menu: bool` (default `true`) and `pub fn field_menu(mut self, emit: bool) -> Self`; in `handlers()`, set `menu: p.field_menu.then(...)`.
   - `SearchPalette` (`crates/strata-components/src/search_palette/view.rs` & `field.rs`): add `field_menu: bool` (default `true`) and `pub fn field_menu(mut self, emit: bool) -> Self` (threaded through `Ctx<S>`); in `search_palette/field.rs:61-69`, attach `.on_secondary_press(...)` only when `cx.field_menu` is `true`.
2. **`strata-components` — stop `SearchPalette` `active_descendant` from stealing `Menu` / `Shift+F10`:**
   - In `crates/strata-components/src/search_palette/view.rs:581`, remove the duplicate `.on_secondary_press(move |s, p, tx| menu_opt(s, p, tx))` from the outer `role("option")` node (or gate it when `!cx.field_menu`), leaving `.on_secondary_press(menu_box)` on the inner `pressable` row (`view.rs:569`).
   - Pointer right-clicks on any result row still hit `pressable` (preserving `Open containing folder` in `global-search-reveal.jsonl` and `palette/tests.rs:170`), while `Menu` / `Shift+F10` with focus in `palette-field` now falls past `secondary.rs:484-508` into `secondary.rs:511-514` (`self.field_menu(...)`) regardless of whether results are highlighted.
   - *Trade-off to note:* Removing `.on_secondary_press` from `role("option")` means AccessKit `ShowContextMenu` directly on an option node will no longer trigger `ResultMenu`; keyboard users still have `Alt+Enter` (shown in the palette footer) and pointer users retain right-click on the row. Verify no accessibility test expects `ShowContextMenu` on `palette-option-*`.
3. **`strata-app` — opt into Rune's `App::on_field_menu` and preserve focus holds:**
   - `crates/strata-app/src/filter/mod.rs:214-226` (`bar`): add `.field_menu(false)`.
   - `crates/strata-app/src/palette/mod.rs:261-280` (`build`): add `.field_menu(false)`.
   - `crates/strata-app/src/tenxer/prompts.rs:73-80` (`prompt_builder`): add `.field_menu(false)`.
   - `crates/strata-app/src/tenxer.rs:226-227` (`Tenxer::poll`): change `app.tenxer.prompt.hold_open(reference_open)` to `app.tenxer.prompt.hold_open(reference_open || crate::menus::field_menu_open(app, tx))` so opening the field menu does not blur-dismiss the 10xer prompt.

### Invariants & Edge Cases to Preserve

- **Columns / Icons / List parity:** `Ctrl+F` filter field menu works identically in all three modes and does not close the Columns filter bar while `field-menu-menu` is open (`filter/blur.rs:25`).
- **Focus restoration & editing:** Selecting `Select All`, `Cut`, `Copy`, or `Paste`, or dismissing with `Escape` / outside click, returns keyboard focus to the exact field (`filter-*-field`, `palette-field`, or `prompt-field`) without closing the filter bar, palette modal, or 10xer prompt, and updates the live query/results on Cut/Paste.
- **Filter result menus unchanged:** Moving focus down into `Ctrl+F` results (`Down`) and pressing `Menu` / `Shift+F10` or right-clicking a result row must still open the file context menu (including `Open file location`).
- **Palette result right-click & `Alt+Enter` unchanged:** Right-clicking a result row in `Ctrl+K` / `Ctrl+Shift+K` must still open `["Open containing folder"]` (and clicking outside `field-menu-menu` inside the palette must dismiss only the field menu, not the palette).
- **Chooser window & themes/transparency:** `menus::open_field_menu` is wired on `chooser_window.rs:46` too, so `Ctrl+F` and `Ctrl+K` in the file chooser inherit the fix automatically; styling comes from `ContextMenu` / `Look` tokens, so themes, transparency, and `reduce_motion` stay consistent.

## Recommended Verification & Regression Tests

- **Component unit tests (`strata-components`):**
  - Extend `crates/strata-components/src/filter_bar/tests/` (filter & prompt) and `crates/strata-components/src/search_palette/tests.rs` to verify `.field_menu(false)` omits `.on_secondary_press` (matching `crates/strata-components/src/rename/tests.rs:477`) and that `SearchPalette` right-clicking a result row still emits `PaletteIntent::ResultMenu` while `Menu` / `Shift+F10` on `palette-field` with a highlighted result reaches Rune's field menu instead of `ResultMenu`.
  - Run: `mise run test filter_bar::` and `mise run test search_palette::`
- **App integration tests (`strata-app`):**
  - Extend `crates/strata-app/src/menus/tests.rs` (reusing `cut_paste` at lines `464-492`, plus `Shift+F10` coverage) to test right-click, `Key::ContextMenu`, and `Shift+F10` opening `field-menu-menu` with working `Select All` / `Cut` / `Paste` / `Escape` and focus/open-state preservation on:
    1. Pane filter (`Ctrl+F`) across Columns, Icons, and List (verify Columns filter stays open and query updates on Cut/Paste);
    2. Global search (`Ctrl+K`) both empty and with highlighted results, plus confirming right-clicking `palette-option-0` still opens `palette-menu-menu` (`Open containing folder`);
    3. Folder jump (`Ctrl+Shift+K`) with visited folders highlighted and with no matches;
    4. 10xer `FooterPrompt` (e.g., `f` filter prompt), verifying `hold_open` keeps the prompt open across `field-menu-menu` open/pick/dismiss.
  - Run: `mise run test menus::` and `mise run test palette::` and `mise run test filter::` and `mise run test tenxer::`
- **QA scenarios (pinned container):**
  - Run existing regression scenarios:
    - `./scripts/qa.sh global-search-reveal`
    - `./scripts/qa.sh global-search-reveal-visited-list`
    - `./scripts/qa.sh pane-menu-directory-actions`
    - `./scripts/qa.sh secondary-click-retargets-menu`
- **Interactive verification (`./scripts/qa-drive.sh`):**
  - Re-run the exact reproduction commands above and confirm every row in the table returns `menu: ["Cut", "Copy", "Paste", "Select All"]` for right-click, `Menu`, and `Shift+F10`, while right-clicking a `Ctrl+K` result row still returns `menu: ["Open containing folder"]`.
