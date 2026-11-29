---
id: INT-DSK-19
title: "Activating an application `.desktop` launcher opens it in its default app instead of launching the app (`lgse/strata#2040`)"
status: open
severity: P3
area: integration
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [integration/open-with]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# INT-DSK-19: Activating an application `.desktop` launcher opens it in its default app instead of launching the app (`lgse/strata#2040`)

## Summary

Activating a `Type=Application` `.desktop` file in Strata opens the `.desktop` file itself in the default handler for `application/x-desktop` (typically a text editor) instead of launching the application described by the launcher. This is an existing tracked gap from `main` (`lgse/strata#2040`) carried over identically to `strata-next`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/open_with/launch.rs:188-209`: `read_web_link` checks `.desktop` files only via `WebLink::from_desktop_entry(...)`, which matches only `Type=Link` entries with no `Exec=` and a credential-free `http(s)://` `URL=`. All `Type=Application` `.desktop` launchers return `None` and fall through to `resolve_default_application`, opening the `.desktop` text file in the default text editor.

## Reproduction Steps

1. Create a standard Freedesktop `Type=Application` `.desktop` launcher file (e.g., `demo.desktop` with `Type=Application`, `Name=Demo`, `Exec=...`) in a browsed directory.
2. Activate `demo.desktop` (press `Enter` or double-click).
3. Observe that Strata opens `demo.desktop` in the default `application/x-desktop` / text-editor handler rather than launching the application defined in `Exec=`.

## Expected vs Actual

- **Expected**: Tracked upstream in `lgse/strata#2040`: activating a trusted `Type=Application` `.desktop` launcher should launch (or prompt/confirm before launching) the application specified by the `.desktop` entry rather than opening its source text in an editor.
- **Actual**: Identical to `main` (`src/ui/browser/desktop.rs:109-132`), `crates/strata-app/src/open_with/launch.rs:188-209` only handles `Type=Link` web-link `.desktop` files and falls through to default file activation for `Type=Application`.

## Root Cause

- `crates/strata-app/src/open_with/launch.rs:188-209`: `read_web_link` delegates to `WebLink::from_desktop_entry`, which intentionally rejects entries with `Type != Link` or an `Exec=` field. No dedicated `gio::DesktopAppInfo::from_filename` launch/confirmation path exists for `Type=Application` launchers.
- `main` reference: `src/ui/browser/desktop.rs:109-132` (tracked in `lgse/strata#2040`).

## Proposed Fix

- Track alongside upstream `lgse/strata#2040` (no regression relative to `main`).
- When implementing `#2040`, parse local regular `.desktop` files with `Type=Application` via `gio::DesktopAppInfo::from_filename`, apply appropriate trust/executable confirmation semantics (comparable to executable script confirmation in `crates/strata-app/src/run.rs`), and launch via `DesktopAppInfo::launch` with `launch_context()`.
- Add unit tests distinguishing `Type=Link`, `Type=Application`, and malformed `.desktop` files.
