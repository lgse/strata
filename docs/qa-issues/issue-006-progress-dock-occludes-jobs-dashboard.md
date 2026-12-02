# ISSUE-006: Progress dock cards paint on top of the open Jobs dashboard popover, occluding controls and inverting hit-testing

- **Status:** Open
- **Severity:** P2
- **Category:** Product bug
- **Area / Feature node(s):** `operations/progress/dock`, `operations/progress/jobs`
- **Reproduced at:** `strata-next` @ `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`
- **Reproduction tools:** `./scripts/qa-drive.sh`
- **Origin QA sweep:** `08-operations-2`

## Summary

When a docked progress card (active, completed countdown, or pinned) is present and the Jobs dashboard popover opens, `region#dock` paints directly on top of `dialog#jobs-list` in the same bottom-right corner above the footer. The opaque progress card completely covers the Jobs popover's **Clear finished**, **Minimize**, **Details**/**Hide**, and **Dismiss** buttons as well as the right end of job status text, while `dialog#jobs-list`'s modal scope simultaneously blocks pointer input to the visibly topmost dock card and intercepts clicks straight through it.

## Reproduction

### Preconditions & Setup

- Default viewport `1200×760` (scale `1.0`), Columns view, default theme.
- Fixture directory containing:
  - `big_dir/` with 20 small files (`f00.txt`–`f19.txt`, >= `IMMEDIATE_ITEMS = 16` so the docked copy card reveals immediately without waiting for `REVEAL_DELAY`).
  - Empty `dst_dir/`.
  - `sample.txt` plus a custom action (`repro-job`, `"Repro Job"`) under `$XDG_CONFIG_HOME/strata/actions/repro-job/action.toml` matching `.txt` files.

### Exact Commands

```sh
# Verified live at fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0
TREE=$(python3 -c '
import json
files = {f"f{i:02d}.txt": f"payload {i}\n" for i in range(20)}
print(json.dumps({"big_dir": files, "dst_dir": {}, "sample.txt": "hello\n"}))
')
./scripts/qa-drive.sh start --tree "$TREE"

./scripts/qa-drive.sh exec '
mkdir -p "$XDG_CONFIG_HOME/strata/actions/repro-job"
cat > "$XDG_CONFIG_HOME/strata/actions/repro-job/action.toml" <<TOML
schema_version = 1
id = "repro-job"
name = "Repro Job"
menu = "top"

[when]
extensions = ["txt"]

[run]
runtime = "command"
program = "/bin/sh"
working_directory = "parent"
args = ["-c", "printf \"REPRO_OK\\n\""]
TOML
'
./scripts/qa-drive.sh restart

# 1. Copy 20 files into dst_dir and pin the docked Copy complete card
./scripts/qa-drive.sh send \
  '{"click":{"entry":"big_dir"}}' \
  '{"key":"Right"}' \
  '{"wait":{"entry":"f00.txt","dir":"big_dir"}}' \
  '{"key":"Ctrl+a"}' \
  '{"key":"Ctrl+c"}' \
  '{"click":{"entry":"dst_dir"}}' \
  '{"key":"Ctrl+v"}' \
  '{"wait":{"present":{"role":"toggle button","name":"Keep notification"}}}' \
  '{"click":{"role":"toggle button","name":"Keep notification"}}'

# 2. Run custom action on sample.txt (auto-opens Jobs dashboard)
./scripts/qa-drive.sh send \
  '{"click":{"entry":"sample.txt"},"button":3}' \
  '{"wait":{"present":{"role":"menu item","name":"Repro Job"}}}' \
  '{"click":{"role":"menu item","name":"Repro Job"}}' \
  '{"wait":{"present":{"role":"dialog","name":"Jobs"}}}' \
  '{"wait":{"present":{"role":"button","name":"Clear finished"}}}'

# 3. Inspect element z-order, rects, accessibility tree, and rendered frame
./scripts/qa-drive.sh send '{"query":"elements"}'
./scripts/qa-drive.sh send '{"query":"tree"}'
./scripts/qa-drive.sh screenshot overlap.png

# 4. Probe hit-testing in the overlap zone:
#    (928, 672) = center of visibly topmost dock-card-1-complete ("Complete")
#    (1134, 680) = center of occluded jobs-row-1-details ("Details") behind opaque dock-card-1
#    (1148, 604) = center of visibly topmost dock-card-1-cancel ("×"), 2 px above jobs-list top
./scripts/qa-drive.sh send \
  '{"click":{"role":"frame"},"at":[928,672]}' \
  '{"query":"elements"}'
./scripts/qa-drive.sh send \
  '{"click":{"role":"frame"},"at":[1134,680]}' \
  '{"query":"elements"}'
./scripts/qa-drive.sh send \
  '{"click":{"role":"button","name":"Hide"}}' \
  '{"click":{"role":"frame"},"at":[1148,604]}' \
  '{"query":"elements"}'

./scripts/qa-drive.sh stop
```

### Observed Output (Actual)

#### Element tree / paint order and exact overlapping rects (`{"query":"elements"}`)

All coordinates are window points `[x, y, w, h]` in the `1200×760` viewport; larger `idx` paints later (on top):

| `idx` | Key | Role | Rect `[x, y, w, h]` | Tree path |
| ---: | --- | --- | --- | --- |
| 360 | `footer` | `group` | `[0.0, 728.0, 1200.0, 32.0]` | `kit-root/window-resize-frame/window-frame/#0/tab-1/footer` |
| 369 | `jobs` | `button` | `[1083.59, 732.0, 104.41, 24.0]` | `.../footer/jobs` |
| 386 | `jobs-list` | `dialog` | `[688.0, 606.0, 500.0, 114.0]` | `kit-root/jobs-list` |
| 393 | `jobs-clear` | `button` | `[1011.59, 622.0, 132.41, 20.0]` | `kit-root/jobs-list/#0/jobs-clear` |
| 396 | `jobs-minimize` | `button` | `[1152.0, 622.0, 20.0, 20.0]` | `kit-root/jobs-list/#0/jobs-minimize` |
| 400 | `jobs-row-1` | `group` | `[688.0, 658.0, 500.0, 62.0]` | `kit-root/jobs-list/#1/#0/jobs-row-1` |
| 405 | `jobs-row-1-name` | `text` | `[744.0, 670.0, 70.2, 20.0]` | `.../jobs-row-1-name` |
| 406 | `jobs-row-1-status` | `text` | `[822.2, 674.0, 66.0, 12.0]` | `.../jobs-row-1-status` |
| 409 | `jobs-row-1-details` | `button` | `[1124.0, 670.0, 20.0, 20.0]` | `.../jobs-row-1-details` |
| 411 | `jobs-row-1-dismiss` | `button` | `[1152.0, 670.0, 20.0, 20.0]` | `.../jobs-row-1-dismiss` |
| 413 | `jobs-row-1-meta` | `text` | `[744.0, 696.0, 428.0, 12.0]` | `.../jobs-row-1-meta` |
| **414** | **`dock`** | **`region`** | **`[866.59, 564.0, 321.41, 148.0]`** | **`kit-root/dock`** |
| **416** | **`dock-card-1`** | **`group`** | **`[882.59, 580.0, 289.41, 116.0]`** | **`kit-root/dock/#0/dock-card-1`** |
| 421 | `dock-card-1-pin` | `button` | `[1118.0, 596.0, 16.0, 16.0]` | `.../dock-card-1-pin` |
| 423 | `dock-card-1-cancel` | `button` | `[1140.0, 596.0, 16.0, 16.0]` | `.../dock-card-1-cancel` |
| 433 | `dock-card-1-complete` | `button` | `[898.59, 664.0, 59.2, 16.0]` | `.../dock-card-1-complete` |

- `kit-root/dock` (`idx=414`) is mounted **after** `kit-root/jobs-list` (`idx=386`), so `dock-card-1` (`x: 882.59..1172.0, y: 580.0..696.0`) paints directly over `jobs-list` (`x: 688.0..1188.0, y: 606.0..720.0`). The opaque intersection spans `289.41 × 90.0` pt (`x: 882.59..1172.0, y: 606.0..696.0`).
- Every interactive control inside `jobs-list` lies 100% inside `dock-card-1`'s opaque rectangle:
  - `jobs-clear` (`[1011.59..1144.0, 622.0..642.0]`)
  - `jobs-minimize` (`[1152.0..1172.0, 622.0..642.0]`) — also holds keyboard focus (`[focused]` in `{"query":"tree"}`), so its focus ring is completely invisible
  - `jobs-row-1-details` (`[1124.0..1144.0, 670.0..690.0]`)
  - `jobs-row-1-dismiss` (`[1152.0..1172.0, 670.0..690.0]`)
- Visually inspecting the captured PNG (`overlap.png`) confirms the `Copy complete` card sits cleanly in front of `Jobs`: only the left strip of `Jobs` (`Jobs 1 finished`, `Repro Job`, `Done in 0` with the `s` and check icon sliced off at `x = 882.59`, and the left half of the folder path) is visible; all four Jobs buttons are completely hidden behind the opaque dark card surface (`c.layer_01`).

#### Accessibility tree and inverted hit-testing proof

`{"query":"tree"}` exposes only `dialog#jobs-list` (with `button#jobs-minimize [focused]`); `region#dock` and `dock-card-1` are absent from the accessibility tree because `jobs-list` is modal.

Live pointer probes in the overlap zone confirmed three contradictory click outcomes:

1. **Click at `(928, 672)` — center of visibly topmost `dock-card-1-complete` ("Complete"):**
   `has_dock=True, has_jobs=True, has_jobs_output=False`. The visible **Complete** button does nothing; the dock card is neither dismissed nor hovered because `dock` is outside `jobs-list`'s modal scope.
2. **Click at `(1134, 680)` — center of completely hidden `jobs-row-1-details` ("Details") underneath opaque `dock-card-1`:**
   `has_dock=True, has_jobs=True, has_jobs_output=True` (`jobs-list` expanded to `[688.0, 582.0, 500.0, 138.0]`, revealing `jobs-row-1-output` `[744.0, 690.0, 428.0, 18.0]` with text `'REPRO_OK'`). Clicking on the lower-right face of the opaque `Copy complete` card silently activates the invisible **Details** button underneath. Visually inspecting `after-details-click-through.png` confirms `REPRO_OK` expanded underneath the still-occluding dock card.
3. **Click at `(1148, 604)` — center of visibly topmost `dock-card-1-cancel` ("×"), 2 px above `jobs-list`'s top edge (`y = 606.0`):**
   `has_dock=True, has_jobs=False`. Clicking the visible close button on the dock card leaves the dock card open and instead dismisses the `Jobs` popover because `(1148, 604)` is outside `jobs-list`'s modal rect.

### Expected Behavior

Per `docs/custom-actions.md:341-349` and `operations/progress/jobs` Behavior:

- Opening the Jobs dashboard presents its header (**Jobs**, running/finished summary, **Clear finished**, **Minimize**) and every row's status text, elapsed time, and action controls (**Cancel**/**Remove**, **Details**/**Hide**, **Dismiss**) unobstructed above the footer without covering the footer.
- Paint order and hit-test order must agree: an active modal popover (`dialog#jobs-list`) must never paint behind a non-modal background overlay (`region#dock`) that cannot receive clicks while the modal is open.

## Root Cause Analysis

### Primary Code Locations

- `crates/strata-app/src/shell/chrome.rs:475-520` (`Placed::build`), `493-507` (slot build order), `612` (`rune_kit::root`) — builds `Slot::Footer` into `frame.layer` **before** `Slot::Overlays`, guaranteeing that every overlay pushed in `Slot::Overlays` paints above anything pushed during `Slot::Footer`.
- `crates/strata-app/src/footer.rs:31-32, 51-61` (`Footer::PLACE`, `footer::build`) — builds `Jobs` inside `Place::Footer`, passing the shared `frame.layer` to `crate::custom_actions::jobs_el(app, frame.layer)`.
- `crates/strata-app/src/custom_actions/jobs.rs:74-86` (`build_footer_jobs`) — invokes `Jobs::build`, which pushes `dialog#jobs-list` onto `frame.layer` during `Slot::Footer`.
- `crates/strata-components/src/progress_dock/jobs/mod.rs:23-24, 255-312, 407-440` (`Jobs::build`, `Jobs::list`) — anchors `dialog#jobs-list` (`LIST_WIDTH = 500.0`) with `Placement::TopEnd` and `gap = look.space.lg` (`12.0`) above the right-aligned footer `"jobs"` button (`crates/strata-components/src/footer/bar.rs:184, 262`), and marks it `.modal(true, ...)` at line 427.
- `crates/strata-app/src/transfer.rs:226-229` (`impl Part for ProgressDock`), `crates/strata-app/src/lib.rs:113, 133` (`slots::parts!`) — registers `ProgressDock` in `Place::Overlays(dock::build_overlay)` at line 133 (after `footer`, `menu`, `pane_header`, `appearance`, `sort`, `tenxer`, `peek`, and `motion`).
- `crates/strata-app/src/transfer/dock.rs:349-361` (`build_overlay`) — builds `DockView` with default `.bottom(None)` and no coordination with open popovers or `jobs_state.is_open()`.
- `crates/strata-components/src/progress_dock/view.rs:14-20, 80-129` (`DOCK_BOTTOM`, `DockView::build`) — unconditionally pushes `region#dock` pinned to `.pin(None, None, Some(space.lg), Some(self.bottom.unwrap_or(DOCK_BOTTOM)))` (`right = 12.0`, `bottom = 48.0`), occupying the exact same bottom-right corner above the footer.
- Upstream Rune (`657ec3e90ec15812630dc2107ba9dc0866eae9e1`):
  - `rune-kit/src/lib.rs:310-316` (`root`) — mounts `overlays` in push order above `base`.
  - `rune/src/runtime/input/focus/query.rs:13-21` (`modal_member`, `allowed`) and `rune/src/runtime/input/hit.rs:436-452, 505-508` (`is_primary_target`, `top_target`, `primary_target`) — skips every node outside `active_modal()`'s subtree during pointer hit-testing, regardless of paint order.
  - `rune/src/runtime/input/pointer/press.rs:134-148` — dismisses `active_modal()` when a press lands outside `point_in_modal(i, x, y)`.

### Causal Chain

1. **Both surfaces target the exact same bottom-right rectangle above the footer.**
   - In `Footer::build` (`crates/strata-components/src/footer/bar.rs:178-185, 262`), the `"jobs"` button sits flush with the footer's right padding (`pr(look.space.lg)` = `12.0`, footer `y = 728..760`, `"jobs"` right edge `x = 1188.0`).
   - When `jobs_state.is_open()` is true, `Jobs::build` (`crates/strata-components/src/progress_dock/jobs/mod.rs:301-310`) pushes `popover::anchored(..., &self.key, Placement::TopEnd, look.space.lg)`, placing `dialog#jobs-list` right-aligned to `x = 1188.0` and `12.0` pt above the button (`y = 606..720`, `x = 688..1188`).
   - Independently, `DockView::build` (`crates/strata-components/src/progress_dock/view.rs:105-128`) pushes `region#dock` with `.pin(None, None, Some(space.lg), Some(self.bottom.unwrap_or(DOCK_BOTTOM)))` (`right = 12.0`, `bottom = 48.0`), placing `region#dock` at `x = 866.59..1188.0, y = 564.0..712.0` (card at `x = 882.59..1172.0, y = 580.0..696.0`).
2. **Slot execution order pushes `ProgressDock` into `frame.layer` *after* `Jobs`, so `ProgressDock` paints on top.**
   In `crates/strata-app/src/shell/chrome.rs:493-501`:
   ```rust
   let footer = built(app, Slot::Footer, frame);
   let mut anchors = built(app, Slot::Overlays, frame);
   let shield_at = frame.layer.len();
   let animate_dialogs = app.look.animations && !frame.cx.is_reduced_motion();
   let (dialogs, closing_shield) = app
       .window
       .dialog_shield
       .scope::<App, _>(animate_dialogs, || built(app, Slot::Dialogs, frame));
   ```
   `Slot::Footer` runs `footer::build` → `custom_actions::jobs_el` → `Jobs::build`, appending `kit-root/jobs-list` to `frame.layer` first. Then `Slot::Overlays` runs `dock::build_overlay` → `DockView::build`, appending `kit-root/dock` later in `frame.layer`. `rune_kit::root(window, layer)` (`chrome.rs:612`) renders `layer` children in push order, so `dock-card-1` (`idx=416`, opaque fill `c.layer_01`) paints directly on top of `jobs-list` (`idx=386`).
3. **Rune's modal hit-test gating ignores `region#dock` because `dialog#jobs-list` is `.modal(true, …)`, inverting visual vs. pointer z-order.**
   Because `Jobs::list` sets `.modal(true, move |s: &mut S| get_mut(s).close())` (`jobs/mod.rs:427`), Rune sets `active_modal() = Some(jobs-list)` and restricts `modal_member(i)` / `allowed(i)` to `jobs-list` and its descendants. `region#dock` is a sibling under `kit-root`, so every node in `dock` has `allowed(i) == false`. When a pointer press arrives:
   - Inside `jobs-list`'s rect (even directly on `dock-card-1-complete` or over `jobs-row-1-details`), `top_target(x, y)` filters out every `dock` node and hits the occluded `jobs-list` control beneath it.
   - Outside `jobs-list`'s rect (e.g., on `dock-card-1-cancel` protruding 2 px above `jobs-list`), `pointer::press` sees `target` disallowed and `!point_in_modal(i, x, y)`, queueing `Action::Dismiss` on `jobs-list` instead of activating the visible dock button.

### Contrasting Working Code Paths & Related Callers

- **Working contrast — `Slot::Dialogs` (`crates/strata-app/src/shell/chrome.rs:495-507`, `crates/strata-app/src/transfer.rs:261-263`, `crates/strata-app/src/custom_actions.rs:60-64`):**
  Modal dialogs (`TransferDialog`, `CustomActions` confirm dialog, `SettingsDialog`, `ErrorDialog`, `Shortcuts`, `Palette`) run in `Slot::Dialogs` **after** `Slot::Overlays`, so they always paint above `ProgressDock`, keeping paint order and modal hit-test order consistent.
- **Working contrast — `SettingsDialog` nested popovers (`crates/strata-app/src/settings_dialog/mod.rs:777-825`):**
  Collects popovers/menus into a separate `menu_layer` and extends `frame.layer` *after* `shell.build` so interactive popovers always stack above the host surface.
- **Related callers sharing the same layer-ordering bug with `ProgressDock`:**
  Because `progress_dock` is registered near the end of `Slot::Overlays` (`crates/strata-app/src/lib.rs:133`), `ProgressDock` also pushes *after*—and therefore paints on top of—every earlier popover/menu in the window:
  1. **10xer chord panel (`crates/strata-app/src/tenxer.rs:175, 243-256`, `crates/strata-app/src/lib.rs:128`, `crates/strata-components/src/filter_bar/chord/view.rs:180-186`):** Also anchors with `Placement::TopEnd` to the right-hand footer chord pill (`footer/bar.rs:263`) and is registered before `progress_dock` (`lib.rs:128` vs `133`), so `ProgressDock` directly collides with and paints over it too.
  2. **10xer footer prompt candidates (`crates/strata-app/src/footer.rs:58`, `crates/strata-components/src/filter_bar/prompt/view.rs:188, 356-362`):** Pushed during `Slot::Footer` before `Slot::Overlays`.
  3. **File context menu (`crates/strata-app/src/menus.rs:509`, `lib.rs:102`), sidebar context menu (`crates/strata-app/src/sidebar.rs:649`, `Slot::Sidebar`), list column-header menu (`crates/strata-components/src/list_table/menu.rs:418`, `Slot::View`), location popup (`crates/strata-app/src/location/mod.rs:126`, `Slot::Location`), Appearance popover (`crates/strata-app/src/appearance.rs:31`, `lib.rs:122`), Sort popover (`crates/strata-app/src/sort/mod.rs:173`, `lib.rs:127`), PaneHeader thumbnail-size popover (`crates/strata-app/src/pane_header/mod.rs:357`, `lib.rs:111`), and Folder Peek (`crates/strata-app/src/peek.rs:57`, `lib.rs:129`):** All push onto `frame.layer` before `progress_dock` (`lib.rs:133`), so any of these overlapping the bottom-right corner will paint behind `ProgressDock`.

### Why Existing Tests Missed It

- `crates/strata-components/src/progress_dock/tests.rs:65-87, 308-509` (`mounted_a11y_focus_pause_return_focus_notices_jobs_escape_and_elision`):
  - The test harness `ui_view` (`tests.rs:79-80`) mirrors the buggy push order (`jobs.build(...)` then `dock.build(...)`).
  - In the first runtime (`rt`, lines 360–457), every dock card is dismissed before `jobs_ui.open(tx)` is called at line 435.
  - In the second runtime (`rt2`, lines 484–508), both dock cards and `jobs_ui.open(tx)` are mounted simultaneously, but the test only asserts text truncation (`el_info(&rt2, "jobs-row-1").clips && el_info(&rt2, "jobs-row-1-name").text_cut`) and never checks element paint order, intersection, or pointer hit-testing.
- `crates/strata-app/src/custom_actions/tests.rs:221-345` (`menu_placement_icons_reload_stability_confirmation_and_jobs_lifecycle`) and `crates/strata-app/src/footer/tests.rs:441-489` exercise Jobs with an empty `ProgressDock`.
- `crates/strata-app/src/transfer/tests/dock_focus.rs:70-150` and `window_dock.rs` test dock cards with `Slot::Dialogs` modals (which already stack above `Slot::Overlays`), never with the `Jobs` footer popover.
- QA scenarios (`tests/qa/scenarios/custom_actions/tenxer-numbered-action-confirms.jsonl`, `archive_errors/cancel-compression-allows-another.jsonl`) test Jobs and docked operations in separate scenarios.

## Suggested Fix Direction

### Recommended Design / Code Changes

1. **Fix overlay z-ordering so ambient non-modal `ProgressDock` always sits *below* popovers, menus, and modal surfaces (primary fix):**
   - **In `crates/strata-app/src/shell/chrome.rs` (`Placed::build`) and `crates/strata-app/src/lib.rs` (`slots::parts!`):**
     - `ProgressDock` is a passive, non-modal background surface ("non-blocking progress cards in the bottom-right corner") and must mount **below** all interactive popovers, menus, and modal dialogs — matching Rune's modal hit-test stack.
     - Collect overlay pushes from chrome/body/footer slots (`Slot::Location`, `Slot::Sidebar`, `Slot::View`, `Slot::Footer`) into a separate `popover_layer` (or move `Jobs`'s popover surface out of `Slot::Footer` into a layer pass that runs after `ProgressDock`), and push `ProgressDock` (and passive animations like `motion`) **first** into `frame.layer`, followed by interactive popovers/menus (`popover_layer`, `menus::Menu`, `appearance`, `sort`, `pane_header`, `tenxer`, `peek`, `rename`), followed by `Slot::Dialogs` and `field_menu`.
     - Concretely, in `crates/strata-components/src/progress_dock/jobs/mod.rs`, `Jobs::build` only needs `"jobs"` to exist in the tree so `popover::anchored(..., &self.key, ...)` can resolve its anchor rect during layout; separating button build from popover layer push (or building `Slot::Footer` with a dedicated `footer_popovers` vec appended after `ProgressDock`) preserves `strata-components` crate boundaries and lets `dialog#jobs-list` always paint above `region#dock`.
     - Also reorder `progress_dock` ahead of interactive overlay parts (`menu`, `pane_header`, `appearance`, `sort`, `tenxer`, `peek`) in `crates/strata-app/src/lib.rs:97-154` (or place passive overlays in their own ordered pass in `Placed::build`), so context menus, the 10xer chord panel, and header popovers also paint above `ProgressDock`.
2. **Evaluate whether `ProgressDock` should also stay clear of `dialog#jobs-list` (optional enhancement):**
   - With z-order fixed alone, opening the modal `Jobs` popover cleanly covers any dock card behind it (just as `Slot::Dialogs` modals do), making all `Jobs` controls 100% visible and aligning visuals with Rune's modal hit-testing (since `region#dock` cannot be clicked while modal `Jobs` is open anyway).
   - If keeping an active transfer card visible *while* viewing `Jobs` is also desired, `DockView::bottom(points)` (`crates/strata-components/src/progress_dock/view.rs:69-72`) already exists and could be driven from `frame.cx.window_layout("jobs-list")` in `crates/strata-app/src/transfer/dock.rs:349-361` when `app.custom_actions.jobs_state.is_open()` (clamping to viewport height and falling back to beneath `Jobs` on short windows). However, avoid jumping `region#dock` dynamically unless verified with `Details` expand/collapse and `reduce_motion` on/off.

### Invariants & Edge Cases to Preserve

- **Modal hit-test and paint parity:** Any element marked `.modal(true, …)` (including `dialog#jobs-list`) must appear **after** non-modal overlays (`region#dock`) in `frame.layer`, so Rune's `active_modal()` never intercepts clicks beneath a visibly higher opaque surface.
- **`Slot::Dialogs` precedence:** `TransferDialog`, `CustomActions` confirmation dialogs, `SettingsDialog`, `ErrorDialog`, and the `dialog_shield` closing backdrop must continue painting above both `ProgressDock` and `Jobs` (and `field_menu` above dialogs).
- **Focus restoration:** Opening `Jobs` programmatically vs. from the footer trigger and pressing `Escape` or `Minimize` must preserve existing `focus_return` behavior (`crates/strata-components/src/progress_dock/tests.rs:432-457`).
- **Transparency & frosted glass (`look.transparency.frosted_glass`) and `reduce_motion`:** Verify both with transparency on (backdrop blur on `raised_popover` + `dock-card`) and off, and with `animations` on/off (`reduce_motion` on/off).
- **Columns / Icons / List parity & compact viewports:** Ensure `Jobs` still fits and scrolls cleanly (`LIST_MAX_HEIGHT = 420.0`, `Placement::TopEnd`) at narrow/short window sizes (`680×520`) without covering the footer (`docs/custom-actions.md:346`).
- **Existing `PARTS` registration constraints:** Keep the documented ordering invariants in `crates/strata-app/src/lib.rs:98, 149-152` (`rename` under `menu`, `new_window` before `menu`, `mount_prompts` below `error_dialog`).

### Pitfalls / Trade-offs to Watch Out For

- Do **not** simply remove `.modal(true, …)` from `Jobs::list` without replacing it with a proper dismiss scrim (like `crate::popover::Plain`): `Jobs` relies on `.modal(true, …)` for Escape/outside-click dismissal, focus trapping, and blocking background interaction.
- Do **not** fix only `Jobs` while leaving `progress_dock` at `lib.rs:133`: `tenxer`'s `Placement::TopEnd` chord panel (`lib.rs:128`), `menus::Menu` (`lib.rs:102`), `sidebar` menu, `list` header menu, and `appearance`/`sort` popovers suffer from the same paint-behind-dock inversion.
- Keep all tests behavioral (z-order / hit-test target / action outcome, not pixel-geometry assertions, per `AGENTS.md`).

## Recommended Verification & Regression Tests

- **Unit / integration Rust tests:**
  - `crates/strata-app/src/custom_actions/tests.rs` (or `crates/strata-app/src/transfer/tests/dock_focus.rs`): mount `Offscreen` with both a pinned/active docked progress card (`region#dock`) and an open `Jobs` dashboard (`dialog#jobs-list`), assert that in `host.elements()` `jobs-list` appears **after** `dock` (paint order) and that clicking `jobs-minimize` / `jobs-clear` / `jobs-row-1-details` succeeds while `dock` is present.
  - `crates/strata-app/src/shell/chrome/tests.rs` (or `shell/tests.rs`): verify layer ordering places `ProgressDock` before `Jobs`, `tenxer` chord panel, and context menus, and below `Slot::Dialogs`.
  - Run: `mise run test custom_actions::tests transfer::tests::dock_focus shell:: progress_dock::tests`
- **QA scenarios:**
  - Run existing custom-action and docked-operation scenarios:
    - `./scripts/qa.sh custom_actions/tenxer-numbered-action-confirms`
    - `./scripts/qa.sh archive_errors/cancel-compression-allows-another`
- **Visual / interactive check:**
  - Re-run the exact `./scripts/qa-drive.sh` reproduction above (pinned `Copy complete` card + `Repro Job` opening `Jobs`, plus an active running transfer card + `Jobs` in both default dark and light themes, transparency on/off, and narrow `680×520`):
    - Verify in `{"query":"elements"}` that `idx(jobs-list) > idx(dock)`.
    - Visually inspect the screenshot (`overlap.png`) to confirm **Clear finished**, **Minimize**, **Details**/**Hide**, **Dismiss**, and full status text (`Done in 0s` + check icon) are completely unobstructed and rendered cleanly above the dock card.
    - Verify clicking **Details** expands output visibly on top and clicking **Minimize** closes `Jobs`, revealing the intact pinned dock card underneath whose **Complete** and **×** buttons then work normally.
