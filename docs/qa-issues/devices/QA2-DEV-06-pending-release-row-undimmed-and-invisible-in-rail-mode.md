---
id: QA2-DEV-06
title: "Pending release row has no visual dimming in full sidebar and zero visual pending cue in collapsed rail mode (and hides spinner from a11y)"
status: fixed
severity: P2
area: devices
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [devices/volumes/release]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-DEV-06: Pending release row has no visual dimming in full sidebar and zero visual pending cue in collapsed rail mode (and hides spinner from a11y)

## Summary

While a device release (Eject, Unmount, or Lock) is pending after hiding the release overlay, `device_row` renders the row's drive icon and text at 100% full brightness in the full sidebar (despite calling `.disabled(true)`), marks the inline spinner `.a11y_hidden()`, and in **collapsed rail mode** renders an ordinary `rail_row(look, icon, selected)` with **neither a spinner nor opacity dimming**. Combined with the missing `"Writing to device…"` header indicator (`DEV-06`), a user in rail mode who hides the overlay gets zero visual signal that data is still flushing and the drive is unsafe to unplug.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-dev` session on Rune `81d3d067`:
    - Triggered held eject on `Slow USB` (`/dev/sde1`), waited 500 ms for `"Ejecting"` overlay, clicked `Hide`.
    - **Full sidebar** (`hover-eject-81d3d067.png` + `query: tree`):
      - Both `Slow USB` and `Busy Proc Stick` show a trailing spinner, but their drive icons and text labels render at **100% full brightness** — visually identical in ink intensity to idle devices like `Clone Stick`.
      - In `query: tree`, `button#sidebar-device-/dev/sde1` has `description="Writing data to the drive. Do not unplug it."`, while `busy_slot`'s spinner is completely omitted from the a11y tree (`.a11y_hidden()`).
    - **Rail mode** (`{"key":"ctrl+b"}` + `query: tree`):
      - `button#sidebar-device-/dev/sde1` renders `rail_row(look, icon, selected)` (`(4,235 24x24)`) with the exact same un-dimmed `IconName::Drive` glyph and zero spinner — 100% visually indistinguishable from idle drives.

## Reproduction Steps

1. Start a QA session with `--bus` and a fake `RemoteVolumeMonitor` providing a removable device `Slow USB` with `hold_release: true`.
2. Click `Eject` on `Slow USB`, wait 500 ms for the `"Ejecting"` overlay, and click `Hide`:
   ```json
   {"click":{"role":"button","name":"Eject","within":{"sidebar":"Slow USB"}}}
   {"sleep":500}
   {"click":{"role":"button","name":"Hide"}}
   ```
3. Capture a screenshot and run `{"query":"tree"}` in full sidebar mode: observe `Slow USB`'s drive icon and label are not dimmed, and the spinner is hidden from a11y.
4. Toggle to collapsed rail mode (`{"key":"ctrl+b"}`), capture a screenshot, and observe `Slow USB` has zero spinner and zero dimming — visually identical to idle devices.

## Expected vs Actual

- **Expected**:
  - In full sidebar mode, pending release rows render their leading icon and label visually dimmed/insensitive (matching GTK `.disabled` / `opacity` styling in `main`) alongside the full-contrast trailing spinner, and expose the spinner/busy state accessibly.
  - In collapsed rail mode, pending release rows visibly indicate pending release (e.g., replacing the drive icon with the spinner or overlaying/dimming the icon cleanly) so users never mistake a flushing drive for idle/safe to unplug.
- **Actual**:
  - Full sidebar shows un-dimmed icon and label (`.disabled(true)` only disables interaction in Rune without automatically styling child text/icons) and hides the spinner from a11y.
  - Collapsed rail mode shows neither a spinner nor dimming.

## Root Cause

- `crates/strata-components/src/sidebar/rows.rs:425-441` (`device_row`):
  - Line `425-426`: when `ctx.rail` is `true`, unconditionally calls `rail_row(look, icon, selected)` without checking `d.pending`.
  - Lines `437-441`: when `d.pending` is `true`, returns `dress(ctx, el, &spec).description(ctx.labels.device.releasing).disabled(true)` without reducing icon/label opacity (e.g., `0.5` / `text_muted`) or suppressing hover highlight.
- `crates/strata-components/src/sidebar/rows.rs:71-83` (`busy_slot`): attaches `.a11y_hidden()` at line `82` instead of exposing `role("progressbar")` / accessible status on the spinner (or keeping the row cleanly labelled with disabled + busy semantics).

## Proposed Fix

1. In `crates/strata-components/src/sidebar/rows.rs`:
   - In **full sidebar mode** when `d.pending` is `true`, dim the leading drive icon and label text (e.g., `look.kit.c.text_muted` / `.opacity(0.55)`) and suppress row hover fill while keeping the trailing `busy_slot` spinner at full contrast.
   - In **collapsed rail mode** when `d.pending` is `true`, render the `Spinner` (sized to `look.icon_size.md` / `action_icon_size(look)`, `look.kit.c.icon_accent`) in place of the static drive icon (and update the rail tooltip to include the releasing state, e.g., `"{label} — {releasing}"`).
   - Expose the pending spinner / row state cleanly in accessibility (avoid suppressing a11y on `busy_slot` if it carries `role("progressbar")` + `label(ctx.labels.device.releasing)`, or ensure the disabled button clearly reports both disabled and releasing status without duplicating announcements).
2. Add component tests in `crates/strata-components/src/sidebar/` verifying pending `Device` rows dim content in full mode and render the spinner in rail mode.

## Resolution

Updated `device_row`, `full_row`, `row_shell`, `busy_slot`, and `dress` in `crates/strata-components/src/sidebar/rows.rs`:

- In full sidebar mode, pending release rows dim the leading drive icon and label text via `.layer_opacity(0.5)` (matching `rune-kit` disabled controls across all themes) and suppress hover/press background fills while keeping the trailing `busy_slot` spinner at full `1.0` contrast.
- In collapsed rail mode, pending release rows replace the static drive icon with the `busy_slot` spinner (`slot::icon_box(look)`, `look.kit.c.icon_accent`) at full contrast, suppress hover/press fills, and include the releasing status in the rail hover tooltip (`"{label} — {releasing}"` when a releasing label is supplied).
- Exposed `busy_slot` in AccessKit with `role("progressbar")` and the localized `ctx.labels.device.releasing` label (while hiding the inner `Spinner`'s default `"Loading"` label so assistive tech never reads duplicates) in both full and rail modes.
- Added behavioral and rendering regression tests in `crates/strata-components/src/sidebar/tests.rs` covering dark/light themes, full/rail modes, hover/press suppression, rail tooltips, and AccessKit output.
