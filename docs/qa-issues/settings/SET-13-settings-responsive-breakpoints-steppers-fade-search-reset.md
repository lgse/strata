---
id: SET-13
title: "Settings responsive breakpoints, stepper stacking, fade animation, and search-on-close diverge from `main`"
status: fixed
severity: P2
area: settings
source_pass: pass1
category: "Parity Gap"
feature_nodes: [settings/preferences]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# SET-13: Settings responsive breakpoints, stepper stacking, fade animation, and search-on-close diverge from `main`

## Summary

Four Settings dialog layout and interaction details diverge from `main`: `COMPACT_CONTENT_BREAKPOINT` is `1000.0` instead of `1250.0` (risking mid-word wrapping of wide localized controls under Deutsch/Magyar), the four numeric stepper rows stack too early at `compact_content` instead of staying inline down to `narrow_controls`, Settings animates open/close with `.fade_only()` instead of showing/hiding immediately, and closing Settings clears the active search query instead of preserving it across close/reopen.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live` (search query clearing reproduced live; breakpoints, stepper stacking, and `.fade_only()` verified in source)
- **Evidence**:
  - Live `qa-agent.sh ver-set`: typing `"rename"` into `Search settings`, closing Settings with `Escape`, and reopening with `Ctrl+,` showed:
    ```text
    search-input#settings-search-field role="text" name="Search settings" text="" (70,77 172x20)
    ```
    The query was cleared instead of preserved.
  - Verified in source:
    - `crates/strata-app/src/settings_dialog/responsive.rs:14-16`: `COMPACT_CONTENT_BREAKPOINT = 1000.0` (vs `1250.0` in `main`).
    - `crates/strata-app/src/settings_dialog/controls.rs:275-281`: `option_row()` stacks whenever `ctx.layout.compact_content` is true, and all four stepper rows (`Text size`, `Corner roundness`, `Thumbnail workers`, `Video preview start`) call `option_row()`.
    - `crates/strata-app/src/settings_dialog/mod.rs:685`: `DialogShell::new(...).fade_only()`.
    - `crates/strata-app/src/settings_dialog/mod.rs:519`: `close_settings()` resets `state.search = SettingsSearchState::new()`.

## Reproduction Steps

1. **Search query reset on close** (live via `qa-agent.sh`):
   ```json
   {"key":"ctrl+comma"}
   {"wait":{"dialog":"Settings"}}
   {"click":{"role":"text","name":"Search settings"}}
   {"type":"units"}
   {"key":"Escape"}
   {"key":"Escape"}
   {"key":"ctrl+comma"}
   {"wait":{"dialog":"Settings"}}
   {"query":"tree"}
   ```
   Observe `search-input#settings-search-field` has `text=""` instead of `"units"`.
2. **Stepper stacking / breakpoint**: Resize window to `1050×760` (or `950×760`) and inspect `Text size`, `Corner roundness`, `Thumbnail workers`, and `Video preview start` — they stack vertically below 1000 px instead of staying inline down to ~620 px (`narrow_controls`), while wide segmented controls in Deutsch/Magyar stay inline between 1000–1249 px.

## Expected vs Actual

- **Expected**:
  1. `COMPACT_CONTENT_BREAKPOINT` aligns with `DIALOG_WIDTH` (`1250.0`) so wide localized controls (`Metric`/`Imperial`) do not wrap mid-word under Deutsch/Magyar near 1100 px (`lgse/strata#2047`).
  2. The four compact numeric stepper rows stay inline down to `narrow_controls` (~620 px) (`lgse/strata#924`).
  3. Settings opens and closes immediately without an opacity fade transition (`lgse/strata#2081`).
  4. A non-empty Settings search query persists across close and reopen (`qa/sweeps/settings.md:85`).
- **Actual**: `COMPACT_CONTENT_BREAKPOINT` is `1000.0`, steppers stack at `compact_content`, `DialogShell` uses `.fade_only()`, and `close_settings()` wipes `state.search`.

## Root Cause

- `crates/strata-app/src/settings_dialog/responsive.rs:14-16`: `COMPACT_CONTENT_BREAKPOINT = 1000.0`.
- `crates/strata-app/src/settings_dialog/controls.rs:275-281`: no `option_row_narrow` helper stacking at `ctx.layout.narrow_controls`, so `appearance_page.rs:648, 708`, `general.rs`, and `general_more.rs` use `option_row()`.
- `crates/strata-app/src/settings_dialog/mod.rs:685`: `.fade_only()` enables open/close opacity fade animation.
- `crates/strata-app/src/settings_dialog/mod.rs:519`: `close_settings()` executes `state.search = SettingsSearchState::new()`.
- `main` reference: `src/ui/settings/responsive.rs`, `src/ui/settings/general.rs:281, 476`, `src/ui/settings/theme.rs:449`, `src/ui/settings.rs`.

## Proposed Fix

1. Add `option_row_narrow(ctx, spec, control)` in `crates/strata-app/src/settings_dialog/controls.rs` (stacking only when `ctx.layout.narrow_controls` is true) and switch `Text size`, `Corner roundness`, `Thumbnail workers`, and `Video preview start` to use it.
2. Restore `COMPACT_CONTENT_BREAKPOINT` to `1250.0` in `crates/strata-app/src/settings_dialog/responsive.rs:15` (and test Deutsch/Magyar layouts at 1050–1249 px).
3. Remove `.fade_only()` (use instant open/close on `DialogShell`) in `crates/strata-app/src/settings_dialog/mod.rs:685`.
4. Preserve `state.search` across `close_settings()` (`mod.rs:519`) so reopening Settings retains the user's non-empty search query (clearing only via Escape-in-search or Clear button).
5. Add unit/offscreen tests verifying stepper inline layout at 800 px, Deutsch/Magyar layout at 1100 px, and query preservation across close/reopen.

## Resolution

- Restored `COMPACT_CONTENT_BREAKPOINT` to `DIALOG_WIDTH` (`1250.0`) in `crates/strata-app/src/settings_dialog/responsive.rs`.
- Added `option_row_narrow` (stacking only at `ctx.layout.narrow_controls`, `< 620.0`) in `crates/strata-app/src/settings_dialog/controls.rs` and switched all four numeric stepper rows (`Video preview start`, `Thumbnail workers`, `Text size`, and `Corner roundness`) to use it.
- Added `DialogShell::instant()` in `crates/strata-components/src/dialog/shell.rs` and switched Settings from `.fade_only()` to `.instant()` so Settings opens and closes immediately without an opacity transition.
- Preserved `state.search` across `close_settings()` (clearing only field focus), refreshing search matches and page/focus targets on reopen in `open_settings_tx()` so non-empty queries survive close/reopen while Escape-in-search and Clear still empty them.
- Added behavioral regression tests in `crates/strata-components/src/dialog/tests.rs` and `crates/strata-app/src/settings_dialog/{responsive,controls}/tests.rs` and `crates/strata-app/src/settings_dialog/tests.rs`.
