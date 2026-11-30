---
id: INT-DSK-04
title: "Inside Flatpak, `Open With…` launches the default app instead of the desktop application chooser"
status: fixed
severity: P1
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/open-with]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# INT-DSK-04: Inside Flatpak, `Open With…` launches the default app instead of the desktop application chooser

## Summary

When Strata runs inside a Flatpak sandbox (`/.flatpak-info` present, so `apps::uses_portal()` is `true`), choosing **Open With…** never opens the host desktop's application chooser. Instead, it silently opens the selected file(s) in the host's default application, behaving identically to plain **Open**.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/open_with/launch.rs:254-275`, `crates/strata-app/src/open_with.rs:151-155`, and `crates/strata-app/src/open_with/menu.rs:263-267`. `launch_with_portal(files, later)` takes no `always_ask` parameter and unconditionally calls `gio::AppInfo::launch_default_for_uri_future(uri.as_str(), Some(&context))` for both `launch_selected_default` (`menu.rs:265`) and `show_chooser` (`open_with.rs:153`).

## Reproduction Steps

1. Run Strata in a Flatpak sandbox (where `/.flatpak-info` exists so `apps::uses_portal()` returns `true`) with `xdg-desktop-portal` running.
2. Right-click a file with a registered default application and select **Open With…** (or press the `OPEN_WITH` shortcut).
3. Observe what D-Bus request is sent / what happens on screen.
4. Observe that the file opens immediately in the host default application instead of displaying the desktop portal's application chooser (`org.freedesktop.portal.OpenURI.OpenFile` with `ask: true`).

## Expected vs Actual

- **Expected**: On `main` (`src/ui/open_with/launch.rs:13-49`, `src/ui/open_with/dialog.rs:509-515`), `launch_with_portal(parent, files, always_ask)` passes `always_ask = false` for activation/**Open** and `always_ask = true` for **Open With…**, opening files one at a time via `org.freedesktop.portal.OpenURI` (`ask: true` shows the desktop app chooser) and stopping without error when the user dismisses the portal dialog (`Cancelled` / response `1`).
- **Actual**: `launch_with_portal` omits `always_ask` and calls `gio::AppInfo::launch_default_for_uri_future`, which never sets `ask = true` on `org.freedesktop.portal.OpenURI.OpenFile`.

## Root Cause

- `crates/strata-app/src/open_with/launch.rs:254-275`: `launch_with_portal(files: Vec<gio::File>, later: Later<App>)` replaced `main`'s `gtk::FileLauncher::set_always_ask(always_ask)` with `gio::AppInfo::launch_default_for_uri_future`, which has no `always_ask` / `ask` portal option.
- `crates/strata-app/src/open_with.rs:151-155`: `show_chooser` calls `launch::launch_with_portal(spec.files, ...)` without indicating `always_ask = true`.
- `crates/strata-app/src/open_with/menu.rs:263-267`: `launch_selected_default` calls the exact same `launch::launch_with_portal(selection.files, ...)`.
- `main` reference: `src/ui/open_with/launch.rs:13-49`, `src/ui/open_with/dialog.rs:509-515`.

## Proposed Fix

- Add `always_ask: bool` to `launch_with_portal` (passing `true` from `open_with::show_chooser` and `false` from `launch_selected_default` / default activation).
- When `apps::uses_portal()` is true, call `org.freedesktop.portal.OpenURI.OpenFile` directly over the session D-Bus (`gio::DBusConnection` with `UnixFDList` for local files, and `OpenURI` for non-local URIs) passing `{"ask": always_ask, "handle_token": ...}` (and `parent_window` when available), subscribing to `org.freedesktop.portal.Request::Response`.
- Treat portal response code `1` (user cancelled/dismissed) as non-error and stop launching remaining files in the batch; surface response code `2` or D-Bus errors via `error_dialog::show`.
- Add a unit/mock-D-Bus test asserting `ask = true` for **Open With…** and `ask = false` for **Open**, plus silent batch termination on response `1`.

## Resolution

- Added `always_ask: bool` to `open_with::launch::launch_with_portal`, passing `matches!(spec.context, OpenWithContext::Explicit)` from `open_with::show_chooser` (`true` for **Open With…**, `false` for single-file activation fallback) and `false` from `open_with::menu::launch_selected_default` (multi-selection **Open**).
- Implemented an async `org.freedesktop.portal.OpenURI` client in `crates/strata-app/src/open_with/portal/mod.rs` using `gio::DBusConnection`: local files and directories are opened off the UI thread via `gio::spawn_blocking` and sent via `OpenFile` with `gio::UnixFDList`, while non-local URIs use `OpenURI`, passing `{"handle_token": ..., "ask": always_ask}`.
- Subscribes to `org.freedesktop.portal.Request::Response` on the predicted request object path before invoking the portal method (and re-subscribes if a portal returns a non-predicted handle path), cleans up signal subscriptions and connection-closed guards on completion/error/drop, stops remaining batch items silently on response code `1` (user cancelled), and surfaces response code `2` / D-Bus / FD errors via `error_dialog::show`.
- Added private-`dbus-daemon` protocol and end-to-end Flatpak UI tests in `crates/strata-app/src/open_with/portal/tests.rs` and `crates/strata-app/src/open_with/tests.rs`.
