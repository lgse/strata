---
id: BRW-NAV-11
title: "Location path completion ignores rebound `focus_next` / `focus_previous` keys (and chooser `open_in_new` flag is unwired)"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/navigation/location-bar/completion, browser/navigation/location-bar]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-11: Location path completion ignores rebound `focus_next` / `focus_previous` keys (and chooser `open_in_new` flag is unwired)

## Summary

`strata-components`'s `LocationBar` exposes `.complete_keys(&[Chord])` (to honor user-rebound `focus_next` / `focus_previous` shortcuts for path completion, `lgse/strata#1885`) and `.open_in_new(bool)` (to omit middle-click crumb handlers in the portal file chooser, `lgse/strata#2038`), but `strata-app` never calls either builder method. Rebound completion keys therefore do nothing in the location entry, and file-chooser crumbs still attach middle-click handlers.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/location/mod.rs:72-84`: `LocationBar::new(...)` chains only `.dnd(...)`, `.content_types(...)`, `.drop_action(...)`, `.labels(...)`, and `.build(...)`, omitting both `.complete_keys(...)` and `.open_in_new(...)`. As a result, `LocationBar` always falls back to `default_complete_keys()` (`["tab", "shift+tab"]`) in `crates/strata-components/src/location_bar/build.rs:178-183` and `open_in_new = true`.

## Reproduction Steps

1. In `$XDG_CONFIG_HOME/strata/settings.toml`, add a custom binding to `focus_next` under `[keymap.default]` (for example, `focus_next = ["Tab", "F7"]`).
2. Launch Strata, press `Ctrl+L`, type a partial path prefix (e.g., `/tmp/doc`), and press `F7`.
3. Observe that `F7` does not trigger or cycle path completion; only hardcoded `Tab` / `Shift+Tab` work.
4. Open the portal file chooser and inspect ancestor breadcrumb elements: they still attach `on_middle_press` handlers because `.open_in_new(false)` is never passed.

## Expected vs Actual

- **Expected**: Keys bound to `focus_next` / `focus_previous` in the active keymap trigger and cycle location path completion (`lgse/strata#1885`), and chooser mode passes `.open_in_new(false)` so ancestor crumbs omit middle-click handlers (`lgse/strata#2038`).
- **Actual**: Path completion only responds to hardcoded `Tab` / `Shift+Tab`, and `.open_in_new(...)` is never wired in chooser mode.

## Root Cause

- `strata-next`: `crates/strata-app/src/location/mod.rs:72-84` fails to call `LocationBar::complete_keys` and `LocationBar::open_in_new` even though both methods are already implemented in `crates/strata-components/src/location_bar/build.rs:110-123`.
- `main` reference: `src/ui/browser/location/completion.rs:514-560` and `src/ui/browser/location/breadcrumbs.rs`.

## Proposed Fix

1. In `crates/strata-app/src/location/mod.rs:72-84`, resolve the current `FOCUS_NEXT` and `FOCUS_PREVIOUS` chords from the active keymap and pass them to `.complete_keys(&chords)`.
2. Pass `.open_in_new(!app.browser.is_chooser_mode())` on the same `LocationBar` builder.
3. Add an offscreen test in `crates/strata-app/src/location/completion/tests.rs` binding `F7` to `focus_next` in `[keymap.default]` and verifying `F7` completes a partial path in the location bar.

## Resolution

Wired both `LocationBar::complete_keys` and `LocationBar::open_in_new(!app.browser.is_chooser_mode())` in `crates/strata-app/src/location/mod.rs`:
- Resolved the active map's `COMPLETE` bindings (ignoring Shift and keeping user-added plain printable keys typed, matching `strata-desktop`'s `COMPLETE.ignoring(SHIFT)` rule) via `shortcuts::binding_chord` so both user-rebound `complete` keys and structural `focus_next` / `focus_previous` aliases (rewritten to canonical `Tab` / `Shift+Tab` by `commands::key_preview`) trigger single-step location path completion cleanly without double-firing.
- Passed `.open_in_new(!app.browser.is_chooser_mode())` so file chooser breadcrumbs omit middle-click open-in-new handlers.
- Added offscreen regression tests in `crates/strata-app/src/location/completion/tests.rs` and `crates/strata-app/src/location/tests.rs`.
