# ISSUE-011: Preview divider drag caption ("Preview panel minimum width") stretches full width across top document content

- **Status:** Open
- **Severity:** P2
- **Category:** Product bug
- **Area / Feature node(s):** `preview/preview-panel/layout`
- **Reproduced at:** `strata-next` @ `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`
- **Reproduction tools:** `./scripts/rune-tool.sh`
- **Origin QA sweep:** `09-preview`

## Summary

While pointer-dragging the preview drawer divider (`preview-grip`), the `"Preview panel minimum width"` caption (`preview-minimum-outline-caption`) stretches across the entire width of the dashed minimum-width outline (`width - 12 pt`) instead of sizing tightly to its text like the hover caption (`preview-divider-caption`, `190.2 pt`). Because the caption uses an opaque accent fill (`Look::resize_caption()`), it renders as a full-width solid accent banner across the top of the preview body, cutting directly across document headings and top content in both dark and light themes across Columns, List, Icons, and the file chooser.

## Reproduction

### Preconditions & Setup

- Pinned QA container (`./scripts/rune-tool.sh`), viewport `1200x760` @ `scale 2`, default dark and light themes, animations enabled.
- Fixture folder containing a single Markdown file (`guide.md`) with a top-level heading (`# Strata Document Preview`) at the start of the preview body.
- Reproduces in Columns (`browser_mode=columns`), List (`browser_mode=list`), Icons (`browser_mode=icons`), and the file chooser (all share `strata_components::preview_drawer::divider::overlays`).

### Exact Commands

```sh
mkdir -p target/rune-tool/repro-11

TREE_JSON='{"guide.md":"# Strata Document Preview\n\nA sample Markdown document with a heading at the top of the preview body.\n\n> Quoted note for preview rendering.\n\n- Bullet one\n- Bullet two\n"}'

# 1. Script: open preview via Down + Space, press preview-grip, drag right to x=540, hold mid-drag
cat > target/rune-tool/repro-11/script-middrag.json <<'EOF'
[
  {"t": 0.1, "type": "key", "name": "Down"},
  {"t": 0.2, "type": "key", "name": " "},
  {"t": 0.6, "type": "down", "key": "preview-grip", "wait_s": 5.0},
  {"t": 0.7, "type": "move", "x": 540, "y": 380},
  {"t": 0.8, "type": "move", "x": 540, "y": 380}
]
EOF

# 2. Script: hover preview-grip past the 400 ms delay without pressing (working pill baseline)
cat > target/rune-tool/repro-11/script-hover.json <<'EOF'
[
  {"t": 0.1, "type": "key", "name": "Down"},
  {"t": 0.2, "type": "key", "name": " "},
  {"t": 0.6, "type": "move", "key": "preview-grip", "wait_s": 5.0},
  {"t": 1.2, "type": "move", "key": "preview-grip"}
]
EOF

# 3. Script: List mode mid-drag
cat > target/rune-tool/repro-11/script-list-middrag.json <<'EOF'
[
  {"t": 0.1, "type": "key", "name": "Down"},
  {"t": 0.2, "type": "key", "name": " "},
  {"t": 0.8, "type": "down", "key": "preview-grip", "wait_s": 5.0},
  {"t": 0.9, "type": "move", "x": 660, "y": 380},
  {"t": 1.0, "type": "move", "x": 660, "y": 380}
]
EOF

# Columns mid-drag (dark @ 2x)
./scripts/rune-tool.sh \
  --pref browser_mode=columns \
  --tree "$TREE_JSON" \
  -- --theme dark --size 1200x760 --scale 2 \
  --script target/rune-tool/repro-11/script-middrag.json \
  --for 0.9 \
  --snap target/rune-tool/repro-11/columns-middrag-dark-2x.png \
  --tree target/rune-tool/repro-11/columns-middrag-dark.tree.json

# Columns mid-drag (light @ 2x)
./scripts/rune-tool.sh \
  --pref browser_mode=columns \
  --tree "$TREE_JSON" \
  -- --theme light --size 1200x760 --scale 2 \
  --script target/rune-tool/repro-11/script-middrag.json \
  --for 0.9 \
  --snap target/rune-tool/repro-11/columns-middrag-light-2x.png \
  --tree target/rune-tool/repro-11/columns-middrag-light.tree.json

# Columns hover baseline (dark @ 2x)
./scripts/rune-tool.sh \
  --pref browser_mode=columns \
  --tree "$TREE_JSON" \
  -- --theme dark --size 1200x760 --scale 2 \
  --script target/rune-tool/repro-11/script-hover.json \
  --for 1.3 \
  --snap target/rune-tool/repro-11/columns-hover-dark-2x.png \
  --tree target/rune-tool/repro-11/columns-hover-dark.tree.json

# List mid-drag (dark @ 2x)
./scripts/rune-tool.sh \
  --pref browser_mode=list \
  --tree "$TREE_JSON" \
  -- --theme dark --size 1200x760 --scale 2 \
  --script target/rune-tool/repro-11/script-list-middrag.json \
  --for 1.1 \
  --snap target/rune-tool/repro-11/list-middrag-dark-2x.png \
  --tree target/rune-tool/repro-11/list-middrag-dark.tree.json
```

### Observed Output (Actual)

Element rects `[x, y, width, height]` (in window logical points) extracted from the live `--tree` JSON dumps:

| Capture | Element key | Role | Rect `[x, y, w, h]` | Fill | Width vs intrinsic (`190.2 pt`) |
| --- | --- | --- | --- | --- | --- |
| Columns hover (dark) | `preview-drawer` | `region` | `[502.0, 36.0, 698.0, 692.0]` | `#00000000` | — |
| Columns hover (dark) | `preview-divider-caption` | `tooltip` | `[512.0, 78.0, 190.2, 16.0]` | `#2cccebff` | `1.00×` (compact pill) |
| Columns mid-drag (dark) | `preview-minimum-outline` | `status` | `[537.0, 36.0, 663.0, 692.0]` | `#00000000` | — |
| Columns mid-drag (dark) | `preview-minimum-outline-caption` | `text` | `[543.0, 78.0, 651.0, 16.0]` | `#2cccebff` | `3.42×` (`663.0 - 2×6.0`) |
| Columns mid-drag (light) | `preview-minimum-outline` | `status` | `[537.0, 36.0, 663.0, 692.0]` | `#00000000` | — |
| Columns mid-drag (light) | `preview-minimum-outline-caption` | `text` | `[543.0, 78.0, 651.0, 16.0]` | `#6a9fb5ff` | `3.42×` (`663.0 - 2×6.0`) |
| List mid-drag (dark) | `preview-minimum-outline` | `status` | `[657.0, 36.0, 543.0, 692.0]` | `#00000000` | — |
| List mid-drag (dark) | `preview-minimum-outline-caption` | `text` | `[663.0, 78.0, 531.0, 16.0]` | `#2cccebff` | `2.79×` (`543.0 - 2×6.0`) |

At initial press before horizontal pointer motion (`dx = 0`, full Columns slot width `698.0 pt`), the outline is `[502.0, 36.0, 698.0, 692.0]` and the caption stretches to `[508.0, 78.0, 686.0, 16.0]` (`698.0 - 2 * 6.0 = 686.0 pt`, `3.61×` intrinsic width, matching the original sweep trace in `~/.cache/strata-qa/fa1f933b/evidence/09-preview/resize-trace.jsonl`).

Visual inspection of the 2× PNG captures:
- **Columns hover (`columns-hover-dark-2x.png`):** `preview-divider-caption` renders as a compact cyan rounded pill (`190.2 × 16.0 pt`, `#2cccebff`) aligned to the left side of the preview body (`x = 512.0..702.2`, `y = 78.0..94.0`), tightly hugging `"Preview panel minimum width"`.
- **Columns mid-drag dark (`columns-middrag-dark-2x.png`) & light (`columns-middrag-light-2x.png`):** `preview-minimum-outline-caption` stretches into a solid full-width accent banner (`#2cccebff` dark / `#6a9fb5ff` light) from `x = 543.0` all the way to `x = 1194.0` (6 pt from the right edge of the window), with `"Preview panel minimum width"` left-aligned inside a `~461 pt` empty colored bar. Because the rendered H1 text node (`"Strata Document Preview"`) sits at `[518.0, 84.0, 666.0, 30.0]` (`preview-document-u0` at `[502.0, 72.0, 698.0, 52.0]`), the stretched `y = 78.0..94.0` banner slices 10 pt into the upper half of the entire heading across the panel width.
- **List mid-drag dark (`list-middrag-dark-2x.png`):** Identical defect in List view: the cyan banner runs from `x = 663.0` to `x = 1194.0` (`531.0 pt` wide) directly across the top half of `"Strata Document Preview"` (`[673.0, 84.0, 511.0, 30.0]`).

### Expected Behavior

Per `docs/preview-panel-layout.md:86-90` and `98-100` (and feature map node `preview/preview-panel/layout`):
- Resting the pointer on the preview divider shows a compact pill caption **Preview panel minimum width**; starting a drag replaces the hover caption with the dashed minimum-width outline captioned **Preview panel minimum width** until release.
- `preview-minimum-outline-caption` should render as a compact rounded pill sized tightly to its text (`~190.2 × 16.0 pt` at default 13 pt font), matching `preview-divider-caption` and Columns' `width_caption`, rather than stretching to `width - 2 * look.space.sm` across the entire preview panel. When the outline is narrow (e.g., at the `300 pt` minimum with large `text_size` or long localized labels), the caption should clamp to `width - 2 * look.space.sm` and truncate cleanly rather than overflowing the dashed border.

## Root Cause Analysis

### Primary Code Locations

- `crates/strata-components/src/preview_drawer/divider.rs:187-211` (`overlays`) — builds `preview-minimum-outline` as a fixed-width `col().w(width)...px(look.space.sm)...child(caption("preview-minimum-outline-caption"))` without `.items_start()` (and without `.max_w(...)` / `.truncate()`).
- `crates/strata-components/src/preview_drawer/divider.rs:159-168` (`overlays`, `caption` closure) — builds the filled pill `text(...)` with `.px(look.space.sm).py(look.space.xxs).radius(...).fill(colors.fill)` and no explicit width or `.truncate()`.
- `crates/strata-kit/src/look.rs:73-81, 141-146` (`Space`, `Look::resize_caption`) — defines `look.space.sm = 6.0` and opaque accent fill `self.kit.c.bg_accent` / `self.kit.c.text_inverse`.
- Upstream Rune layout default (`rune-taffy/src/style/mod.rs:421-437`, `CompactStyle::rune_base`) — `rune::col()` sets `FlexDirection::Column` with `align_items = AlignItems::NORMAL`, which flexbox resolves to `stretch` on the horizontal cross axis.

### Causal Chain

1. User presses on `preview-grip` (`crates/strata-components/src/preview_drawer/divider.rs:87-99`), setting `st.dragging = true`, `st.hint = false`, and updating `st.manual_width` on `Phase::Move`.
2. `PreviewDrawer::build` (`crates/strata-components/src/preview_drawer/mod.rs:421-441`) computes `top_clearance` from `preview-body` relative to `preview-split` (`36.0 pt` when the find bar is closed) and appends `divider::overlays(...)` to `preview-split`.
3. In `divider::overlays` (`crates/strata-components/src/preview_drawer/divider.rs:187-211`), the `if st.dragging` branch constructs the dashed outline container:

```rust
    if st.dragging {
        let width = value(st, layout.solved, layout.columns).min(layout.available);
        out.push(
            col()
                .key("preview-minimum-outline")
                .role("status")
                .label(shared.labels.divider.clone())
                .absolute((layout.available - width).max(0.0), 0.0)
                .w(width)
                .h_full()
                .border(1.0, k.c.border_strong)
                .border_dash(4.0, 4.0)
                .pt(caption_y)
                .px(look.space.sm)
                .pb(look.space.sm)
                .paint_order(1)
                .transition(if shared.animations {
                    Transition::opacity()
                } else {
                    Transition::none()
                })
                .child(caption("preview-minimum-outline-caption")),
        );
    }
```

4. `col()` creates a `FlexDirection::Column` container with default `align_items = Normal` (CSS/Taffy flexbox `stretch` along the cross axis) and an explicit width `.w(width)` (`663.0 pt` in the Columns mid-drag run, `698.0 pt` at initial press, `543.0 pt` in List) plus horizontal padding `.px(look.space.sm)` (`6.0 pt` each side).
5. Its child `caption("preview-minimum-outline-caption")` is a `text(...)` element with `width: auto` and an opaque `.fill(colors.fill)` (`k.c.bg_accent`).
6. Taffy stretches the auto-width cross-axis child to fill the container's inner width: `width - 2 * look.space.sm` (`663.0 - 12.0 = 651.0 pt` in Columns mid-drag; `698.0 - 12.0 = 686.0 pt` at full Columns width; `543.0 - 12.0 = 531.0 pt` in List).
7. Rune paints the stretched element's solid accent rounded rect across the entire width of the preview outline at `y = split_y + top_clearance + look.space.sm` (`78.0..94.0 pt`) with `.paint_order(1)`, directly on top of the preview body's top content (`preview-document-u0` heading at `y = 84.0..114.0 pt`).

### Contrasting Working Code Paths & Related Callers

- **Hover caption in the same function (`crates/strata-components/src/preview_drawer/divider.rs:171-186`):** `preview-divider-caption` places `caption(...)` directly as an `.absolute(x, caption_y).max_w(max_w).inert()` child of `preview-split` without a fixed-width `col()` wrapper. Because it is out-of-flow with `width: auto`, Taffy shrinks it to its intrinsic text width (`190.2 × 16.0 pt`), clamped only when `max_w` is smaller.
- **Columns width caption (`crates/strata-components/src/columns/column.rs:119-140`, `width_caption`):** Uses `row().pin(None, Some(0.0), Some(EDGE_REACH + look.space.xs), None).h(tokens::header_height(look)).max_w(max_w).items_center().paint_order(2)` wrapping `text(label)...truncate()...fill(caption.fill)`. Because the parent is a `row()` with `.max_w(max_w)` (not a fixed-width `col()`), the text pill sizes to its intrinsic width on the main axis and truncates cleanly when constrained.
- **Audit of other overlays/captions in `crates/strata-components/src/`:**
  - `crates/strata-components/src/rename/editor.rs:252-282` (`message_el`): `col()` has no fixed `.w(...)`; sizes to content and wraps within anchor bounds.
  - `crates/strata-components/src/filter_bar/flash.rs:62-81` (`flash`): uses `row()`.
  - `crates/strata-components/src/collection/marquee/view.rs:36-45` (`band_view`): plain bordered `el()`, no caption child.
  - `crates/strata-components/src/sidebar/build.rs:736-780` (`grip`): divider grip only, no caption overlay.
  - **Result:** `preview-minimum-outline` in `crates/strata-components/src/preview_drawer/divider.rs:187-211` is the only overlay/outline caption in `strata-components` with this bug.
- **Callers affected (all share `PreviewDrawer::build` → `divider::overlays`):**
  - `crates/strata-app/src/preview/mod.rs:696-726` (`wrap`) — Columns, Icons, List, and the file chooser.
  - `crates/strata-gallery/src/scenes/{c2,c9,c10,c11,c11b,c12,c14b}.rs` — gallery scenes mounting `PreviewDrawer`.

### Why Existing Tests Missed It

1. `crates/strata-components/src/preview_drawer/tests.rs:498-513` (`find_bar_responsive_focus_header_details_a11y_and_divider_caption`) hovers `preview-grip` and inspects only `preview-divider-caption` (verifying it clears `preview-header` and `preview-find-bar`). It never enters a pointer drag or inspects `preview-minimum-outline-caption`.
2. `crates/strata-components/src/preview_drawer/tests.rs:318-323` (`drawer_state_solver_focus_overlay_and_find_close_copy`) drags `preview-grip` from down through up and asserts only `rt.state.drawer.manual_width().is_some()` after release; it never checks the mid-drag overlay elements.
3. `tests/qa/scenarios/quick_preview/preview-boundary-resizes-grabbed-side.jsonl:14` checks mid-drag via `{"wait":{"present":{"role":"label","name":"Preview panel minimum width"}}}`, which asserts only accessibility presence and passes regardless of rendered pill width.
4. `crates/strata-components/src/columns/tests/drawn.rs:356-376` (`cursor_ring_resize_caption_and_parent_pulse`) checks only the column resize caption (`{col}-width-caption`), which uses `row()`.

## Suggested Fix Direction

Keep the fix minimal and self-contained inside `crates/strata-components/src/preview_drawer/divider.rs` (no `strata-app` or `strata-kit` token changes needed):

- **Add `.items_start()` to `preview-minimum-outline` (`crates/strata-components/src/preview_drawer/divider.rs:190-210`):**
  - Prevents the fixed-width `col().w(width)` from cross-axis stretching `preview-minimum-outline-caption`, so the pill shrinks to its intrinsic text width (`190.2 pt` at default 13 pt font), matching `preview-divider-caption`.
- **Clamp and truncate for narrow outlines, large text sizes, and long localizations:**
  - Add `.truncate()` inside the shared `caption` closure (`divider.rs:159-168`), matching `columns/column.rs:133`.
  - Pass `.max_w((width - 2.0 * look.space.sm).max(0.0))` on `caption("preview-minimum-outline-caption")` (mirroring `preview-divider-caption`'s `.max_w(max_w)` on line 181). Several of Strata's 13 locales have substantially longer translations of `"Preview panel minimum width"` (e.g., Italian 42 chars `"Larghezza minima del riquadro di anteprima"`, Russian 39 chars, Vietnamese 39 chars, Spanish 38 chars); at `manual_min = 300.0 pt` or `text_size = 24..28`, without `.max_w(...)` + `.truncate()`, an `.items_start()` pill could overflow the dashed outline's right border.
- **Invariants & edge cases to preserve:**
  - **Columns / Icons / List / file chooser parity:** All four go through `divider::overlays`, so fixing `divider.rs` fixes every view and the file chooser at once.
  - **Transparency on vs off & themes:** `Look::resize_caption()` tokens (`colors.fill`, `colors.ink`) stay unchanged and continue updating live across dark/light, custom, Omarchy, and transparent themes.
  - **`reduce_motion` (`animations: false`) on vs off:** Preserve `Transition::opacity()` vs `Transition::none()` on `preview-minimum-outline` (lines 204-208).
  - **Find bar clearance:** Keep `.pt(caption_y)` unchanged so `preview-minimum-outline-caption` stays below `preview-header` and `preview-find-bar` when Find in preview is open.
  - **Accessibility:** Keep `.role("status")` and `.label(shared.labels.divider.clone())` on `preview-minimum-outline` and the text content on `preview-minimum-outline-caption` so `preview-boundary-resizes-grabbed-side.jsonl` continues to match.
- **Pitfall to watch out for:**
  - Do not remove `.w(width)` from `preview-minimum-outline`; the container itself must span the full proposed minimum width so its dashed `.border(1.0, k.c.border_strong).border_dash(4.0, 4.0)` outlines the exact minimum width from pointer to right edge. Only its cross-axis alignment (`.items_start()`) and the caption's `.max_w(...)` / `.truncate()` should change.
  - Optional consistency check: `preview-divider-caption` calls `.inert()` (line 183) while `preview-minimum-outline` does not; adding `.inert()` to `preview-minimum-outline` guarantees the overlay never intercepts pointer hits even during fade-out transitions, without affecting its accessibility `status` role.

## Recommended Verification & Regression Tests

- **Unit / integration Rust test(s):**
  - Extend `find_bar_responsive_focus_header_details_a11y_and_divider_caption` in `crates/strata-components/src/preview_drawer/tests.rs` (after the existing hover check at lines 498-513) with a mid-drag assertion that avoids hardcoded pixel constants (respecting `AGENTS.md` and `docs/preview-panel-layout.md`):
    1. After measuring `hover_caption = active_el(&rt, "preview-divider-caption").rect`, press `pointer_down` on `preview-grip` and `pointer_move` horizontally while holding the button down.
    2. Assert `preview-minimum-outline-caption` is present, its width matches `hover_caption[2]` (e.g., `(drag_caption[2] - hover_caption[2]).abs() < 1.0`, proving it no longer stretches to `outline[2] - 2*px`), it stays inside `preview-minimum-outline` horizontally (`drag_caption[0] >= outline[0]` and `drag_caption[0] + drag_caption[2] <= outline[0] + outline[2]`), and it still clears `preview-header` and `preview-find-bar`.
    3. Optionally repeat with a narrow `300.0 pt` width and large `text_size: 24` to verify the caption clamps within `preview-minimum-outline` without overflowing its right border.
  - Run: `mise run test preview_drawer::`
- **QA scenario:**
  - Run `./scripts/qa.sh preview-boundary-resizes-grabbed-side` (all 3 variants: `column`, `preview-on-line`, `preview-inside`) to verify the `status` / caption accessibility contract and drag behavior remain intact.
- **Visual / interactive check:**
  - Re-run the `./scripts/rune-tool.sh` commands in the Reproduction section for Columns (dark & light @ 2x) and List (dark @ 2x), inspect the PNGs, and verify in the `--tree` JSON that `preview-minimum-outline-caption` has width `~190.2 pt` (matching `preview-divider-caption`) instead of `651.0 pt` / `686.0 pt` / `531.0 pt`, with the `"Strata Document Preview"` heading unobstructed to the right of the compact pill.
