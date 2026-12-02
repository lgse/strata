# QA Issues (`strata-next` @ `fa1f933b8`)

Reproduced defect reports and code-verified root-cause analyses from the full agentic QA sweep of `strata-next` at `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0` (2026-12-02), exercised with both Rune native headless tooling (`./scripts/rune-tool.sh`) and the interactive JSONL REPL (`./scripts/qa-drive.sh`), alongside `./scripts/qa.sh`, `./scripts/test-headless.py`, and `mise run test-platform`.

Every issue listed below was independently reproduced live at `fa1f933b8` and includes exact reproduction commands, observed output, verified source locations and causal traces, contrasting working paths, fix direction respecting `AGENTS.md`, and recommended regression tests.

## Issue Tracker

| ID | Status | Severity | Category | Area | Summary | Primary Root Cause |
| --- | --- | --- | --- | --- | --- | --- |
| [`ISSUE-001`](issue-001-rar5-truncated-corrupt-silent-success.md) | Open | P1 | Product bug | `operations/archives` | Truncated/header-corrupted RAR5 (and RAR4) archives silently succeed with 0 extracted files | `crates/strata-preview/src/sandbox_helper/archive_rar.rs:257-260` |
| [`ISSUE-002`](issue-002-rapid-ctrl-click-deselect-activates-item.md) | Open | P1 | Product bug | `browser/selection` | Rapid `Ctrl+click` toggle-off activates/launches the just-deselected item (breaks `filtered-control-selection-group/list`) | `crates/strata-components/src/collection/pointer/machine.rs:557-567` |
| [`ISSUE-003`](issue-003-columns-header-nested-inside-list-role.md) | Open | P1 | Product bug | `app/accessibility` | Columns header toolbar nested inside `role="list"`, breaking `Shift+Tab` out of empty columns (breaks `empty-directory-focus-and-tab-order/columns-*`) | `crates/strata-components/src/collection/element/mod.rs:701-767`, `columns/view.rs:516-523` |
| [`ISSUE-004`](issue-004-filtered-unselected-result-blocks-space-close-preview.md) | Open | P1 | Product bug | `preview/quick-preview` | `Space` on a focused-but-unselected filtered result cannot close an open preview (+ late search-batch selection wipe race) | `crates/strata-app/src/filter/targets.rs:45-58`, `filter/mod.rs:1297-1325`, `filter_bar/filter/target.rs:44-59` |
| [`ISSUE-005`](issue-005-filter-and-search-inputs-missing-field-context-menu.md) | Open | P2 | Product bug | `browser/context-menu` | Pane filter (`Ctrl+F`), Folder jump (`Ctrl+Shift+K`), Global search (`Ctrl+K`), and 10xer prompt fail to open text-editing context menus | `filter_bar/field.rs:75-79`, `search_palette/field.rs:61-69`, `search_palette/view.rs:581`, `filter/mod.rs:341` |
| [`ISSUE-006`](issue-006-progress-dock-occludes-jobs-dashboard.md) | Open | P2 | Product bug | `operations/progress` | Progress dock cards paint over the open Jobs dashboard popover, occluding controls and inverting hit-testing | `crates/strata-app/src/shell/chrome.rs:493-501` (`Slot::Footer` built before `Slot::Overlays`) |
| [`ISSUE-007`](issue-007-opaque-view-switch-transparent-flash.md) | Open | P2 | Product bug | `browser/view-modes` | View-mode switches drop viewport alpha to ~1.6–7.1% (Columns → Icons/List) and ~75% (Icons ↔ List), even with Transparency off and `reduce_motion=true` | `crates/strata-app/src/shell/chrome.rs:546-555`, `preview_drawer/mod.rs:362-420` |
| [`ISSUE-008`](issue-008-sidebar-hidden-to-full-transparent-hole.md) | Open | P2 | Product bug | `browser/sidebar/rail` | Reopening sidebar `Hidden → Full` renders an ~84–98% transparent hole for ~200 ms even with Transparency disabled | `crates/strata-components/src/sidebar/build.rs:140-147` |
| [`ISSUE-009`](issue-009-tab-switch-translucent-window-flash.md) | Open | P2 | Product bug | `browser/tabs` | Switching tabs turns the entire window below the tab strip translucent (~75–81% alpha) even with Transparency disabled | `crates/strata-app/src/shell/chrome.rs:591-612`, `header/frame.rs:15-50` |
| [`ISSUE-010`](issue-010-settings-dialog-fades-in-defeating-instant.md) | Open | P2 | Product bug | `settings/preferences` | Settings dialog fades in over ~250 ms (`reduce_motion=false`), defeating `DialogShell::instant()`; reduced-motion dialogs also fade over 180 ms | `crates/strata-components/src/dialog/shell.rs:430-523` |
| [`ISSUE-011`](issue-011-preview-divider-drag-caption-full-width.md) | Open | P2 | Product bug | `preview/preview-panel` | Preview divider drag caption (`"Preview panel minimum width"`) stretches full width across top document content | `crates/strata-components/src/preview_drawer/divider.rs:187-211` |
| [`ISSUE-012`](issue-012-columns-rows-end-ellipsize-hiding-extensions.md) | Open | P2 | Product bug | `browser/view-modes` | Columns view rows end-ellipsize long filenames instead of middle-ellipsizing, hiding file extensions | `crates/strata-components/src/collection/element/row.rs:802-815` |
| [`ISSUE-013`](issue-013-columns-recursive-filter-shows-absolute-paths.md) | Open | P2 | Product bug | `browser/search/filter` | Columns recursive pane-filter results show full absolute paths instead of paths relative to the filtered folder | `crates/strata-app/src/filter/mod.rs:106`, `filter/hits.rs:60-65` |
| [`ISSUE-014`](issue-014-text-size-48-unscaled-row-icons-and-header-clipping.md) | Open | P2 | Product bug | `browser/view-modes` | Hardcoded 17/18 px Columns/List row icons, overflowing breadcrumb scrollbar/left-clipping, and Columns width overflow at extreme `text_size` / narrow widths | `columns/thumbs.rs:16`, `list/thumbs.rs:15`, `location_bar/crumbs.rs:66-82,236-328`, `columns/width.rs:40-52` |
| [`ISSUE-015`](issue-015-thumbnail-cache-main-process-gdk-pixbuf-glycin.md) | Open | P2 | Sandbox boundary | `browser/thumbnails` | Main `strata` process calls `gdk_pixbuf::PixbufLoader` in `thumbnail_cache.rs`, spawning persistent `bwrap ... glycin-image-rs` children and contradicting `docs/preview-sandbox.md:1004` | `crates/strata-fs/src/adapters/thumbnail_cache.rs:180-220` |
| [`ISSUE-016`](issue-016-platform-test-qa-window-temporary-peer-drop.md) | Open | P2 | Test bug | `app/window` | `mise run test-platform window::qa` fails deterministically because temporary `Peer` is dropped before `Ctrl+V`, clearing Wayland clipboard | `tests/window/qa.rs:100-102` |
| [`ISSUE-017`](issue-017-qa-scenario-secondary-click-retargets-menu-modal-occlusion.md) | Open | P2 | Test bug | `app/dialogs` | `secondary-click-retargets-menu/list` fails deterministically by waiting on background `panes` selection while modal menu occludes AccessKit | `tests/qa/scenarios/dialogs_and_menus/secondary-click-retargets-menu.jsonl:9-13` |

## Related Groups

- **Opaque-window transparent flash family (`ISSUE-007`, `ISSUE-008`, `ISSUE-009`):** All three stem from transparent swapchain windows (`WindowOptions { transparent: true }`) combined with unfilled ancestor chrome containers (`#00000000`) and Rune opacity/color transitions. Coordinate fixes across these three so opaque mode (`transparency_enabled = false`) remains strictly `alpha = 255` without introducing double-compositing artifacts when variable transparency is enabled (`transparency_enabled = true`).
- **Deterministic CI/suite failures (`ISSUE-002`, `ISSUE-003`, `ISSUE-016`, `ISSUE-017`):** Fixing these four restores 100% deterministic passes across the affected `./scripts/qa.sh` scenarios and `mise run test-platform window::` suite.

## Workflow Note for Coding Agents

When closing an issue:
1. Reproduce it using the exact command(s) in the issue's **Reproduction** section.
2. Implement the fix following `AGENTS.md` workspace and testing conventions.
3. Add and run the regression tests listed under **Recommended Verification & Regression Tests**, and confirm the original reproduction command now passes.
4. Update the issue's `Status` field (or remove the file when the tracking pass finishes, per owner preference).
