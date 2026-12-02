# ISSUE-014: Fix unscaled Columns/List row icons, overflowing breadcrumb scrollbar/left-clipping, and Columns width overflow at extreme `text_size` and narrow headers

- **Status:** Open
- **Severity:** P2
- **Category:** Product bug
- **Area / Feature node(s):** `browser/view-modes/text-size`, `app/window`, `browser/navigation/location-bar`
- **Reproduced at:** `strata-next` @ `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`
- **Reproduction tools:** `./scripts/rune-tool.sh`
- **Origin QA sweep:** `03-browser-2` & `01-app`

## Summary

At extreme interface text sizes (`text_size = 48` and `text_size = 8`) and narrow viewports (`420×360` at `text_size = 14`), three related scaling/layout defects break visual legibility and hit-testing:

1. **Unscaled Columns & List row icons:** File and folder row icons stay hardcoded at `17.0 px` (Columns) and `18.0 px` (List) while toolbar, header, and sidebar icons scale with `look.icon_size.md` (`10.0 px` at `text_size = 8`, `59.0 px` at `text_size = 48`), contradicting `docs/preferences.md:304` and desynchronizing icon geometry from List/Columns hit-test, tooltip, and autofit math that already uses `look.icon_size.md`.
2. **Breadcrumb scrollbar divider overlap & leading-character left-clipping:** `LocationBar` anchors its horizontal scrollbar below the location box by `+cx.band()` (`+4.0 px`), causing the `4.0 px` trough/thumb to paint outside `location` and directly over the header's `1 px` bottom divider (`y = 96..97` at `text_size = 48`, flush against `y = 35..36` at `text_size = 14` on `420×360`). Simultaneously, pinning `scroll_to_x(..., f32::MAX)` reserves `105 px` of blank right-hand space (`89 px` invisible `location-copy` button + `16 px` trailing spacer) and only elides crumbs at a fixed `CRUMB_CHARS = 32`, pushing the leading characters of the current breadcrumb off the left edge under the `16 px` edge fade.
3. **Columns root column width overflow & header/badge clipping:** `columns::width::drawn` scales the `300.0 px` minimum floor linearly to `1107.70 px` at `text_size = 48`, and both `publish_column_width_cap` and `ColumnsState::drawn_width` / `narrow_to_cap` refuse to narrow a column below that scaled `STANDARD` floor even when the `columns-strip` viewport is only `999.0 px` wide (on a `1200×760` window), clipping `Filter this pane` completely off-screen, partially clipping `Choose sort field`, and cutting `No items` badges mid-word (`No ite|`).

## Reproduction

### Preconditions & Setup

- Clean `strata-next` checkout at `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0` with pinned QA container image.
- Default `./scripts/rune-tool.sh` fixture (`tests/fixtures/harness.json`, containing empty folder `archive`, folders `documents` / `pictures`, and files `readme.md` / `todo.txt` inside `/tmp/strata-rune-fixture-XXXXXX`).
- Dark theme (`--theme dark`), default frame density (Compact, `inset = 0`), default `columns_show_sizes = true`, default `scrollbar_expand_on_hover = true` (`scrollbar_hover_width = 8`).

### Exact Commands

```sh
# 1. Columns at text_size=48 (1200x760) — --frames 15 lets async folder counts populate "No items" badges
./scripts/rune-tool.sh --pref text_size=48 --pref browser_mode=columns -- \
  --size 1200x760 --theme dark --frames 15 --settle \
  --snap target/rune-tool/repro14-text48-columns-settled.png \
  --tree target/rune-tool/repro14-text48-columns-settled.json

# 2. List at text_size=48 (1200x760)
./scripts/rune-tool.sh --pref text_size=48 --pref browser_mode=list -- \
  --size 1200x760 --theme dark --settle \
  --snap target/rune-tool/repro14-text48-list.png \
  --tree target/rune-tool/repro14-text48-list.json

# 3. Columns at text_size=8 (1200x760) — shows hardcoded 17 px row icons oversized vs 10 px chrome icons
./scripts/rune-tool.sh --pref text_size=8 --pref browser_mode=columns -- \
  --size 1200x760 --theme dark --settle \
  --snap target/rune-tool/repro14-text8-columns.png \
  --tree target/rune-tool/repro14-text8-columns.json

# 4. Narrow 420x360 at text_size=14 — shows breadcrumb overflow scrollbar below location bar
./scripts/rune-tool.sh --pref text_size=14 --pref browser_mode=columns -- \
  --size 420x360 --theme dark --settle \
  --snap target/rune-tool/repro14-text14-narrow.png \
  --tree target/rune-tool/repro14-text14-narrow.json
```

### Observed Output (Actual)

All four captures exited `0` with `warnings: []`.

#### Sub-defect 1 — Hardcoded `17.0 px` / `18.0 px` row icons vs scaled `look.icon_size.md`

| Run | `header-sidebar-toggle/icon` | `sidebar-place-home/icon` | `columns-refresh-0/icon` | `row-1/.../icon` & `glyph` (folder) | `row-5/.../icon` & `glyph` (file) |
| --- | --- | --- | --- | --- | --- |
| `text_size=48`, Columns (`1200×760`) | `[19.00, 19.00, 59.00, 59.00]` | `[8.00, 116.00, 59.00, 59.00]` | `[963.70, 116.00, 59.00, 59.00]` | **`[210.00, 219.00, 17.00, 17.00]`** | **`[210.00, 420.00, 17.00, 17.00]`** |
| `text_size=48`, List (`1200×760`) | `[19.00, 19.00, 59.00, 59.00]` | `[8.00, 116.00, 59.00, 59.00]` | N/A (pane icons `59.00×59.00`) | **`[210.00, 285.50, 18.00, 18.00]`** | **`[210.00, 486.50, 18.00, 18.00]`** |
| `text_size=8`, Columns (`1200×760`) | `[6.50, 13.00, 10.00, 10.00]` | `[8.00, 42.50, 10.00, 10.00]` | `[324.12, 49.00, 10.00, 10.00]` | **`[210.00, 76.50, 17.00, 17.00]`** | **`[210.00, 154.50, 17.00, 17.00]`** |
| `text_size=14`, Columns (`420×360`) | `[8.50, 9.50, 17.00, 17.00]` | `[8.00, 44.50, 17.00, 17.00]` | `[252.58, 45.50, 17.00, 17.00]` | `[42.00, 76.50, 17.00, 17.00]` | `[42.00, 154.50, 17.00, 17.00]` |

Visual inspection confirms:
- At `text_size = 48` (Columns and List), folder/file icons appear as tiny `17–18 px` dots beside `48 px` entry labels (`67.0 px` row height) and `59 px` sidebar/header icons.
- At `text_size = 8` (Columns), folder/file icons remain `17×17 px` — nearly double the `10×10 px` sidebar and header icons and towering over the `8 px` labels.

#### Sub-defect 2 — Overflowing breadcrumb scrollbar over header bottom divider & left-clipping

Exact rects from `repro14-text48-columns-settled.json` (`1200×760`, `text_size = 48`, identical header in `repro14-text48-list.json`):
- `header`: `rect=[0.00, 0.00, 1200.00, 97.00]`, bottom `1 px` divider at logical `y = 96..97`
- `location` / `location-crumbs`: `rect=[97.00, 4.00, 472.00, 89.00]` (`right = 569.00`, `bottom = 93.00`)
- `location-trail-1`: `rect=[-458.82, 4.00, 1027.82, 89.00]` (`right = 569.00`)
- `location-current`: `rect=[-292.80, 4.00, 756.80, 89.00]` (`right = 464.00`, left-clipped by `389.80 px` past `location-crumbs` left `x = 97.00`)
- `location-copy`: `rect=[464.00, 4.00, 89.00, 89.00]`, **`opacity = 0.0`** (blank space)
- `location-crumbs-space`: `rect=[553.00, 4.00, 16.00, 89.00]` (blank space; total empty right space = `105.00 px`)
- `location-crumbs-bar`: `rect=[97.00, 89.00, 472.00, 8.00]`, `opacity = 1.0`
- `location-crumbs-bar/trough`: `rect=[97.00, 93.00, 472.00, 4.00]`, `fill=#123d5240`, `opacity = 1.0`
- `location-crumbs-bar/trough/thumb`: `rect=[352.25, 93.00, 216.75, 4.00]`, `fill=#2cccebff`, `opacity = 1.0`, **`bottom = 97.00`**

Exact 2× PNG pixel readings from `repro14-text48-columns-settled.png` (`2400×1520`):
- At `x = 700` (outside thumb): logical `y = 95` is header background `rgba(6, 26, 41, 255)`, logical `y = 96` is the header bottom divider `rgba(13, 47, 66, 255)`, and logical `y = 97..99` is `columns-col-1-indicator` `rgba(44, 204, 235, 255)`.
- At `x = 400` (inside thumb): logical `y = 93..96` is `rgba(44, 204, 235, 255)` (`#2cccebff`), completely overwriting the header bottom divider at `y = 96` and merging visually with the `y = 97..99` active-column top indicator into a single `7 px` cyan bar.
- Visually, the breadcrumb renders `ixture-nwAe8v` with the leading `i` faded/clipped on the left next to the sidebar toggle while `105 px` of empty dark background sits to the right before the `+` button. (For shorter names like `media-fixture` in `03-browser-2`, reserving `105 px` for the invisible copy button + spacer alone pushes the leading `m` off the left edge, rendering `nedia-fixture`.)

Exact rects & pixel readings from `repro14-text14-narrow.json` / `.png` (`420×360`, `text_size = 14`, 2× `840×720`):
- `header`: `rect=[0.00, 0.00, 420.00, 36.00]` (bottom `1 px` divider at logical `y = 35` = `rgba(13, 47, 66, 255)`)
- `location` / `location-crumbs`: `rect=[34.00, 5.00, 195.00, 26.00]` (`bottom = 31.00`)
- `location-current`: `rect=[-39.41, 5.00, 226.41, 26.00]` (`right = 187.00`), followed by invisible `location-copy` (`w = 26.00`, `opacity = 0.0`) + `location-crumbs-space` (`w = 16.00`) = `42.00 px` of blank right space, clipping the breadcrumb to `une-fixture-jH3TP5`.
- `location-crumbs-bar/trough/thumb`: `rect=[114.61, 31.00, 114.39, 4.00]`, `opacity = 1.0`, painting `rgba(44, 204, 235, 255)` across logical `y = 31..34` completely below `location` (`bottom = 31.00`) and sitting directly flush with the `y = 35` header divider (`y = 36..38` active column indicator immediately below).

#### Sub-defect 3 — Columns root column width exceeds viewport, clipping header buttons & badges

Exact rects from `repro14-text48-columns-settled.json` (`1200×760`, `text_size = 48`):
- `sidebar`: `rect=[0.00, 97.00, 201.00, 566.00]`
- `body-files` / `columns-strip`: `rect=[201.00, 97.00, 999.00, 566.00]` (`right = 1200.00`)
- `columns-slot-1` / `columns-col-1` / `columns-col-1-header`: `rect=[201.00, 97.00, 1107.70, 566.00]` (`right = 1308.70`, exceeding the `999.00 px` strip viewport by **`108.70 px`**)
- `columns-sort-0` ("Choose sort field"): `rect=[1126.70, 101.00, 89.00, 89.00]` (`right = 1215.70` > `1200.00`; icon `right = 1200.70`, partially clipped at viewport edge)
- `columns-filter-0` ("Filter this pane"): `rect=[1215.70, 101.00, 89.00, 89.00]` (`right = 1304.70`, **100% clipped off the right edge**)
- `row-1/.../badge` (`"No items"` on selected empty folder `archive`): `rect=[1040.73, 197.00, 208.96, 61.00]` (`right = 1249.69` > `1200.00`, visually clipped mid-word as `No ite|` at `x = 1200`)
- `columns-col-1-bar/trough`: `rect=[1298.70, 199.00, 4.00, 0.00]` (vertical scrollbar also sits `98.70 px` off-screen)

### Expected Behavior

- **Row icons (`browser/view-modes/text-size`, `docs/preferences.md:304`):** *"Toolbar and row icons scale with the text size; Icons thumbnail size and preview zoom do not."* / *"Toolbar/row icons and initial column widths follow typography."* Columns and List file/folder row icons (and their requested thumbnail decode step) must scale with `look.icon_size.md` (capped safely to row height as needed), matching toolbar, column-header, and sidebar icons (`10 px` at `text_size = 8`, `59 px` at `text_size = 48`).
- **Location bar breadcrumbs (`app/window`, `browser/navigation/location-bar`):** The horizontal overflow scrollbar must never paint over the header's bottom divider or outside the header's safe content band, and the current breadcrumb must remain legible without clipping its leading character while large invisible trailing space (`location-copy` at `opacity = 0`) sits empty on the right.
- **Columns root width (`app/window`, `browser/view-modes/columns`):** A column's effective minimum/initial width must not exceed the available strip viewport width (`999 px` on a default `1200×760` window), keeping header controls (`Sort`, `Filter`), row badges (`No items`), and vertical scrollbars visible inside the viewport at rest without forcing horizontal scroll for a single column.

## Root Cause Analysis

### Primary Code Locations

**Sub-defect 1 (Unscaled row icons):**
- `crates/strata-app/src/columns/thumbs.rs:16,153-155,164-180` (`ROW_THUMBNAIL`, `Thumbs::step`, `Thumbs::icon`) — hardcodes `const ROW_THUMBNAIL: f32 = 17.0` for both `icon_slot(..., ROW_THUMBNAIL)` and `Step::for_tile(look, ROW_THUMBNAIL, ...)`.
- `crates/strata-app/src/list/thumbs.rs:15,47-49,56-67` (`ROW_THUMBNAIL`, `Thumbs::step`, `Thumbs::icon`) — hardcodes `const ROW_THUMBNAIL: f32 = 18.0` for both `icon_slot(..., ROW_THUMBNAIL)` and `Step::for_tile(look, ROW_THUMBNAIL, ...)`.
- `crates/strata-components/src/thumbnails/part.rs:78-91,128-188` (`icon_slot`, `From<IconSlot<S>> for Slot<S>`) — renders both `placeholder` glyph and `picture` thumbnail at the caller-supplied `points` square instead of reading `rcx.look.icon_size.md`.

**Sub-defect 2 (Breadcrumb scrollbar overlap & left-clipping):**
- `crates/strata-components/src/location_bar/crumbs.rs:128-139` (`crumbs::view`) — mounts `bar_el` via `crate::scroll::anchor(0.0, cx.band(), bar_el)` (`y = +4.0 px`) below a `col().h(cx.row())` whose child `strip` already supplies height `cx.row()` to `Bar::rects`.
- `crates/strata-components/src/scroll/bar/mod.rs:436-455` (`Inner::rects`) — positions a horizontal bar's bottom edge flush with `p.viewport[1]` (`across = width_across - edge - hit_band`, `trough` at `vis_offset = hit_band - vis_band`). Combined with `anchor(0.0, cx.band(), ...)`, the trough/thumb shifts below `location`'s bottom edge by `cx.band()` (`4.0 px`), landing at `y = 93..97` inside a `97 px` header whose bottom `1 px` (`y = 96..97`) is the header divider (`crates/strata-components/src/header/bar.rs:108-120`, `crates/strata-kit/src/density.rs:92-99`).
- `crates/strata-components/src/location_bar/crumbs.rs:66-82,99-105,236-281,284-328` (`crumbs::view`, `copy_path_button`, `current`) — unconditionally includes `copy_path_button` at full width `cx.row()` (`89 px` at `text_size = 48`) even when invisible (`rest = 0.0`) plus `location-crumbs-space` (`min_w = look.space.xl = 16 px`), then calls `tx.scroll_to_x(reveal_key, f32::MAX)` on initial layout and resize.
- `crates/strata-components/src/location_bar/data.rs:8,187-198` (`CRUMB_CHARS`, `elide_middle`) — elides only by fixed character count (`32`), never by rendered pixel width relative to viewport width.

**Sub-defect 3 (Columns width overflow & header/badge clipping):**
- `crates/strata-components/src/columns/width.rs:8,40-52` (`STANDARD`, `drawn`, `dragged`) — computes `drawn(base, scale) = base.max(STANDARD) * scale`, giving `300.0 * (48.0 / 13.0) = 1107.6923 px` at `text_size = 48`.
- `crates/strata-components/src/columns/state.rs:816-827,846-864` (`ColumnsState::drawn_width`, `ColumnsState::narrow_to_cap`) — enforces `floor = width::drawn(width::STANDARD, scale)` (`1107.70 px`) as a hard lower bound even when `self.cap` (`c.limit`) is smaller (`limit.max(floor)` and `cap.max(floor)`).
- `crates/strata-app/src/preview/layout.rs:90-103` (`publish_column_width_cap`) — floors the published cap itself at `standard`: `let cap = (split_width - reserved - shell::sidebar_held_back(app)).max(standard);`.

### Causal Chain

#### 1. Unscaled row icons in Columns and List

1. `strata_kit::typography::apply` (`crates/strata-kit/src/typography.rs:165-172`) scales `look.kit.ty`, `look.ty`, and `look.icon_size` (`sm: 12`, `md: 16`, `lg: 20`) by `factor = root_px / 13.0`, yielding `look.icon_size.md = 10.0` at `text_size = 8` and `59.0` at `text_size = 48`. `strata_kit::density::rows` (`crates/strata-kit/src/density.rs:101-115`) scales `look.row.list` and `look.row.columns` using `label.max(look.icon_size.md)` (`67.0 px` at `text_size = 48`).
2. `Collection`'s default icon renderer (`crates/strata-components/src/collection/element/row.rs:785-800`) draws icons at `look.icon_size.md`.
3. However, both `strata-app` views replace the default icon slot with `thumbnails::icon_slot`:
   - `crates/strata-app/src/columns/view.rs:187` -> `app.columns.thumbs.icon(&app.look, depth)` -> `icon_slot(shell::thumbnails, self.step(look), ROW_THUMBNAIL)` with `ROW_THUMBNAIL = 17.0`.
   - `crates/strata-app/src/list/view.rs:46,65` -> `app.list.thumbs.icon(&app.look)` -> `icon_slot(shell::thumbnails, self.step(look), ROW_THUMBNAIL)` with `ROW_THUMBNAIL = 18.0`.
4. `icon_slot` (`crates/strata-components/src/thumbnails/part.rs:162-186`) passes that fixed `points` to `placeholder(rcx, points, ...)` and `.w(points).h(points)`, ignoring `rcx.look.icon_size.md` completely. `Thumbs::step` also calls `Step::for_tile(look, ROW_THUMBNAIL, self.scale.get())`, locking decoded row thumbnail bitmaps to the `32 px` (1×) / `64 px` (2×) step regardless of `text_size`.
5. Meanwhile, `list_table/rows.rs:103,201-204`, `columns/badge.rs:145`, and `columns/fit.rs:50` all compute layout/hit-testing/tooltip/autofit geometry using `look.icon_size.md` (`59 px` at `text_size = 48`), causing an additional `41–42 px` mismatch between the drawn icon and List's `Region::Content` vs `Region::Name` hit zone and tooltip truncation threshold.

#### 2. Breadcrumb scrollbar divider overlap & leading-character left-clipping

1. `density::frame` (`crates/strata-kit/src/density.rs:92-99`) sets `control = (24.0 * factor).round()` and `bar = (control + 8.0).max(36.0)`. At Compact frame density (`inset = 0`) and any `text_size >= 15`, `header` height is `control + 8.0` (`97.0 px` at `text_size = 48`), with `.items_center()` placing `location` (`h = control = 89.0 px`) at `y = 4.0..93.0`, leaving only `4.0 px` below `location` — of which the bottom `1.0 px` (`y = 96..97`) is `header`'s `.border_sides([0.0, 0.0, 1.0, 0.0], ...)` divider (`header/bar.rs:117-120`).
2. `crumbs::view` (`crumbs.rs:128-139`) mounts `bar_el` via `crate::scroll::anchor(0.0, cx.band(), bar_el)` (`y = +4.0 px`) inside `col().h(cx.row())`.
3. `Bar::rects` (`scroll/bar/mod.rs:445-454`) lays out `band` at `across = strip_h - hit_band` (`89 - 8 = 81.0`, since `scrollbar_hover_width` defaults to `8.0` in `crates/strata-app/src/theme.rs:455-458` / `scrollbar_hover_width.rs:7`) and `trough`/`thumb` at `vis_offset = hit_band - vis_band` (`8 - 4 = 4.0` inside `band`). Adding the `anchor` y-offset (`+4.0`) places `trough`/`thumb` at `y = 4 + 4 + 81 + 4 = 93.0..97.0` — **directly on top of `header`'s `y = 96..97` bottom divider** (and at `text_size = 14`, `420×360`: `y = 5 + 4 + 18 + 4 = 31.0..35.0`, entirely outside `location` and flush against the `y = 35..36` divider).
4. On initial mount (`crumbs.rs:76-82`), `take_reveal()` triggers `tx.scroll_to_x(reveal_key, f32::MAX)`. That scroll jump from `0.0` to `555.82` fires `on_scroll_offset` -> `bar.follow(p)` -> `bar.reveal()` (`scroll/bar/mod.rs:526-528`), pulsing scrollbar opacity to `1.0` for `HOLD = 1.0 s` so the cyan thumb paints prominently across the bottom divider right after navigation/launch (and persistently on hover/drag or `BarMode::Always`).
5. Simultaneously, `scroll_to_x(..., f32::MAX)` aligns the right edge of `location-crumbs-space` (`16 px`) and invisible `location-copy` (`89 px` at `text_size = 48`, `opacity = 0.0`) with the right edge of `location-crumbs` (`x = 569.0`), stealing `105.0 px` (`22%` of the `472 px` strip) on the right. Combined with `elide_middle(..., CRUMB_CHARS = 32)` ignoring rendered text width and `.scroll_edge_fade(look.space.xl)`, even moderate names overflow and clip/fade their leading characters on the left.

#### 3. Columns root width exceeds viewport at `text_size = 48`

1. At `text_size = 48`, `width::scale(look)` = `48.0 / 13.0 = 3.6923077`. `width::drawn(300.0, scale)` = `1107.6923 px`.
2. On a `1200×760` window with the `201 px` sidebar open, `body-files` / `columns-strip` has `split_width = 999.0 px`.
3. `publish_column_width_cap` (`crates/strata-app/src/preview/layout.rs:90-103`) computes `cap = (999.0 - 0.0 - 0.0).max(1107.6923) = 1107.6923 px`.
4. Even if `cap` were passed as `999.0 px` (as `columns/width.rs:34-40` does when no drawer is present), `ColumnsState::drawn_width` (`columns/state.rs:822`) and `ColumnsState::narrow_to_cap` (`columns/state.rs:851-852`) both clamp `limit`/`cap` back up to `floor = width::drawn(width::STANDARD, scale) = 1107.6923 px`.
5. Consequently, `columns-slot-1` / `columns-col-1` renders at `1107.70 px` inside a `999.00 px` `columns-strip`, pushing `columns-filter-0` (`x = 1215.70..1304.70`), the right edge of `columns-sort-0` (`x = 1126.70..1215.70`), the right half of `No items` badges (`x = 1040.73..1249.69`), and the vertical scrollbar (`x = 1298.70`) past `x = 1200.00`.

### Contrasting Working Code Paths & Related Callers

- **Sidebar row icons (working):** `crates/strata-kit/src/slots/sidebar.rs:94-98` defines `icon_box(look) = look.icon_size.md.round().min(row_height(look)).max(1.0)`, and `crates/strata-components/src/sidebar/rows.rs:45-58,215-242` uses it for both the icon box and glyph. Sidebar icons scale cleanly to `10 px` at `text_size = 8` and `59 px` at `text_size = 48`.
- **Default Collection icon & List/Columns layout consumers (working):** `collection/element/row.rs:785-800` (`default_icon`), `list_table/rows.rs:103,201-204`, `columns/badge.rs:145`, `columns/fit.rs:50`, `columns/column.rs:458`, and `density.rs:104` all already read `look.icon_size.md`.
- **List filtered results (shared caller):** `crates/strata-app/src/list/view.rs:65` reuses `app.list.thumbs.icon(&app.look)` for filtered/search hit rows (`results()`), so fixing `list/thumbs.rs` fixes both normal List rows and filtered List results.
- **Icons view thumbnails & Search palette (intentionally independent):** `crates/strata-components/src/icons_grid/tile.rs` uses per-folder tile size (`32..256 px`), which intentionally does *not* scale with `text_size` (`docs/preferences.md:309`). `crates/strata-components/src/search_palette/view.rs:495-498` uses `PALETTE_THUMB = 32.0` (`density.rs:59`) for preview thumbnails while `density.rs:107-108` grows palette row height for text; verify separately if palette icon scaling is desired, as `view.rs:232` already uses `look.icon_size.md` for non-thumbnail icons.
- **Standard overlay scrollbars (working):** `crate::scroll::overlay` (`crates/strata-components/src/scroll/bar/mod.rs:389-401`) anchors scrollbars at `(0.0, 0.0)` inside the viewport's bounds so the bar stays strictly inside the container rather than overflowing below it.
- **Columns header & List table headers at `text_size = 48`:** In `repro14-text48-list.png`, List's pane header stays fitted to the `999 px` viewport width (with all controls visible and only the table columns horizontally scrolling), whereas Columns ties its pane header width to the overflowing `1107.70 px` column shell.

### Why Existing Tests Missed It

- **Row icons:** `crates/strata-app/src/appearance/tests/text_size.rs` only checks `host.app().look.kit.ty.ui.size`, saved TOML values, and dock notices — never checking `columns::thumbs` / `list::thumbs` icon size or `Step` across text sizes. `crates/strata-app/src/columns/thumbs/tests.rs` only tests `Synced` state transitions and drag-deferral timing, never `Thumbs::step` or `Thumbs::icon`. `crates/strata-app/src/list/thumbs.rs` has no unit tests. `tests/qa/scenarios/text_size/custom-text-size-shortcuts-restart.jsonl` only checks preference persistence and shortcuts via accessibility roles, which hide row icons (`a11y_hidden()`).
- **Breadcrumb scrollbar & left-clipping:** `crates/strata-components/src/location_bar/tests.rs:263-284,312-319,422-471` mounts `LocationBar` standalone without `Header` chrome (no bottom divider to collide with), uses default `Look::default()` (`text_size = 13`, `hover_width = None`), and only tests `deep_trail` widths where the current crumb + `24 px` copy button + `16 px` spacer fit inside `280 px` (`cur.rect[0] >= strip.rect[0] - 1.0` never triggers overflow of a single crumb).
- **Columns width floor:** `crates/strata-components/src/columns/tests.rs:31-36` explicitly asserts `dragged(300.0, 900.0, 1.0, Some(100.0)) == STANDARD` (testing only `scale = 1.0` and codifying the `STANDARD` floor above `cap`), and `crates/strata-components/src/columns/tests/drawn.rs:356-376` only tests `text_size = 28` on `W = 900.0` (`300 * 28 / 13 = 646.15 px < 900 px`), missing the `text_size = 48` crossover where `STANDARD * scale > viewport_w`.

## Suggested Fix Direction

### 1. Scale Columns and List row icons from `Look`

- Replace hardcoded `const ROW_THUMBNAIL: f32 = 17.0` / `18.0` in `crates/strata-app/src/columns/thumbs.rs` and `crates/strata-app/src/list/thumbs.rs` with a helper derived from `look` — ideally `look.icon_size.md` (capped to available inner row height, matching `strata_kit::slots::sidebar::icon_box(look)` and the `look.icon_size.md` already assumed by `collection/element/row.rs:788`, `list_table/rows.rs:103,201`, `columns/badge.rs:145`, `columns/fit.rs:50`, and `density::rows`).
  - If a slight visual distinction from `16 px` at `text_size = 13` is still desired, compute `(base * factor).round().max(1.0)` via a shared token/helper in `strata-kit` so `list_table/rows.rs`, `columns/badge.rs`, `columns/fit.rs`, `columns/thumbs.rs`, and `list/thumbs.rs` all read the exact same scaled value. Using `look.icon_size.md` directly is the cleanest single source of truth.
- Pass that scaled `points` to both `Step::for_tile(look, points, self.scale.get())` (so thumbnail decode resolution upgrades to `64`/`128` px when icons grow at large `text_size`) and `icon_slot(shell::thumbnails, step, points)`.
- Invalidate/restep thumbnails automatically on `text_size` change: `thumbs::poll` already recomputes `let step = thumbs.step(&app.look)` and checks `let restep = thumbs.step.replace(step) != Some(step)` (`columns/thumbs.rs:209,215`, `list/thumbs.rs:85,91`), and `icon_slot`'s memo version hashes both `step` and `points.to_bits()` (`thumbnails/part.rs:141-142`), so live zoom via `Ctrl+=`/`Ctrl+0` will re-render and re-step smoothly without extra plumbing.
- **Edge cases:** Check `thumbnails/part.rs:30-32` (`badge_size(points) = (points * 0.55).clamp(10.0, 24.0)`) so corner badges stay legible at `text_size = 8` (`10 px` icon -> `badge_size` should not exceed `points`!) and proportional at `text_size = 48` (consider `.clamp((points * 0.45).min(10.0), (points * 0.55).max(24.0))` or `.min(points)`).

### 2. Keep breadcrumb scrollbar inside the header safe band and stop left-clipping the current crumb

- **Scrollbar vertical placement (`crates/strata-components/src/location_bar/crumbs.rs:128-139` & `build.rs:203-220`):**
  - Anchor the horizontal scrollbar inside `location` (e.g., `anchor(0.0, 0.0, bar_el)` or `scroll::overlay(strip, [bar_el])`, or allocate `bar_look.thickness` inside `location`'s height / offset above `header`'s `1 px` bottom border by setting `BarLook::edge` or sizing `location` so `trough.bottom <= header.bottom - 1.0` even at `frame_density = 0` and any `text_size`).
  - Ensure `BarLook` for the header breadcrumb bar respects the `1 px` header divider (never extending into `y >= header_h - 1.0`) and behaves cleanly when `scrollbar_expand_on_hover` expands thickness up to `24 px` (either keeping hover expansion upward inside `location` or disabling/capping `hover_thickness` on the slim location bar strip).
  - Avoid pulsing the overlay scrollbar to `opacity = 1.0` solely from the programmatic initial `take_reveal()` / `should_follow_end()` scroll on mount or navigation (or settle quietly when `ScrollSource::None`), so an overflowing breadcrumb doesn't flash a bright cyan bar at rest on launch.
- **Current-crumb left-clipping (`crates/strata-components/src/location_bar/crumbs.rs`):**
  - Do not let invisible `location-copy` (`cx.row()` = `89 px` at `text_size = 48`) + `location-crumbs-space` (`16 px`) push `location-current` off the left edge when pinning to the end. Options (combinable):
    1. Keep `location-copy` overlaid/collapsed until hovered/focused/copied, or pin scroll to keep `location-current`'s leading edge visible when `current` fits in the viewport (`offset = (current_right - viewport_w).max(0.0)` instead of forcing `f32::MAX` past `105 px` of empty space).
    2. Cap `location-current`'s max width (or middle-elide `current` using measured text width against available viewport width minus chrome, e.g. `.truncate_middle()` on a width-bounded `current` label when a single crumb exceeds the strip width), so even a long folder name at `text_size = 48` shows its start and end cleanly (`strata-r…nwAe8v`) instead of fading/clipping the first characters under `.scroll_edge_fade`.
  - **Edge cases:** Preserve clicking empty space / separators to enter text-edit mode (`Ctrl+L`), hover/focus/Tab reveal of `Copy path`, drag-and-drop spring-open on ancestor crumbs, manual wheel horizontal scroll unpinning, and `reduce_motion` / `transparency_enabled` parity.

### 3. Cap Columns effective minimum width to the available viewport

- Separate the *saved/preferred* `STANDARD` base width (`300.0 px`) from the *effective drawn floor* when the available viewport (`cap`) is narrower than `width::drawn(STANDARD, scale)`:
  - In `crates/strata-app/src/preview/layout.rs:101` (`publish_column_width_cap`), do not clamp `cap` up to `standard` when `split_width < standard`; clamp to a small safe minimum (e.g., `available.max(MIN_USABLE_COL)` or `available.min(standard)` when `available < standard`), preserving preview drawer reservation rules.
  - In `crates/strata-components/src/columns/state.rs:816-827,846-864` (`drawn_width` and `narrow_to_cap`) and `columns/width.rs:45-52` (`dragged`), compute the effective floor as `let floor = match cap { Some(cap) => standard_drawn.min(cap), None => standard_drawn };` (or apply `c.limit` directly when `limit < standard_drawn`), so a column never draws wider than its strip viewport on initial open or after text-size zoom, while keeping the saved `c.width` (`browser_column_width`) untouched so zooming back down to `13 px` restores the user's exact width.
  - Update `columns/fit.rs:10-22` (`columns_fit`) and `columns/state.rs:428-431` (`new_column`) consistently so newly pushed columns at `text_size = 48` also respect `cap < standard_drawn` and `preview_drawer` math stays well-behaved.
- **Edge cases:** Preserve saved `browser_column_width` / `chooser_column_width` (never overwrite preferences during temporary viewport clamping), double-click column autofit (`column-autofit-stays-inside`), clipped-parent click-to-reveal (`single-click-clipped-parent-column`), and `text_size = 13..28` where `standard_drawn <= cap` (zero behavior change at normal text sizes).

## Recommended Verification & Regression Tests

- **Unit / integration Rust tests:**
  - `crates/strata-app/src/columns/thumbs/tests.rs` & new `crates/strata-app/src/list/thumbs/tests.rs`: verify `Thumbs::step` (and row icon sizing helper) scales monotonically with `text_size` across `8`, `13`, `24`, `48` and matches `look.icon_size.md` (and upgrades `Step` at `text_size = 48`), plus `mise run test thumbs::`.
  - `crates/strata-components/src/thumbnails/tests.rs`: verify `overlay_badge` / `badge_size` stays `<= points` at `text_size = 8` (`points = 10`).
  - `crates/strata-components/src/location_bar/tests.rs`: mount `LocationBar` inside `Header` at `text_size = 48` (`1200 px`) and `text_size = 14` (`420 px`) with `hover_width = Some(8.0)`; assert behavioral invariants (the scrollbar remains within the header content band clear of the bottom divider, and a moderate current crumb is not pushed off the left edge while `location-copy` is hidden); run `mise run test location_bar::`.
  - `crates/strata-components/src/columns/tests.rs` & `crates/strata-app/src/preview/layout/tests.rs`: verify `narrow_to_cap`, `drawn_width`, and `publish_column_width_cap` cap a column to `cap` when `width::drawn(STANDARD, scale) > cap` (e.g. `text_size = 48`, `split_width = 999.0`) without mutating saved `c.width`; run `mise run test columns:: preview::layout::`.
- **QA scenarios:**
  - `./scripts/qa.sh custom-text-size-shortcuts-restart column-autofit-stays-inside single-click-clipped-parent-column`
- **Visual / interactive check (`./scripts/rune-tool.sh`):**
  - Re-run all four commands under **Exact Commands** above and inspect the resulting PNGs and `--tree` JSONs:
    1. `repro14-text48-columns-settled.json` / `.png`: row `icon`/`glyph` = `59.0×59.0` (matching sidebar/header), `columns-slot-1` width `<= 999.0`, `columns-filter-0` and `No items` badge fully inside `x <= 1200.0`, breadcrumb scrollbar clear of `y = 96..97` divider, current crumb unclipped on the left.
    2. `repro14-text48-list.json` / `.png`: row `icon`/`glyph` = `59.0×59.0` (matching sidebar/pane header).
    3. `repro14-text8-columns.json` / `.png`: row `icon`/`glyph` = `10.0×10.0` (matching `10.0 px` sidebar/header icons).
    4. `repro14-text14-narrow.json` / `.png`: breadcrumb scrollbar does not protrude below `location` onto the header divider at `420×360`.
