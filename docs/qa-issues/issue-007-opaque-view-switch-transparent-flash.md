# ISSUE-007: Keep opaque windows 100% opaque during view-mode switches

- **Status:** Open
- **Severity:** P2
- **Category:** Product bug
- **Area / Feature node(s):** `browser/view-modes`
- **Reproduced at:** `strata-next` @ `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`
- **Reproduction tools:** `./scripts/rune-tool.sh` (`--script`, `--out`, `--strip`, `--trace`, `--tree-at`, `--size`, `--scale`) + Python `PIL.Image` RGBA pixel inspection
- **Origin QA sweep:** `03-browser-2`

## Summary

Switching views from Columns to Icons or List on an opaque window (`transparency_enabled = false`) drops the right ~70% of the browser viewport (`x = 501..1200`) to `1.6%` alpha (`4/255`) on the commit frame and `7.1%` (`18/255`) on the next frame, exposing whatever bright desktop backdrop sits behind the window as a ~167 ms blinding white flash. Switching between Icons and List drops the entire `999 × 692` pt browser viewport (including the pane header) to `75.3%` alpha (`192/255`) at midpoint, causing a visible gray/white wash on every switch. The defect reproduces identically with `reduce_motion = true` and also severely degrades `transparency_enabled = true` (plunging the right pane from `85%` to `1.6%` alpha).

This is one of three sister defects sharing the same systemic unfilled-ancestor pattern on `transparent: true` swapchains (see also **ISSUE-008** for Hidden → Full sidebar reopen and **ISSUE-009** for tab switching).

## Reproduction

### Preconditions & Setup

- Default dark theme (`azure-glow`), `transparency_enabled = false`, starting in `browser_mode = columns`, `1200 × 760` viewport at `1x` scale (exact 1:1 pt-to-px coordinates).
- No special fixtures beyond the default `./scripts/rune-tool.sh` temporary directory fixture (6 entries: `archive`, `documents`, `pictures`, `readme.md`, `todo.txt`, plus hidden).

### Exact Commands

```sh
# 1. Create a Rune input script exercising Columns -> Icons -> List -> Icons -> Columns
mkdir -p target/rune-tool
cat <<'EOF' > target/rune-tool/repro-07.json
[
  {"t": 0.10, "type": "key", "name": "2", "ctrl": true},
  {"t": 0.70, "type": "key", "name": "3", "ctrl": true},
  {"t": 1.30, "type": "key", "name": "2", "ctrl": true},
  {"t": 1.90, "type": "key", "name": "1", "ctrl": true}
]
EOF

# 2. Render 144 frames @ 60 fps with per-frame RGBA PNGs, filmstrip, trace, and mid-transition trees
./scripts/rune-tool.sh \
  --pref browser_mode=columns \
  --pref transparency_enabled=false \
  -- \
  --size 1200x760 --scale 1 --theme dark \
  --script target/rune-tool/repro-07.json \
  --start 0.0 --frames 144 --fps 60 \
  --out target/rune-tool/repro-07-frames \
  --strip target/rune-tool/repro-07-strip.png --cols 12 \
  --trace target/rune-tool/repro-07-trace.jsonl \
  --tree target/rune-tool/repro-07-tree.json \
  --tree-at 0.05,0.117,0.15,0.20,0.75,0.80,1.35,1.95

# 3. Inspect per-frame RGBA alpha across the browser viewport (x=201..1199, y=36..728)
python3 - <<'PY'
import glob, os
from PIL import Image

files = sorted(glob.glob("target/rune-tool/repro-07-frames/*.png"))
for idx, path in enumerate(files):
    im = Image.open(path).convert("RGBA")
    min_l = min(px[3] for px in im.crop((201, 36, 500, 728)).get_flattened_data())
    min_r = min(px[3] for px in im.crop((501, 36, 1199, 728)).get_flattened_data())
    if min(min_l, min_r) < 255:
        print(
            f"f{idx:03d} (t={idx/60:.4f}s): minL={min_l:3d}/255 minR={min_r:3d}/255 | "
            f"L(350,400)={im.getpixel((350,400))} R(850,400)={im.getpixel((850,400))} "
            f"Hdr(850,54)={im.getpixel((850,54))}"
        )
PY

# 4. Direct Columns -> List, reduce_motion=true, and transparency_enabled=true variants
printf '[{"t": 0.10, "type": "key", "name": "3", "ctrl": true}]\n' > target/rune-tool/repro-07-col2list.json
./scripts/rune-tool.sh --pref browser_mode=columns --pref transparency_enabled=false -- \
  --size 1200x760 --scale 1 --theme dark --script target/rune-tool/repro-07-col2list.json \
  --start 0.0 --frames 20 --fps 60 --out target/rune-tool/repro-07-col2list-frames

printf '[{"t": 0.10, "type": "key", "name": "2", "ctrl": true}]\n' > target/rune-tool/repro-07-col2icons.json
./scripts/rune-tool.sh --pref browser_mode=columns --pref transparency_enabled=false --pref reduce_motion=true -- \
  --size 1200x760 --scale 1 --theme dark --script target/rune-tool/repro-07-col2icons.json \
  --start 0.0 --frames 20 --fps 60 --out target/rune-tool/repro-07-rm-frames

./scripts/rune-tool.sh --pref browser_mode=columns --pref transparency_enabled=true -- \
  --size 1200x760 --scale 1 --theme dark --script target/rune-tool/repro-07-col2icons.json \
  --start 0.0 --frames 20 --fps 60 --out target/rune-tool/repro-07-trans-frames
```

### Observed Output (Actual)

#### 1. RGBA pixel alpha readings (opaque dark theme, `transparency_enabled = false`)

At rest (`frame_0005.png`, `t = 0.0833s`), the entire browser viewport is `100%` opaque:
`L(350, 400) = (3, 17, 30, 255)`, `R(850, 400) = (3, 17, 30, 255)`, `Hdr(850, 54) = (3, 17, 30, 255)`.

- **Columns → Icons (`Ctrl+2` at `t = 0.1000s`, 10 translucent frames spanning ~167 ms):**
  - `f006 (t = 0.1000s)`: `minL = 251/255 (98.4%)`, **`minR = 4/255 (1.6%)`** | `L(350,400) = (3, 17, 29, 251)`, `R(850,400) = (0, 0, 64, 4)`, `Hdr(850,54) = (0, 0, 64, 4)`
  - `f007 (t = 0.1167s)`: `minL = 238/255 (93.3%)`, **`minR = 18/255 (7.1%)`** | `L(350,400) = (3, 17, 30, 238)`, `R(850,400) = (0, 14, 28, 18)` (`srgba(0, 14, 28, 0.0706)`), `Hdr(850,54) = (0, 28, 42, 18)`
  - `f008 (t = 0.1333s)`: `minL = 221/255 (86.7%)`, `minR = 41/255 (16.1%)`
  - `f009 (t = 0.1500s)`: `minL = 203/255 (79.6%)`, `minR = 73/255 (28.6%)` (`R(850,400) = (3, 17, 31, 73)`)
  - `f010 (t = 0.1667s)`: **`minL = 192/255 (75.3%)`**, `minR = 111/255 (43.5%)`
  - `f011 (t = 0.1833s)`: `minL = 194/255 (76.1%)`, `minR = 152/255 (59.6%)`
  - `f012 (t = 0.2000s)`: `minL = 206/255 (80.8%)`, `minR = 189/255 (74.1%)`
  - `f013 (t = 0.2167s)`: `minL = 225/255 (88.2%)`, `minR = 220/255 (86.3%)`
  - `f014 (t = 0.2333s)`: `minL = 242/255 (94.9%)`, `minR = 241/255 (94.5%)`
  - `f015 (t = 0.2500s)`: `minL = 252/255 (98.8%)`, `minR = 252/255 (98.8%)`
- **Columns → List (`Ctrl+3` at `t = 0.1000s`):** Identical alpha curve (`minR = 4/255` at `f006`, `18/255` at `f007`, `minL = 192/255` at `f010`, settling at `f016`).
- **Icons → List (`Ctrl+3` at `t = 0.7000s`, 10 translucent frames across the entire `999 × 692` viewport):**
  - `f042 (t = 0.7000s)`: `251/255 (98.4%)`
  - `f043 (t = 0.7167s)`: `238/255 (93.3%)`
  - `f044 (t = 0.7333s)`: `221/255 (86.7%)`
  - `f045 (t = 0.7500s)`: `203/255 (79.6%)`
  - `f046 (t = 0.7667s)`: **`192/255 (75.3%)`** across both `L(350,400) = (3, 17, 31, 192)`, `R(850,400) = (3, 17, 31, 192)`, and `Hdr(850,54) = (5, 27, 41, 192)`
  - `f047..f051 (t = 0.7833s..0.8500s)`: `194 → 206 → 225 → 242 → 252/255`
- **List → Icons (`Ctrl+2` at `t = 1.3000s`):** Identical symmetric dip to **`192/255 (75.3%)`** at `f082 (t = 1.3667s)`.
- **Icons → Columns (`Ctrl+1` at `t = 1.9000s`):** Stays `255/255 (100%)` on every frame (`f113..f140`) with `animating = False` (see Contrasting Working Code Paths below).
- **Columns → Icons with `reduce_motion = true` (`transparency_enabled = false`):** Identical flash (`minR = 4/255` at `f006`, `18/255` at `f007`, `minL = 192/255` at `f010`), because Rune still runs `REDUCED_FADE` for presence changes under reduced motion.
- **Columns → Icons with `transparency_enabled = true` (default 15% background transparency, at-rest alpha `217/255 = 85.1%`):** Right `699` px plunges from `217/255` (`85.1%`) to `4/255` (`1.6%`) at `f006` and `15/255` (`5.9%`) at `f007`; left `300` px dips to `172/255` (`67.5%`) at `f010`.

#### 2. Visual inspection of rendered PNGs

- `frame_0006.png` (`t = 0.1000s`, Columns → Icons) and `frame_0007.png` (`t = 0.1167s`, Columns → Icons & Columns → List): The top header bar, left sidebar, footer, and the exiting 300 px Columns pane (`x = 201..501`) remain dark navy, while the entire right `699 × 692` px region (`x = 501..1200, y = 36..728`) renders as a glaring near-solid-white block (when composited over any white viewer/light desktop backdrop) with barely visible ghost outlines of incoming Icons tiles or List columns.
- `frame_0046.png` (`t = 0.7667s`, Icons → List): The entire `999 × 692` px browser viewport — including the pane header bar (`y = 36..72`) — washes out to flat medium-light gray (`75.3%` alpha over white) against the jet-dark `#061a29` chrome around it, with ghosted Icons tiles and List rows overlapping.

#### 3. Element tree & motion trace evidence (`repro-07-tree.*.json` & `repro-07-trace.jsonl`)

Every ancestor from `kit-root` down to `preview-files` has `fill = #00000000`:

- **`t = 0.0500s` (settled Columns):**
  - `body-files`: `rect=[201, 36, 999, 692]`, `fill=#00000000`, `op=1.0`
  - `preview-split`: `rect=[201, 36, 999, 692]`, `fill=#00000000`, `op=1.0`
  - `preview-files`: `rect=[201, 36, 300, 692]`, `fill=#00000000`, `op=1.0`
  - `preview-files/columns-host`: `rect=[201, 36, 300, 692]`, `fill=#03111eff`, `op=1.0`
  - `preview-slot`: `rect=[501, 36, 699, 692]`, `fill=#03111eff`, `op=1.0`
- **`t = 0.1167s` (+16.7 ms after Columns → Icons):**
  - `preview-files`: snapped to `rect=[201, 36, 999, 692]`, `fill=#00000000`
  - `preview-slot`: snapped to `rect=[1200, 36, 0, 692]`, `fill=#03111eff`, `op=1.0` (zero width!)
  - `preview-files/columns-host`: `rect=[201, 36, 300, 692]`, `fill=#03111eff`, `op=0.9300`, `exiting=True`
  - `preview-files/icons-pane`: `rect=[201, 36, 999, 692]`, `fill=#00000000`, `op=0.0700` (with `icons-header` `fill=#061a29ff` and body `fill=#03111eff` both multiplied by `op=0.0700`)
- **`t = 0.7667s` (+66.7 ms after Icons → List, trace):**
  - `preview-files/icons-pane`: `rect=[201, 36, 999, 692]`, `op=0.564` (`exiting=True`)
  - `preview-files/list-pane`: `rect=[201, 36, 999, 692]`, `op=0.436` (entering)
  - Porter-Duff `source-over` alpha over `#00000000`: $0.436 + 0.564 \times (1 - 0.436) = 0.754 \approx 192/255$.

*(Supplementary QA sweep evidence from the original run: `~/.cache/strata-qa/fa1f933b/evidence/03-browser-2/view-switch-strip.png`, `flash-t0400.png`, `flash-t0400.json`, `view-switch-trace.jsonl`.)*

### Expected Behavior

- Per `docs/planned-features.md:26-28` (*Variable surface transparency — Zero-restart live adjustment*): *"Because the swapchain carries an alpha channel, disabling transparency keeps every surface at 100% opacity (pixel-identical to an opaque window)"*.
- When `transparency_enabled = false`, every pixel of the browser viewport must remain `100%` opaque (`alpha = 255/255`) on every frame across all six view-mode transitions (Columns ↔ Icons ↔ List), with both `reduce_motion = false` and `reduce_motion = true`.
- When `transparency_enabled = true`, switching view modes must not collapse surface alpha from the configured background opacity (e.g., `85%`) down to ~`1.6%`–`7%` or double-composite surfaces at rest.

## Root Cause Analysis

### Primary Code Locations

- `crates/strata-app/src/host/windowed.rs:345-349`, `crates/strata-app/src/host/chooser_window.rs:39-44`, `crates/strata-app/src/host/offscreen.rs:34-38` — construct every window and offscreen runtime with `WindowOptions { transparent: true, .. }`, so any pixel whose painted surfaces sum to `alpha < 1.0` exposes the desktop backdrop through the `PreMultiplied` swapchain.
- `crates/strata-app/src/shell/chrome.rs:546-555` (`body`) — `body-files` omits `.fill(app.look.kit.c.bg_base)` unconditionally whenever `files.is_some()`, even when `!app.look.transparency.enabled`.
- `crates/strata-components/src/header/frame.rs:15-16` (`frame`) & `53-58` (`resize_bands`) — `"window-frame"` and `"window-resize-frame"` paint no fill (`#00000000`), leaving `kit-root`, `window-resize-frame`, `window-frame`, `tab-<id>`, `body`, `body-beside`, `body-files`, `preview-split`, and `preview-files` completely transparent.
- `crates/strata-components/src/preview_drawer/mod.rs:362-367`, `406-420`, `495-509` (`PreviewDrawer::build`, `compute_slot_width`) — `"preview-split"` and `"preview-files"` paint no fill and carry no `.instant_changes()`; `"preview-slot"` keeps its key across view switches and immediately snaps its width from `solved.empty_slot` (`699` pt) to `0.0` when `Arrangement` changes from `Arrangement::Columns(_)` to `Arrangement::Icons`/`Arrangement::List` (`crates/strata-app/src/preview/layout.rs:14-23`).
- `crates/strata-app/src/columns/part.rs:44-54` (`columns-host`), `crates/strata-app/src/single/mod.rs:378-434` (`group`, `{view}-pane`), `crates/strata-app/src/pane_header/mod.rs:147-166` (`{view}-header`), `crates/strata-components/src/list_table/mod.rs:479-505` (`backdrop`) — each view pane uses a distinct root key (`"columns-host"`, `"icons-pane"`, `"list-pane"`) with no `.transition(Transition::none())`, so Rune applies its default presence opacity cross-fade whenever `preview-files`'s child key changes.
- `crates/strata-app/src/shell.rs:979-1019` (`show_view`) & `crates/strata-app/src/appearance/views.rs:51-62` (`switch`) — switch the active `Slot::View` part without suppressing the presence cross-fade for Icons/List targets.
- `crates/strata-kit/src/transparency.rs:108-118`, `264-285` (`Transparency::disabled`, `apply`) — resolves `look.transparency.enabled = false` with `background_alpha = 1.0` / `raised_alpha = 1.0`, restoring all `BaseSurfaces` tokens to full `1.0` alpha.

### Causal Chain

1. **Transparent swapchain + single-paint transparency architecture:** Every browser and chooser window uses `WindowOptions { transparent: true, .. }` (`windowed.rs:347`, `chooser_window.rs:42`). To prevent double-compositing when `transparency_enabled = true` (`docs/planned-features.md:33`), every structural container above the active view pane — `kit-root` → `window-resize-frame` → `window-frame` → `tab-<id>` → `body` → `body-beside` → `body-files` → `preview-split` → `preview-files` — intentionally leaves `.fill(...)` unset (`#00000000`). In particular, `crates/strata-app/src/shell/chrome.rs:552-554` skips filling `body-files` whenever `files.is_some()`, regardless of whether `app.look.transparency.enabled` is true or false:
   ```rust
   let mut files_col = col().key(BODY_FILES).grow(1.0).h_full().min_w(0.0).min_h(0.0);
   if files.is_none() {
       files_col = files_col.fill(app.look.kit.c.bg_base);
   }
   ```
2. **Default Rune keyed-child presence cross-fade:** Pressing `Ctrl+2` or `Ctrl+3` (or picking a mode in the Appearance menu) calls `appearance::views::switch` → `shell::show_view` (`shell.rs:979-1019`), swapping the active `Slot::View` part. On the next build, `preview-files` (`preview_drawer/mod.rs:412-417`) replaces its single keyed child (`"columns-host"` ↔ `"icons-pane"` ↔ `"list-pane"`). Because neither `preview-files` (no `.instant_changes()`) nor the view roots (no `.transition(Transition::none())`) opt out of presence animation, Rune starts a default `Transition::opacity()` cross-fade (`~167 ms`, 10 frames at 60 fps) — even when `reduce_motion = true`, because Rune's reduced-motion mode still runs `REDUCED_FADE` for presence changes.
3. **Icons ↔ List drops alpha to 75% (`192/255`):** Both `"icons-pane"` and `"list-pane"` span `999 × 692` pt. Their opaque surfaces (`bg_deep` pane header + `bg_base` body) cross-fade at complementary opacities $p$ and $1 - p$ over `#00000000`. Under Porter-Duff `source-over` blending with zero backdrop alpha:
   $$\alpha_{\text{out}}(p) = p + (1 - p)(1 - p) = 1 - p + p^2$$
   At midpoint ($p = 0.5$, `t = +66.7 ms`), viewport alpha reaches its minimum $0.75$ (`192/255`), exposing 25% of the desktop backdrop across the entire `999 × 692` pt area.
4. **Columns → Icons / List drops the right ~70% to `1.6%` / `7.1%` alpha:** While in Columns (with no open preview, 1 column of `300` pt), `columns-host` fills only `x = 201..501` (`300` pt), and `preview-slot` fills `x = 501..1200` (`699` pt, `preview_drawer/mod.rs:362-367`). On switching to Icons or List:
   - `preview::layout::arrangement` (`layout.rs:14-23`) switches from `Arrangement::Columns(_)` to `Arrangement::Icons` / `Arrangement::List`.
   - `compute_slot_width` (`preview_drawer/mod.rs:495-509`) immediately returns `0.0`. Because `"preview-slot"` keeps the same key and has no width `.motion(...)`, it snaps in 1 frame from `w = 699` to `w = 0`, vacating `x = 501..1200` immediately.
   - `preview-files` expands to `w = 999` (`fill = #00000000`), while exiting `columns-host` remains frozen at its old `300` pt rect (`x = 201..501`).
   - Over `x = 501..1200`, only the incoming `icons-pane` or `list-pane` draws at opacity $p$: `0.017` (`4/255`, `1.6%`) on the commit frame and `0.070` (`18/255`, `7.1%`) at `+16.7 ms`. Even with `transparency_enabled = true` (`85%` rest opacity), this plunges the right `699` px to `1.6%` / `5.9%` alpha.

### Contrasting Working Code Paths & Related Callers

- **Working path — Icons/List → Columns (`crates/strata-components/src/columns/state.rs:571-583`):** When switching *to* Columns, `shell::show_view` replays the browser snapshot into `Columns::apply`, which calls `ColumnsState::replace(...)`. Line 583 explicitly calls `tx.instant();` (*"Old columns go at once, new ones come in at once"*), snapping the entire commit with zero presence cross-fade. Consequently, Icons/List → Columns stays `255/255` opaque on every frame — creating an unintended asymmetry where switching *to* Columns snaps cleanly while switching *from* Columns or between Icons and List cross-fades through a transparent hole.
- **Same window pipeline in the portal file chooser:** `crates/strata-app/src/host/chooser_window.rs:35,42` reuses `shell::view` with `WindowOptions { transparent: true, .. }`, and `browser/view-modes` supports `Ctrl+1`/`2`/`3` inside the chooser, so the chooser exhibits the exact same flash.
- **Sister defects sharing the unfilled-ancestor root cause (fix together or keep aligned):**
  - **ISSUE-008 (`crates/strata-components/src/sidebar/build.rs:140-147`):** Reopening the sidebar Hidden → Full interpolates `#sidebar` fill from `#00000000` (omitted in the `Step::Hidden` early return) to `bg_deep` over unfilled `body-beside`/`window-frame`, producing an ~84% transparent hole (`alpha = 41/255`).
  - **ISSUE-009 (`crates/strata-app/src/shell/chrome.rs:592-608`):** Switching tabs cross-fades `tab-<id>` inside unfilled `window-frame` (`header/frame.rs:15-16`), dipping the entire window below the tab strip to `alpha ≈ 191–206/255`.

### Why Existing Tests Missed It

- **Unit/integration tests (`crates/strata-app/src/appearance/tests.rs`, `crates/strata-app/src/shell/tests.rs`, `crates/strata-app/src/shell/chrome/tests.rs:88-117`):** Every view-switch test calls `idle(&mut host)` after `shell::show_view` and inspects logical state or settled AccessKit trees (`shown(host)`, `browser_mode`, selection/focus). None step mid-transition frames or inspect rendered RGBA alpha.
- **Transparency unit tests (`crates/strata-kit/src/transparency/tests.rs`):** Only verify `Transparency::resolve` and `apply` token math on `Look`, never composited swapchain pixels during transitions.
- **QA scenarios (`tests/qa/scenarios/view_switching/*.jsonl`, e.g., `appearance-menu-switches-view.jsonl`, `shortcut-round-trip-keeps-selection.jsonl`, `switching-keeps-directory-and-sort.jsonl`):** Operate over AccessKit queries after `wait` settles and do not sample intermediate animation frame pixels.

## Suggested Fix Direction

Use a two-layer fix that preserves single-pass surface transparency when `transparency_enabled = true` while guaranteeing `100%` opacity when `transparency_enabled = false` AND eliminating the translucent plunge even when `transparency_enabled = true`:

1. **Layer 1 — Opaque window & files-area backing when `!look.transparency.enabled` (systemic guard shared with ISSUE-008 and ISSUE-009):**
   - When `look.transparency.enabled == false`, every surface token has `alpha = 1.0`, so painting an opaque `bg_base` backdrop on an ancestor produces **zero** double-compositing artifact (`opaque over opaque == opaque`).
   - In `crates/strata-components/src/header/frame.rs:15-19` (`header::frame`, key `"window-frame"`), conditionally paint `.fill(look.kit.c.bg_base)` when `!look.transparency.enabled`.
   - Likewise, in `crates/strata-app/src/shell/chrome.rs:552-554`, change `if files.is_none()` to `if files.is_none() || !app.look.transparency.enabled` so `body-files` is backed by `bg_base` whenever transparency is off, and stays unfilled (`#00000000`) whenever `app.look.transparency.enabled` is true (preserving single-pass variable transparency per `docs/planned-features.md:33`).
   - This immediately guarantees no swapchain hole (`alpha < 255`) can ever open anywhere inside an opaque window during view switches, sidebar disclosures (**ISSUE-008**), or tab switches (**ISSUE-009**).

2. **Layer 2 — Eliminate the view-switch presence cross-fade inside `preview-files` (fixes `transparency_enabled = true`, `reduce_motion = true`, and Columns/Icons/List symmetry):**
   - Attach `.instant_changes()` to `preview-files` (`crates/strata-components/src/preview_drawer/mod.rs:412-417`), or `.transition(Transition::none())` on the view roots (`columns-host` in `crates/strata-app/src/columns/part.rs:44-51` and `{view}-pane` in `crates/strata-app/src/single/mod.rs:381-388`).
   - **Why prefer `.instant_changes()` on `preview-files` / `Transition::none()` on view roots over `tx.instant()` in `shell::show_view`:**
     - It makes all 6 view transitions symmetric with Icons/List → Columns (which already snaps via `ColumnsState::replace`'s `tx.instant()`).
     - Unlike calling `tx.instant()` in `shell::show_view`, scoping the snap to `preview-files` or the view roots does **not** snap unrelated animations triggered on the same commit (such as the Appearance popover closing when a user clicks Icons/List in the Appearance menu).
     - When `transparency_enabled = true`, eliminating the cross-fade prevents the right `699` px from plunging from `85%` to `1.6%` alpha on Columns → Icons/List and prevents `85%`-over-`85%` mid-fade alpha dips (`85% → 67.5%`) on Icons ↔ List.
   - **Pitfall to check if using `.instant_changes()` on `preview-files`:** Verify in `rune` whether `.instant_changes()` suppresses only direct-child presence transitions on `preview-files` or cascades to descendants (such as Columns' own slide-in child-column animation in `crates/strata-components/src/columns/column.rs:142-160`). If `.instant_changes()` cascades to descendant column slides, prefer `.transition(Transition::none())` directly on `"columns-host"` and `"{view}-pane"` (and verify `preview-slot` stays synced with zero flash).

3. **Invariants & edge cases to preserve:**
   - **Variable surface transparency (`transparency_enabled = true`):** At rest, `window-frame` and `body-files` (when `files.is_some()`) MUST remain unfilled (`#00000000`) so `bg_base` (`background_percent`) and `bg_deep` (`raised_percent`) paint once without double-compositing; verify live toggling `transparency_enabled` false ↔ true in Settings updates `window-frame` and `body-files` immediately without restart.
   - **Columns child-column motion:** Opening/closing deeper Miller columns inside Columns view must retain its `Entrance::Slide` / fade motion (`columns/column.rs:142-160`).
   - **Preview drawer slide-out:** Closing an open preview drawer (`Space` / close button) must keep its `slide_exit` transition (`preview_drawer/mod.rs:525-534`) without flashing transparent on opaque windows.
   - **Portal file chooser (`chooser_window.rs`):** Benefits automatically since it uses `shell::view` and `header::frame`.
   - **`reduce_motion = true`:** Both opaque and transparent windows remain free of translucent flashes.

## Recommended Verification & Regression Tests

- **Unit / integration Rust test(s):**
  - Extend `crates/strata-app/src/shell/chrome/tests.rs` (or `crates/strata-app/src/appearance/tests.rs`) with a behavioral test driving `Offscreen` (`transparent: true` runtime, matching production) across Columns → Icons → List → Icons → Columns with `transparency_enabled = false`, advancing frame-by-frame (`+16.67 ms`) without calling `idle()` first, and verifying:
    1. When `transparency_enabled = false`, `"window-frame"` / `"body-files"` carries an opaque `bg_base` fill (`a == 1.0`), and no view-pane root enters/exits at partial opacity during view switches.
    2. When `transparency_enabled = true`, `"window-frame"` and `"body-files"` carry `Color::TRANSPARENT` (no double-compositing regression) and switching Columns → Icons / List does not leave an exiting/entering cross-fade opacity `< 1.0` on `"columns-host"` / `"icons-pane"` / `"list-pane"`.
  - Run: `mise run test shell::chrome::tests` and `mise run test appearance::tests` and `mise run test preview_drawer::tests` and `mise run test transparency::tests`.
- **QA scenario check:**
  - `./scripts/qa.sh view_switching/appearance-menu-switches-view`
  - `./scripts/qa.sh view_switching/shortcut-round-trip-keeps-selection`
  - `./scripts/qa.sh view_switching/switching-keeps-directory-and-sort`
- **Visual / interactive check (`./scripts/rune-tool.sh`):**
  - Re-run the exact Commands above (`repro-07.json`, `repro-07-col2list.json`, `repro-07-rm`, `repro-07-trans`) and assert:
    - With `transparency_enabled = false` (both `reduce_motion = false` and `reduce_motion = true`): `min(alpha)` across `(201, 36, 1199, 728)` is **`255/255`** on **all 144 frames** across Columns → Icons → List → Icons → Columns and Columns → List.
    - With `transparency_enabled = true` (`background_percent = 15`, `raised_percent = 10`): at-rest `bg_base` alpha stays `217/255` (`85%`, confirming no double-compositing) and `bg_deep` alpha stays `230/255` (`90%`), with zero frames dropping below `217/255` during view switches.
