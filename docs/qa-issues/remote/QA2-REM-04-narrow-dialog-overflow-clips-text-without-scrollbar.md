---
id: QA2-REM-04
title: "Narrow-window overflow in Verify server identity and Connect to server clips warning/error text with no visible scrollbar"
status: fixed
severity: P2
area: remote
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [remote/file-providers/network-locations, browser/sidebar/connect-to-server, app/dialogs]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-REM-04: Narrow-window overflow in Verify server identity and Connect to server clips warning/error text with no visible scrollbar

## Summary

When `StrataDialog` bodies overflow vertically in narrow or short windows (e.g., `420×360`), critical dialog content—such as the missing-fingerprint security warning in **Verify server identity** and the inline connection error plus `"Pin to sidebar"` checkbox in **Connect to server**—is hard-clipped off the bottom edge (or sliced mid-line) of the scroll viewport with **no visible scrollbar** or scroll indicator to tell the user more content exists below.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - **Verify server identity (`text_size=14`, `420×360`)**: Live `ver-rem` SFTP host-key prompt (`qa2-rem04-hostkey-narrow.png`): the entire final security warning paragraph (`"If the server did not provide a fingerprint, verify it outside Strata before continuing."`) is clipped completely below the bottom edge of `scroll-view#mount-question-body` with zero visible scrollbar cue.
  - **Connect to server (`text_size=24`, `420×360`)**: Live `ver-rem` session after submitting `sftp://user@host.invalid/share` (`qa2-rem04-connect-narrow.png`): the inline error text (`"The sftp:// backend isn't / installed. Install your…"`) is horizontally sliced mid-glyph along the bottom edge of `scroll-view#connect-server-1-body`, `"Pin to sidebar"` is completely hidden below the fold, and zero scrollbar is rendered.

## Reproduction Steps

1. **Connect to server overflow (`text_size=24`)**:
   - Launch with `--pref text_size=24`.
   - Right-click `Network` in sidebar (`{"click":{"role":"button","name":"Network"},"button":3}`) → `{"click":{"role":"menu item","name":"Connect to server…"}}`.
   - Submit an unreachable/uninstalled URI (`{"type":"sftp://user@host.invalid/share"}`, `{"key":"Return"}`, `{"wait":1400}`).
   - Resize to `{"resize":{"width":420,"height":360}}` and capture a screenshot.
2. **Verify server identity overflow (`text_size=14`)**:
   - Start `gvfsd` + disposable `sshd` with an unknown host key and connect via `Ctrl+L` → `sftp://<user>@<ip>:2222/<dir>` (`GIO_USE_VFS=gvfs`).
   - When `Verify server identity` opens, resize to `{"resize":{"width":420,"height":360}}` and capture a screenshot.

## Expected vs Actual

- **Expected**: Whenever a `StrataDialog` body overflows its viewport height, a visible scrollbar (or scroll cue) is rendered along the right edge of the dialog body so users immediately see that warnings, error details, or checkboxes continue below the fold.
- **Actual**: Overflowing dialog bodies clip text mid-line or hide entire warning paragraphs and checkboxes with zero visual indication that the body is scrollable.

## Root Cause

- `crates/strata-components/src/dialog/action.rs:448-466`: `StrataDialog::build` creates `scroll-view#{key}-body` using bare `.scroll(ScrollSpec { stick_bottom: false })` without attaching a `strata_components::scroll::Bar` overlay (compare `crates/strata-app/src/settings_dialog/mod.rs:761-786`, which wires `.on_scroll_offset(bar.watch())` and overlays `bar.build(...)`). Because Rune's `.scroll(...)` container does not paint a built-in scrollbar on its own, overflowing `StrataDialog` bodies never display a scrollbar.

## Proposed Fix

1. Attach a `strata_components::scroll::Bar` (e.g., via an internal or keyed `Bar` handle / Rune scroll-bar component) to `StrataDialog`'s `{key}-body` scroll container in `crates/strata-components/src/dialog/action.rs:448-466` so any overflowing `StrataDialog` automatically renders a visible scrollbar when `content_height > viewport_height` (and also consider adding bottom padding `.pb(space.sm)` inside the scroll child so the last control isn't flush with the footer edge).
2. Add a visual/layout test in `crates/strata-components/src/dialog/` verifying that an overflowing `StrataDialog` exposes and renders its scrollbar indicator when constrained to a short viewport (e.g., `420×360`).

## Resolution

Attached a `strata_components::scroll::Bar` overlay (`BarMode::Always`, styled via `BarLook::app(look)` and persisted per `(runtime_id, dialog_key)` with automatic unmounted pruning) to `StrataDialog`'s `{key}-body` scroll container (`crates/strata-components/src/dialog/action.rs`). Any overflowing `StrataDialog` body now renders a visible, draggable, wheel-forwarding scrollbar (`{key}-body-scrollbar`) whenever content overflows its viewport and keeps it hidden when content fits. Moved `space.sm` of vertical spacing from the footer's top padding into the body's bottom padding so bottom controls stay clear of the scroll clip edge without increasing non-overflowing dialog height. Added behavioral regression tests in `crates/strata-components/src/dialog/tests.rs`.
