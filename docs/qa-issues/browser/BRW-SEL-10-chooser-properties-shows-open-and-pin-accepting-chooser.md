---
id: BRW-SEL-10
title: "Properties dialog in the portal file chooser shows Open and Pin/Unpin, and clicking Open prematurely accepts the chooser"
status: fixed
severity: P1
area: browser
source_pass: pass1
category: "Rune Bug"
feature_nodes: [browser/properties, integration/portal-file-chooser]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-SEL-10: Properties dialog in the portal file chooser shows `Open` and `Pin/Unpin`, and clicking `Open` prematurely accepts the chooser

## Summary

When Properties is opened inside the portal file chooser, `strata-next` still mounts both the **Open** and **Pin/Unpin** footer buttons. Clicking **Open** invokes `app.browser.open_location(location)`, which emits `BrowserEvent::OpenRequested` — intercepted by the chooser listener to immediately accept and close the portal file chooser with that file.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/properties/view.rs:51-65` unconditionally appends `.action_tx("open", tr("Open"), actions::open_clicked)` (line 53) and `.action("pin", ...)` (lines 59-65) without checking `app.browser.is_chooser_mode()`.
  - `crates/strata-app/src/chooser/mod.rs:165-171` listens for `BrowserEvent::OpenRequested { location }` whenever `browser.is_chooser_mode()` and calls `accept::activate_file(app, &location, tx)`.

## Reproduction Steps

1. Open Strata in portal file chooser mode (`--portal` Open File chooser).
2. Select a file (or folder) and open **Properties** (`Alt+Enter` or context menu → Properties).
3. Observe both **Open** and (for folders) **Pin to sidebar** / **Unpin** appear in the dialog footer.
4. Click **Open** on a file; observe `BrowserEvent::OpenRequested` fires and prematurely accepts and closes the portal file chooser.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/browser/properties.rs:620, 630`), when `app.browser.is_chooser_mode()` (non-interactive portal chooser), Properties hides both **Open** and **Pin/Unpin** (leaving only Rename when applicable and Copy path).
- **Actual**: Both **Open** and **Pin/Unpin** are rendered in chooser Properties, and clicking **Open** triggers chooser acceptance.

## Root Cause

- `crates/strata-app/src/properties/view.rs:51-65` (`build_single`): omits `!app.browser.is_chooser_mode()` guards before adding the `"open"` and `"pin"` actions.
- `crates/strata-app/src/chooser/mod.rs:165-171`: converts any `BrowserEvent::OpenRequested` emitted by `actions::open_clicked` into `accept::activate_file(app, &location, tx)`.
- Reference in `main`: `src/ui/browser/properties.rs:620, 630` (`open.set_visible(self.interactive)` and `pin.set_visible(self.interactive && pin_action.is_some())`).

## Proposed Fix

1. In `crates/strata-app/src/properties/view.rs:51-65`, compute `let interactive = !app.browser.is_chooser_mode();` and gate both `.action_tx("open", ...)` and `.action("pin", ...)` on `interactive`.
2. Add a hosted unit test in `crates/strata-app/src/properties/tests.rs` (or `chooser/tests.rs`) opening Properties for both a file and a folder in chooser mode and asserting neither `properties-*-open` nor `properties-*-pin` buttons exist in the accessibility/UI tree.

## Resolution

- Gated the **Open** and **Pin/Unpin** footer actions in `crates/strata-app/src/properties/view.rs` (`build_single`) on `!app.browser.is_chooser_mode()`.
- Guarded `open_clicked`, `pin_clicked`, and `unpin_clicked` in `crates/strata-app/src/properties/actions.rs` against `app.browser.is_chooser_mode()` so chooser mode cannot emit `BrowserEvent::OpenRequested` or modify sidebar bookmarks from Properties.
- Added behavioral regression tests in `crates/strata-app/src/properties/tests.rs` verifying chooser Properties hides **Open** and **Pin/Unpin** and blocks premature acceptance/pin changes while normal browser Properties still mounts and wires them.
