---
id: APP-14
title: "Initial window launch drops Wayland activation tokens (including D-Bus/FileManager1 cold activation)"
status: blocked-upstream
severity: P2
area: app
source_pass: pass1
category: "Rune Bug"
feature_nodes: [app/window, app/infrastructure]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: ["anomalyco/rune#2845"]
consolidated_ids: []
---

# APP-14: Initial window launch drops Wayland activation tokens (including D-Bus/FileManager1 cold activation)

## Summary

On initial launch — including `--gapplication-service` cold activation from `org.freedesktop.FileManager1.ShowItems` carrying a `startup_id` activation token — Strata strips `Asked.token` by calling `application::take()` instead of `application::take_asked()` and re-queues remaining openings with `token: None`. Additionally, upstream Rune (`anomalyco/rune#2845`) does not pass a pre-queued `AppHandle::activate(token)` into `create_window` (`with_activation_token`) before the initial Wayland surface commit.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/launch.rs:224-230`: calls `application::take()` (which drops `Asked.token` at `crates/strata-app/src/application.rs:78-83`), passes no token to `host::windowed::run`, and calls `application::queue_first(openings)` (which sets `token: None` at `crates/strata-app/src/application.rs:85-96`).
  - Upstream Rune `anomalyco/rune#2845` confirmed: `Host::resume` calls `self.open(event_loop, None)` before `self.drain()`, so even when Strata forwards `token` via `handle.activate(token)`, the first window maps without `with_activation_token` and only triggers a redundant post-map activation. (Note: env `XDG_ACTIVATION_TOKEN` on CLI launch IS already read by Rune's `Host::startup_token`.)

## Reproduction Steps

1. Start Strata in service mode (`strata --gapplication-service`) under a Wayland compositor enforcing focus-stealing prevention (e.g., Sway/Hyprland/GNOME).
2. Invoke `org.freedesktop.FileManager1.ShowItems` with a valid `startup_id` (`XDG_ACTIVATION_TOKEN`) before any window exists, or pass multiple opening requests.
3. Observe that `launch.rs:224` strips the D-Bus `Asked.token` before `host::windowed::run`, so the cold-activated window opens unactivated behind the caller.

## Expected vs Actual

- **Expected** (`main` `src/main.rs:395-424`): Forwarded Wayland activation tokens from D-Bus / `FileManager1` cold activation (and any queued multi-window openings) are preserved and applied to the initial native window creation (`xdg_activation_v1.activate` before initial `wl_surface.commit`).
- **Actual**:
  1. `launch.rs:224` calls `application::take()`, discarding `Asked.token`, and `application::queue_first` (`application.rs:85-96`) drops tokens for remaining openings.
  2. Even once Strata calls `handle.activate(token)`, Rune's `Host::resume` (`anomalyco/rune#2845`) creates and commits the native window with `token = None` before draining queued `activate` requests.

## Root Cause

- **Strata side**: `crates/strata-app/src/launch.rs:224-230` and `crates/strata-app/src/application.rs:73-96` strip `Asked.token` on the initial launch path (unlike the warm-instance path in `crates/strata-app/src/host/windowed.rs:145-165`, which calls `application::take_asked()` and `window.handle().activate(token)`).
- **Upstream Rune side (`anomalyco/rune#2845`)**: `crates/rune/src/window/host/events.rs:40-49` calls `self.open(event_loop, None)` before draining pre-queued `WindowRequest::Open(Some(token))`, skipping `WindowAttributesExtStartupNotify::with_activation_token` in `window/host/create.rs:86-89`.

## Proposed Fix

- **Strata side**: Update `crates/strata-app/src/launch.rs:224-230` to use `application::take_asked()`, forward the first `Asked.token` into `host::windowed::run` (calling `handle.activate(token)` when `Some`), and change `application::queue_first` (`application.rs:85-96`) to accept `IntoIterator<Item = Asked>` so remaining openings preserve their tokens.
- **Upstream Rune**: Track `anomalyco/rune#2845` so pre-queued `activate(token)` is passed into `try_create` (`with_activation_token`) prior to initial Wayland commit.
- Verify on headless Sway / Wayland with `WAYLAND_DEBUG=1` and `FileManager1.ShowItems` cold activation.

## Resolution

- **Strata-side fix landed**:
  - Updated `crates/strata-app/src/launch.rs` (`take_initial_asked` / `open`) to use `application::take_asked()` instead of `application::take()`, preserving the first `Asked.token` (including D-Bus / `FileManager1` cold-activation `startup_id` tokens) and forwarding it into `host::windowed::run(...)`.
  - Updated `crates/strata-app/src/application.rs` (`queue_first`) to accept `IntoIterator<Item = Asked>` so remaining multi-window openings retain their original activation tokens when re-queued at the front, and gated `application::take()` to `#[cfg(any(test, feature = "qa"))]`.
  - Updated `crates/strata-app/src/host/windowed.rs` (`WindowLaunch`, `window`, `run`, `open_asked`) so both initial and subsequent browser windows queue `handle.activate(token)` via `WindowLaunch::activation_token` before Rune starts the window.
  - Added regression tests in `crates/strata-app/src/application/tests.rs` and `crates/strata-app/src/launch/tests.rs` covering `queue_first` token preservation and multi-window `FileManager1.ShowItems` cold-activation extraction.
- **Remaining upstream Rune blocker (`anomalyco/rune#2845`, verified on pinned Rune `81d3d067`)**:
  - `crates/rune/src/window/host/events.rs:44-53` (`Host::resume`) still invokes `self.open(event_loop, None)` before `self.drain(event_loop, false)`, so a pre-queued `AppHandle::activate(token)` is only applied post-map via `Host::wayland_activate` rather than passed into `try_create` (`with_activation_token`) prior to the initial `wl_surface.commit`. Once Rune fixes `anomalyco/rune#2845` and Strata bumps its pinned Rune revision, verify with `WAYLAND_DEBUG=1` on Sway and mark this issue `fixed`.
