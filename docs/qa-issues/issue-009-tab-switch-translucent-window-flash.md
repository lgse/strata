# ISSUE-009: Switching tabs turns the entire window below the tab strip translucent (~75–81% alpha) even with Transparency disabled

- **Status:** Open
- **Severity:** P2
- **Category:** Product bug
- **Area / Feature node(s):** `browser/tabs`
- **Reproduced at:** `strata-next` @ `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`
- **Reproduction tools:** `./scripts/rune-tool.sh`
- **Origin QA sweep:** `02-browser-1`

## Summary

With default opaque theming (`transparency_enabled = false`), switching between tabs turns the entire window below the 36 pt tab strip (header, location bar, sidebar, file pane, and footer) visibly translucent for ~150 ms, with swapchain pixel alpha dipping to `192/255` (~75.3%) at the crossfade midpoint and ~`203/255` (~79.6%) on neighboring frames. The defect occurs on every tab switch—even with `animations = false` (reduced motion)—because `shell::chrome::view` keys the full per-tab subtree as `tab-<id>` without disabling Rune's default `Transition::opacity()` crossfade over an unfilled transparent `window-frame`. This is the third member of the opaque-window transparent-flash family alongside `ISSUE-007` (view-mode switches over unfilled `body-files`) and `ISSUE-008` (sidebar `Hidden → Full` fill interpolation from `#00000000`).

## Reproduction

### Preconditions & Setup

- Default opaque dark theme (`transparency_enabled = false`, `theme` default dark, `1200x760` viewport, `scale = 1`).
- Also reproduces identically with `--pref animations=false` (reduced motion).
- Isolated container runner `./scripts/rune-tool.sh` in the repository root (no host display or user config touched).

### Exact Commands

```sh
mkdir -p target/rune-tool
cat > target/rune-tool/repro-09-script.json << 'EOF'
{
  "events": [
    {"t": 0.10, "type": "key", "name": "t", "ctrl": true},
    {"t": 0.80, "type": "key", "name": "PageDown", "ctrl": true}
  ]
}
EOF

# 1. Motion filmstrip + element tree timeline across the Ctrl+PageDown switch at t=0.80 s
./scripts/rune-tool.sh -- \
  --script target/rune-tool/repro-09-script.json \
  --size 1200x760 --scale 1 --theme dark \
  --start 0.78 --frames 24 --every 2 --cols 4 \
  --strip target/rune-tool/repro-09-strip.png \
  --tree target/rune-tool/repro-09-tree.json \
  --tree-at 0.78,0.82,0.85,0.88,0.92,1.20 \
  --snap target/rune-tool/repro-09-mid.png --at 0.85

# 2. Exact crossfade nadir (t=0.87 s) vs settled (t=1.20 s)
./scripts/rune-tool.sh -- \
  --script target/rune-tool/repro-09-script.json \
  --size 1200x760 --scale 1 --theme dark \
  --tree target/rune-tool/repro-09-nadir-tree.json --at 0.87 \
  --snap target/rune-tool/repro-09-nadir.png

./scripts/rune-tool.sh -- \
  --script target/rune-tool/repro-09-script.json \
  --size 1200x760 --scale 1 --theme dark \
  --snap target/rune-tool/repro-09-settled.png --at 1.20

# 3. Verify defect persists with animations disabled (reduced motion)
./scripts/rune-tool.sh --pref animations=false -- \
  --script target/rune-tool/repro-09-script.json \
  --size 1200x760 --scale 1 --theme dark \
  --tree target/rune-tool/repro-09-nomotion-tree.json --at 0.87 \
  --snap target/rune-tool/repro-09-nomotion.png
```

### Observed Output (Actual)

**1. Element tree opacity timeline (`--tree-at 0.78,0.82,0.85,0.88,0.92,1.20` and `--at 0.87`):**

Every ancestor container reports `fill=#00000000` throughout (`kit-root`, `window-resize-frame`, `window-frame`, `tab-1`, `tab-2`, `body`, `body-beside`, `body-files`). Only `tabs-band` (`rect=[0, 0, 1200, 36]`, outside `tab-<id>`) remains opaque at `fill=#061a29ff`, `opacity=1.0`. Below `y=36`, both `tab-2` (exiting) and `tab-1` (entering) occupy `rect=[0, 36, 1200, 724]` simultaneously:

| Time | `tab-1` (entering) opacity | `tab-2` (`exiting: true`) opacity | Expected Porter-Duff `a + b*(1 - a)` | Measured PNG alpha (below `y=36`) |
| --- | ---: | ---: | ---: | ---: |
| `0.78 s` (before switch) | absent | `1.000` | `1.000` (`255/255`) | `255/255` |
| `0.82 s` (+20 ms) | `0.070` | `0.930` | `0.935` (`238/255`) | — |
| `0.85 s` (+50 ms) | `0.286` | `0.714` | `0.796` (`203/255`) | `203/255` (79.6%) |
| `0.87 s` (+70 ms, nadir) | `0.436` | `0.564` | `0.754` (`192/255`) | `192/255` (75.3%) |
| `0.88 s` (+80 ms) | `0.595` | `0.405` | `0.759` (`194/255`) | — |
| `0.92 s` (+120 ms) | `0.861` | `0.139` | `0.880` (`224/255`) | — |
| `1.20 s` (settled) | `1.000` | absent | `1.000` (`255/255`) | `255/255` |

At `t = 0.87 s`, `header`, `sidebar`, and `footer` inside `tab-1` all report `opacity=0.436`, while their exiting duplicates inside `tab-2` all report `opacity=0.564, exiting=true`. GPU draw instances nearly double mid-switch (`434` instances at `t=0.87 s` vs `243` instances at rest `t=1.20 s`).

**2. Measured RGBA pixel readings (`1200x760`, dark theme, `transparency_enabled = false`):**

| Region `(x, y)` | `t=0.85 s` (`repro-09-mid.png`) | `t=0.87 s` (`repro-09-nadir.png`) | `t=0.87 s`, `animations=false` (`repro-09-nomotion.png`) | `t=1.20 s` settled (`repro-09-settled.png`) |
| --- | --- | --- | --- | --- |
| Tab strip `(60, 16)` | `RGBA(13, 58, 76, 255)` | `RGBA(13, 58, 76, 255)` | `RGBA(13, 58, 76, 255)` | `RGBA(13, 58, 76, 255)` |
| Header `(600, 56)` | `RGBA(6, 26, 40, 203)` | `RGBA(5, 27, 41, 192)` | `RGBA(5, 27, 41, 192)` | `RGBA(6, 26, 41, 255)` |
| Sidebar `(100, 300)` | `RGBA(6, 26, 40, 203)` | `RGBA(5, 27, 41, 192)` | `RGBA(5, 27, 41, 192)` | `RGBA(6, 26, 41, 255)` |
| Files col 0 `(300, 400)` | `RGBA(3, 16, 30, 203)` | `RGBA(3, 17, 31, 192)` | `RGBA(3, 17, 31, 192)` | `RGBA(3, 17, 30, 255)` |
| Files empty `(900, 400)` | `RGBA(3, 16, 30, 203)` | `RGBA(3, 17, 31, 192)` | `RGBA(3, 17, 31, 192)` | `RGBA(3, 17, 30, 255)` |
| Footer `(600, 745)` | `RGBA(6, 26, 40, 203)` | `RGBA(5, 27, 41, 192)` | `RGBA(5, 27, 41, 192)` | `RGBA(6, 26, 41, 255)` |

**3. Visual inspection (`repro-09-strip.png`, `repro-09-mid.png`, `repro-09-nadir.png` vs `repro-09-settled.png`):**

- In `repro-09-strip.png`, frames 3–5 (immediately after `Ctrl+PageDown` at `t=0.80 s`) show a sharp horizontal seam at `y = 36` right below the tab strip: the tab strip stays deep opaque navy, while the entire `1200x724` area below it (header bar, breadcrumb bar, sidebar, Columns listing, empty right viewport, and `F1 Shortcuts` footer) flashes starkly washed-out gray-slate as the transparent swapchain shows through.
- In `repro-09-nadir.png` compared to `repro-09-settled.png`, the visual contrast drop spans every surface below `y = 36` uniformly (`alpha = 192/255`, ~25% desktop bleed-through; on a bright Wayland/X11 desktop backdrop this appears as a full-window white/gray flash on every tab switch).
- Passing `--pref animations=false` produces the exact same `0.436 / 0.564` crossfade and `alpha = 192/255` flash.

*(Supplementary evidence from origin sweep: `~/.cache/strata-qa/fa1f933b/evidence/02-browser-1/tabs-switch-strip.png`, `tabs-overflow-snap.png`, `tabs-fade-tree.0..4.json`.)*

### Expected Behavior

- When `transparency_enabled = false`, every window chrome and pane surface must remain fully opaque (`alpha = 255/255`, pixel-identical to an opaque window) during tab switches (`docs/planned-features.md:26-28`: *"disabling transparency keeps every surface at 100% opacity (pixel-identical to an opaque window)"*; `crates/strata-kit/src/transparency.rs:24`: *"When `false`, all surface alphas stay at their base theme values (`1.0`)"*).
- Switching tabs must not crossfade static window chrome (`header`, `sidebar`, `footer`) or expose `#00000000` behind fading tab layers; per `browser/tabs` (`features/browser/tabs/index.md:121,172`), the 3 px tab-strip accent underline slides to the selected tab (jumping when animations are disabled), while tab content swaps cleanly without flashing translucent or ghosting duplicate chrome.
- With `animations = false` / Reduce Motion enabled (`docs/preferences.md:84`), nonessential transition motion must not run at all on tab switches.

## Root Cause Analysis

### Primary Code Locations

- `crates/strata-app/src/shell/chrome.rs:591-612` (`view`) — keys the entire below-tab-strip container (`bar`, `body`, `footer`, `anchors`) as `tab-<id>` with no `.transition(...)` and no entrance suppression inside an unfilled `content` column.
- `crates/strata-components/src/header/frame.rs:15-50` (`frame`) and `53-61` (`resize_bands`) — mounts `window-frame` and `window-resize-frame` with no background `.fill(...)` (`#00000000`), even when `!look.transparency.enabled`.
- `crates/strata-app/src/host/windowed.rs:345-349`, `crates/strata-app/src/host/chooser_window.rs:39-44`, `crates/strata-app/src/host/offscreen.rs:34-38` — constructs every Rune window/offscreen surface with `WindowOptions { transparent: true, .. }` so transparency can toggle live without recreating the window (`docs/planned-features.md:22-28`).
- `crates/strata-kit/src/transparency.rs:23-25,108-124,264-285` (`TransparencyParams`, `Transparency::resolve`, `apply`) — leaves surface tokens (`bg_base`, `bg_deep`, etc.) at `alpha = 1.0` when `enabled = false`, relying on leaf surfaces rather than ancestor containers to paint opaque backgrounds so transparency mode avoids double-compositing (`docs/planned-features.md:29-33`).
- `crates/strata-app/src/shell/tabs.rs:717-749` (`show`) — swaps `app.window.here` (changing `app.window.here.key`) during an animated input commit without suppressing `tab-<id>`'s presence transition.
- Upstream Rune runtime (pinned rev `657ec3e`): `crates/rune/src/runtime/commit/apply.rs:286-319,348`, `crates/rune/src/runtime/commit/apply/exits.rs:112-119,326-332`, `crates/rune-motion/src/scene/presence.rs:63-82` — defaults any keyed node without an explicit `.transition(...)` to `Transition::opacity()`, retains `REDUCED_FADE` (`0.15 s`) under reduced motion, and makes newly mounted descendants animate their own `Transition::opacity()` if their parent is immediately `Presence::Present`.

### Causal Chain

1. **Transparent swapchain + unfilled ancestors by design:** Strata creates every window with `WindowOptions { transparent: true, .. }` (`windowed.rs:347`) and leaves `kit-root` (`rune_kit::root`), `window-resize-frame` (`header/frame.rs:54-58`), `window-frame` (`header/frame.rs:16`), `content` (`chrome.rs:601-606`), `tab-<id>` (`chrome.rs:592-600`), `body`, `body-beside`, and `body-files` (when `files.is_some()`, `chrome.rs:546-554`) unfilled (`#00000000`) so that enabling variable transparency never double-composites overlapping translucent backgrounds (`docs/planned-features.md:22-33`).
2. **Per-tab container is dynamically keyed for element-path isolation:** In `crates/strata-app/src/shell/chrome.rs:592-606`:
   ```rust
   let bar = bar(app, &chrome, placed.location);
   let tab = col()
       .key(format!("tab-{}", app.window.here.key.0))
       .w_full()
       .grow(1.0)
       .min_h(0.0)
       .child(bar)
       .child(body(app, placed.sidebar, placed.files))
       .children(placed.footer)
       .children(placed.anchors);
   let content = col()
       .w_full()
       .h_full()
       .children(placed.tabs)
       .children(crate::dnd::keep_alive(app))
       .child(tab);
   ```
   Commit `5b4111184` introduced `.key(format!("tab-{}", app.window.here.key.0))` solely so Rune isolates per-tab scroll offsets and layout state by element path (breadcrumbs, sidebar, file views). It was never intended to animate tab content.
3. **Unintended default crossfade on tab switch:** When the user switches tabs (`Ctrl+PageDown`, `Ctrl+Tab`, clicking a tab, `Ctrl+T`, `Ctrl+W`, etc.), `tabs::show` (`shell/tabs.rs:717-749`) swaps `app.window.here`, changing the key from `tab-2` to `tab-1` in an input-triggered (animated) commit. Because `tab-<id>` specifies no `.transition(...)`, Rune's commit/exit pass (`apply.rs:289,348`, `exits.rs:118`) applies `Transition::opacity()` to both nodes: `tab-2` exits (`opacity: 1.0 → 0.0`) while `tab-1` enters (`opacity: 0.0 → 1.0`). Even with `animations = false` (`chrome.rs:578-579` sets `frame.cx.reduced_motion(true)`), Rune preserves `REDUCED_FADE` (`0.15 s`) for `Transition::opacity()`.
4. **Children ride the fading `tab-<id>` container:** Because `tab-1` is `Presence::Entering`, its children (`header` with `bg_deep`, `sidebar` with `bg_deep`, `body-files` pane with `bg_base`, `footer` with `bg_deep`) ride `tab-1`'s opacity (`presence.rs:64-78`), while `tab-2`'s duplicate subtree fades out at complementary opacity `1 - a`. Meanwhile `tabs-band` (`crates/strata-components/src/tabs/build.rs:277-287`, `fill(slot::strip_fill(look))`) sits above `tab-<id>` as a sibling in `content`, so the top 36 pt tab strip remains at `alpha = 255`.
5. **Porter-Duff alpha dip over `#00000000`:** Compositing two opaque (`alpha = 1.0`) full-window subtrees at opacities `a` and `b = 1 - a` over `#00000000` produces:
   $$\alpha_{\text{out}} = a + b(1 - a) = a + (1 - a)^2 = 1 - a + a^2$$
   At the 50/50 midpoint (`a = b = 0.5`), $\alpha_{\text{out}} = 0.75$ (`191.25/255`). At our measured `t = 0.87 s` frame (`a = 0.436, b = 0.564`), $\alpha_{\text{out}} = 0.436 + 0.564(0.564) = 0.7541 \approx 192/255$, matching the observed PNG alpha (`192/255`) across `header`, `sidebar`, `files`, and `footer`.
6. **Transparency-ON impact as well:** Even when `transparency_enabled = true` (e.g., `background_alpha = 0.85`), crossfading two translucent `tab-<id>` subtrees over `#00000000` dips combined alpha below the configured opacity (`0.425 + 0.425 * 0.575 = 0.669 < 0.85`) and ghosts duplicate headers, sidebars, file listings, and footers on top of each other (`434` vs `243` instances).

### Contrasting Working Code Paths & Related Callers

- **Sibling opaque-window flash bugs (same unfilled-ancestor architecture):**
  - **`ISSUE-007` (`browser/view-modes`):** `crates/strata-app/src/shell/chrome.rs:546-555` only paints `bg_base` on `body-files` when `files.is_none()`. Switching Columns → Icons/List unmounts `preview-slot` immediately while `icons-pane`/`list-pane` crossfades over `#00000000`, dropping viewport alpha to ~7% (Columns → Icons) and ~75% (Icons ↔ List).
  - **`ISSUE-008` (`browser/sidebar/rail`):** `crates/strata-components/src/sidebar/build.rs:140-147` applies `.motion(look.kit.motion.disclosure)` to `#sidebar` but omits `.fill(look.kit.c.bg_deep)` on the `Step::Hidden` early return, so Rune interpolates `#sidebar`'s fill from `#00000000` over unfilled `body-beside`/`window-frame`, dropping sidebar alpha to `41/255` (~16%) for ~200 ms.
- **Working tabbed / pane-swap components:**
  - `crates/strata-components/src/controls/tabbed_form/view.rs:157-161` (`TabbedForm`) sets `.instant_changes()` on its panel container (`{key}-panels`) so switching tabs snaps panel visibility immediately without crossfading over transparent ancestors.
  - `crates/strata-components/src/media_player/{video.rs:232,314, audio/mod.rs:132,140,220,266,356, timeline/mod.rs:53}`, `crates/strata-components/src/preview_drawer/mod.rs:660,699`, and `crates/strata-components/src/columns/column.rs:180,247` explicitly suppress unwanted Rune default opacity exits/entrances with `Transition::none()`.
- **Callers coupled to the `tab-<id>` key path and `header::frame`:**
  - `crates/strata-app/src/dnd/drag.rs:82-96` (`TailProbe::tail_in`) and `crates/strata-app/src/dnd/router.rs:610-645` (`keep_alive`) slice element paths starting at `format!("tab-{}", self.tab.0)` to keep cross-tab drag sources alive during hover-activated tab switches.
  - `crates/strata-app/src/tab_strip/tests.rs:97-107,117-121` (`drawn_in_shown_tab`) asserts `"sidebar"` is mounted inside `tab-<n>`.
  - `crates/strata-gallery/src/scenes/x1/shell.rs:111-116` is the only other caller of `header::frame` (it paints `bg_base` on `x1-body` at line 107).

### Why Existing Tests Missed It

- **Rust offscreen tab suites settle animations immediately:** `crates/strata-app/src/shell/tabs/tests.rs` (`tab_lifecycle_held_queue_settings_focus_view_sync_and_scroll`) and `crates/strata-app/src/tab_strip/tests.rs` (`tab_switching_sidebar_focus_rename_mirror_and_busy_close_guards`, `reopen.rs`, `badges.rs`, `drops.rs`) call `idle(host)` (`crates/strata-app/src/test_support/view.rs:202-206`), which invokes `host.runtime().settle_all()` on every turn—skipping all intermediate crossfade frames. `drawn_in_shown_tab` (`tab_strip/tests.rs:97-107`) also filters `!e.exiting` and never inspects intermediate `opacity` or exiting `tab-<old>` nodes.
- **QA scenarios do not check mid-transition alpha or pixels:** All 12 scenarios under `tests/qa/scenarios/tabs/` (`tenxer-tab-chords.jsonl`, `tab-drag-reorders-numbers.jsonl`, `reopen-closed-tabs.jsonl`, etc.) run with animations settled and assert AccessKit state, focus, and filesystem outcomes—never rendered swapchain alpha or `ElementInfo` opacity mid-switch.

## Suggested Fix Direction

### Recommended Design & Code Changes

1. **Do not crossfade `tab-<id>` (or chrome/sidebar/footer) on tab switch—keep `tab-<id>` for path isolation, suppress its presence transition, and land its newly mounted subtree on the switch commit:**
   - Keep `.key(format!("tab-{}", app.window.here.key.0))` on `tab` in `crates/strata-app/src/shell/chrome.rs:592-600` (required for per-tab scroll-offset isolation in `shell::tabs::tests`, `dnd::drag::TailProbe::tail_in`, and `tab_strip::tests::drawn_in_shown_tab`). Do **not** split `header`/`sidebar`/`footer` out of `tab-<id>` without also reworking per-tab breadcrumb/sidebar scroll isolation and `dnd::keep_alive`.
   - Set `.transition(rune::Transition::none())` on `tab` so `tab-<old>` unmounts immediately on exit (`exits.rs:332`) instead of lingering and doubling GPU instances.
   - **Critical Rune subtlety (`presence.rs:64-78`) — also land `tab-<new>`'s initial subtree mount on the switch commit:** Because `.transition(Transition::none())` makes `tab-<new>` mount immediately as `Presence::Present` (not `Presence::Entering`), `rides_parent` becomes `false` for `tab-<new>`'s newly keyed descendants (`header`, `sidebar`, `body-files` pane, `footer`). Without landing their initial mount, those descendants would each fade in from `opacity = 0.0 → 1.0` after `tab-<old>` already unmounted—turning a 75% alpha dip into a **0% alpha (fully transparent) flash**.
   - To land ONLY the tab-switch mount without disabling subsequent in-tab animations (preview drawer slide, sidebar rail toggle, column transitions) and without calling `tx.instant()` (which would kill the tab-strip underline's `.matched("tabs-underline")` slide in `crates/strata-components/src/tabs/build.rs:778-790`), track the last rendered tab key in `Window` (e.g., `rendered_tab: Cell<Option<TabKey>>`, alongside existing `chrome: Cell<WindowChrome>`) and attach `.instant_entrances()` to `tab` on the commit where `rendered_tab` changes:
     ```rust
     let tab_switched = app.window.rendered_tab.replace(Some(app.window.here.key))
         != Some(app.window.here.key);
     let mut tab = col()
         .key(format!("tab-{}", app.window.here.key.0))
         .transition(rune::Transition::none())
         .w_full()
         .grow(1.0)
         .min_h(0.0)
         .child(bar)
         .child(body(app, placed.sidebar, placed.files))
         .children(placed.footer)
         .children(placed.anchors);
     if tab_switched {
         tab = tab.instant_entrances();
     }
     ```
     On the switch commit, `tab-<old>` unmounts immediately (`Transition::none()`), every descendant of `tab-<new>` mounts at `Mount::Initial` (`flatten.rs:759`, `apply.rs:314`), and `tabs-band` (a sibling, not a descendant) keeps its sliding 3 px underline. On all subsequent commits within the same tab, `tab_switched` is `false`, so normal in-tab animations work unchanged.
2. **Complementary defense-in-depth for opaque mode (shared with `ISSUE-007` and `ISSUE-008`):**
   - In `crates/strata-components/src/header/frame.rs:15-19` (`header::frame`), paint `look.kit.c.bg_base` on `window-frame` whenever `!look.transparency.enabled`:
     ```rust
     let mut root = col().key(key.to_owned()).w_full().h_full().child(content);
     if !look.transparency.enabled {
         root = root.fill(look.kit.c.bg_base);
     }
     ```
   - This guarantees that when Transparency is disabled, no transient crossfade or unfilled region anywhere in the window can leak swapchain alpha `< 255`, while keeping `window-frame` completely unfilled (`#00000000`) when `look.transparency.enabled` is `true` so single-pass translucent surfaces never double-composite.

### Invariants & Edge Cases to Preserve

- **Tab-strip underline animation:** Switching tabs with `animations = true` must still slide the 3 px accent underline (`tabs-underline` `.matched(...)` in `strata-components/src/tabs/build.rs:786`); with `animations = false`, it snaps.
- **Transparency ON vs OFF:** With `transparency_enabled = true`, `window-frame` must remain unfilled (`#00000000`), and switching tabs must neither dip alpha below configured `background_alpha`/`raised_alpha` nor ghost overlapping translucent tab layers. With `transparency_enabled = false`, every pixel in the window must remain `alpha = 255` across every frame of a tab switch.
- **Reduced motion (`animations = false`):** Tab switches must produce zero animating `tab-*` or chrome frames.
- **Cross-tab drag keep-alive & scroll isolation:** `dnd::drag::TailProbe::tail_in` (`dnd/drag.rs:85`), `dnd::router::keep_alive` (`dnd/router.rs:610-645`), per-tab scroll preservation (`shell::tabs::tests`), and `tab_strip::tests::drawn_in_shown_tab` must continue working unchanged.
- **View-mode & focus parity:** Verify Columns, Icons, and List tabs, plus switching via `Ctrl+Tab`, `Ctrl+PageDown`/`PageUp`, `Ctrl+Shift+1..0`, clicking tab headers, `Ctrl+T` (new tab), `Ctrl+W` (close tab), and `Ctrl+Shift+T` (reopen tab).
- **In-tab animations after switching:** After switching tabs, toggling the sidebar (`Ctrl+B`), opening/closing the preview drawer (`Space`), and opening child columns must still animate normally when `animations = true`.

### Pitfalls / Trade-offs to Watch Out For

- **Never add only `.transition(Transition::none())` without landing `tab-<new>`'s subtree mount:** As traced in `rune-motion/src/scene/presence.rs:64-78`, that makes the flash *worse* (dropping alpha from ~75% to 0%) because `header`/`sidebar`/`files`/`footer` stop riding `tab-<new>` and fade in from `0.0` with no exiting layer underneath.
- **Never rely solely on a `bg_base` backing on `window-frame`:** `header`, `sidebar`, and `footer` use `bg_deep` (not `bg_base`), so crossfading `tab-<id>` over `bg_base` still washes them out toward `bg_base`; in Transparency-ON mode `window-frame` cannot be filled anyway, leaving the alpha dip, ghosting, and 2× GPU instance overhead unfixed.
- **Never call `tx.instant()` in `tabs::show`:** That suppresses the tab strip's matched underline flight (`tabs/build.rs:786`).
- **Verify `tab_switched` with Rune settle passes / multi-view commits:** Confirm whether `view()` can be called more than once before a commit lands (e.g., `settle`); if so, store `last_committed_tab` or clear the one-shot flag after layout/poll rather than unconditionally in `view()`, or verify with a mid-switch Rust test that `tab-<new>` and all chrome children start at `opacity == 1.0` on the very first frame after `tabs::show`.
- **Pane-only crossfade consideration:** If a subtle pane-only transition were ever desired in the future, it would need to live strictly on the inner file-view content (never on `tab-<id>` covering `header`/`sidebar`/`footer`), stay off under reduced motion, and keep an opaque backing or non-dipping replacement compositing so neither opaque nor transparent windows dip alpha.

## Recommended Verification & Regression Tests

- **Unit / integration Rust test(s):**
  - Add a mid-transition assertion in `crates/strata-app/src/tab_strip/tests.rs` (extending `tab_switching_sidebar_focus_rename_mirror_and_busy_close_guards` or adding a sibling test) that switches tabs with animations enabled (`look.animations = true`), steps 1–4 virtual frames (`dt = 0.016 s` without calling `settle_all()`), and asserts on `host.runtime().elements()`:
    1. No `tab-*` element has `exiting == true`.
    2. The active `tab-<id>` and its `header`, `sidebar`, `body-files` pane, and `footer` all have `opacity == 1.0` on frame 1 (catching both the original 75% crossfade bug and the naive-`Transition::none()` 0% fade-in regression).
    3. Repeat with `animations = false` and verify identical immediate `opacity == 1.0`.
  - Run:
    ```sh
    mise run test tab_strip::
    mise run test shell::tabs::
    mise run test shell::chrome::
    mise run test dnd::
    ```
- **QA scenario check:**
  - Verify cross-tab switching and hover-activated tab-switch drags stay green:
    ```sh
    ./scripts/qa.sh tabs/tenxer-tab-chords
    ./scripts/qa.sh tabs/hovered-tab-takes-drop
    ./scripts/qa.sh tabs/reopen-closed-tabs
    ```
- **Visual / interactive check:**
  - Re-run the exact `./scripts/rune-tool.sh` commands from **Reproduction** above (`repro-09-strip.png`, `repro-09-nadir.png` at `t=0.87 s`, `repro-09-nomotion.png` with `--pref animations=false`, plus a `--pref transparency_enabled=true` run) and verify:
    1. Every sampled pixel across `header`, `sidebar`, `files`, and `footer` at `t=0.82..0.92 s` has `alpha == 255` with `transparency_enabled = false`.
    2. `repro-09-strip.png` shows the tab strip accent underline sliding cleanly between tabs while the window below stays solid with zero translucent flash or ghosting.
    3. GPU instance count stays at single-tab count (~`243`) rather than doubling (~`434`) mid-switch.
