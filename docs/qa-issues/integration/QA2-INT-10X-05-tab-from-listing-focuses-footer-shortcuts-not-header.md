---
id: QA2-INT-10X-05
title: "Tab from the file list in 10xer mode focuses footer F1 Shortcuts instead of the window header"
status: fixed
severity: P2
area: integration
source_pass: pass2
category: "Parity Gap"
feature_nodes: [integration/10xer-mode]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-INT-10X-05: `Tab` from the file list in 10xer mode focuses footer `F1 Shortcuts` instead of the window header

## Summary

Pressing `Tab` once from the file listing in 10xer mode moves keyboard focus to the footer's `F1 Shortcuts` toggle button instead of moving directly to the window header (`Toggle sidebar (Ctrl+N)`), requiring a second `Tab` to reach the header. Compounded by `INT-10X-12`, pressing `j` while `F1 Shortcuts` is focused also immediately steps the listing cursor down rather than only returning focus.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-int-10x`, Rune `81d3d067`, Columns view, `tenxer_mode = true`, focused on `alpha_folder`):
    ```text
    Tab #1 -> focus: button role="toggle button" name="F1 Shortcuts"
    Tab #2 -> focus: button role="toggle button" name="Toggle sidebar (Ctrl+N)"
    ```
  - Source verified at `crates/strata-components/src/footer/bar.rs:286-293` (`button#footer-shortcuts` unconditionally sets `.focusable(true)` in the tab order directly after the main body) and `crates/strata-app/src/tenxer/keys.rs` (no `FOCUS_NEXT` handler routing `Tab` from the listing to the header).

## Reproduction Steps

1. Start `strata --qa` with `--pref tenxer_mode=true --pref view_mode=columns` with keyboard focus on the first listing item (`alpha_folder`).
2. Send `{"key":"Tab"}` once and run `{"query":"tree"}`.
3. Observe `focus: button role="toggle button" name="F1 Shortcuts"` instead of `button#header-sidebar-toggle` (`Toggle sidebar (Ctrl+N)`).
4. Send `{"key":"Tab"}` a second time and observe focus only now reaches the window header.

## Expected vs Actual

- **Expected**: Per `features/integration/10xer-mode/index.md` (`Tab` from the file list focuses the window header; `Enter` and `Space` activate the header control, and `h` or `j` return to the files), pressing `Tab` once from the file listing moves focus directly to the window header.
- **Actual**: The first `Tab` lands on `button#footer-shortcuts` (`F1 Shortcuts`) in the footer; reaching the window header requires two `Tab` presses.

## Root Cause

- `crates/strata-components/src/footer/bar.rs:286-293` builds `button#footer-shortcuts` with `.focusable(true)` directly after the main body in the window's element tree, so Rune's default sequential `Tab` traversal always visits `footer-shortcuts` before wrapping around to the top-bar `group#header`.
- `crates/strata-app/src/tenxer/keys.rs` does not intercept `FOCUS_NEXT` (`Tab`) from the listing in 10xer mode to jump straight to the header (nor does `footer/bar.rs` skip `footer-shortcuts` in 10xer mode's primary Tab loop).

## Proposed Fix

- In `crates/strata-app/src/tenxer/keys.rs` (inside `listing_keys` or `tenxer_stage`), handle `FOCUS_NEXT` (`Tab`) when `at.in_view()` in a browser window (non-chooser; chooser Tab cycle is tracked separately in `INT-DSK-12`) to move focus directly to the first focusable header control (`header-sidebar-toggle` / `shell::header_first(app)`), or keep `F1 Shortcuts` reachable via `F1` / `Shift+Tab` / dedicated focus order matching `main`.
- Pair with `INT-10X-12` so `h`/`j` from header controls (and from `F1 Shortcuts` if ever focused) cleanly returns focus to the listing without executing a listing navigation step.
- Add an offscreen test pressing `Tab` once from the file list in 10xer mode and asserting focus lands in `group#header`.

## Resolution

Added `FOCUS_NEXT` and `FOCUS_PREVIOUS` handlers (`tenxer-tab-next` / `tenxer-tab-previous`) at `Stage::FocusNavigation` in `crates/strata-app/src/tenxer/keys.rs` for non-chooser browser windows in 10xer mode, matching `main`'s `tenxer_pane_focus`:

- Pressing `Tab` (`FOCUS_NEXT`) from the file listing focuses `header-sidebar-toggle` directly instead of landing on `footer-shortcuts`.
- Pressing `Shift+Tab` (`FOCUS_PREVIOUS`) from the file listing keeps focus on the file listing.
- Pressing `Tab` or `Shift+Tab` from surrounding chrome (header, `footer-shortcuts`, sidebar) returns focus to the active file listing.
- Preview drawer focus, chooser Tab cycling, text fields/prompts/modals/popovers, and default mode remain unchanged, and `F1 Shortcuts` stays reachable via `F1` and pointer click.
- Added offscreen regression tests in `crates/strata-app/src/tenxer/keys/tests.rs` covering Columns, List, Icons, `h`/`j` return from the header without stepping the cursor, `footer-shortcuts` return, and open-preview behavior.
