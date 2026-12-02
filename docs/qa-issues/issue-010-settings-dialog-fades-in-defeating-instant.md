# ISSUE-010: Make `DialogShell::instant()` and reduced-motion dialogs open without child opacity fade

- **Status:** Open
- **Severity:** P2
- **Category:** Product bug
- **Area / Feature node(s):** `settings/preferences`, `app/dialogs`
- **Reproduced at:** `strata-next` @ `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`
- **Reproduction tools:** `./scripts/qa-drive.sh`, `./scripts/rune-tool.sh`
- **Origin QA sweep:** `11-settings`

## Summary

Opening Settings (`Ctrl+,` or clicking `header-settings`) fades `settings-dialog` and its contents from `0.0` to `1.0` over ~300 ms (`Transition::opacity()`'s default `SETTLE` spring, reaching 95% at ~233 ms) when `reduce_motion = false`, and over 180 ms (Rune's `REDUCED_FADE` ease-in-out tween) when `reduce_motion = true`—defeating `DialogShell::instant()`, while `strata-dialog-backdrop` and `settings-layer` snap immediately to `1.0` and closing unmounts immediately. The exact same `DialogShell` bug also affects every non-instant `DialogShell` and `StrataDialog` (Shortcuts Reference `F1`, Delete Confirmation `Shift+Delete`, Properties, etc.) under `reduce_motion = true`, causing the inner `*-dialog` panel to fade in over 180 ms while its backdrop and outer `*-layer` appear immediately at full opacity.

## Reproduction

### Preconditions & Setup

- Clean `strata-next` checkout at `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`.
- Pinned QA container (`./scripts/qa-drive.sh` and `./scripts/rune-tool.sh`).
- Default fixture tree (`archive`, `documents`, `pictures`, `readme.md`, `todo.txt`), viewport `1200x760`, scale `1.0`.
- Two preference configurations verified independently:
  1. `reduce_motion = false` (`animations = true`, `reduced_motion = false`) — reproduces the primary ~300 ms Settings entrance fade on 1st and 2nd open.
  2. `reduce_motion = true` (saved preference, no env overrides) — reproduces the 180 ms `REDUCED_FADE` entrance fade on Settings **and** on normal dialogs (`F1` Shortcuts Reference and `Shift+Delete` Delete Confirmation).

### Exact Commands

#### 1. Interactive `qa-drive.sh` reproduction (`reduce_motion = false`, 1st & 2nd open + close)

```sh
./scripts/qa-drive.sh start --pref reduce_motion=false
./scripts/qa-drive.sh send '{"env":{"animations":true,"reduced_motion":false}}'

# 1st open: inspect opacity curve of strata-dialog-backdrop, settings-layer, settings-dialog, settings-body
./scripts/qa-drive.sh send '{"key":"ctrl+comma"}'
./scripts/qa-drive.sh send '{"query":"elements"}'
for step in 16 16 18 16 34 50 50 50 50 50; do
  ./scripts/qa-drive.sh send "{\"step_ms\":$step}"
  ./scripts/qa-drive.sh send '{"query":"elements"}'
done

# Close via Escape (immediate unmount)
./scripts/qa-drive.sh send '{"key":"Escape"}'
./scripts/qa-drive.sh send '{"step_ms":16}'
./scripts/qa-drive.sh send '{"query":"elements"}'

# 2nd open: identical fade repeats
./scripts/qa-drive.sh send '{"key":"ctrl+comma"}'
./scripts/qa-drive.sh send '{"query":"elements"}'
for step in 16 16 34 84 100 100; do
  ./scripts/qa-drive.sh send "{\"step_ms\":$step}"
  ./scripts/qa-drive.sh send '{"query":"elements"}'
done

./scripts/qa-drive.sh stop
```

#### 2. Native Rune `--trace` reproduction (`reduce_motion = false` and `reduce_motion = true`, Settings + `F1` Shortcuts + `Shift+Delete`)

```sh
mkdir -p target/rune-tool
cat > target/rune-tool/repro10-script.json <<'EOF'
[
  {"t": 0.10, "type": "tap", "key": "header-settings"},
  {"t": 0.50, "type": "key", "name": "Escape"},
  {"t": 0.60, "type": "key", "name": "F1"},
  {"t": 1.00, "type": "key", "name": "Escape"},
  {"t": 1.10, "type": "key", "name": "Delete", "shift": true},
  {"t": 1.50, "type": "key", "name": "Escape"}
]
EOF

./scripts/rune-tool.sh --pref reduce_motion=false -- \
  --script target/rune-tool/repro10-script.json \
  --trace target/rune-tool/repro10-anim-on.jsonl \
  --fps 60 --duration 1.65 --size 1200x760

./scripts/rune-tool.sh --pref reduce_motion=true -- \
  --script target/rune-tool/repro10-script.json \
  --trace target/rune-tool/repro10-anim-off.jsonl \
  --fps 60 --duration 1.65 --size 1200x760
```

### Observed Output (Actual)

#### 1. `qa-drive.sh` (`reduce_motion = false`, `animations = true`, `reduced_motion = false`)

In `{"query":"elements"}`, `crates/strata-app/src/qa/elements.rs:117-118` omits `"opacity"` (`null` in extracted fields) whenever `(opacity - 1.0).abs() <= 0.001`.

**Settings — 1st open (`ctrl+comma`):**

| Elapsed (`step_ms` sum) | `animating` | `strata-dialog-backdrop` | `settings-layer` | `settings-dialog` | `settings-body` | `settings-nav-general` |
| --- | --- | --- | --- | --- | --- | --- |
| +0 ms | — | `1.0` (omitted) | `1.0` (omitted) | `0.0` | `0.0` | `0.0` |
| +16 ms (`t=0.169`) | `true` | `1.0` | `1.0` | `0.045` | `0.045` | `0.045` |
| +32 ms (`t=0.185`) | `true` | `1.0` | `1.0` | `0.146` | `0.146` | `0.146` |
| +50 ms (`t=0.203`) | `true` | `1.0` | `1.0` | `0.282` | `0.282` | `0.282` |
| +66 ms (`t=0.219`) | `true` | `1.0` | `1.0` | `0.402` | `0.402` | `0.402` |
| +100 ms (`t=0.253`) | `true` | `1.0` | `1.0` | `0.619` | `0.619` | `0.619` |
| +150 ms (`t=0.303`) | `true` | `1.0` | `1.0` | `0.821` | `0.821` | `0.821` |
| +200 ms (`t=0.353`) | `true` | `1.0` | `1.0` | `0.921` | `0.921` | `0.921` |
| +250 ms (`t=0.403`) | `true` | `1.0` | `1.0` | `0.967` | `0.967` | `0.967` |
| +300 ms (`t=0.453`) | `true` | `1.0` | `1.0` | `0.986` | `0.986` | `0.986` |
| +350 ms (`t=0.503`) | `true` | `1.0` | `1.0` | `0.995` | `0.995` | `0.995` |

**Close (`Escape` + 16 ms):**
- `{"step_ms":16}` returns `{"animating":false,"t":0.519}`; all Settings and backdrop elements are gone immediately (`[]`).

**Settings — 2nd open (`ctrl+comma`):**
- Identical fade curve repeats:
  - +0 ms: `strata-dialog-backdrop` = `1.0`, `settings-layer` = `1.0`, `settings-dialog` / `settings-body` = `0.0`
  - +16 ms (`t=0.535`): `0.045` (`animating: true`)
  - +32 ms (`t=0.551`): `0.146`
  - +66 ms (`t=0.585`): `0.402`
  - +150 ms (`t=0.669`): `0.821`
  - +250 ms (`t=0.769`): `0.967`
  - +350 ms (`t=0.869`): `0.995`

**Contrasting normal animated dialog (`F1` Shortcuts Reference, `reduce_motion = false`):**
- +0 ms: `strata-dialog-closing-shield` = `1.0`, `strata-dialog-backdrop` = `0.0`, `shortcuts-layer` = `0.0`, `shortcuts-dialog` = `0.0`
- +16 ms: `strata-dialog-backdrop` = `0.091`, `shortcuts-layer` = `0.091`, `shortcuts-dialog` = `0.091`
- +66 ms: `strata-dialog-backdrop` = `0.614`, `shortcuts-layer` = `0.614`, `shortcuts-dialog` = `0.614`
- +250 ms: `strata-dialog-backdrop` = `0.997`, `shortcuts-layer` = `0.997`, `shortcuts-dialog` = `0.997`
- Note the faster `0.20 s` `MOTION_SECONDS` spring (`0.091` at +16 ms vs `0.045` on Settings' accidental `0.30 s` `SETTLE` spring), and that `shortcuts-dialog` matches `shortcuts-layer` rather than compounding a second fade.

#### 2. Rune `--trace` at 60 fps (`repro10-anim-on.jsonl` vs `repro10-anim-off.jsonl`)

**`reduce_motion = false` (`repro10-anim-on.jsonl`, `tap header-settings` at `t=100 ms`, release at `166.7 ms`):**
- `t=183.3 ms`: `strata-dialog-backdrop: 1.0`, `settings-layer: 1.0`, `settings-dialog: 0.048`, `settings-body: 0.048`
- `t=200.0 ms`: `settings-dialog: 0.155` → `216.7 ms: 0.282` → `233.3 ms: 0.407` → `250.0 ms: 0.521` → `266.7 ms: 0.619` → `300.0 ms: 0.768` → `333.3 ms: 0.863` → `366.7 ms: 0.921` → `400.0 ms: 0.956` → `450.0 ms: 0.982` → `483.3 ms: 0.990`.
- `t=500.0 ms` (`Escape`): Settings unmounts in 0 ms.
- `t=600.0 ms` (`F1`) and `t=1100.0 ms` (`Shift+Delete`): `strata-dialog-backdrop`, `*-layer`, and `*-dialog` all enter together on the `0.20 s` spring (`0.097 → 0.282 → 0.466 → 0.619 → ... → 1.0`) and exit together on `Escape`.

**`reduce_motion = true` (`repro10-anim-off.jsonl`, 46 animating frames despite `reduce_motion = true`):**
- **Settings (`tap header-settings`):**
  - `t=183.3 ms`: `strata-dialog-backdrop: 1.0`, `settings-layer: 1.0`, **`settings-dialog: 0.017`, `settings-body: 0.017`**
  - `200.0 ms: 0.070` → `216.7 ms: 0.160` → `233.3 ms: 0.286` → `250.0 ms: 0.436` → `266.7 ms: 0.595` → `283.3 ms: 0.742` → `300.0 ms: 0.861` → `316.7 ms: 0.944` → `333.3 ms: 0.989` → `350.0 ms: 1.0` (exact 180 ms `REDUCED_FADE` ease-in-out curve!).
  - `t=500.0 ms` (`Escape`): unmounts in 0 ms.
- **Shortcuts Reference (`F1`):**
  - `t=600.0 ms`: `strata-dialog-backdrop: 1.0`, `shortcuts-layer: 1.0`, **`shortcuts-dialog: 0.017`**
  - `616.7 ms: 0.070` → `633.3 ms: 0.160` → `650.0 ms: 0.286` → `666.7 ms: 0.436` → `683.3 ms: 0.595` → `700.0 ms: 0.742` → `716.7 ms: 0.861` → `733.3 ms: 0.944` → `750.0 ms: 0.989` → `766.7 ms: 1.0`.
  - `t=1000.0 ms` (`Escape`): unmounts in 0 ms.
- **Delete Confirmation (`Shift+Delete`, `StrataDialog`):**
  - `t=1100.0 ms`: `strata-dialog-backdrop: 1.0`, `delete-confirm-1-layer: 1.0`, **`delete-confirm-1-dialog: 0.017`**
  - `1116.7 ms: 0.070` → `1133.3 ms: 0.160` → `1150.0 ms: 0.286` → `1166.7 ms: 0.436` → `1183.3 ms: 0.595` → `1200.0 ms: 0.742` → `1216.7 ms: 0.861` → `1233.3 ms: 0.944` → `1250.0 ms: 0.989` → `1266.7 ms: 1.0`.
  - `t=1500.0 ms` (`Escape`): unmounts in 0 ms.

*(Supplementary reference from sweep `11-settings`: `~/.cache/strata-qa/fa1f933b/evidence/11-settings/theme-transparency-strip.png`, top row tile 2, shows the semi-transparent Settings panel mid-fade over the file list.)*

### Expected Behavior

- Feature map `settings/preferences` (`Behavior → Opening and closing`):
  - *"Opening Settings shows it at once, with no fade. lgse/strata#2081"*
  - *"The backdrop and panel show at full opacity on the first and every later open. lgse/strata#2081 (unverified)"*
  - *"Closing Settings by any route hides it at once. lgse/strata#2081"*
- `crates/strata-components/src/dialog/shell.rs:409-413` (`DialogShell::instant`):
  - *"Opens and closes immediately with no panel or backdrop transition: Settings' layer."*
- `crates/strata-components/src/dialog/shell.rs:431, 622-625` (`motion`):
  - When `!animate || style == ShellMotion::Instant`, `motion()` returns `(Transition::none(), Transition::none())` with the explicit intent that opening and closing have **no** transition: `strata-dialog-backdrop`, `*-layer`, `*-dialog`, and all descendants inside `*-dialog` must mount at `opacity = 1.0` on frame 0 with `animating == false`, both for `DialogShell::instant()` (regardless of `reduce_motion`) and for any `DialogShell`/`StrataDialog` when animations are disabled (`!look.animations || self.reduced_motion`).

## Root Cause Analysis

### Primary Code Locations

- `crates/strata-components/src/dialog/shell.rs:430-471` (`DialogShell::build`) — attaches `.transition(panel_motion)` only to the outer `{key}-layer` wrapper and does not set `.instant_entrances()` when `!animated_shell`.
- `crates/strata-components/src/dialog/shell.rs:473-523` (`DialogShell::build_panel`) — builds the keyed `{key}-dialog` panel (`col().key(panel_key.clone())...`) with **no** `.transition(...)`, leaving it on Rune's implicit default `Transition::opacity()`.
- `crates/strata-components/src/dialog/shell.rs:622-637` (`motion`) — returns `(Transition::none(), Transition::none())` whenever `!animations || style == ShellMotion::Instant`, which causes `{key}-layer` to mount as `Presence::LANDED` (`Present`) instead of `Presence::Entering`.
- `crates/strata-app/src/settings_dialog/mod.rs:779-786, 804-825` (`build`) — calls `DialogShell::new("settings", ...).instant()`, and builds `settings-body` with `.instant_changes()` (which suppresses entrances of `settings-body`'s *children*, but **not** `settings-body` itself unless its parent also suppresses entrances).
- Upstream Rune (`rev 657ec3e90ec15812630dc2107ba9dc0866eae9e1`, for causal verification):
  - `crates/rune/src/runtime/commit/apply.rs:275, 289, 314` — assigns default `Transition::opacity()` (`SETTLE`, 0.30 s enter / 0.24 s exit) to every node with `transition == None`; mounts via `Mount::Initial` only if `enters_at_once || nodes[i].instant_entrances || ...`.
  - `crates/rune-motion/src/scene/presence.rs:45-82` (`Scene::insert_delayed`) — suppresses a child's default `Transition::opacity()` via `rides_parent` **only** when an ancestor is `Presence::Entering` with `presence_now < 0.5`; an ancestor mounted with `Transition::none()` has `ins.shows_nothing() == true`, so it mounts directly as `Presence::LANDED` (`Present`), making `rides_parent == false` for its descendants.
  - `crates/rune-motion/src/props.rs:42-83` — under `reduced_motion == true`, `Transition::opacity()` does not become instant; it is remapped to `REDUCED_FADE` (`Curve::Tween { duration: 0.18, easing: Easing::EASE_IN_OUT }`).
  - `crates/rune/src/runtime/commit/apply/exits.rs:313-343` (`retire_removed_nodes`) — explains why closing is unaffected: when `{key}-layer` is removed, its `Transition::none()` unmounts the entire `{key}-layer` subtree immediately.

### Causal Chain

1. User triggers a prompted input (`Ctrl+,`, tapping `header-settings`, or under `reduce_motion = true`, pressing `F1` or `Shift+Delete`). Because an input caused the commit, `tx.unprompted` is `false` and `cut` is `false` (`apply.rs:109`).
2. `DialogShell::build` (`shell.rs:431-432, 449`) computes:
   ```rust
   let animate = look.animations && !self.reduced_motion;
   let animated_shell = animate && self.motion != ShellMotion::Instant;
   let (panel_motion, backdrop_motion) = motion(animate, self.motion);
   ```
   When `self.motion == ShellMotion::Instant` **or** `!animate` (`reduce_motion = true` / `reduced_motion(true)`), `motion()` returns `(Transition::none(), Transition::none())`.
3. `DialogShell::build` pushes `backdrop` with `.transition(Transition::none())` (`shell.rs:533`) and pushes `{key}-layer` with `.transition(Transition::none())` (`shell.rs:468`), containing `panel` (`{key}-dialog`) built by `build_panel()` (`shell.rs:473-523`), which sets **no** `.transition(...)` and **no** `.instant_entrances()`.
4. During Rune's commit (`apply.rs:286-319`):
   - `strata-dialog-backdrop` mounts with `Transition::none()`. In `presence.rs:76-82`, `ins.shows_nothing()` is `true`, so `animate = false` and it mounts directly at `Presence::LANDED` (`opacity = 1.0`).
   - `{key}-layer` mounts with `Transition::none()`. Again `ins.shows_nothing() == true`, so `{key}-layer` mounts directly at **`Presence::LANDED` (`Present`)** (`opacity = 1.0`)—it never enters `Presence::Entering`.
   - Child `{key}-dialog` mounts next. Because `build_panel()` left `transition: None`, `apply.rs:289` assigns `Transition::opacity()` (`SETTLE`, 0.30 s enter spring). Because `{key}-layer` did not set `.instant_entrances()` or `.instant_changes()`, `mount` is `Mount::Animated` (`apply.rs:314`).
   - In `presence.rs:64-75`, `Scene::insert_delayed` walks ancestors to compute `rides_parent`:
     ```rust
     match self.nodes[a as usize].presence {
         Presence::Present { .. } if plain => a = self.nodes[a as usize].parent,
         Presence::Present { .. } => break false,
         Presence::Entering { .. } => break self.presence_now(a as usize) < 0.5,
         Presence::Exiting { .. } => break true,
     }
     ```
     Because `{key}-layer` is `Presence::Present` (not `Presence::Entering`), the walk reaches the root and returns **`rides_parent = false`**.
   - Therefore `presence.rs:78` evaluates `animate = true`, and `{key}-dialog` starts its own `Presence::Entering` fade from `opacity = 0.0` to `1.0`:
     - When `cx.is_reduced_motion() == false` (Settings with `reduce_motion = false`): plays `Transition::opacity()`'s default `SETTLE` spring (0.30 s duration; `0.045` at +16 ms, `0.402` at +66 ms, `0.967` at +250 ms).
     - When `cx.is_reduced_motion() == true` (Settings **or any normal dialog** with `reduce_motion = true`): Rune remaps `Transition::opacity()` to `REDUCED_FADE` (`props.rs:42-83`, 0.18 s `EASE_IN_OUT` tween; `0.017` at +16.7 ms, `0.500` at +90 ms, `1.0` at +180 ms).
   - Every keyed descendant of `{key}-dialog` (`settings-body`, `settings-nav-general`, `d-primary`, etc.) now sees `{key}-dialog` in `Presence::Entering` (`presence_now == 0.0 < 0.5`), so they set `rides_parent = true` and inherit `{key}-dialog`'s unintended opacity fade.
5. **Crucial subtlety for any fix:** Putting `.transition(Transition::none())` on `{key}-dialog` *alone* is **not sufficient**! If both `{key}-layer` and `{key}-dialog` are `Presence::Present`, the next keyed level down—such as `settings-body` (`settings_dialog/mod.rs:780`, whose own `.instant_changes()` only suppresses its *children*'s entrances per `apply.rs:275`, not its own entrance!) and every keyed child of `StrataDialog` (`{key}-close`, `{key}-body`, `{key}-primary`, `{key}-secondary`, etc.)—would then see `rides_parent == false` and fade in on default `Transition::opacity()` while the empty panel card snaps to `1.0`.
6. On close (`Escape` or backdrop click), `{key}-layer` leaves the tree; its `Transition::none()` unmounts `{key}-layer` and its entire subtree (`{key}-dialog` and descendants) in the same frame (`exits.rs:313-343`), which is why closing already works immediately.

### Contrasting Working Code Paths & Related Callers

- **Animated `DialogShell` (`animated_shell == true`, e.g., `F1` Shortcuts / `Shift+Delete` with `reduce_motion = false`):** `{key}-layer` mounts with `Transition::scale(0.96)` (0.20 s spring), so `{key}-layer` enters `Presence::Entering`. `{key}-dialog` and all descendants see `rides_parent == true` and mount at `opacity = 1.0`, riding `{key}-layer`'s single 0.20 s transition cleanly.
- **`folder_peek` (`crates/strata-components/src/folder_peek/card.rs:65-72`):** When `!animate`, `apply_transition` explicitly pairs `.transition(Transition::none())` with `.frame_motion(Anim::INSTANT).instant_changes()`, which prevents both the card and its keyed descendants from playing default entrance fades.
- **All `DialogShell` callers in the workspace (all benefit from fixing `DialogShell::build`):**
  1. `crates/strata-app/src/settings_dialog/mod.rs:804-823` — **only production caller of `.instant()`** (affected in both `reduce_motion = false` and `reduce_motion = true`).
  2. `crates/strata-components/src/dialog/action.rs:395` (`StrataDialog`) — wraps `DialogShell` for ~25 dialogs across `strata-app` (`trash/dialog.rs`, `trash/empty.rs`, `trash/restore.rs`, `properties/view.rs`, `drive_dialogs/*`, `conflict_dialog.rs`, `drop_dialog.rs`, `compress/view.rs`, `archive/view.rs`, `open_with/view.rs`, `run.rs`, `error_dialog.rs`, `leftovers/dialog.rs`, `missing_tools.rs`, `custom_actions/dialog.rs`, `customize.rs`, `customize/custom.rs`, `connect_server/view.rs`, `mount_prompts/view.rs`, `chooser/view.rs`, `settings_dialog/{notice,actions,theme_editor,keyboard/reset_all,updates/dialog}`). All are affected under `reduce_motion = true`.
  3. `crates/strata-components/src/footer/reference/mod.rs:187-198` (`ShortcutsReference`, `F1`) — affected under `reduce_motion = true`.
  4. `crates/strata-components/src/search_palette/view.rs:161-188` (`SearchPalette`) — affected under `reduce_motion = true`.
  5. `crates/strata-gallery/src/scenes/c15.rs:420-424` and `crates/strata-gallery/src/scenes/c20d.rs:404-408` — gallery dialogs using `.reduced_motion(...)`.
- **Related secondary observation on `StrataDialog` callers and `reduced_motion`:** Only 5 `strata-app` dialog sites (`settings_dialog/mod.rs:810`, `settings_dialog/notice.rs:63`, `settings_dialog/keyboard/reset_all.rs:53`, `settings_dialog/theme_editor/view.rs:377`, `settings_dialog/updates/dialog/view.rs:71`) plus `shortcuts.rs:245` pass `.reduced_motion(frame.cx.is_reduced_motion())`; most other `StrataDialog` callers (such as `trash/dialog.rs:229`) omit `.reduced_motion(...)` and rely solely on `app.look.animations` being synced to `false` via `sync_reduced_motion_from_cx` (`shell/chrome.rs:586` → `theme.rs:439-450`). In normal production `look.animations` is `false` whenever `saved.reduce_motion || system_reduced_motion` (so the fix in `DialogShell` fixes all of them), whereas if an animations override is active while `system_reduced_motion == true` (e.g., QA `{"env":{"animations":true,"reduced_motion":true}}`), callers omitting `.reduced_motion(frame.cx.is_reduced_motion())` still run `panel_motion` on `REDUCED_FADE` on both open and close.

### Why Existing Tests Missed It

1. **`crates/strata-components/src/dialog/tests.rs:542-552` (`closing_shield_swallows_events_skips_instant_reopens_supersedes_and_isolates_types`):**
   - Explicitly exercises `(anim, instant) in [(false, false), (true, true)]`, **but** opens the dialog via `rt.update(|s, _| s.open = true)` (an unprompted programmatic commit, where Rune sets `tx.unprompted = true` and snaps entrances via `Mount::Initial`!) rather than a prompted user input (key/click).
   - Even if opened via input, it only asserts `!has_sh(&rt, true)` and immediate close hit-testing—never `find(&rt, "d-dialog").opacity == 1.0`, child opacity, or `!rt.animating`.
2. **`crates/strata-app/src/settings_dialog/tests.rs:196-354` and `tests/focus_return.rs`:**
   - Every `press(...)` and `click(...)` helper calls `idle(host)` (`crates/strata-app/src/test_support/view.rs:201`), which advances the virtual clock until all animations finish before any assertion runs. No test inspects `settings-dialog` or `settings-body` opacity immediately (+0 ms / +16 ms) after `Ctrl+,` or clicking `header-settings`.
3. **`crates/strata-app/src/trash/dialog/tests.rs:168-179`:**
   - Sets `host.runtime().set_system_reduced_motion(true)` and opens `delete-confirm-4`, but only asserts `!has_shield(&host)` and immediate backdrop dismissal—never `find_el(&host, "delete-confirm-4-dialog").opacity`.
4. **QA scenarios (`./scripts/qa.sh`, e.g., `settings-closes-on-an-outside-click.jsonl`):**
   - Default QA runs execute with `auto_settle = true` (`crates/strata-app/src/qa/staged.rs:340`), which fast-forwards all in-flight animations after every command before returning, completely hiding any entrance fade unless `{"env":{"animations":true}}` + `{"step_ms":...}` or `./scripts/rune-tool.sh --trace` is used.

## Suggested Fix Direction

- **Recommended change in `crates/strata-components/src/dialog/shell.rs:454-471` (`DialogShell::build`) and `build_panel` (`shell.rs:473-523`):**
  - When `!animated_shell` (i.e., `!animate || self.motion == ShellMotion::Instant`), mark the `{key}-layer` wrapper with `.instant_entrances()` in addition to `.transition(panel_motion)` (which is `Transition::none()`), and optionally also attach `.transition(Transition::none())` on `{key}-dialog` (or unconditionally on `{key}-dialog` since `{key}-layer` owns the shell's enter/exit transition):
    ```rust
    let mut layer_col = col()
        .key(layer_key)
        .role("none")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        // A narrow window: the panel fills its width less this margin.
        .padding(padding)
        .center()
        .transition(panel_motion);
    if !animated_shell {
        layer_col = layer_col.instant_entrances();
    }
    layer.push(layer_col.child(panel));
    ```
  - Why `.instant_entrances()` on `{key}-layer` (and **not** just `.transition(Transition::none())` on `{key}-dialog`):
    - In Rune (`flatten.rs:759`, `apply.rs:314`), `instant_entrances` propagates to the entire subtree (`{key}-dialog`, `settings-body`, `settings-nav-*`, `StrataDialog` buttons/body/close, etc.) so every node mounts via `Mount::Initial` at `opacity = 1.0` on frame 0 with `animating == false`.
    - Unlike `.instant_changes()`, `.instant_entrances()` preserves color/hover/focus springs, layout springs, and existing-element `opacity_motion` inside the dialog (so Settings' `stacked_shield` fade-out on `opacity: 1.0 -> 0.0` via `opacity_motion` and interactive control feedback keep working when `reduce_motion = false`).
    - Popovers and stacked dialogs (`menu_layer` and `stacked_layer` in `settings_dialog/mod.rs:824-825`) are pushed as **siblings** of `settings-layer` on `frame.layer`, not children of `settings-layer`, so they do not inherit `instant_entrances` and keep their own transitions when `reduce_motion = false`.
- **Invariants & edge cases to preserve:**
  - **Animated dialogs (`animated_shell == true`):** Do **not** set `.instant_entrances()` when `animated_shell == true`, so normal `StrataDialog`, `ShortcutsReference`, and `SearchPalette` keep their `0.20 s` scale+opacity enter/exit transition and `ClosingShield` behavior unchanged.
  - **Repeated open/close cycles:** Verify 1st open, close, and 2nd open all mount at `opacity = 1.0` immediately with no residual exiting nodes and focus return intact (`settings-nav-general` on open, file list or filter field on close).
  - **Stacked dialogs over Settings (`reduce_motion = false`):** Confirm `settings-keymap-reset-all`, `settings-save-notice`, theme-delete confirmation, and `stacked_shield` still animate cleanly and shield underlying Settings controls during close.
  - **Transparency & frosted glass on vs off:** `settings-dialog` keeps `overlay_color` fill alpha and `backdrop_blur` unchanged when mounting via `Mount::Initial`.
  - **Optional follow-up hygiene:** Audit `StrataDialog` callers in `strata-app` for consistent `.reduced_motion(frame.cx.is_reduced_motion())` wiring (or keep relying on `look.animations` intentionally and document it).
- **Pitfalls to watch out for:**
  - Do **not** fix this by only adding `.transition(Transition::none())` to `build_panel()`—as shown in the Causal Chain, that merely shifts the bug one level down so `settings-body` and keyed `StrataDialog` children still fade in over ~300 ms / 180 ms while the empty panel border snaps to `1.0`.
  - Do **not** test only with `rt.update(|s, _| s.open = true)` in Rust unit tests—`rt.update` is an unprompted commit in Rune and masks entrance-transition bugs. Trigger open via a prompted click or key press (e.g., pressing an "Open" button or `Ctrl+,`).

## Recommended Verification & Regression Tests

- **Unit / integration Rust tests:**
  1. **`crates/strata-components/src/dialog/tests.rs`** (extend `closing_shield_swallows_events_skips_instant_reopens_supersedes_and_isolates_types` or add a focused behavioral test):
     - Trigger dialog open via a **prompted input** (button click or key handler, not `rt.update`) across a table of cases:
       - `DialogShell::instant()` with `look.animations = true, system_reduced_motion = false` (1st open, close, 2nd open)
       - `DialogShell::instant()` with `look.animations = false, system_reduced_motion = true`
       - Default `DialogShell` (`ShellMotion::Scale`) with `look.animations = false` and/or `.reduced_motion(true)`
     - Assert on the very next frame (+0 ms and +16 ms, **without** calling `settle_all()` or `idle()`): `strata-dialog-backdrop`, `{key}-layer`, `{key}-dialog`, and a keyed child inside `{key}-dialog` (e.g., `d-confirm`) all have `(el.opacity - 1.0).abs() < 1e-3`, `!el.exiting`, and `!rt.animating`.
     - Contrast with animated `DialogShell` (`animations = true, reduced_motion = false, instant = false`): assert `rt.animating == true` and `{key}-layer` starts below `1.0` after +16 ms.
     - Run: `mise run test dialog::tests`
  2. **`crates/strata-app/src/settings_dialog/tests.rs`:**
     - Add an assertion (with `reduce_motion = false` and `system_reduced_motion = false`) pressing `Ctrl+,`, stepping a single frame (`step_virtual(1.0 / 60.0)` without `idle`), and verifying `strata-dialog-backdrop`, `settings-layer`, `settings-dialog`, and `settings-body` all have `opacity >= 0.999` on both 1st and 2nd open, and that closing via `Escape` removes them on the next frame while stacked `settings-keymap-reset-all` still mounts `STACKED_CLOSING_SHIELD_KEY`.
     - Run: `mise run test settings_dialog::tests`
- **QA scenarios:**
  - `./scripts/qa.sh settings-closes-on-an-outside-click`
  - `./scripts/qa.sh dismissed-overlays-return-focus`
  - `./scripts/qa.sh modal-dialog-blocks-window-shortcuts`
- **Visual / interactive check:**
  - Re-run the exact `./scripts/qa-drive.sh` sequence from **Reproduction** above and verify `{"query":"elements"}` at +0 ms and +16 ms after `ctrl+comma` (1st and 2nd open) reports `"opacity"` omitted (`1.0`) for `strata-dialog-backdrop`, `settings-layer`, `settings-dialog`, `settings-body`, and `settings-nav-general`, with `{"step_ms":16}` reporting `"animating": false`.
  - Re-run `./scripts/rune-tool.sh --pref reduce_motion=true -- --script target/rune-tool/repro10-script.json --trace ... --fps 60 --duration 1.65` and confirm `settings-dialog`, `shortcuts-dialog`, and `delete-confirm-1-dialog` all open at `opacity = 1.0` on their first rendered frame with zero dialog-fade animating frames.
