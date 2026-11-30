---
id: BRW-NAV-06
title: "`Open in New Tab`, `Ctrl+Shift+T`, and drag-to-open-tabs bypass mount validation and unavailable/Retry overlays"
status: fixed
severity: P1
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/tabs, browser/navigation/startup-arguments]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-06: `Open in New Tab`, `Ctrl+Shift+T`, and drag-to-open-tabs bypass mount validation and unavailable/Retry overlays

## Summary

Opening a location in a new tab (via `"Open in New Tab"`, middle-click, `Ctrl+Shift+T` reopen closed tab, or dragging a folder onto the tab strip) calls `app.browser.navigate(location.clone())` directly instead of routing through the location-argument pipeline. Unmounted remote shares never trigger mount/sign-in prompts, and reopening a deleted folder renders a failed column listing instead of the inline `"The requested location is unavailable"` overlay with `Retry`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-nav` run on Rune `81d3d067`: opened `tab_06_delta` in a second tab, closed it with `Ctrl+W`, deleted it via `rm -rf`, and pressed `Ctrl+Shift+T`. The reopened tab rendered a failed column (`list-box#columns-col-1 description="Unable to read this directory\nNo such file or folder"`) instead of the `"The requested location is unavailable"` overlay.
  - Source check: `crates/strata-app/src/shell/tabs.rs:383-392` calls `app.browser.navigate(location.clone())` synchronously, which immediately sets `active_location` so lines `386-389` (`if app.browser.active_location().is_none() { app.window.here.awaited = Some(location); ... }`) are effectively dead code.

## Reproduction Steps

1. Start a live QA session with a subfolder `tab_06_delta`:
   ```bash
   STRATA_QA_REPO=/home/wmfeht/dev/strata-next "$QA" ver-brw-nav start --tree '{"tab_06_delta":{"item.txt":"hi\n"}}'
   ```
2. Open `tab_06_delta` in a new tab, close it, delete the folder, and reopen the closed tab:
   ```bash
   "$QA" ver-brw-nav send '{"key":"ctrl+t"}' '{"key":"ctrl+l"}' '{"type":"<FIXTURE>/tab_06_delta"}' '{"key":"Return"}' '{"wait_ms":200}'
   "$QA" ver-brw-nav send '{"key":"ctrl+w"}'
   "$QA" ver-brw-nav exec "rm -rf '<FIXTURE>/tab_06_delta'"
   "$QA" ver-brw-nav send '{"key":"ctrl+shift+t"}' '{"wait_ms":300}'
   "$QA" ver-brw-nav send '{"query":"tree"}' | jq -r .result | grep -E "Unable to read|unavailable|Retry"
   ```
3. Separately, middle-click or choose `"Open in New Tab"` on an unmounted `sftp://` or `smb://` sidebar pin.

## Expected vs Actual

- **Expected**: Matching `main` (`lgse/strata#1543`, `#1800`, `#2030`), `open_in_new_tab`, `reopen`, and drag-to-open-tabs set the tab's awaited location and route through `open_argument`: unmounted remote shares trigger mount/sign-in prompts with the 1 s `"Connecting to location…"` overlay, and missing/deleted folders show the inline `"The requested location is unavailable"` overlay with `Retry` while titling the tab and window after the awaited location.
- **Actual**: `browser.navigate()` bypasses mount validation completely (immediately failing unmounted remote shares without prompting) and renders a failed directory column (`"Unable to read this directory\nNo such file or folder"`) for deleted folders.

## Root Cause

- `strata-next`:
  - `crates/strata-app/src/tab_strip.rs:312-322, 349-358` (`open_in_new_tab`, `reopen`) and `crates/strata-app/src/tab_strip/drops.rs:79-91` (`open_tabs`) all delegate to `tabs_of::open`.
  - `crates/strata-app/src/shell/tabs.rs:383-392` calls `app.browser.navigate(location.clone())` directly instead of `set_awaited` + `application::argument::open`.
- `main` reference: `src/ui/window/composition/tabs.rs:237-260` (`open_in_new_tab` / `reopen_closed_tab` calling `await_location` + `open_argument::route_location`) and `src/ui/window/composition/tabs/tests/reopen.rs:112-157`.

## Proposed Fix

1. After porting the full `OpenRequest` pipeline in `BRW-NAV-04`, update `crates/strata-app/src/shell/tabs.rs:383-392` so opening a tab with `Some(location)` sets `app.window.here.awaited = Some(location.clone())`, retitles the window/tab, and invokes `application::argument::open(app, location)` instead of `app.browser.navigate(...)`.
2. Ensure `tab_strip::open_in_new_tab`, `tab_strip::reopen`, and `tab_strip::drops::open_tabs` all flow through that path.
3. Port `main`'s `reopening_a_deleted_directory_keeps_a_retryable_tab` and `open_in_new_tab_reuses_the_unavailable_overlay_for_a_missing_target` tests, plus a test middle-clicking an unmounted remote pin.

## Resolution

Updated `shell::tabs::open` (and added `shell::tabs::open_background`) so `tab_strip::open_in_new_tab`, `tab_strip::reopen`, and `tab_strip::drops::open_tabs` set the tab's awaited location, retitle the tab and window, and route through per-tab `application::open_argument` / `open_argument_in_tab`. Updated `OpenArgument` to deliver callbacks by `TabKey` across shown and parked tabs without aborting parked-tab requests on tab switch or leaking overlays/title/focus onto the active tab, while aborting in-flight requests when closing a tab or window. Added behavioral tests in `crates/strata-app/src/tab_strip/tests/reopen.rs` and `crates/strata-app/src/tab_strip/tests/drops.rs` covering deleted-folder reopen + Retry, closing an unavailable tab onto the closed-tab stack, missing `open_in_new_tab`, middle-clicking an unmounted remote sidebar pin, drag-to-open-tabs for missing/unmounted folders, and background tab loading/overlays.
