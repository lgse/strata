# ISSUE-008: Reopening sidebar Hidden → Full renders an ~84%–98% transparent hole for ~200 ms even with Transparency disabled

- **Status:** Open
- **Severity:** P2
- **Category:** Product bug
- **Area / Feature node(s):** `browser/sidebar/rail`
- **Reproduced at:** `strata-next` @ `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`
- **Reproduction tools:** `./scripts/rune-tool.sh` (`--script`, `--strip`, `--tree`, `--tree-at`, `--trace`, `--snap`)
- **Origin QA sweep:** `02-browser-1` (independently corroborated by `05-devices` OOS)

## Summary

When the sidebar transitions from `Step::Hidden` to `Step::Full` (via `Ctrl+B`, the header toggle button, or toggling `sidebar_expanded = true`), `#sidebar` immediately allocates its full `201 pt` width while its background `fill` animates from `#00000000` (transparent) to `look.kit.c.bg_deep` over ~200 ms. Because every ancestor container behind `#sidebar` leaves its `fill` unset (`#00000000`), this punches a near-clear hole (1.6%–16% alpha in the first ~50 ms; 98%–84% transparent) straight through the window swapchain—flashing bright white/desktop wallpaper behind unreadable fading place rows even when **Transparency** is disabled (`transparency_enabled = false`), and dipping far below the configured `raised_alpha` when Transparency is enabled (`transparency_enabled = true`).

## Reproduction

### Preconditions & Setup

- Default bundled dark or light theme (`--theme dark` / `--theme light`), default opaque settings (`transparency_enabled = false`, `reduce_motion = false`).
- Sidebar starting hidden (`--pref sidebar_expanded=false`), or reached live by cycling `Full → Rail → Hidden → Full` with `Ctrl+B`.
- Also reproduces with `--pref transparency_enabled=true` (default `raised_percent = 10`, target `bg_deep` alpha `0.90`).

### Exact Commands

```sh
# Verified live in strata-next @ fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0
mkdir -p target/rune-tool/repro-08
printf '[{"t": 0.10, "type": "key", "name": "b", "ctrl": true}]\n' \
  > target/rune-tool/repro-08/reopen.json

# 1. 60 fps filmstrip + per-frame element trees (dark opaque, Hidden -> Full)
./scripts/rune-tool.sh \
  --pref sidebar_expanded=false \
  --pref transparency_enabled=false \
  -- \
  --theme dark --size 1200x760 --scale 1 --fps 60 \
  --script target/rune-tool/repro-08/reopen.json \
  --duration 0.45 \
  --strip target/rune-tool/repro-08/strip-60fps.png --crop 0,0,360,320 --every 2 --cols 6 \
  --tree target/rune-tool/repro-08/tree-60fps.json \
  --tree-at 0.050,0.100,0.117,0.133,0.150,0.167,0.200,0.250,0.350

# 2. Mid-transition full-window snaps at +17 ms (60 fps) and +67 ms (30 fps)
./scripts/rune-tool.sh \
  --pref sidebar_expanded=false \
  --pref transparency_enabled=false \
  -- \
  --theme dark --size 1200x760 --scale 1 --fps 60 \
  --script target/rune-tool/repro-08/reopen.json \
  --at 0.117 \
  --snap target/rune-tool/repro-08/dark-t0117.png

./scripts/rune-tool.sh \
  --pref sidebar_expanded=false \
  --pref transparency_enabled=false \
  -- \
  --theme dark --size 1200x760 --scale 1 --fps 30 \
  --script target/rune-tool/repro-08/reopen.json \
  --at 0.167 \
  --snap target/rune-tool/repro-08/dark-t0167.png

# 3. Same transition with Transparency enabled (raised_percent=10 -> target alpha 0.90)
./scripts/rune-tool.sh \
  --pref sidebar_expanded=false \
  --pref transparency_enabled=true \
  -- \
  --theme dark --size 1200x760 --scale 1 --fps 60 \
  --script target/rune-tool/repro-08/reopen.json \
  --at 0.117 \
  --snap target/rune-tool/repro-08/transp-t0117.png

# 4. Full -> Rail -> Hidden -> Full cycle (contrasts working Full -> Rail vs broken Hidden -> Full)
printf '[{"t":0.10,"type":"key","name":"b","ctrl":true},{"t":0.60,"type":"key","name":"b","ctrl":true},{"t":1.10,"type":"key","name":"b","ctrl":true}]\n' \
  > target/rune-tool/repro-08/cycle.json
./scripts/rune-tool.sh \
  --pref transparency_enabled=false \
  -- \
  --theme dark --size 1200x760 --scale 1 --fps 30 \
  --script target/rune-tool/repro-08/cycle.json \
  --at 1.70 \
  --tree target/rune-tool/repro-08/cycle-tree.json \
  --tree-at 0.05,0.167,0.50,0.667,1.00,1.167,1.60
```

### Observed Output (Actual)

#### Element tree progression (`Hidden → Full`, 60 fps, dark opaque, `Ctrl+B` at `t = 0.100 s`)

Every ancestor of `#sidebar` (`kit-root`, `window-resize-frame`, `window-frame`, `tab-1`, `body`, `body-beside`) reports `fill: "#00000000"` throughout. Immediately upon `Ctrl+B` (`t = 0.1000 s`), `#sidebar` jumps to its full `201 × 692 pt` rect while `fill`, `borderColor`, and newly mounted `sidebar-scroll` `opacity` animate from zero:

| Timestamp | `#sidebar` `rect` | `#sidebar` `fill` (alpha) | `#sidebar` `borderColor` | `#sidebar-scroll` `opacity` |
| --- | --- | --- | --- | --- |
| `0.0500 s` (Hidden) | `[0, 36, 0, 692]` | `#00000000` (`0/255`, 0.0%) | `None` | *(unmounted)* |
| `0.1000 s` (`+0 ms`) | `[0, 36, 201, 692]` | `#061a2904` (`4/255`, 1.6%; **98.4% clear**) | `#123d5203` | `0.017` |
| `0.1167 s` (`+17 ms`) | `[0, 36, 201, 692]` | `#061a2912` (`18/255`, 7.1%; **92.9% clear**) | `#123d520b` | `0.070` |
| `0.1333 s` (`+33 ms`) | `[0, 36, 201, 692]` | `#061a2929` (`41/255`, 16.1%; **83.9% clear**) | `#123d5219` | `0.160` |
| `0.1500 s` (`+50 ms`) | `[0, 36, 201, 692]` | `#061a2949` (`73/255`, 28.6%) | `#123d522c` | `0.286` |
| `0.1667 s` (`+67 ms`) | `[0, 36, 201, 692]` | `#061a296f` (`111/255`, 43.5%) | `#123d5243` | `0.436` |
| `0.2000 s` (`+100 ms`) | `[0, 36, 201, 692]` | `#061a29bd` (`189/255`, 74.1%) | `#123d5271` | `0.742` |
| `0.2500 s` (`+150 ms`) | `[0, 36, 201, 692]` | `#061a29fc` (`252/255`, 98.8%) | `#123d5297` | `0.989` |
| `0.3500 s` (`+250 ms`) | `[0, 36, 201, 692]` | `#061a29ff` (`255/255`, 100.0%) | `#123d5299` | `1.000` |

Motion trace (`--trace` at `t = 100.0 ms`, 30 fps) confirms the exact active tracks on `#sidebar` (node `41`) and `#sidebar-scroll` (node `119`):
```json
"tk": [[41, "border-color", 1], [41, "fill-color", 1], [41, "frame", 0], [119, "presence", 1]]
```

#### Rendered PNG pixel readings & visual inspection

- **Dark opaque, `t = 0.117 s` (60 fps, `dark-t0117.png`):**
  - Sidebar interior `(100, 350)` & `(100, 500)`: `RGBA(0, 28, 42, 18)` (`alpha = 18/255 = 7.1%`, **92.9% transparent**).
  - Sidebar right divider `(200, 500)`: `RGBA(9, 36, 55, 28)` (`alpha = 28/255 = 11.0%`).
  - Adjacent Columns pane `(600, 350)`: `RGBA(3, 17, 30, 255)` (`100%` opaque).
  - Visually (`dark-t0117.png` and `strip-60fps.png` frames 4–8): a stark near-white rectangle covers the full `201 × 692 px` left strip; `Home`, `Trash`, `Network`, and `Desktop` rows are nearly invisible against the bright backdrop before darkening over ~200 ms.
- **Dark opaque, `t = 0.167 s` (30 fps, `dark-t0167.png`) vs settled `t = 0.600 s`:**
  - Mid-transition `(100, 500)`: `RGBA(7, 25, 40, 152)` (`59.6%` alpha, `fill = #061a2998`); `(200, 500)`: `RGBA(12, 43, 61, 189)` (`74.1%` alpha). Visually renders as a washed-out slate-gray slab beside the dark navy files pane.
  - Settled `(100, 500)`: `RGBA(6, 26, 41, 255)` (`100.0%` alpha, `fill = #061a29ff`); `(200, 500)`: `RGBA(13, 47, 66, 255)`.
- **Light opaque, `t = 0.167 s` (30 fps, `light-t0167.png`):**
  - Identical alpha drop: `#sidebar` interpolates `#00000000 → #e0e0e098 → #e0e0e0ff`; pixel `(100, 500)` reads `RGBA(223, 223, 223, 152)` (`59.6%` alpha) while files pane `(600, 350)` stays `RGBA(245, 245, 245, 255)`.
- **Dark with `transparency_enabled = true` (default `raised_percent = 10`, target `bg_deep = #061a29e6`, `230/255 = 90.2%` alpha):**
  - At `t = 0.117 s` (60 fps): pixel `(100, 500)` drops to `RGBA(0, 32, 48, 16)` (`6.3%` alpha, **93.7% transparent**) instead of holding `90.2%`, while the files pane holds `RGBA(4, 16, 31, 217)` (`85.1%`).
  - At `t = 0.167 s` (30 fps): `#sidebar` `fill = #061a2989`, pixel `(100, 500)` = `RGBA(6, 26, 41, 137)` (`53.7%` alpha), settling to `#061a29e6` (`90.2%`) by `t = 0.600 s`.
- **Full → Rail → Hidden → Full cycle (`cycle-tree.*.json`):**
  - `Full → Rail` (`t = 0.067 s → 0.167 s`): `#sidebar` stays `#061a29ff` (`100%` alpha) and `border = #123d5299` on every frame; no flash.
  - `Rail → Hidden` (`t = 0.667 s`): `#sidebar` snaps to `w = 0.0` and animates `fill` `#061a29ff → #061a2967 → #00000000` while exiting `sidebar-scroll` fades (`opacity = 0.405`, `exiting = true`).
  - `Hidden → Full` (`t = 1.167 s`): reproduces identically (`rect = [0, 36, 201, 692]`, `fill = #061a2998`, `sidebar-scroll opacity = 0.595`).

*(Supplementary origin-sweep evidence under `~/.cache/strata-qa/fa1f933b/evidence/02-browser-1/sidebar-from-hidden-dark.png`, `sidebar-flash-frame.png`, `qa-sidebar-flash.png`, and `05-devices/rune-sidebar-strip.png` frame 8 confirms the same defect in both `rune-tool.sh` and `qa-drive.sh`.)*

### Expected Behavior

- With Transparency disabled (`transparency_enabled = false`), `look.kit.c.bg_deep` stays at full base opacity (`alpha = 1.0`, `crates/strata-kit/src/transparency.rs:24, 108-118`, `docs/themes.md:24`). Reopening the sidebar `Hidden → Full` must immediately paint the sidebar surface with opaque `bg_deep` (`alpha = 255/255`) with no transparent hole or white flash.
- With Transparency enabled (`transparency_enabled = true`), `#sidebar` must maintain its configured `look.kit.c.bg_deep` (`raised_alpha`, e.g. `0.90` at default `raised_percent = 10`) throughout the transition rather than interpolating up from `0.0` alpha.

## Root Cause Analysis

### Primary Code Locations

- `crates/strata-components/src/sidebar/build.rs:135-147` (`PlacesSidebar::build`) — attaches `.motion(look.kit.motion.disclosure)` to `root` (`#sidebar`), then returns early on `shown == Step::Hidden` via `root.w(0.0).a11y_hidden()` **without** `.fill(look.kit.c.bg_deep)` (or border color).
- `crates/strata-components/src/sidebar/build.rs:193-197` (`PlacesSidebar::build`) — sets `.fill(look.kit.c.bg_deep)` and `.border_sides([0.0, 1.0, 0.0, 0.0], look.kit.c.border_base)` only for `Step::Full` and `Step::Rail`.
- `crates/strata-app/src/shell/chrome.rs:534-567` (`body`) & `592-612` (`view`) — leaves `kit-root`, `window-resize-frame`, `window-frame`, `tab-<id>`, `body`, and `body-beside` unfilled (`#00000000`), and `crates/strata-components/src/header/frame.rs:15-19, 53-61` sets no background fill on `window-frame` / `window-resize-frame`.
- `crates/strata-kit/src/transparency.rs:264-285` (`transparency::apply`) — scales `bg_deep` by `resolved.raised_alpha` when enabled and leaves it opaque (`1.0`) when disabled; because `Step::Hidden` drops `.fill(bg_deep)` entirely, both modes interpolate from `Color::TRANSPARENT`.
- Upstream Rune (`657ec3e90ec15812630dc2107ba9dc0866eae9e1`): `crates/rune/src/runtime/commit/apply.rs:260, 574-596` and `crates/rune/src/runtime/paint/tracks.rs:199-227` (`commit_paint`) animate `P_FILL` and `P_BORDER` on `nodes[i].motion` (`look.kit.motion.disclosure` = `Spring::new(0.3, 0.0)` in `rune-kit/src/tokens/kit.rs:327` / `rune-motion/src/tokens.rs:18, 41`) whenever a keyed element's `prev_fill != vis.fill`.

### Causal Chain

1. In `PlacesSidebar::build` (`crates/strata-components/src/sidebar/build.rs:140-147`):
   ```rust
   let root = col()
       .key(self.key.clone())
       .h_full()
       .min_h(0.0)
       .motion(look.kit.motion.disclosure);
   if shown == Step::Hidden {
       return root.w(0.0).a11y_hidden();
   }
   ```
   When hidden, `#sidebar` stays mounted under key `"sidebar"` (`KEY` from `crates/strata-app/src/sidebar.rs:659`) with `w(0.0)`, `vis.fill = Color::TRANSPARENT` (`#00000000`), no border (`Color::TRANSPARENT`), and no children.
2. When the user triggers `Hidden → Full` (`crates/strata-app/src/sidebar/width.rs:25-41`, `stepped` → `app.sidebar.state.width.advance()`), `PlacesSidebar::build` falls through past line 147 to lines 193-197:
   ```rust
   let mut root = root
       .w(width)
       .fill(look.kit.c.bg_deep)
       .border_sides([0.0, 1.0, 0.0, 0.0], look.kit.c.border_base)
       .child(scroll);
   ```
3. During Rune's commit pass (`apply.rs:246, 260, 574-596`), Rune matches the persistent `"sidebar"` key against the previous `Step::Hidden` node (`old = Some(...)`):
   - `prev_fill` is `Some(Color::TRANSPARENT)` while `vis.fill` is `look.kit.c.bg_deep`.
   - `paint_tracks::commit_paint(&mut self.scene, id, P_FILL, prev_fill, vis.fill, spring_c, instant)` (`tracks.rs:199-227`) starts a color animation from `#00000000` to `bg_deep` using `spring_c = look.kit.motion.disclosure` (`Spring::new(0.3, 0.0)`).
   - `P_BORDER` similarly animates from `#00000000` to `look.kit.c.border_base` (`#123d5299`), and the newly mounted `sidebar-scroll` child (`build.rs:323-344`) enters on Rune's default `Transition::opacity()` (`0.0 → 1.0`).
   - Meanwhile, `#sidebar`'s layout frame immediately occupies `[0.0, 36.0, 201.0, 692.0]` (`[41, "frame", 0]` in `--trace`) and pushes `body-files` to `x = 201.0`.
4. Every ancestor container behind `#sidebar` (`kit-root`, `window-resize-frame`, `window-frame`, `tab-1`, `body`, `body-beside` in `chrome.rs:534-612` and `header/frame.rs:15-16, 53-61`) has `fill = #00000000` so that variable transparency does not double-composite layers. Consequently, the animating `P_FILL` composites directly over an empty transparent swapchain, leaving the `201 × 692 pt` sidebar strip 98.4% → 83.9% → 56.5% → 25.9% transparent for ~200 ms.

### Contrasting Working Code Paths & Related Callers

- **Working `Step::Full ↔ Step::Rail` (`crates/strata-components/src/sidebar/build.rs:148-197`):** Both `Full` and `Rail` share the post-early-return path, so both keep `.fill(look.kit.c.bg_deep)` and `.border_sides([0.0, 1.0, 0.0, 0.0], look.kit.c.border_base)` and keep `sidebar-scroll` mounted. In `commit_paint`, `prev_fill == Some(vis.fill)` returns immediately (`tracks.rs:208-211`), so alpha remains `255/255` (opaque) or `raised_alpha` (transparent) on every frame.
- **Working `rune-kit` `SplitView` (`rune-kit/src/shell/split.rs:496, 695-703`):** Keeps a constant `.fill(k.c.bg_deep)` on the pane surface regardless of open/closed state (and fills its outer `shell`), never transitioning `fill` from `Color::TRANSPARENT`.
- **All `PlacesSidebar` callers affected by this single site:**
  - `crates/strata-app/src/sidebar.rs:654-674` (`sidebar::element`) — shared by both browser windows and the portal file chooser (`confined_grip(app.browser.is_chooser_mode())`).
  - `crates/strata-gallery/src/scenes/{k4.rs:319, c8.rs:406, c23.rs:465}` and `crates/strata-gallery/examples/dnd_wiring/host.rs:1520`.
- **Cross-references — systemic opaque-window transparent flash family:**
  - **ISSUE-007** (`browser/view-modes`): `crates/strata-app/src/shell/chrome.rs:546-555` leaves `body-files` unfilled when `files.is_some()`, so Columns → Icons/List and Icons ↔ List crossfades drop viewport alpha to ~7% / ~75% with Transparency off.
  - **ISSUE-009** (`browser/tabs`): `crates/strata-app/src/shell/chrome.rs:592-606` and `crates/strata-components/src/header/frame.rs:15-16` leave `window-frame` unfilled behind keyed `tab-<id>` crossfades, dropping the whole window body below the tab strip to ~75%–81% alpha on every tab switch with Transparency off.
  - **Important distinction:** Filling opaque ancestors when `!look.transparency.enabled` (for ISSUE-007 / ISSUE-009) does **not** eliminate ISSUE-008: when `transparency_enabled = false`, `#sidebar` would still wrongly fade from `bg_base` to `bg_deep`, and when `transparency_enabled = true`, ancestors must stay `#00000000` (to avoid double-compositing `bg_base` and `bg_deep`), so `#sidebar` would still drop to `6.3%` alpha instead of holding `raised_alpha` (`90%`). ISSUE-008 must be fixed directly in `PlacesSidebar::build`.

### Why Existing Tests Missed It

- `crates/strata-components/src/sidebar/tests.rs:346-348, 379-386` steps `Full → Rail → Hidden → Full`, but immediately calls `r.settle(40)` / `r.settle(120)` (fast-forwarding 0.67–2.0 s) and only asserts presence/absence of `places-grip` and `places-scrollbar`, never inspecting `r.el("places").unwrap().fill` on intermediate frames.
- `crates/strata-app/src/sidebar/tests.rs:256-269, 287-298` only asserts `shown()`, saved prefs, and focus after `wait(...)`/`idle(...)`.
- `crates/strata-app/src/chooser/tests/sidebar.rs:48-108` runs with `reduce_motion = true` (`chooser/tests.rs:148`), which bypasses color springs, and only checks `step()` and saved preferences.
- `tests/qa/scenarios/` has no scenario covering `Hidden → Full` animation frames (and `strata-qa`'s frozen 35 scenario commands do not inspect element fill colors or framebuffer alpha).

## Suggested Fix Direction

- **Primary fix in `crates/strata-components/src/sidebar/build.rs:140-197` (`PlacesSidebar::build`):**
  1. Move `.fill(look.kit.c.bg_deep)` onto `root` **before** the `if shown == Step::Hidden` early return (lines 140-147), so `#sidebar` carries `look.kit.c.bg_deep` in all three steps (`Full`, `Rail`, and `Hidden`). While `shown == Step::Hidden`, `root.w(0.0)` has zero area and paints zero pixels, and `commit_paint` sees `prev_fill == Some(look.kit.c.bg_deep)` on both `Rail → Hidden` and `Hidden → Full`, preventing any `#00000000 → bg_deep` interpolation.
  2. For the 1 px right divider, keep width `0.0` while hidden so no 1 px vertical stripe paints at `x = 0` (`border_sides([0.0; 4], look.kit.c.border_base)` on the `Step::Hidden` return sets `vis.border()` to `look.kit.c.border_base` with zero painted width—see Rune's `El::border_sides`—so `borderColor` also starts at `border_base` instead of animating from `#00000000` on `Hidden → Full`).
- **Invariants & edge cases to preserve:**
  - **Transparency off vs on:** Uses semantic `look.kit.c.bg_deep` (no hardcoded colors, respecting `strata-components` crate boundaries and `strata-kit::Look`). Works identically for opaque themes (`alpha = 1.0`), variable transparency (`alpha = raised_alpha`), live theme/override switches, and dark/light polarity.
  - **`reduce_motion` on vs off:** Behaves consistently in both modes (`fill` is already `bg_deep` at frame 0 regardless of motion settings).
  - **`Step::Hidden` visual cleanliness:** Verify `w(0.0)` with `.fill(look.kit.c.bg_deep)` and `.border_sides([0.0; 4], look.kit.c.border_base)` draws zero pixels at `x = 0` when hidden (no 1 px seam on the left window edge) and keeps `.a11y_hidden()`.
  - **`Rail → Hidden` and `Hidden → Full` child fade:** Keeping `sidebar-scroll` unmounted while hidden lets rows fade in cleanly over the already-solid `bg_deep` surface on reopen without exposing the window backdrop. If `Rail → Hidden` leaving an exiting `sidebar-scroll` overlay over `body-files` is unwanted, note it is separate from the `fill` interpolation bug and should be evaluated independently.
  - **Sibling issues:** Coordinate with ISSUE-007 and ISSUE-009 if also adding an opaque window backdrop when `!look.transparency.enabled`, but keep this component-level fix in `PlacesSidebar::build` so `transparency_enabled = true`, the file chooser, and `strata-gallery` are all fixed too.

## Recommended Verification & Regression Tests

- **Unit Rust test (`crates/strata-components/src/sidebar/tests.rs`):**
  - Extend the `Step::Rail` / `Step::Hidden` / `Step::Full` transition coverage in `crates/strata-components/src/sidebar/tests.rs` (around lines 379-386) to step `Hidden → Full` frame-by-frame (`for _ in 0..20 { r.0.frame(DT); ... }`) under **both**:
    1. Default opaque `Look` (`transparency_enabled = false`): assert `r.el("places").unwrap().fill == h.look.kit.c.bg_deep` (specifically `fill.a == 1.0`) and `r.el("places").unwrap().border_color == Some(h.look.kit.c.border_base)` on every intermediate frame (starting on frame 1, before settling).
    2. Transparent `Look` (`LookParams { transparency: TransparencyParams { enabled: true, raised_percent: 10, .. }, .. }`): assert `r.el("places").unwrap().fill == h.look.kit.c.bg_deep` (`fill.a ≈ 0.90`) on every intermediate frame—never dipping toward `0.0`.
    3. `Step::Hidden` at rest: assert `r.el("places").unwrap().border_color.is_none()` (zero border width painted while hidden).
  - Run with:
    ```sh
    mise run test sidebar::tests::
    ```
- **Visual / interactive verification (`./scripts/rune-tool.sh`):**
  - Re-run commands #1, #2, and #3 from **Exact Commands** above and verify:
    - In `tree-60fps.*.json` (`t = 0.100 s .. 0.350 s`), `#sidebar` reports `fill: "#061a29ff"` (`dark`, `transparency_enabled=false`) and `fill: "#061a29e6"` (`dark`, `transparency_enabled=true`) on **every** frame starting at `t = 0.1000 s`.
    - In `dark-t0117.png`, pixel `(100, 500)` reads `RGBA(6, 26, 41, 255)` (`alpha = 255/255`) instead of `RGBA(0, 28, 42, 18)`.
    - In `transp-t0117.png`, pixel `(100, 500)` reads `alpha ≈ 230/255` (`90.2%`) instead of `16/255` (`6.3%`).
    - In `strip-60fps.png`, zero white/gray flash appears on `Hidden → Full`, and frames 1–3 (`Step::Hidden`) show no 1 px stray border along `x = 0`.
