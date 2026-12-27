# Strata UI style guide

A file manager should make it easy to tell **where you are, what is selected and what the next command will affect**. Keep those answers visible as the window changes size, a folder refreshes or a preview loads.

- [Shared controls and styling](#shared-controls-and-styling)
- [Layout and alignment](#layout-and-alignment)
- [Settings](#settings)
- [File views and search](#file-views-and-search)
- [Focus, menus and dialogs](#focus-menus-and-dialogs)
- [Previews and file operations](#previews-and-file-operations)
- [Review checklist](#review-checklist)

## Shared controls and styling

Start with an existing Strata control that does the same job. Put each decision where other views can reuse it.

| Decision | Where it belongs |
| --- | --- |
| Colors, typography, spacing, shape and density | [strata-kit](../crates/strata-kit/src/look.rs) resolves the theme and user preferences into `Look`. Use the [component slots](../crates/strata-kit/src/slots/) for view-specific styling. |
| How a control lays out, draws and responds to input | Reuse a [strata-components](../crates/strata-components/src/) control or a Rune Kit primitive. Pass in state and labels. |
| Which action is available, what it affects and how to describe it | [strata-app](../crates/strata-app/src/) supplies file operations, command routing and [localized text](internationalization.md), including accessible names. Keep I/O outside reusable controls. |

### Follow the active theme

- **Shape.** Use the resolved kit radius. For custom shapes, use `look.round` on the base radius once. Match the fill, clipping and focus contours. Changing roundness should leave the content and hit area in place.
- **Type and icons.** Use `look.ty` for text hierarchy and [bundled icons](../crates/strata-kit/icons/README.md) for actions and file types. Give icon-only buttons a name and a tooltip. Labeled controls already explain themselves. File rows and tiles can show more detail on hover.
- **Contrast.** Use semantic colors from the active [theme](themes.md). Check text and focus against the actual fill, including selection, transparency and inactive windows. Pair color with a label, symbol or visible change in shape.
- **Interaction states.** Selection shows which items a command affects. Focus shows where the keyboard acts. Hover shows what the pointer can activate. Keep each cue legible when they overlap.

For example, a selected file should keep its focus ring when the pointer crosses it. The [Icons tile](../crates/strata-components/src/icons_grid/tile.rs) resolves the ring separately from the [selected and hovered fills](../crates/strata-kit/src/slots/icons.rs). Follow that pattern when adding a state.

## Layout and alignment

**Let the parent align its children.** Define common edges for labels, values and actions. Use `look.space` for gaps and let the parent own the gap between siblings. Keep a description near its title and leave more space between unrelated groups.

### Alignment examples

The guides mark the relationships to preserve as the font, density or window size changes. The measurements belong to the screenshots.

**Settings rows.** Align titles, descriptions and errors on the leading edge. Center each switch against its full text block, including any wrapped lines.

![Guides connect each switch to the vertical center of its label and description.](https://github.com/user-attachments/assets/dff252e8-2319-4d8b-911b-5b16155dbbdb)

**Mixed controls.** Align the outer frames on the trailing edge. The last segment of a segmented control sits inside its frame, so using that segment as the guide would shift the whole control.

![A picker, segmented control, switch and stepper end on the same vertical guide.](https://github.com/user-attachments/assets/64fdc031-57ee-43c2-b235-749c2011c525)

**Toolbar.** Center breadcrumbs, separators and buttons along the same horizontal line. Align adjacent text on its baseline and center each glyph inside its target.

![A horizontal guide runs through the breadcrumb bar, toolbar icons and window controls.](https://github.com/user-attachments/assets/30fa2829-5a32-4740-9baa-4bf45a74643a)

**Sidebars.** Give header and navigation icons a common centerline, even when their shapes differ. Reserve the icon slot on rows without an icon so the labels stay aligned.

![Vertical guides show how the browser toggle lines up with place icons and how Settings search lines up with navigation icons.](https://github.com/user-attachments/assets/5c53d596-75b7-4790-9993-a8475839273e)

### Lists and grids

Align headings with their data and numeric values by the trailing digit. Give thumbnails a common frame, preserve their aspect ratio and align captions across each row.

**Make room for the task.** Use the [density settings](../crates/strata-kit/src/density.rs) for chrome and content. Let text wrap, stack a control under its label or reflow the grid before actions collide. Let the body scroll while the current location and essential actions stay reachable.

Judge density by what people can compare. A row of filenames is useful for browsing. To find the largest file, people also need to see the sizes at the same time.

## Settings

| Room for labels and controls side by side | Less room for the same settings |
| --- | --- |
| ![General with a labeled navigation rail and controls aligned along the trailing edge](https://github.com/user-attachments/assets/564db47d-4d60-46f8-8675-1db0de8c8a02) | ![General with icon navigation, wrapped descriptions and controls below their labels](https://github.com/user-attachments/assets/24b661fb-cef9-4d1c-bee1-f9a699fb3f93) |

**Show the effective value.** When Strata follows the system appearance, the current theme and the selected catalog card should agree. Explain a disabled setting’s prerequisite beside it.

**Choose a control by the decision.** Use a switch for an immediate on/off preference, a segmented control for a few mutually exclusive choices and a searchable picker for a long list. Use a button for an action such as checking for updates.

**Adding a preference:** Start with `switch_row` or `option_row` in the [Settings controls](../crates/strata-app/src/settings_dialog/controls.rs). Give the row a stable key, a localized title and a short explanation when the consequence is unclear. Let [ResponsiveLayout](../crates/strata-app/src/settings_dialog/responsive.rs) handle the rail, insets and available space. Preserve the query, focus and unsaved changes when the page reflows.

## File views and search

Keep the information that distinguishes choices visible in the collection. Put additional detail in the preview or Properties.

| View | What to preserve |
| --- | --- |
| [Columns](https://github.com/user-attachments/assets/f1eb8e5d-6cb2-4dfc-9cd4-7cfbefb321aa) | The path through parent folders and a clear indication of which directory receives commands. |
| [List](https://github.com/user-attachments/assets/d207c4e8-4701-4521-9a60-7b8253bb144c) | Comparable metadata and enough of the name to tell `invoice.pdf` from `invoice.pdf.sig`. |
| [Icons](https://github.com/user-attachments/assets/0c43e3ce-b6bc-4996-9339-36a384a890f6) | Recognizable thumbnails, readable captions and a clear selection while artwork loads. |
| [Jump to folder](https://github.com/user-attachments/assets/f8b5fb59-844b-4c0d-95c4-ed696d8352ef) | Enough of the parent path to tell identically named folders apart. For `2025/May` and `2026/May`, keep the year visible. |

**Track items by identity.** Sorting or [refreshing a directory](keyboard-navigation.md#refreshing-a-directory) should keep the same files selected. If the file under the cursor disappears, the next row can receive the cursor without inheriting selection.

| Filtering a folder | No matches |
| --- | --- |
| ![A filter and its matching entries in the current pane](https://github.com/user-attachments/assets/84c73580-7754-486e-ad4f-8e69c9d4a0e1) | ![The query remains editable when the filter returns no files](https://github.com/user-attachments/assets/9e24b543-dd86-422b-9645-5ce24cad8ec1) |

**Keep the search scope clear.** Use the [filter bar](../crates/strata-components/src/filter_bar/) for the current pane and the [search palette](../crates/strata-components/src/search_palette/) for search and folder jumps. Keep the query editable when there are no results. Scroll the entire highlighted result, including its focus outline, into view above the footer.

## Focus, menus and dialogs

**Follow the last deliberate input.** In Columns, park the pointer over the parent, navigate into a child with the keyboard and paste. The child should receive the file. A layout change beneath a stationary pointer must not redirect the command. Follow [input precedence](keyboard-navigation.md#input-precedence) and use the [shortcut catalog](keyboard-shortcuts.md#shortcut-labels) for labels.

**Keep actions close to their subject.** Anchor a [context menu](../crates/strata-components/src/context_menu/) to the relevant item or selection. Group related commands and align icons, labels and shortcuts. Keep the menu inside the window and make every command reachable by keyboard.

| Choosing an application | Confirming deletion |
| --- | --- |
| ![Open With places a filter above the application choices](https://github.com/user-attachments/assets/6ba8cd74-3f9b-409b-bc09-435a84860b44) | ![The deletion dialog identifies the affected files and separates Cancel from the destructive action](https://github.com/user-attachments/assets/daa20924-1b64-4233-9860-8336b00881ca) |

**Make consequences explicit.** Separate opening a file once from changing its default application. When Trash is unavailable, explain why, identify the affected items and focus Cancel. Use the [dialog footer controls](../crates/strata-components/src/dialog/footer_button.rs) to keep actions reachable while long content scrolls.

**Return focus predictably.** Dismiss the innermost menu or editor first. Keep background commands inactive while a modal is open. Follow the [focus return rules](keyboard-navigation.md#closing-dialogs-and-overlays) for the invoking control, file cursor and active filter.

## Previews and file operations

**Show feedback where the task is happening.** A preview failure belongs in the viewer. A failed transfer belongs beside the affected job. Leave unrelated folders and commands usable.

| Situation | Implementation |
| --- | --- |
| Selection changes during loading | Update the highlight immediately. Use the [preview session](../crates/strata-app/src/preview/session.rs) and [loader](../crates/strata-app/src/preview/load.rs) to delay transient loading indicators and discard stale results. Moving from a photo to a text file must never let a late image replace the text. |
| The shelf opens | Follow the [shelf drawer rules](preview-panel-layout.md#shelf-drawer). The shelf takes the preview’s place. Keep the preview preference and follow selection so closing the shelf restores the current file. |
| A transfer is queued or running | Show the destination and status in the [progress dock](../crates/strata-components/src/progress_dock/). Reserve room for changing rates and units so Cancel stays under the pointer. Completion must leave focus in any open dialog. |
| A name conflicts | Show both paths and explain what Replace, Merge or Keep Both will do. Keep the affected item visible during recovery. |
| A [mount stops responding](filesystem-compatibility.md#unresponsive-mounts) | Retain known rows, explain the refresh failure and keep other locations available. |

Respect `look.animations`. With motion disabled, selection, progress and completion should still be clear.

## Review checklist

- Can someone identify the active folder, selection and target of the next command?
- Do longer translations, larger text and different density settings leave every action reachable?
- Can a keyboard user see focus through hover, selection, scrolling and dismissal?
- Does the UI remain legible after changing theme, roundness or transparency while it is open?
- What happens if a file disappears, a preview finishes late or a transfer fails?

Use sample files for [isolated captures](testing.md). Attach examples to the pull request as described in [Contributing](../CONTRIBUTING.md). Review alignment visually and cover behavior in tests.
