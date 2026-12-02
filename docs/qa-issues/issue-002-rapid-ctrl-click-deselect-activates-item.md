# ISSUE-002: Rapid Ctrl+click toggle-off activates/launches the just-deselected item

- **Status:** Open
- **Severity:** P1
- **Category:** Product bug
- **Area / Feature node(s):** `browser/selection`, `browser/selection/pointer-intent`
- **Reproduced at:** `strata-next` @ `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`
- **Reproduction tools:** `./scripts/qa.sh`, `./scripts/qa-drive.sh`
- **Origin QA sweep:** `04-browser-3`

## Summary

Performing two `Ctrl+click` inputs on the same entry within the 400 ms double-click interval (toggling the item into a multi-selection and immediately toggling it back off) both deselects the entry and emits `Outcome::Activate { how: ActivateBy::DoubleClick }`. On a file, this launches the just-deselected file (or opens the `"Open With"` modal dialog over the browser); on a folder, it navigates into the just-deselected folder (or opens its child column in Columns view) and destroys the in-progress multi-selection. Because `PointerMachine` is shared across all views, this affects **List**, **Icons**, **Columns**, **in-place filter results**, and **multi-select file choosers**, and causes the active QA scenario `filtered-control-selection-group/list` to fail deterministically.

## Reproduction

### Preconditions & Setup

- Pinned QA container image via `./scripts/qa.sh` and `./scripts/qa-drive.sh` on `strata-next` @ `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`.
- Default preferences (`double_click = 400 ms`, `double_click_distance = 5.0 pt`, Columns single-click folders, List/Icons double-click).
- For the interactive check, a three-entry fixture containing `alpha.txt`, `beta.txt`, and `sub/inside.txt`.

### Exact Commands

#### 1. Failing QA scenario (`filtered-control-selection-group/list`)

```sh
./scripts/qa.sh filtered-control-selection-group/list
```

#### 2. Interactive `./scripts/qa-drive.sh` across List, Icons, and Columns

```sh
TREE='{"alpha.txt":"a\n","beta.txt":"b\n","sub":{"inside.txt":"in\n"}}'
./scripts/qa-drive.sh start --tree "$TREE"

# List view: select alpha.txt, pause >400 ms, then rapidly Ctrl+click beta.txt twice (ON -> OFF)
./scripts/qa-drive.sh send '{"key":"ctrl+3"}' '{"wait":{"view_mode":"List"}}' '{"click":{"entry":"alpha.txt"}}'
sleep 0.6
./scripts/qa-drive.sh send \
  '{"click":{"entry":"beta.txt"},"mods":["ctrl"]}' \
  '{"click":{"entry":"beta.txt"},"mods":["ctrl"]}' \
  '{"query":"state"}'
./scripts/qa-drive.sh send '{"key":"Escape"}'

# List view: rapid Ctrl+click ON -> OFF on folder sub
./scripts/qa-drive.sh send '{"click":{"entry":"alpha.txt"}}'
sleep 0.6
./scripts/qa-drive.sh send \
  '{"click":{"entry":"sub"},"mods":["ctrl"]}' \
  '{"click":{"entry":"sub"},"mods":["ctrl"]}' \
  '{"query":"state"}'
./scripts/qa-drive.sh send '{"key":"alt+Left"}'

# Icons view: rapid Ctrl+click ON -> OFF on beta.txt and on folder sub
./scripts/qa-drive.sh send '{"key":"ctrl+2"}' '{"wait":{"view_mode":"Icons"}}' '{"click":{"entry":"alpha.txt"}}'
sleep 0.6
./scripts/qa-drive.sh send \
  '{"click":{"entry":"beta.txt"},"mods":["ctrl"]}' \
  '{"click":{"entry":"beta.txt"},"mods":["ctrl"]}' \
  '{"query":"state"}'
./scripts/qa-drive.sh send '{"key":"Escape"}' '{"click":{"entry":"alpha.txt"}}'
sleep 0.6
./scripts/qa-drive.sh send \
  '{"click":{"entry":"sub"},"mods":["ctrl"]}' \
  '{"click":{"entry":"sub"},"mods":["ctrl"]}' \
  '{"query":"state"}'
./scripts/qa-drive.sh send '{"key":"alt+Left"}'

# Columns view: rapid Ctrl+click ON -> OFF (<400 ms via count:2) on beta.txt and on folder sub
./scripts/qa-drive.sh send '{"key":"ctrl+1"}' '{"wait":{"view_mode":"Columns"}}' '{"click":{"entry":"alpha.txt"}}'
sleep 0.6
./scripts/qa-drive.sh send '{"click":{"entry":"beta.txt"},"count":2,"mods":["ctrl"]}' '{"query":"state"}'
./scripts/qa-drive.sh send '{"key":"Escape"}' '{"click":{"entry":"alpha.txt"}}'
sleep 0.6
./scripts/qa-drive.sh send '{"click":{"entry":"sub"},"count":2,"mods":["ctrl"]}' '{"query":"state"}'

./scripts/qa-drive.sh stop
```

### Observed Output (Actual)

#### 1. `./scripts/qa.sh filtered-control-selection-group/list` (exit code 101)

```text
running 1 test
RUN filtered-control-selection-group/list
test filtered-control-selection-group/list ... FAILED <18.706s>

---- filtered-control-selection-group/list stdout ----
filtered-control-selection-group/list failed:
  line 11 {"message":"Ctrl-click to deselect a result","wait":{"state":{"selected":false,"target":{"result":"alpha/match-note.txt"}}}}: timed out after 15000 ms: Ctrl-click to deselect a result expected {"state":{"selected":false,"target":{"result":"alpha/match-note.txt"}}}, actual "not on screen"
  artifacts: /workspace/target/qa-artifacts/filtered-control-selection-group/list
```

Relevant excerpt from `target/qa-artifacts/filtered-control-selection-group/list/transcript.jsonl` (commands 8–11):

```json
{"command":{"click":{"result":"alpha/match-note.txt"},"mods":["ctrl"]},"reply":{"app":{"dialog":null,"directory":"strata-qa-fixture-ecHcYk","focused":"match-note.txt","panes":[{"focused":"match-note.txt","name":"strata-qa-fixture-ecHcYk","selected":["match-note-other.md","match-note.txt","only-match.txt"]}],"view_mode":"List"},"ok":true}}
{"command":{"message":"Ctrl-click to add a third result to the selection","wait":{"state":{"selected":true,"target":{"result":"alpha/match-note.txt"}}}},"reply":{"ok":true}}
{"command":{"click":{"result":"alpha/match-note.txt"},"mods":["ctrl"]},"reply":{"app":{"dialog":"Open With","directory":null,"field":{"caret":0,"focused":true,"name":"Search applications…","selection":null,"text":""},"focused":null,"focused_pane":null,"matches":[],"panes":[],"view_mode":null},"changed":["dialog","directory","field","focused","focused_pane","matches","panes","view_mode"],"ok":true}}
{"command":{"message":"Ctrl-click to deselect a result","wait":{"state":{"selected":false,"target":{"result":"alpha/match-note.txt"}}}},"reply":{"error":"timed out after 15000 ms","failures":[{"actual":"not on screen","message":"Ctrl-click to deselect a result","predicate":{"state":{"selected":false,"target":{"result":"alpha/match-note.txt"}}}}],"ok":false}}
```

In the captured failure screenshot (`screenshot.png`), behind the `"Open With"` modal dialog (`dialog#open-with-1-dialog`, `360,226 480x308`), `alpha/match-note.txt` is already deselected while `match-note-other.md` and `beta/only-match.txt` remain selected. `input.log` lines 29–38 confirm two `Ctrl+button 1` clicks at the exact same window coordinate `(700, 204)`:

```text
29: key ctrl down
30: pointer 700 204 button 1 down
31: pointer 700 204 button 1 up
32: key ctrl up
33: motion 694 198
34: motion 700 204
35: key ctrl down
36: pointer 700 204 button 1 down
37: pointer 700 204 button 1 up
38: key ctrl up
```

#### 2. Interactive `./scripts/qa-drive.sh` across views

Every view reproduced the defect whenever the second `Ctrl+click` arrived within the 400 ms `double_click` window:

| View | Target | Starting selection | Input (<400 ms) | Actual observed state |
| --- | --- | --- | --- | --- |
| **List** | `beta.txt` (file) | `["alpha.txt"]` | `Ctrl+click` × 2 (ON → OFF) | Opened `"dialog": "Open With"` (`"field": {"name": "Search applications…"}`) |
| **List** | `sub` (folder) | `["alpha.txt"]` | `Ctrl+click` × 2 (ON → OFF) | Navigated into `"directory": "sub"` (`"matches": ["inside.txt"]`), wiping multi-selection |
| **List** | `beta.txt` (file) | `["alpha.txt", "beta.txt"]` | `Ctrl+click` × 2 (OFF → ON) | Click 1 deselected `beta.txt`; Click 2 re-selected and opened `"dialog": "Open With"` |
| **Icons** | `beta.txt` (file) | `["alpha.txt"]` | `Ctrl+click` × 2 (ON → OFF) | Opened `"dialog": "Open With"` |
| **Icons** | `sub` (folder) | `["alpha.txt"]` | `Ctrl+click` × 2 (ON → OFF) | Navigated into `"directory": "sub"` (`"matches": ["inside.txt"]`) |
| **Columns** | `beta.txt` (file) | `["alpha.txt"]` | `Ctrl+click` `count:2` (ON → OFF) | Opened `"dialog": "Open With"` |
| **Columns** | `sub` (folder) | `["alpha.txt"]` | `Ctrl+click` `count:2` (ON → OFF) | Opened child column `"directory": "sub"` (`panes: [{"name":"strata-qa-fixture-hkGScv","selected":["sub"]},{"name":"sub","selected":[]}]`) |

*(Note: in Columns view, sending two separate `qa-drive.sh` `click` JSON commands took 974 ms total because of per-command settle time, exceeding the 400 ms threshold so `g.count` stayed `1` and it cleanly deselected; with `count:2` or real fast human double-clicks <400 ms, Columns reproduces identically to List and Icons.)*

### Expected Behavior

- From `browser/selection` (`lgse/strata#526`): *"Ctrl+click toggles one entry in or out of the selection and moves the range anchor to it."*
- In `tests/qa/scenarios/filter_results/filtered-control-selection-group.jsonl`, the second `Ctrl+click` on `alpha/match-note.txt` must deselect `alpha/match-note.txt` without launching it or opening `"Open With"`, leaving `["beta/only-match.txt", "match-note-other.md"]` selected and ready for the group drag to `Home`.
- More generally, toggling an entry **off** with `Ctrl+click` must never activate/open/launch that deselected entry, even when performed rapidly (<400 ms) after selecting it.
- Intentional `Shift+double-click` (and `Ctrl+Shift+double-click`) activation, where the clicked entry ends selected, must continue to activate (`browser/selection/pointer-intent`, `lgse/strata#2096`).

## Root Cause Analysis

### Primary Code Locations

- `crates/strata-components/src/collection/pointer/machine.rs:551-582` (`primary_release`) — unconditionally emits `Outcome::Activate { id, how: ActivateBy::DoubleClick }` whenever `(mods.ctrl || mods.shift) && g.count == 2`, right after `apply_deferred` has toggled the entry **off**.
- `crates/strata-components/src/collection/pointer/machine.rs:478-505` (`modified_press`) — toggles an unselected entry **on** at press time (lines 500–501), and defers toggling an already-selected entry **off** to release via `g.deferred = Deferred::Toggle` (lines 502–504) so a `Ctrl`-drag can still carry it.
- `crates/strata-components/src/collection/pointer/machine.rs:517-528` (`apply_deferred`) — executes `sel.toggle(src, index)` on release, deselecting the entry immediately before lines 559–565 emit `Outcome::Activate`.
- `crates/strata-components/src/collection/pointer/clicks.rs:23-48` (`Clicks::press`) — pairs any two primary presses on the same `EntryId` within `settings.double_click` (400 ms) and `settings.double_click_distance` (5.0 pt) into `count == 2`, regardless of whether the clicks had different modifiers (e.g., plain click then `Ctrl+click`) or whether the second click is a toggle-off.
- Commit `4e95671ed` (`fix(pointer): allow Ctrl and Shift double-click activation`) — introduced lines 560–565 in `machine.rs` to address `BRW-SEL-19` (`browser/selection/pointer-intent`, `lgse/strata#2096`).

### Causal Chain

1. User (or `filtered-control-selection-group/list` line 8) `Ctrl+click`s unselected entry `E` (`alpha/match-note.txt`):
   - `PointerMachine::press` (`machine.rs:228`) calls `Clicks::press` (`clicks.rs:23`), recording `Last { button: Primary, target: Some(E), window, at: t1, count: 1 }`.
   - `primary` (`machine.rs:430-438`) sees `selected == false` and calls `primary_multi` → `modified_press` (`machine.rs:500-501`), which immediately runs `sel.toggle(src, index)`. `E` is now **selected**; `g.deferred = Deferred::None`.
   - `primary_release` (`machine.rs:557-567`) sees `mods.ctrl == true` and `g.count == 1`, so it returns `None`.
2. Within `400 ms` (`PointerSettings::default().double_click`, `settings.rs:74`), user (or scenario line 10) `Ctrl+click`s `E` again at the same coordinate to deselect it:
   - `Clicks::press` (`clicks.rs:32-39`) matches `button`, `target == Some(E)`, `now - t1 < 0.4`, and `distance <= 5.0`, returning **`count = 2`**.
   - `primary` sees `selected == true`. `modified_press` (`machine.rs:502-504`) sets `g.deferred = Deferred::Toggle` (preserving `E` in case the press becomes a `Ctrl`-drag).
   - On release without crossing `drag_threshold`, `PointerMachine::release` (`machine.rs:308-309`) calls `primary_release`:
     ```rust
     // crates/strata-components/src/collection/pointer/machine.rs:557-567
     apply_deferred(g, index, settings, s);
     let mods = g.press.mods;
     if mods.ctrl || mods.shift {
         if g.count == 2 {
             s.emit(Outcome::Activate {
                 id,
                 how: ActivateBy::DoubleClick,
             });
         }
         return None;
     }
     ```
   - Line 557 calls `apply_deferred`, toggling `E` **off** (`s.selection().is_selected_at(s.source(), index)` is now `false`).
   - Lines 559–565 do **not** check whether `E` is still selected (or whether the click was a pure-`Ctrl` toggle-off). Seeing `mods.ctrl && g.count == 2`, it emits `Outcome::Activate { id: E, how: ActivateBy::DoubleClick }`.
3. `PointerIntent` (`adapter.rs:103-109`) translates `Outcome::Activate` into `Intent::Activate { id: E, how: Activation::DoubleClick }`.
4. The host immediately opens/launches `E`:
   - In filter results (`filter/pane.rs:342` → `filter/mod.rs:1037-1040` → `filter/mod.rs:946-961`, `open_hit`), `app.browser.open_location(entry.location)` runs; with no default text handler in the container, Strata opens the modal `"Open With"` dialog over the browser (or launches the app on a desktop, or navigates into a folder, or confirms a file chooser via `chooser::accept::confirm_file`).
   - In List/Icons (`single/mod.rs:644` → `single/mod.rs:587-602`, `open_in_place`) and Columns (`columns/view.rs:688-717` → `columns/intents.rs:165` → `columns/intents.rs:41-64`, `activate`), `app.browser.activate_in_place` / `app.browser.activate` launches the file or enters the folder.

Note a second trigger of the same chain: a **plain click** on `E` (selecting `E`, `count = 1`) followed within 400 ms by a **`Ctrl+click`** on `E` (deselecting `E`, `count = 2` because `Clicks::press` ignores modifiers) also emits `Outcome::Activate` on the deselected entry.

### Contrasting Working Code Paths & Related Callers

- **How `upstream/main` (GTK4) behaved and why `filtered-control-selection-group/list` passed there:**
  - In `upstream/main` (`src/ui/inline_search/collection.rs:783-791`), the filtered-results `GtkListView::activate` callback explicitly ignored pointer-originated activations:
    ```rust
    let dispatch_activate: Rc<dyn Fn(u32)> = Rc::new(move |position| {
        if pointer_activation.activation().is_some() {
            return;
        }
        ...
    });
    ```
    Because `PointerSequence::press(CTRL)` set `activation = Some(false)`, neither `connect_click_release` nor GTK's `connect_activate` ever fired on `Ctrl+click` in filtered results.
  - Meanwhile, in normal GTK4 listings (`src/ui/browser_modes/clicks.rs:92-95` and `src/ui/collection_interaction/double_press.rs:10-22`), `lgse/strata#2096` (`9a6b9243a`) only wrote `if count != 2 || self.activation() != Some(true) { return; }` to confine its tap-drag claim to unmodified double-presses—leaving GTK's native `GtkListItemWidget` double-press activation unclaimed for modified clicks as an incidental carry-over rather than an explicit toggle-off activation feature.
- **All `strata-next` callers affected by `PointerMachine`:**
  - `crates/strata-app/src/list/mod.rs:81` (List view normal listing, via `crates/strata-app/src/single/mod.rs:644`)
  - `crates/strata-app/src/icons/mod.rs:79` (Icons view normal listing, via `crates/strata-app/src/single/mod.rs:644`)
  - `crates/strata-app/src/single/mod.rs:65` + `crates/strata-app/src/filter/pane.rs:180,342` (List & Icons in-place filter results, via `crates/strata-app/src/filter/mod.rs:1037`)
  - `crates/strata-components/src/columns/state.rs:417` (`ColumnPointer` wrapping `PointerIntent`, used by Columns normal listings and Columns in-place filter results via `crates/strata-app/src/columns/intents.rs:161-165`)
  - Multi-select file chooser (`app.chooser.allows_multiple() == true` across Columns, Icons, and List)
- **Non-affected controllers:**
  - `crates/strata-components/src/controls/icon_picker/grid.rs:225-232` (`OneChoice` strips all `Mods` before forwarding to `PointerIntent`).
  - `crates/strata-components/src/viewers/archive/controllers.rs:54-96` (`ArchivePointer` uses its own controller and only activates folders on `input.clicks == 1`).

### Why Existing Tests Missed It

1. **`tests/qa/scenarios/selection/control-click-toggles.jsonl`** tests `Ctrl+click` add and remove on two *different* entries (`pictures` then `archive`), so `Clicks::press` resets `count` to `1` on each click and never exercises `count == 2` on the same entry.
2. **Unit tests in `crates/strata-components/src/collection/pointer/tests.rs` and `tests/element.rs`** currently have **zero** coverage of modified double-clicks or rapid `Ctrl+click` toggle-on/toggle-off: the tests originally added in `4e95671ed` were removed during test-suite consolidation (`254694b72` / `4abb0c2e9`), and even `4e95671ed`'s original test (`ctrl_and_shift_double_clicks_activate_in_both_click_modes`) asserted the buggy sequence itself (clicking an unselected entry with `Ctrl` twice 100 ms apart and expecting `Outcome::Activate` even though the second click deselected it!).
3. **`tests/qa/scenarios/filter_results/filtered-control-selection-group.jsonl`** *does* catch the bug reliably (100% deterministic failure), but `4e95671ed` only validated `strata-components` unit tests and did not run that QA scenario before merge.

## Suggested Fix Direction

### Recommended Design / Code Change

Because `PointerMachine` lives in `strata-components` and owns pointer interaction for every collection view, fixing this in `crates/strata-components/src/collection/pointer/machine.rs` fixes List, Icons, Columns, in-place filter results, and the file chooser in one place.

**Recommended minimal fix (Option A — gate modified double-click activation on the entry remaining selected):**

In `crates/strata-components/src/collection/pointer/machine.rs:557-567`:

```rust
fn primary_release(
    g: &Gesture,
    (index, id): (usize, EntryId),
    settings: &PointerSettings,
    s: &mut dyn Surface,
) -> Option<f64> {
    apply_deferred(g, index, settings, s);
    let mods = g.press.mods;
    if mods.ctrl || mods.shift {
        if g.count == 2 && s.selection().is_selected_at(s.source(), index) {
            s.emit(Outcome::Activate {
                id,
                how: ActivateBy::DoubleClick,
            });
        }
        return None;
    }
```

And optionally in `crates/strata-components/src/collection/pointer/clicks.rs:23-48`, compare modifier state (`(l.mods.ctrl, l.mods.shift) == (mods.ctrl, mods.shift)`) when deciding whether a press continues a click run, so a plain click followed rapidly by a `Ctrl+click` or `Shift+click` is never miscounted as a double-click (`count == 2`).

**Behavior matrix under Option A:**

| Rapid 2-click sequence (<400 ms on entry `E`) | `E` selected after release 2 | Result |
| --- | --- | --- |
| Unselected `E`: `Ctrl+click` (ON) → `Ctrl+click` (OFF) | `false` | Deselects cleanly, **does not activate** (fixes `filtered-control-selection-group/list` and rapid toggle-off in all views) |
| Plain click (select) → `Ctrl+click` (OFF) | `false` | Deselects cleanly, **does not activate** |
| `Shift+double-click` (any starting state) | `true` | Extends range and **activates** (`#2096`) |
| `Ctrl+Shift+double-click` (any starting state) | `true` | Extends range and **activates** (`#2096`) |
| Already-selected `E`: `Ctrl+double-click` (OFF → ON) | `true` | Re-selects and **activates** (`#2096`) |
| Single-selection (`multiple: false`): `Ctrl`/`Shift` double-click | `true` | Keeps `E` selected and **activates** |

**Alternative worth weighing with the maintainer (Option B — never activate on pure-`Ctrl` toggle in multi-select):**

If rapid "deselect then immediately re-select" on an already-selected item (Row 3 of our live `qa-drive` table above: `["alpha.txt", "beta.txt"]` → `Ctrl+click beta.txt` OFF → rapid `Ctrl+click beta.txt` back ON) should *also* never launch the file or wipe the multi-selection, restrict modified double-click activation to `mods.shift || !settings.multiple` (so pure `Ctrl+click` in multi-select mode is strictly a toggle gesture and never activates, while `Shift+double-click`, `Ctrl+Shift+double-click`, and single-select chooser modified double-clicks still activate). Note that Option B requires updating the `browser/selection/pointer-intent` map bullet if pure-`Ctrl` double-click is intentionally retired.

### Invariants & Edge Cases to Preserve

- **Columns / Icons / List / filter-results / chooser parity:** Single fix in `PointerMachine::primary_release` applies uniformly to all views and `ClickCount::One` / `ClickCount::Two` modes.
- **Ctrl-drag copy & Shift-drag move (`#623`, `#2096`):** Keep `g.deferred = Deferred::Toggle` on press for already-selected entries so dragging a second `Ctrl+press` past `drag_threshold` still clears `g.deferred`, breaks the click run, starts `Outcome::BeginDrag`, and never activates.
- **Slow-click rename & triple-click:** Modified clicks must still never arm slow-click rename (`PendingRename`), emit `Outcome::Clicked`, collapse `kept_group`, or activate on `g.count >= 3`.
- **Do not rely on `Ctrl` key-up to break click runs:** Real users typically keep `Ctrl` held continuously while toggling items on and rapidly back off. Relying on `key_seen` or modifier-up would only hide the QA script (which releases `Ctrl` between `click` commands) while leaving real continuous-`Ctrl` users broken.
- **No `strata-qa` protocol changes:** Keep the frozen 35 scenario commands untouched; `filtered-control-selection-group.jsonl` requires no edits.

### Pitfalls / Trade-offs to Watch Out For

- The event sequence of *"unselected item → `Ctrl+click` to select → rapid `Ctrl+click` (<400 ms) to deselect"* is identical at the input level to *"unselected item → `Ctrl+double-click`"*. Under Option A, an unselected entry cannot be activated by `Ctrl+double-click` because the second click deselects it; `Shift+double-click`, `Ctrl+Shift+double-click`, and `Ctrl+double-click` on an already-selected entry continue to activate.
- Keep `crates/strata-components` free of file-manager policy (e.g., do not special-case filter results inside `PointerMachine`); checking `s.selection().is_selected_at(s.source(), index)` uses only the generic `Surface` selection state already owned by `PointerMachine`.

## Recommended Verification & Regression Tests

- **Unit / integration Rust tests:**
  - Add table-driven behavioral tests in `crates/strata-components/src/collection/pointer/tests.rs` (and end-to-end runtime coverage in `crates/strata-components/src/collection/pointer/tests/element.rs`) covering across both `ClickCount::One` and `ClickCount::Two` modes:
    1. Unselected entry → rapid `Ctrl+click` × 2 (within 400 ms): toggles ON then OFF, leaves entry deselected, emits **no** `Outcome::Activate` and arms no rename.
    2. Plain click → rapid `Ctrl+click` (within 400 ms): selects then deselects, emits **no** `Outcome::Activate`.
    3. `Shift+double-click` and `Ctrl+Shift+double-click`: extends range and emits `Outcome::Activate { id, how: ActivateBy::DoubleClick }`; third click does not re-activate.
    4. Already-selected entry → `Ctrl+double-click` (if Option A: asserts activation while selected; if Option B: asserts toggle-only with no activation).
    5. Dragged second `Ctrl`/`Shift` press: emits `Outcome::BeginDrag` and never `Outcome::Activate`.
  - Run:
    ```sh
    mise run test collection::pointer::
    ```
- **QA scenarios:**
  ```sh
  ./scripts/qa.sh filtered-control-selection-group/list
  ./scripts/qa.sh control-click-toggles
  ./scripts/qa.sh tap-drag-waits-for-release
  ```
- **Interactive check (`./scripts/qa-drive.sh`):**
  - Run the exact List, Icons, and Columns rapid `Ctrl+click` (ON → OFF) commands from the Reproduction section above and verify that after the second `Ctrl+click`, `dialog` stays `null`, `directory` stays at the fixture root, `panes[0].selected` is `["alpha.txt"]`, and `Shift+double-click` (`count:2`, `mods:["shift"]`) on `sub` still enters `sub`.
