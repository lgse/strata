---
id: QA2-DEV-07
title: "`\"Passphrase required\"` dialog clips bottom body controls (`\"Password storage\"` radio group / input) with no scrollbar cue at short window height (`420×300`)"
status: fixed
severity: P3
area: devices
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [devices/volumes/encrypted]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-DEV-07: `"Passphrase required"` dialog clips bottom body controls (`"Password storage"` radio group / input) with no scrollbar cue at short window height (`420×300`)

## Summary

At a short/narrow window size (`420×300`), the `"Passphrase required"` modal dialog (`mount-password-dialog`) shrinks its scrollable `mount-password-body` viewport to `156 px` tall (`y=84..240`), clipping the `"Password storage"` radio group (`Don't remember`, `Until logout`, `Forever`) down to a ~4 px top-border sliver — or even pushing controls completely below `y=240` when additional fields/banners are present. Because `StrataDialog` creates `{key}-body` with `.scroll(...)` and **no visible scrollbar indicator**, users see silently truncated controls with no visual hint that the dialog body can scroll.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-dev` session on Rune `81d3d067` at `420×300` opening `"Passphrase required"` on `Vault One`:
    - `dialog#mount-password-dialog` bounds: `(12,12 396x276)`
    - `scroll-view#mount-password-body` bounds: `(12,84 396x156)` (bottom `y=240`)
    - Lower body child bounds extended past `y=240` (`(28,244 364x24)` with `ANONYMOUS_SUPPORTED`, and `(28,236 364x32)` — 4 px visible sliver — for `radio-group#mount-password-remember` under `SAVING_SUPPORTED`), with **zero scrollbar element** inside `mount-password-dialog` in `query: tree`.
  - Source verified at `crates/strata-components/src/dialog/action.rs:448-466`: `{key}-body` attaches `.scroll(ScrollSpec { stick_bottom: false })` with no `crate::scroll::Bar` overlay scrollbar or scroll-overflow cue.

## Reproduction Steps

1. Start a QA session with `--bus` and a fake `RemoteVolumeMonitor` providing a locked encrypted volume `Vault One` (`ask_password: true`, `GAskPasswordFlags::NEED_PASSWORD | SAVING_SUPPORTED`).
2. Resize the window to `420×300` and click `Vault One`:
   ```json
   {"resize":{"width":420,"height":300}}
   {"sleep":100}
   {"click":{"sidebar":"Vault One"}}
   {"sleep":250}
   {"query":"tree"}
   ```
3. Inspect the bounds of `scroll-view#mount-password-body` (`y=84..240`) vs `radio-group#mount-password-remember` (`y=236..268`), and take a screenshot.
4. Observe the `"Password storage"` radio group is clipped to a ~4 px sliver at the bottom edge of `mount-password-body` with no scrollbar indicator showing that the body scrolls.

## Expected vs Actual

- **Expected**: When a `StrataDialog` body (such as `"Passphrase required"`) overflows vertically at short window heights, a visible scrollbar indicator (and/or slightly tighter vertical padding on compact viewports) clearly communicates scrollability so controls like `"Password storage"` are not silently cut off to a 4 px sliver.
- **Actual**: `mount-password-body` clips `"Password storage"` to a 4 px sliver (or hides lower controls entirely when an error banner or Connect-as row is present) with no visible scrollbar cue.

## Root Cause

- `crates/strata-components/src/dialog/action.rs:448-466` (`StrataDialog::build`): builds the dialog body as a bare `.scroll(ScrollSpec { stick_bottom: false })` column without attaching a `crate::scroll::Bar` (or any overflow fade/scrollbar indicator) and with fixed `look.space.lg` gaps/padding (`:459-461`) regardless of available viewport height.
- `crates/strata-components/src/mount_prompts/view.rs:132-255` (`MountPrompts::password`): stacks message, optional error banner, optional Connect-as segmented control, input fields, and `"Password storage"` segmented control inside `StrataDialog`'s body.

## Proposed Fix

1. Attach an overlay scrollbar (`crate::scroll::Bar`, or an explicit scroll-indicator bar wired via `.on_scroll_offset`) to `StrataDialog`'s `{key}-body` scroll container in `crates/strata-components/src/dialog/action.rs:448-466` whenever content height exceeds viewport height, so all overflowing `StrataDialog`s (including `"Passphrase required"`) display a clear scrollbar cue.
2. Add bottom padding (`pb(space.md)` or `pb(space.lg)`) inside the scrolled inner column at `action.rs:457-465` so scrolling to the bottom leaves clean breathing room below the last control (`mount-password-remember`), and ensure tabbing to a clipped control scrolls it cleanly into view.
3. Add a layout test in `crates/strata-components/src/mount_prompts/` at `420×300` verifying that when `mount-password-body` overflows, the dialog exposes a visible scrollbar indicator and scrolling reveals `mount-password-remember` completely.

## Resolution

`StrataDialog`'s `{key}-body` scroll container (`crates/strata-components/src/dialog/action.rs`) renders a visible `strata_components::scroll::Bar` overlay (`{key}-body-scrollbar`, `BarMode::Always`) whenever content overflows while keeping it hidden when content fits, reserves `space.sm` of bottom breathing room inside the scroll content (balanced with footer top padding so non-overflowing dialog height is unchanged), and sets `.scroll_margin(space.lg)` on `{key}-body` so Tab / Shift+Tab focus-scrolling reveals the full focused control container (including outer radio-group/input borders) with breathing room clear of the viewport clip edges. Added behavioral regression tests in `crates/strata-components/src/mount_prompts/tests.rs` (at `420×300` and `800×700`) and `crates/strata-components/src/dialog/tests.rs`.
