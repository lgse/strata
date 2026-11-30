---
id: INT-DSK-11
title: "Floating destination choosers lack Hyprland centering rule, chooser app ID, and modal/transient parent attachment"
status: blocked-upstream
severity: P1
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/portal-file-chooser/window-placement, integration/portal-file-chooser]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: [anomalyco/rune#524]
consolidated_ids: []
---

# INT-DSK-11: Floating destination choosers lack Hyprland centering rule, chooser app ID, and modal/transient parent attachment

## Summary

In-process floating destination choosers (**Move to…**, **Copy to…**, **Extract to…**) open as ordinary top-level windows with the browser's `io.github.lgse.Strata` application ID, skip refreshing Hyprland's `strata-file-chooser-center` placement rule, and establish no modal or `transient_for` parent relationship with their originating browser window. As a result, tiling compositors like Hyprland tile them as regular windows instead of floating them centered and modal over the parent Strata window.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - Verified in `crates/strata-app/src/host/floating.rs:105-161` and `crates/strata-app/src/chooser/floating.rs:156-192`: `host/floating.rs:134-152` constructs `chooser_app(...)` and calls `rune::open_window(WindowSpec::from_app(&token, app).state(state))` without calling `window_geometry::prepare_chooser_placement()`, without setting `.app_id(CHOOSER_APPLICATION_ID)`, and without attaching a transient/modal parent.
  - **Partially UNBLOCKED by Rune `81d3d067` repin**: Rune PR `#2862` (`8fcbc157`, closing our `anomalyco/rune#2855`) shipped per-window `app_id` / `WM_CLASS` override in Rune `81d3d067` via:
    - `App::app_id(mut self, id: impl Into<String>) -> Self` (`crates/rune/src/app/options.rs:180`)
    - `WindowSpec::app_id(id: impl Into<String>)` (`crates/rune/src/window/spec.rs:150`)
    Applied in `Host::try_create` (`crates/rune/src/window/host/create.rs:82`) via `apply_unix_app_id` for both Wayland `app_id` and X11 `WM_CLASS`. Both `CHOOSER_APPLICATION_ID` (`io.github.lgse.Strata.FileChooser`) and `prepare_chooser_placement()` are therefore **immediately implementable on Strata's side**.
  - **Remaining upstream Rune gap**: First-class in-process `TransientParent::Window(WindowHandle)` + modal attachment remains tracked upstream in `anomalyco/rune#524`.

## Reproduction Steps

1. Run Strata under Hyprland (or Sway/X11) with a browser window open.
2. Right-click a file and choose **Move to…** (or **Copy to…** / **Extract to…**).
3. Inspect the newly opened chooser window via `hyprctl clients` and `hyprctl rules` (or `xprop` on X11).
4. Observe that:
   - Its Wayland `app_id` / X11 `WM_CLASS` is `io.github.lgse.Strata` instead of `io.github.lgse.Strata.FileChooser`.
   - Hyprland's `strata-file-chooser-center` float/center rule was never refreshed or matched, so the chooser tiles beside the browser window.
   - The chooser is not attached as modal / transient-for the originating browser window.

## Expected vs Actual

- **Expected**: On `main` (`src/ui/chooser/destination.rs:94-99`, `src/ui/chooser/layout.rs:195-215, 706-712`), floating destination choosers:
  1. Refresh Hyprland's `strata-file-chooser-center` rule via `prepare_chooser_placement()` before opening.
  2. Report `io.github.lgse.Strata.FileChooser` (`CHOOSER_APPLICATION_ID`) so compositor float/center rules match destination choosers without affecting browser windows.
  3. Attach as modal and transient-for the originating browser window.
- **Actual**: `host/floating.rs:105-161` opens a plain `rune::open_window` inheriting `io.github.lgse.Strata`, skipping `prepare_chooser_placement()`, and setting no modal/transient parent.

## Root Cause

- `crates/strata-app/src/host/floating.rs:134-152`: opens the floating chooser via `chooser_app(...)` + `WindowSpec::from_app(&token, app)` without calling `.app_id(CHOOSER_APPLICATION_ID)`, without invoking `strata_desktop::window_geometry::prepare_chooser_placement()`, and without parenting the floating window to the originating browser window's `WindowHandle`.
- In-process `transient_for` + `modal` API is not yet exposed by Rune (`anomalyco/rune#524`), though `strata-platform::foreign_parent` exists for external handles and `App::app_id` / `WindowSpec::app_id` are now available in Rune `81d3d067`.
- `main` reference: `src/ui/chooser/destination.rs:94-99`, `src/ui/chooser/layout.rs:195-215, 706-712`.

## Proposed Fix

- **Immediately doable on Rune `81d3d067`**:
  1. In `crates/strata-app/src/host/floating.rs:134-152`, call `.app_id(strata_desktop::CHOOSER_APPLICATION_ID)` on `app` (or `WindowSpec::from_app(&token, app).app_id(...)`, newly shipped in Rune `81d3d067` via `#2862`).
  2. Refresh `window_geometry::prepare_chooser_placement()` asynchronously (off the UI thread, matching `host/portal.rs`) before opening the floating chooser window so Hyprland's `strata-file-chooser-center` rule matches `io.github.lgse.Strata.FileChooser`.
- **Follow-up / platform parity**:
  3. Attach the floating chooser as modal / transient-for the originating browser `WindowHandle` (using `strata-platform` X11 `WM_TRANSIENT_FOR` / Wayland `xdg_toplevel.set_parent` or Rune's `TransientParent::Window` once `anomalyco/rune#524` ships).
- Verify on nested Hyprland with `hyprctl clients` and `hyprctl rules` that the destination chooser floats, centers, and reports `class: io.github.lgse.Strata.FileChooser` while the browser remains `io.github.lgse.Strata`.

## Resolution

Both Strata-side fixes for floating destination choosers have been implemented on Rune `81d3d067`:

1. **Chooser `app_id` / `WM_CLASS`**: `crates/strata-app/src/host/chooser_window.rs` now sets `.app_id(CHOOSER_APPLICATION_ID)` (`io.github.lgse.Strata.FileChooser`) on `chooser_app(...)` so both floating destination choosers and portal choosers report the chooser application ID independently of the browser's `io.github.lgse.Strata` identity.
2. **Async Hyprland centering rule refresh**: `crates/strata-app/src/host/floating.rs` now awaits `window_geometry::prepare_chooser_placement()` off the UI thread (via `glib::MainContext::default().spawn_local` + `gio::spawn_blocking`) before calling `rune::open_window`, with immediate cancellation and completion cleanup if the originating browser window closes or a newer request supersedes it while preparing.

**Remaining upstream Rune blocker (`anomalyco/rune#524`)**: Pinned Rune `81d3d067` exposes neither an in-process `TransientParent::Window(WindowHandle)` / modal API on `App` or `WindowSpec` nor `xdg_toplevel` handles on `WindowHandle` (only `wl_surface` via `raw-window-handle`), which is required for Wayland `xdg_toplevel.set_parent` and `xdg_dialog_v1` modality. Status is therefore `blocked-upstream` pending `anomalyco/rune#524`.
