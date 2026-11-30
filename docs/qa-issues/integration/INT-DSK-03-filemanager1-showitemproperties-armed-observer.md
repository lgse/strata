---
id: INT-DSK-03
title: "`FileManager1::ShowItemProperties` leaves an armed `LoadFinished` observer after an in-place reveal"
status: fixed
severity: P2
area: integration
source_pass: pass1
category: "Rune Bug"
feature_nodes: [integration/file-manager-interface]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# INT-DSK-03: `FileManager1::ShowItemProperties` leaves an armed `LoadFinished` observer after an in-place reveal

## Summary

When `org.freedesktop.FileManager1.ShowItemProperties` reveals an item inside a directory that is already loaded in the browser, `application::reveal::open` opens the Properties dialog immediately but never disarms the `BrowserEvent::LoadFinished` observer it attached first. The next time that directory finishes reloading (for example on `F5` or an external filesystem change), the Properties dialog unexpectedly pops open a second time.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/application/reveal.rs:14-54`: lines `24-26` call `show_properties_once_listed(app, directory.clone())`, which registers a permanent `app.browser.observe(...)` callback capturing `waiting = Rc::new(Cell::new(true))` (lines `35-53`). When `app.browser.reveal_locations(directory, selection)` returns `true` (already loaded, revealed in place) at line `27`, line `29` schedules `show_focused_properties` without setting `waiting.set(false)`.

## Reproduction Steps

1. Start Strata with a directory `/tmp/demo` already loaded containing `notes.txt` (for example on a session D-Bus with `org.freedesktop.FileManager1` exported).
2. Invoke `org.freedesktop.FileManager1.ShowItemProperties(["file:///tmp/demo/notes.txt"], "")` targeting the already-loaded directory so `browser.reveal_locations(...)` returns `true` (in-place reveal).
3. Close the Properties dialog that opens (`Escape`).
4. Press `F5` (or modify a file in `/tmp/demo` to trigger a directory reload emitting `BrowserEvent::LoadFinished`).
5. Observe that the Properties dialog unexpectedly opens a second time.

## Expected vs Actual

- **Expected**: On `main` (`src/ui/browser/events/reveal.rs:184-201`), when `browser.reveal_locations(...)` succeeds in place, `self.pending_properties.take()` immediately consumes the pending properties request so subsequent `LoadFinished` events do not reopen Properties.
- **Actual**: `show_properties_once_listed` (`crates/strata-app/src/application/reveal.rs:33-54`) leaves `waiting == true` permanently attached to `app.browser.observe(...)` after an in-place reveal; the next `LoadFinished` on that directory fires `show_focused_properties` again.

## Root Cause

- `crates/strata-app/src/application/reveal.rs:24-30`: `open()` registers `show_properties_once_listed(app, directory.clone())` before calling `app.browser.reveal_locations(directory, selection)`, and returns no handle to cancel `waiting` when `reveal_locations` returns `true`.
- `crates/strata-app/src/application/reveal.rs:33-54`: `show_properties_once_listed` pushes a new permanent closure into `app.browser.observe` on every call, leaking inert closures over time as well as leaving `waiting` armed on in-place reveals.
- `main` reference: `src/ui/browser/events/reveal.rs:184-201`.

## Proposed Fix

- Either store `pending_properties: Option<Location>` on a window/tab part (cleared immediately when `reveal_locations` returns `true`, matching `main` and avoiding permanent closure accumulation in `app.browser.observe`), or have `show_properties_once_listed` return the `Rc<Cell<bool>>` handle and call `waiting.set(false)` in `open()` when `reveal_locations` returns `true` (or only register `show_properties_once_listed` in the `!reveal_locations(...)` branch).
- Add a unit test invoking `application::reveal::open` with `properties: true` on an already-loaded folder, closing Properties, triggering `reload_active()`, and asserting Properties does not reopen.

## Resolution

Moved pending `FileManager1::ShowItemProperties` reveal state onto the per-tab `Properties` part (`pending_reveal: Option<PendingReveal>`) observed once per tab via `Part::listen` instead of attaching permanent closures in `application::reveal::open`. In-place reveals now open Properties immediately without arming `pending_reveal`, non-properties reveals clear any pending request, and `LoadFinished`, `LoadFailed`, `Reset`, `ColumnsTruncated`, non-mountable `LocationNavigationRejected`, mount abandonment, and tab hide clear `pending_reveal` cleanly. Added behavioral regression tests in `crates/strata-app/src/application/tests.rs`.
