# Strata UI style guide

Use this guide when designing a file view, adding a control or reviewing a Strata change. Start with the [task](#strata-surfaces): which folder will receive a paste? Which file is being previewed? Can someone cancel a transfer after the window shrinks?

The examples use [Strata `f1e0c737`](https://github.com/wmfeht/strata/commit/f1e0c73792835b311f3468b7ff7bf390735b0822) with sample data. Distances are in logical pixels unless marked otherwise. Measurements describe that build, including its clipping problems. Use the current [Look](../crates/strata-kit/src/look.rs), [theme](themes.md) and user preferences for implementation. [Full image set](https://github.com/lgse/strata/issues/3680).

- [Shape and spacing](#shape-and-spacing) · [Information density](#information-density) · [Alignment](#horizontal-and-vertical-alignment) · [Type and icons](#type-and-icons) · [Color and contrast](#color-and-contrast)
- [Settings](#settings) · [Collections and search](#collections-and-search) · [Menus and dialogs](#menus-and-dialogs)
- [Feedback and motion](#feedback-and-motion) · [Strata surfaces](#strata-surfaces) · [Anti-patterns](#visual-anti-patterns) · [Review checklist](#review-checklist)

## Shape and spacing

| General · 60% | General · 0% |
| --- | --- |
| ![General · 60%](https://github.com/user-attachments/assets/d86c2325-1338-4698-9bee-a8c1dddb37e4) | ![General · 0%](https://github.com/user-attachments/assets/32b27651-bd14-4659-94d5-1301cecff0ee) |

**Compare at 100%.** These two Strata examples keep JetBrains Mono, spacing and content fixed. The rail selection, search field and perimeter change curvature while their bounds stay fixed.

### One multiplier for the whole surface

[Shape settings](../crates/strata-kit/src/shape.rs) scale each base radius once by the normalized roundness and round the result to hundredths. A menu and the dialog behind it use the same factor.

| Role | Base / 100% | 60% | 0% | Example use |
| --- | ---: | ---: | ---: | --- |
| xs | 3 | 1.8 | 0 | Keycap, small interior mark |
| sm | 5 | 3 | 0 | Small action, close control |
| md | 6 | 3.6 | 0 | Toolbar button, ordinary control |
| lg | 9 | 5.4 | 0 | Menu shell, confirmation, anchored panel |
| xl | 14 | 8.4 | 0 | Settings shell, large floating surface |

The roundness control runs from 0% to 200% in steps of 10. Its default is 60%. When following Omarchy, use the [effective window corners](preferences.md#omarchy-corners), including any per-theme override.

Use the resolved kit radius for standard controls. For a custom shape, `look.round(8.0)` gives 4.8 at 60%. Subtract any inset from the scaled outer radius and clamp the result at zero. Share the contour across clipping, fill, border, focus and shadow. Keep padding and hit bounds fixed.

**Check square mode.** A radio dot or color handle can stay circular. Inspect badges, selected rows and scrollbar thumbs separately. A radius in a layout trace may belong to a hidden part with zero extent. Compare the visible edges at 0% and 60%.

### Spacing by purpose

Use `look.space` for gaps. The values below are the [shared spacing steps](../crates/strata-kit/src/look.rs). Follow the component’s existing metrics for row heights, icon slots and padding.

| Distance | Token | Example |
| ---: | --- | --- |
| 2 | xxs | Adjacent line or navigation-row gap |
| 4 | xs | Glyph-to-text gap, tight interior padding |
| 6 | sm | Compact toolbar inset |
| 8 | md | Related controls or label and value |
| 12 | lg | Rail padding, related rows within a group |
| 16 | xl | Group interior, dialog action cluster |
| 24 | xxl | Section separation, outer margin |

Count each separator once. If both a row and its parent add an 8 px gap, adjacent rows will look like separate groups.

**Group by proximity.** In [Settings](../crates/strata-app/src/settings_dialog/controls.rs), 2 px joins a title to its explanation; 16 px separates that pair from its control, even when stacked. Try spacing before adding another border or card.

**Density controls.** [Frame density](../crates/strata-kit/src/density.rs) changes bar insets (Compact 0, Airy 4). Content density changes the padding used to size rows and tiles (Compact 4, Airy 8). Hold one fixed when comparing the other. Repeat with larger text to catch rows whose content now determines their height.

## Information density

**Count the facts people can compare before scrolling.** To find the largest file, Compact List shows 22 sizes at once. Columns fits one more row but shows only the selected file's size.

### How much fits before scrolling

![Equal 308 px crops of Strata Columns. Compact fits eleven 28 px rows and Airy fits seven 44 px rows. The selected file alone shows its size.](https://github.com/user-attachments/assets/9a1a72a6-6748-483e-8a09-919c6f0e19f5)

Both crops show 308 px of the same folder. The full-window counts below use 1200 × 760, 13 px JetBrains Mono and a Compact frame. Changing theme or corner style left these counts unchanged across the four reference themes at 0% and 60%.

| View | Compact | Airy | What the user can compare |
| --- | --- | --- | --- |
| [Columns](https://github.com/user-attachments/assets/f1eb8e5d-6cb2-4dfc-9cd4-7cfbefb321aa) | 23 rows × 28 px | 14 rows × 44 px | Icons and names, with room for hierarchy or preview. |
| [List](https://github.com/user-attachments/assets/d207c4e8-4701-4521-9a60-7b8253bb144c) | 22 rows × 28 px | 14 rows × 44 px | Name, permissions, size, type and date. Headings cost 32 px of row space. |
| [Icons](https://github.com/user-attachments/assets/0c43e3ce-b6bc-4996-9339-36a384a890f6) | 8 × 4 tiles, 138 px high | 8 × 4 tiles, 148 px high | Artwork, names and sizes. |

**A complete row can still lose information.** List has 620 px between the first row and footer (y=108–728). Both densities leave 4 px unused. In Compact, 12 of the 22 type labels are shortened.

![Four representative List rows. All filenames fit; Markdown and plain-text type labels are shortened while CSV and JSON fit.](https://github.com/user-attachments/assets/6016170d-7b3f-4aab-beb8-b2a621ca62fb)

### Where density changes abruptly

![The fifth Compact grid row at two heights. At 760 px the sizes are cut off. At 800 px all eight additional tiles fit.](https://github.com/user-attachments/assets/4cd4ed2e-cd7e-4a79-8b90-8b4a74dfb7e3)

At 760 px high, Compact shows six extra filename boxes but none of their sizes. Another 40 px fits the entire fifth row: 32 → 40 tiles. Airy stays at 32. Test both sides of a grid breakpoint.

![Bottom of the Strata search palette. At 13 px both lines of the seventh result fit, but its row is clipped. At 18 px the sixth path crosses the footer boundary.](https://github.com/user-attachments/assets/8f6a8db7-c5c1-4788-bc54-97740924da0e)

At 13 px, search fits six full results and 42 px of a seventh. Both lines are readable, yet the target is incomplete. At 18 px, the sixth path's line box crosses the footer by 1 px. **Scroll the whole active row into view**, including focus and actions.

At 760 px high, General fits seven settings at widths of 1440, 1200 and 860 px. At [620 px](https://github.com/user-attachments/assets/385352db-7383-4c45-9b7e-fbb7c7e40fbd), wrapping and a stacked stepper leave five. Keep the explanation and scroll the page.

### Choose what to show in each view

| Task | Keep visible for every choice | Show on selection or request |
| --- | --- | --- |
| Compare files in List | Name, relevant metadata and aligned sizes with units | Full permissions, owner and exact timestamps in Properties |
| Follow a path in Columns | Parent selection, active directory and the next directory or file name | The focused file’s preview and metadata |
| Choose a thumbnail in Icons | Recognizable artwork, filename and any visible size label | A larger view with zoom or playback controls |
| Jump to a folder | Folder name and enough of the path to distinguish repeated names | Contents of the destination after opening it |

**Progressive disclosure.** Show the [selected decoding backend](../crates/strata-app/src/settings_dialog/general_more.rs) in Settings before the menu opens. In a file view, leave the filename visible while the adjacent pane loads a preview.

**Example.** Search for `report.csv` in folders `2025/May` and `2026/May`. A second line showing only `May` leaves both results ambiguous. Include the nearest differing ancestor. Count how many results people can actually distinguish after wrapping.

## Horizontal and vertical alignment

**Align peers on both axes.** Define shared edges, centers and baselines in the parent. Keep them fixed across interaction states and corner styles.

![Measured General rows: all labels and descriptions start at x 305, all switches end at x 1145, and each switch shares its row’s vertical center with its text block.](https://github.com/user-attachments/assets/dff252e8-2319-4d8b-911b-5b16155dbbdb)

*[General, Tokyo Night at 60%](https://github.com/user-attachments/assets/d86c2325-1338-4698-9bee-a8c1dddb37e4). Green marks column edges; dashed lines join text and switch centers. The guides held across four themes and both corner styles.*

### Horizontal placement: align columns

- **Labels:** Align titles, descriptions and errors. Reserve missing icon slots. Indent children; mirror leading and trailing edges in right-to-left layouts.
- **Values:** Align trailing digits and give units a column. Keep optional checks, shortcuts and arrows in fixed slots.
- **Grids:** Share heading, body and footer gutters. Center artwork in equal frames at its native aspect ratio. Align captions across each row. Reflow before labels and controls collide.

### Vertical placement: align what people see

| Peers | Alignment rule |
| --- | --- |
| Text on one line | Share the font baseline across sizes, weights, values and units. |
| Icon and label | Center the icon slot on the line box. In a centered button, center icon, gap and label as a group. |
| Icon or switch beside two lines | Center against the full text block, including the gap. Recalculate after wrapping. Use the title line alone only for a title-specific action. |
| Toolbar and dialog actions | Match heights and centers. Anchor badges without moving the underlying icon. |
| Vertical bar or icon rail | Use a common x center, equal slots and regular gaps. Exclude focus rings, indicators and dividers from content measurements. |

**Worked check.** Text at y=410, height 37, and a switch at y=416.5, height 24, both center at **428.5**. Rows repeat every 58 px. In [Delete](https://github.com/user-attachments/assets/daa20924-1b64-4233-9860-8336b00881ca), buttons of different widths share a centerline. Derive the centers from available space.

### Different controls on one vertical edge

![Four controls of different widths align on the same right edge: a language picker, segmented choice, switch and stepper.](https://github.com/user-attachments/assets/64fdc031-57ee-43c2-b235-749c2011c525)

In [wide General](https://github.com/user-attachments/assets/564db47d-4d60-46f8-8675-1db0de8c8a02), the picker, segments, switch and stepper span 160, 348, 46 and 104 px. Their frames **end at x=1278** across the section break. Labels start at x=412.

The last segment ends at x=1275, inset 3 px. Aligning that inner edge would push the frame too far right.

**Align the outer frame** at `guide − outer width`. In the [stacked layout](https://github.com/user-attachments/assets/d86c2325-1338-4698-9bee-a8c1dddb37e4), the full-width field inherits both guides.

### A shared centerline across the top bar

![The breadcrumb text, separators, toolbar glyphs and window controls share y 18. The seven buttons on the right have centers 24 pixels apart.](https://github.com/user-attachments/assets/30fa2829-5a32-4740-9baa-4bf45a74643a)

In the [36 px Columns bar](https://github.com/user-attachments/assets/1abc5db6-5f83-418c-997b-eb9a4dfce18a), targets (24 px at y=6), icons and breadcrumb line boxes (16 px at y=10) share **y=18**. Check shaped text baselines separately.

From the gear to the window controls, seven centers run from x=1038 to 1182 in 24 px steps. The illustration omits the empty middle.

**Narrow toolbar.** Keep the right-hand actions on their shared centers as a long path grows. Shorten intermediate crumbs before obscuring the current directory. For time labels, Strata’s [media controls](../crates/strata-components/src/media_player/transport.rs) can combine elapsed and total time as `1:23/4:56`.

### Sidebar alignment across components

![Browser toggle and place icons share x 17. Settings search and navigation icons share x 57. The label columns and horizontal row centers are marked separately.](https://github.com/user-attachments/assets/5c53d596-75b7-4790-9993-a8475839273e)

Green shows icon centers, purple label starts and amber row centers. Coordinates refer to each original window.

- **[Browser](https://github.com/user-attachments/assets/1abc5db6-5f83-418c-997b-eb9a4dfce18a):** The toolbar toggle (16 px at x=9) and four place icons (17 px at x=8.5) share **x=17**. Labels start at x=37. The Home icon starts at y=46.5 and its text at y=47; both center at y=55. Keep fractions until output scaling.
- **[Settings](https://github.com/user-attachments/assets/d86c2325-1338-4698-9bee-a8c1dddb37e4):** Search and navigation frames span x=37–261. Search (16 px at x=49) and navigation icons (18 px at x=48) share **x=57**. Search text starts at x=72, titles and subtitles at x=76. The General icon centers on both lines at y=144.

Share an icon axis across the header, search and navigation. When the rail collapses, recenter the column as a unit. Compare the toggle with the first and last destinations.

These relationships held across all four themes at both corner settings. Derive positions from the current layout; the absolute coordinates above belong to the illustrated windows.

### Checking alignment

**Optical alignment.** In Strata's [16-unit placeholder artwork](../crates/strata-kit/src/icons.rs), Pause centers at x=8. The Play triangle spans x=5–12.5, centering its bounds at 8.75. Inspect the visible weight of asymmetric shapes at actual size. Adjust shared artwork while keeping the slot and hit area centered.

**Check:** Compare edges, baselines and centers (`start + size / 2`) before rounding. Exclude shadows, halos and separators. Overlay guides at 1×, fractional scale and 2×. Investigate drift greater than one physical pixel. Repeat with the bundled font, a proportional font, a wrapped label and a missing icon.

## Type and icons

**Hierarchy.** Read just the titles and values. If finding a setting requires every description, make the titles more specific. Strata's 13 px JetBrains Mono sample uses weight to separate name from value; its 8–48 px size setting scales the hierarchy.

| Example | Size / line, logical px | Weight | Purpose |
| --- | --- | ---: | --- |
| General page title | 15 / 22 | 700 | One page heading |
| Rail label, setting name | 13 / 18 | 600 | Navigable destination or row title |
| Current value | 13 / 18 | 400 | Scannable value |
| Search field, dialog action | 13 / 20 | 400 | Editing or command |
| Row explanation | 12 / 17 | 400 | One consequence or prerequisite |
| Section label | 11 / 16 | 700 | Short uppercase group name |
| Rail subtitle | 11 / 16 | 400 | Disambiguation only |

Scale from the [configured text size and weight](../crates/strata-kit/src/typography.rs). Measure shaped text, including fallback glyphs and translated labels. Keep distinguishing suffixes visible: `invoice.pdf` and `invoice.pdf.sig` should remain distinguishable when shortened. Preserve the native path separately from its display label.

**Icons and tooltips.** Use [bundled icons](../crates/strata-kit/icons/README.md): Lucide for the interface and generic files, Catppuccin for code and configuration files. Respect **File icon colors**. Give icon-only buttons an accessible name and a tooltip. Omit tooltips on labeled controls. List and Columns rows and Icons tiles can show item details on hover.

**Pointer targets.** Start with 12 px status marks, 16 px actions and 20 px destination icons. At 13 px text, Strata's [slider](../crates/strata-components/src/controls/slider/view.rs) gives a 6 px track and 16 px knob a 24 px hit height. All three scale with text. Aim for 24 × 24 logical px per action, 32 × 32 for close buttons and actions on transient surfaces. A single action can own the row. Test padded edges between neighboring targets for overlap.

## Color and contrast

### Nine interface colors

The table records raw palette values in the reference build. Read the resolved roles from the active `Kit` and `Look`. The [theme mapping](../crates/strata-kit/src/theme/map.rs) and [component slots](../crates/strata-kit/src/slots/) account for overrides. A live theme change should update even an open menu or preview.

| Key | Tokyo Night | Catppuccin Latte | GitHub Dark High Contrast | Gruvbox Light | Purpose |
| --- | --- | --- | --- | --- | --- |
| `background` | `#16161e` | `#eff1f5` | `#0a0c10` | `#f9f5d7` | Canvas |
| `surface` | `#1f2335` | `#e6e9ef` | `#272b33` | `#ebdbb2` | Chrome, floating sheets |
| `text` | `#c0caf5` | `#4c4f69` | `#f0f3f6` | `#504945` | Labels |
| `dim_text` | `#737aa2` | `#acb0be` | `#bdc4cc` | `#665c54` | Secondary ink |
| `accent` | `#7aa2f7` | `#1e66f5` | `#dbb7ff` | `#076678` | Focus, selection, links |
| `danger` | `#e5484d` | `#d20f39` | `#ffb757` | `#9d0006` | Irreversible action, error |
| `muted` | `#292e42` | `#ccd0da` | `#7a828e` | `#d5c4a1` | Neutral control well |
| `highlight` | `#33406a` | `#ccd0da` | `#7a828e` | `#d5c4a1` | Persistent selection |
| `border` | `#3b4261` | `#bcc0cc` | `#9ea7b3` | `#bdae93` | Boundaries |

### Resolved contrast

Ratios show **background / raised surface** using `(lighter + 0.05) / (darker + 0.05)` on linearized sRGB luminance. Strata blends dim toward primary in 1/255 steps, targeting 4.5:1 then 3:1 respectively. Weak borders have a separate 3:1 correction.

| Theme | Resolved dim | Text | Dim | Accent | Danger |
| --- | --- | ---: | ---: | ---: | ---: |
| Tokyo Night | #767da6 | 11.14/9.63 | 4.50/3.89 | 7.14/6.18 | 4.60/3.97 |
| Catppuccin Latte | #696d83 | 7.06/6.57 | 4.51/4.20 | 4.34/4.04 | 4.80/4.46 |
| GitHub Dark High Contrast | #bdc4cc | 17.57/12.74 | 11.12/8.06 | 11.40/8.27 | 11.34/8.22 |
| Gruvbox Light | #665c54 | 8.01/6.43 | 5.92/4.75 | 6.00/4.81 | 7.83/6.28 |

**Review targets.** Aim for 4.5:1 for ordinary text, including hints, links and destructive labels, and 3:1 for large text, essential icons, edges and focus indicators. Measure the final composite in each state. Pair status colors with words or symbols.

### Where a stronger foreground is needed

In the 95 palettes measured for the reference build, every resolved dim color reached 4.5:1 on the background. On raised surfaces, 45 dim, 8 primary, 48 accent and 65 danger colors fell short. The [bundled catalog](themes.md) changes over time. Check the foreground and fill the control actually uses.

**Example: a permanent deletion dialog.** In Tokyo Night, ordinary text on the raised surface reaches 9.63:1. Dim text reaches 3.89:1 and danger reaches 3.97:1. Use ordinary text for the filenames and consequence. The danger icon can still identify the destructive action. Check the button label on its own tinted fill, then repeat with focus and hover.

**Example: a selected folder.** In Latte, accent on the background reaches 4.34:1. Use a readable text role for the name and reserve accent for the focus outline. Measure again on the selected fill. The [contrast helper](../crates/strata-kit/src/theme/color.rs) takes opaque colors, so composite translucent layers first.
### State recipe

| State | Example in the reference build | Review guidance |
| --- | --- | --- |
| Rest | Neutral well uses `muted`; base border uses 60% of `border` | Use surface level and whitespace first. Keep required input boundaries visible. |
| Hover | Accent at 15%; hover border at 68% | Highlight only the actionable target. Preserve the selected marker. |
| Pressed | Accent at 22% | Change fill immediately; keep bounds fixed. |
| Selected | General rail uses accent at 10%; active theme segment uses 22% | Pair tint with a check, leading marker or selected semantic state and visible weight change. |
| Keyboard focus | Focus border uses accent | Draw a continuous high-contrast outline, including when selected. Scroll it above the footer. |
| Disabled | Kit uses 30% muted fill, 38% border | Suppress activation and hover. Put a readable prerequisite beside the control. |
| Destructive | Danger ink and icon, 14% tint, 32% border in the kit | Name the consequence and target count. Keep Cancel visually distinct. |

**Combined states.** When Strata's [selected tile](../crates/strata-components/src/icons_grid/tile.rs) has keyboard focus, hover preserves its 2 px ring and [strengthens the default fill](../crates/strata-kit/src/slots/icons.rs) from 22% to 30%. Use one resolved fill. Move the pointer off the tile: focus and selection must remain clear.

### Transparency and separation

Strata starts opaque. Transparency defaults are 15% base, 10% raised and 1.25× when unfocused (87.5% raised opacity). Overlays retain at least 72% opacity with frost (sigma 22), 82% without. Delete adds a roughly 55% scrim.

Try a path over a light window, a dark window and a busy wallpaper. Unfocus Strata and disable blur. Check the selected filename, shortcut hints and focus outline again. Use the [overlay opacity floors](../crates/strata-kit/src/transparency.rs) and keep text, icons, thumbnails and media opaque.

**Depth signals interaction.** Keep related rows flat. Float an [anchored menu](../crates/strata-components/src/context_menu/view.rs) above its trigger. Give a [blocking dialog](../crates/strata-components/src/dialog/shell.rs) a dimmed, inert backdrop.

## Settings

### Layout at four widths

| Viewport | Measured dialog | Rail | Behavior |
| --- | --- | ---: | --- |
| [1440 × 940](https://github.com/user-attachments/assets/564db47d-4d60-46f8-8675-1db0de8c8a02) | 1250 × 800 | 250 | Capped and centered; short controls fit beside their descriptions. |
| [1200 × 760](https://github.com/user-attachments/assets/d86c2325-1338-4698-9bee-a8c1dddb37e4) | 1152 × 711 | 250 | Labeled rail; language picker stacks under its label. |
| [860 × 640](https://github.com/user-attachments/assets/35fa3c9d-3d26-43bc-b2d4-af984c30f1aa) | 812 × 591 | 61 | Destinations reduce to icons; title remains in the page. |
| [620 × 560](https://github.com/user-attachments/assets/24b661fb-cef9-4d1c-bee1-f9a699fb3f93) | 572 × 511 | 61 | Narrow controls; fields spread across available width. |

**[Responsive layout](../crates/strata-app/src/settings_dialog/responsive.rs).** Subtract two `space.xxl` margins (48 px total) from the window width, clamp to 1–1250, then divide by the effective text scale relative to 13 px. Below 1250 logical px, use compact content; below 900, collapse navigation; below 620, narrow controls. Full rail width is `round(75 + 175 × scale)`. Insets (horizontal/top/bottom) change from 48/24/40 to 20/18/32, row padding from 18 to 10. Dependent rows indent 20.

**At 1200 px:** The 224 × 32 search field sits 16 px above 224 × 46 navigation entries on 48 px centers. The page scrolls below a 58 px header. Keep the 32 × 32 close control accessible. The 46 × 24 switch communicates state by thumb position in both shapes.

**Example.** At a window width of 1200 with 18 px text and no other scaling, `1152 / (18 / 13)` gives 832 logical px. The rail should already be compact. Preserve focus, query, scroll position and drafts during the transition. When labels disappear, give the icons name tooltips on hover and focus. Keep the selected page title visible.

### Eight examples from Settings

| Page | What to look for | Design guidance |
| --- | --- | --- |
| [General](https://github.com/user-attachments/assets/d86c2325-1338-4698-9bee-a8c1dddb37e4) | Sections of labeled rows, a short explanation, then a value, switch, stepper or segmented choice. | Use a switch for an immediate binary state, a short segment for visible exclusive choices and a searchable picker for a long list. Keep value and units together. |
| [Appearance](https://github.com/user-attachments/assets/ef2a5703-f4b7-48db-aec2-d53af9451ca9) | Current theme, search, filters and a scrollable swatch catalog. | When following the system, show the effective theme in both the heading and the selected card. Change the system appearance while the page is open. |
| [Actions](https://github.com/user-attachments/assets/3d61cebc-d862-4ab2-95e5-588aab10c2bc) | A short explanation, creation/import controls and an explicit empty list. The [editor](https://github.com/user-attachments/assets/93fba69b-9600-46c5-902e-d849da8976d5) opens as a dedicated form. | Choose one creation path per object type. Put secondary import beside it. Preserve drafts after invalid input; use a specific commit verb. |
| [Keyboard](https://github.com/user-attachments/assets/9f1704d4-af51-435e-a14c-3457a14e7173) | Shortcut capture takes over the edited row. | Name the command while listening. Keep Esc available to cancel, explain conflicts beside the binding and separate resetting a single binding from resetting all bindings. |
| [Integrations](https://github.com/user-attachments/assets/8db80efe-3961-44c1-b48d-b32d80a009e1) | Refresh and open-folder actions above a grid of integrations with status and requirements. | Put the target and install state before actions. Explain a missing dependency where the blocked action appears. Collapse cards to one column before clipping actions. |
| [Updates](https://github.com/user-attachments/assets/fd55356d-8e3b-46d6-8ff3-11bc913b9bde) | Version status and Check now precede automation, channel and release details. | Separate current state from policy. Keep a timestamp and a retry path on failure. Give long release notes their own scroll region. |
| [Diagnostics](https://github.com/user-attachments/assets/e14eb1f9-ffbc-47f7-ba83-65dc6798fdbb) | Explicit Run and Copy report actions with a sparse initial state. | Keep startup cheap. Show progress and scope. Disable copying until there is a report. Distinguish a partial result from a clean run. |
| [About](https://github.com/user-attachments/assets/3ae02375-b6fa-42a4-aca0-ebca358b9fb8) | Identity, version/build rows, one copy command and grouped links. | Use selectable values and a single concise copy action. Put links after the facts people need for bug reports. |

**Form check.** In the [theme editor](https://github.com/user-attachments/assets/04d0b334-ab41-4a16-b3f7-06fdf9ae27f1), focus the last field. Its outline, error message and the actions below it should remain reachable. See the [clipped footer example](#visual-anti-patterns).

## Collections and search

| Jump · 60% | Jump · 0% |
| --- | --- |
| ![Jump · 60%](https://github.com/user-attachments/assets/f8b5fb59-844b-4c0d-95c4-ed696d8352ef) | ![Jump · 0%](https://github.com/user-attachments/assets/36e4cc49-fa63-4c57-8bf7-2433ef10da32) |

The toolbar and footer stay in place across views. In these examples, Columns starts with a 300 px pane and List uses the remaining 998 px. Keep the 32 px footer stable as shortcut hints and counts change. Compare logical sizes: an 800 × 600 window at 2× produces a 1600 × 1200 image.

**Selection, cursor and focus.** Distinguish the selected files, the keyboard cursor and the pane receiving commands. On [refresh](keyboard-navigation.md#refreshing-a-directory), keep the same files selected by identity. When the cursor’s file disappears, its replacement can receive the cursor without acquiring selection. A focused filter keeps its query and focus.

**Drag feedback.** Show an insertion line at the current valid drop position, including the [first slot in an empty group](../crates/strata-components/src/sidebar/tests.rs). Clear it on drop or cancellation.

| Search intent | Example with default shortcuts | Interaction guidance |
| --- | --- | --- |
| Refine the current collection | [Ctrl+F](https://github.com/user-attachments/assets/84c73580-7754-486e-ad4f-8e69c9d4a0e1) edits inside the pane. [No matches](https://github.com/user-attachments/assets/9e24b543-dd86-422b-9645-5ce24cad8ec1) keeps the field. | Preserve scope and the original collection. Clear restores the previous selection if it is still present. |
| Go to a destination | [Ctrl+Shift+K](https://github.com/user-attachments/assets/f8b5fb59-844b-4c0d-95c4-ed696d8352ef) places the query above folder names and paths. | Use Up/Down to highlight a destination and Enter to open it. Esc returns to the caller. Keep the distinguishing path on the second line. |
| Search across scopes | [Ctrl+K](https://github.com/user-attachments/assets/a349d6c9-fad3-4b39-b8c7-1ca93116f7e2) uses a centered palette and a status region. | State the searched scope. Keep the query when broadening scope; provide an explicit clear or change-scope action. |
| Find a setting | [Settings search](https://github.com/user-attachments/assets/f7ee868e-c4c5-47ea-9fa7-050c3b3a9a0b) narrows navigation. [Zero results](https://github.com/user-attachments/assets/242ae457-fdb9-477a-a4cb-2ebd92617993) preserves the query. | Reveal the matching row and its page. Keep the query editable when nothing matches. Enter must never activate a hidden control. |
| Learn a command | [F1 with a filter](https://github.com/user-attachments/assets/9b85fe5d-de2f-4351-bfc0-03383e685207) narrows the shortcut reference. | Get labels from the [shortcut catalog](keyboard-shortcuts.md). Match the active [keymap](keymap.md), including rebinding and 10xer mode. Limit footer hints to actions available now. |

**Jump palette:** 760 × 454, including a 58 px input band, 360 px results, 34 px footer and two 1 px rules. A 53 px row fits a 32 px thumbnail beside 30 px of text, plus 10 px above and below and a 1 px rule. On short screens remove secondary hints as whole commands. Keep query, active result and primary action visible.

## Menus and dialogs

| Permanent delete · 60% | Permanent delete · 0% |
| --- | --- |
| ![Permanent delete · 60%](https://github.com/user-attachments/assets/daa20924-1b64-4233-9860-8336b00881ca) | ![Permanent delete · 0%](https://github.com/user-attachments/assets/bc0cab15-d496-476f-95ef-fe55adea13e4) |

**Visual weight.** Match sibling actions in height and type. Strata's [Settings buttons](../crates/strata-app/src/settings_dialog/surfaces.rs) share 32 px height and 12 px side padding. At rest, only an enabled Confirm gets an accent border. In [Delete](../crates/strata-components/src/dialog/footer_button.rs), danger ink identifies the consequence. Keep Cancel neutral and easy to find.

| Pattern | Measured example | Interaction guidance |
| --- | --- | --- |
| Toolbar popover | [Appearance](https://github.com/user-attachments/assets/f3b502d8-67dd-477f-82cb-2c1da05bff11): about 291 × 525, 8 px from the right edge, 28 px choices, 2 px gaps | Align to the anchor, clamp to the usable output, flip when necessary and scroll the body. Reposition if scale or output changes. |
| Context menu | [File](https://github.com/user-attachments/assets/c622650d-7a76-4477-a8ae-422570edb496): 312 × 677, 26 px commands, 9 px from outer edge to row | Group by task, align icon, label and key columns. Separate irreversible actions. Use an ellipsis when another choice is required. |
| Inline change | [Rename](https://github.com/user-attachments/assets/5a82a01e-2921-4306-bdb5-2c511c524d76) shows the new name immediately and [reverts on denial](../crates/strata-app/src/rename/tests/optimistic.rs) | Enter commits; Esc restores. On failure show the last confirmed name and keep the attempted edit available for correction. |
| Selection dialog | [Open With](https://github.com/user-attachments/assets/6ba8cd74-3f9b-409b-bc09-435a84860b44) puts the filter above the choices | Focus search immediately. Keep a persistent choice such as “Always use” separate from confirming one operation. |
| Editor | [New action](https://github.com/user-attachments/assets/93fba69b-9600-46c5-902e-d849da8976d5): 762 × 651 at 1200 × 760 | Place object identity and title first. Group related fields and put secondary settings behind a clear tab or disclosure. |
| Confirmation | [Delete](https://github.com/user-attachments/assets/daa20924-1b64-4233-9860-8336b00881ca): 560 × 244, 36 px close target, 32 px actions separated by 8 px | Identify the items and consequence. When Trash is unavailable, explain why and focus Cancel. For network storage, distinguish bypassing Trash from any recovery the provider may offer. |

**Focus return.** Dismiss the innermost menu or editor first. A stationary pointer must not override keyboard navigation. On cancel, return to the trigger or the file cursor if the trigger is gone. [Closing dialogs and overlays](keyboard-navigation.md#closing-dialogs-and-overlays) covers the exceptions for Settings, operations and filters. Keep modal backgrounds inert. An outside click must never confirm deletion.

**Choose a destination.** A [folder chooser](https://github.com/user-attachments/assets/ebb80c6b-fce0-413d-98e8-dc9f7ce733f4) keeps Cancel and Copy here at lower right. The [portal](https://github.com/user-attachments/assets/d0b45093-5e36-414e-969b-bef63bebcbae) adds its own selection field. Label the confirmation with the operation the caller requested.

## Feedback and motion

| Copy or move · 60% | Copy or move · 0% |
| --- | --- |
| ![Copy or move · 60%](https://github.com/user-attachments/assets/00e7c37c-53d5-4f38-b3a9-fd2478610ebd) | ![Copy or move · 0%](https://github.com/user-attachments/assets/4871d688-cee0-47d2-a2a6-67f07f7a8146) |

Keep [source code](https://github.com/user-attachments/assets/b5db449d-6d4c-4800-9bc5-d9cb8cf2d6e7), [images](https://github.com/user-attachments/assets/0afaa32a-46b7-444a-8f0e-ea8df887a860) and [video](https://github.com/user-attachments/assets/08a93dc4-c15c-40ce-9042-abbab96ee52a) in the same preview pane. A [malformed route](https://github.com/user-attachments/assets/ed042ecc-a1bf-4af4-9998-38dcceb30fb3) or an [unavailable preview](https://github.com/user-attachments/assets/22889dea-3852-4ab3-a3a3-5eaac9ed63b3) replaces only the viewer. Keep the list and recovery action in reach.

**File manager states**

| Condition | What the user should see and be able to do |
| --- | --- |
| First use | In an empty [Actions page](https://github.com/user-attachments/assets/3d61cebc-d862-4ab2-95e5-588aab10c2bc), offer creation and import. In an empty folder, show the current path and keep folder commands available. |
| Filtered to zero | Leave the query and scope visible. Clearing the filter should return to the folder. Distinguish no matches from an empty folder. |
| Loading | Keep the header, selected object and final geometry stable. If the subject changes, stop showing the old subject's data. |
| Partial or stale | If a [mount stops responding](filesystem-compatibility.md#unresponsive-mounts), retain known rows. Explain the refresh failure and keep other locations usable. |
| Unavailable preview | Explain whether access failed or the format cannot be read. Only offer Retry when another attempt could help. |
| Conflict | Show source and destination, including paths when names match. Explain whether Keep Both creates another name, Replace overwrites an item or Merge combines folders. |
| Long operation | Show scope and measured progress. Strata [reserves width for transfer speed](../crates/strata-components/src/progress_dock/dialog.rs); budget for changing digits and units so Cancel and Retry stay put. |
| Success | Reflect the new value immediately. Offer Undo for reversible work; avoid an extra modal acknowledgment. |

**Timing.** Strata waits [75 ms after focus changes](../crates/strata-app/src/preview/session.rs) to update the preview. A [120 ms timer](../crates/strata-app/src/preview/load.rs) shows the spinner only if the same preview is still pending and empty. The captures show resting geometry.

**Example.** Move quickly from `one.png` to `two.png` to `notes.txt`. The highlight should follow each keypress immediately. A late image decode must never replace the text preview. With animations off, keep the same focus, progress and completion signals.

## Strata surfaces

Start with the task the person is performing. These examples show how to review a change using sample folders and files.

| Surface | Apply the standard | Example check |
| --- | --- | --- |
| [Columns](keyboard-navigation.md#input-precedence) | Make the destination of a paste predictable. A parked pointer cannot reclaim control after keyboard navigation. | Park the pointer in the parent column. Move by keyboard to the child and paste a sample file. It should land in the child directory. |
| List and Icons | Keep file identity and keyboard focus visible across sorting and thumbnail loads. | Select two files, change sort order and wait for a thumbnail. Both files stay selected and the cursor remains distinguishable. |
| [Preview and shelf](preview-panel-layout.md#shelf-drawer) | The shelf uses the preview’s space. Retain the preview preference and follow selection while the viewer is hidden. | Start with preview enabled. Open the shelf, select another file, then close the shelf. The new selection appears in the restored preview. |
| Sidebar and toolbar | Mark the active location independently of hover. Reserve room for the final path component and actions. | Open two folders with the same name under different parents. Check the breadcrumb, sidebar and focus after going back. |
| Transfers | Show the destination, distinguish queued work from running work and keep Cancel reachable as the rate changes. | Queue a copy behind a move. Open a dialog and let the move finish. The dialog keeps focus when the next operation starts. |
| Settings and shortcuts | Keep the edited command visible during capture. Show the active binding wherever the command appears. | Rebind a command. Compare its entry in Settings, F1 and the context menu. Cancel another edit and check the first binding remains intact. |
| File chooser | Show the active folder, selected item and action together. Keep navigation separate from accepting a file. | Enter a subfolder, select a file, then cancel. No file should be returned to the caller. |

### Where to implement a change

- [strata-kit](../crates/strata-kit/src/) defines the look. Start with the existing typography, spacing, shape and state tokens. Adjust a shared slot when the same role changes across views.
- [strata-components](../crates/strata-components/src/) owns reusable layout, placement and interaction. Reuse an existing control or a Rune Kit primitive. Pass state and labels in; keep I/O and file policy outside the component.
- [strata-app](../crates/strata-app/src/) supplies the file operation, focus destination and [localized text](internationalization.md), including accessible names. Keep filenames and external labels intact.
- **Example: adding a transfer action.** Let the app decide whether the transfer can be retried. Give the progress control a localized action and enabled state. Use the shared button metrics and focus colors. When the status changes, the neighboring Cancel button should stay under the pointer.

### Visual anti-patterns

**The last row looks complete but loses its action.** In the [search example](https://github.com/user-attachments/assets/8f6a8db7-c5c1-4788-bc54-97740924da0e), both lines of the seventh result fit at 13 px. Its full target does not. Scroll the whole row and focus outline above the footer as the highlight moves.

**The form scrolls past its buttons.** In the short theme editor below, the dialog clips the bottom 15 px of the action row. Put Cancel and Save in a fixed footer. Let just the form scroll.

![Theme editor at a short window height, with the lower part of the action row cut off.](https://github.com/user-attachments/assets/04d0b334-ab41-4a16-b3f7-06fdf9ae27f1)

**Quick checks:** Remove redundant headings and nested cards. If spacing already explains the groups, leave the dividers out. Reserve solid accent fills for the primary action in a group. If a value changes, the next button should stay under the pointer.

## Review checklist

1. **Freeze the fixture.** Record revision, viewport, scale, font, density, theme, focus and selection. Include translated labels, long paths, similar filenames, a disabled row, zero matches and a recoverable error.
2. **Isolate shape.** Hold typography and density fixed. Compare 0% and 60%, then the user's setting and 200%. Check for clipping and unexpected movement.
3. **Check contrast.** Try dark, light, high-contrast and custom palettes. Check the final composite, including selected + focused + hovered, disabled and inactive states.
4. **Stress layout.** Try the four Settings widths, a short dialog, fractional scale, 1× and 2×, bundled and custom fonts, and larger text. Reach the last row and every action.
5. **Use pointer and keyboard.** Test padded edges, tab order, arrows, filter, activate, Esc and focus return. Inspect accessible names, roles and states.
6. **Interrupt the task.** Rename a file during a refresh, simulate a missing mount or deny access to a sample file. Disable blur and animations. Stale results must never act on a different object.
7. **Verify [alignment](#horizontal-and-vertical-alignment).** Overlay column edges, baselines and row centers. Watch for drift as labels wrap, values change and focus moves.
8. **Measure [density](#information-density).** Record complete choices, visible distinguishing values and partial targets.
9. **Attach evidence.** Compare before and after with the same sample data. Record the expected behavior and observed differences. Follow [Contributing](../CONTRIBUTING.md) and [Testing](testing.md) for isolated captures. Keep screenshots in the PR. Cover behavior in tests and review geometry visually.
