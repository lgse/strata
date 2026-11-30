---
id: SET-17
title: "`--portal` daemon drops initial `Saved` and reloads `settings.toml` independently per chooser window"
status: fixed
severity: P1
area: settings
source_pass: pass1
category: "Main Bug (Mutated)"
feature_nodes: [settings/preferences/storage]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# SET-17: `--portal` daemon drops initial `Saved` and reloads `settings.toml` independently per chooser window

## Summary

While normal browser startup in `strata-next` fixes `main`'s double-load warning (`lgse/strata#1544`) by passing its single `Saved` into the first window, `--portal` mode discards `_initial_settings` in `host::portal::run_with()` and calls `startup::load_settings()` from scratch on every `open_chooser_window()` request. As a result, `--portal` logs unreadable-settings warnings at daemon startup AND again on every chooser open, and simultaneous chooser windows hold separate `Store`/`Saving` instances that neither synchronize preferences nor coordinate disk saves in-process.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/launch.rs:234-239`: `portal()` calls `let settings = startup::initialize_process();` and passes `settings` into `host::portal::run(..., settings)`.
  - `crates/strata-app/src/host/portal.rs:165-169`: `pub(crate) fn run_with(ui: UiThread, _initial_settings: Saved, mut hooks: Hooks)` silently drops `_initial_settings`.
  - `crates/strata-app/src/host/portal.rs:330-334`: `open_chooser_window()` calls `App::new_chooser(&ui, startup::load_settings(), ...)`, loading `settings.toml` and creating a brand-new isolated `Store` for every single chooser window.

## Reproduction Steps

1. Place a malformed/unreadable `$XDG_CONFIG_HOME/strata/settings.toml`.
2. Start the portal daemon (`strata --portal`) and trigger two `OpenFile` portal requests (sequentially or simultaneously).
3. Inspect the portal daemon logs — the unreadable-settings warning is logged once at daemon startup and again for each chooser window opened.
4. With a valid `settings.toml`, open two concurrent portal chooser windows and change a preference (e.g., show hidden files / sort / view mode) in one — the other chooser window never receives in-process `Store` synchronization and concurrent saves race through separate `Saving` queues.

## Expected vs Actual

- **Expected**: The portal daemon retains the single `initial_settings: Saved` on `Daemon` and shares it via `daemon.settings.share()` into every `App::new_chooser(...)` (adopting external on-disk updates cleanly when needed), logging unreadable-file warnings at most once and synchronizing concurrent chooser windows through one shared `Store`/`Saving` instance.
- **Actual**: `_initial_settings` is discarded on startup and `startup::load_settings()` creates an isolated `Saved`/`Store`/`Saving` per chooser window.

## Root Cause

- `crates/strata-app/src/host/portal.rs:165-169` (`run_with`): ignores `_initial_settings: Saved` instead of storing it on `Daemon`.
- `crates/strata-app/src/host/portal.rs:330-334` (`open_chooser_window`): invokes `startup::load_settings()` instead of `daemon.settings.share()`.
- `main` reference: `src/main.rs:328` (Known gap `lgse/strata#1544` where `PreferenceManager::shared()` dropped its temporary `Rc`).

## Proposed Fix

1. Store `settings: Saved` on `Daemon` in `crates/strata-app/src/host/portal.rs` (initialized from `initial_settings` passed to `run_with`).
2. Pass `daemon.settings.share()` into `App::new_chooser(...)` inside `open_chooser_window()`, refreshing from disk only when external changes occurred without re-logging identical startup failures.
3. Add a `--portal` test opening two chooser windows with an unreadable `settings.toml` (asserting only one warning is logged) and verifying live preference sync and coordinated saving between concurrent choosers.

## Resolution

- Retained `initial_settings: Saved` on `host::portal::Daemon` (marked for async-only system appearance discovery via `set_async_system_appearance()`) instead of discarding it in `run_with`.
- Updated `open_chooser_window` to call `daemon.settings.refresh_from_disk()` and share `daemon.settings.share()` into `App::new_chooser(...)` instead of reloading `startup::load_settings()` per chooser window.
- Added metadata-gated `Saving::reload_rune_if_changed_on_disk` / `Saved::refresh_from_disk` so the long-lived daemon adopts external `settings.toml` edits between chooser requests without re-logging unchanged read failures, without reloading its own completed saves, and without clobbering in-flight or pending local saves.
- Added headless regression tests in `strata-desktop` (`settings::saving::tests`) and `strata-app` (`host::portal::tests`) covering single-warning unreadable startup + recovery, concurrent chooser synchronization + coordinated saves, and external on-disk reload with in-flight save preservation.
