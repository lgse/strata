---
id: SET-16
title: "Save-failure and unreadable-settings notices are per-window and show dialogs inside chooser/inactive windows"
status: fixed
severity: P1
area: settings
source_pass: pass1
category: "Rune Bug"
feature_nodes: [settings/preferences/storage]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# SET-16: Save-failure and unreadable-settings notices are per-window and show dialogs inside chooser/inactive windows

## Summary

In `strata-next`, `NoticeStreaks` lives per-window on `Saved` instead of process-wide on `Store`, and `notice::poll()` raises modal error dialogs unconditionally in every window without checking whether the window is an active browser window or a `--portal` chooser. Consequently, an unreadable or failing `settings.toml` triggers duplicate error dialogs across browser windows, fails to re-arm other windows after a successful save, and pops modal dialogs inside portal file choosers and unfocused/background windows.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/settings.rs:126-137, 175-189`: `Saved` owns a per-window `notices: NoticeStreaks`, initialized fresh (`NoticeStreaks::default()`) on every `Saved::share()`.
  - `crates/strata-app/src/settings.rs:465-527`: `commit()` and `saved()` call `self.notices.raise(...)` / `self.notices.arm(...)` on only that window's `NoticeStreaks` rather than on shared `Store`.
  - `crates/strata-app/src/settings_dialog/notice.rs:28-41`: `notice::poll()` pops `shell::saved(app).take_notice()` and sets `notice.open = true` without checking `!app.browser.is_chooser_mode()` or `app.window.active`.

## Reproduction Steps

1. **Duplicate dialogs across windows**: Place a corrupt/unreadable `$XDG_CONFIG_HOME/strata/settings.toml`, open two Strata browser windows (A and B), change a preference in Window A (shows `"Settings file can't be read"`), then change a preference in Window B — a second identical error dialog opens in the same session.
2. **Broken re-arm**: Make `$XDG_CONFIG_HOME/strata` read-only so saves fail in both Window A and Window B; restore write permissions and save successfully in Window A (`arm()` resets only Window A's `settings_shown`); break permissions again and save in Window B — Window B's `settings_shown` stays `true` permanently and never warns.
3. **Chooser / inactive window modal**: Trigger a failing settings save inside a `--portal` file chooser or from an unfocused background browser window (e.g., Omarchy update) — `notice::poll` mounts a modal error dialog inside the chooser/inactive window instead of logging only.

## Expected vs Actual

- **Expected**: Save-notice streaks are tracked once process-wide across all browser windows (`SaveNotices` on `PreferenceManager`), error dialogs open only in an active visible browser window, and portal file choosers or inactive/background failures are logged only while keeping the streak armed (`main`: `src/ui/preferences/save_notice.rs:36-122`, `lgse/strata#1455`, `lgse/strata#1544`).
- **Actual**: Streaks are isolated per window, causing duplicate dialogs and desynchronized re-arming, and modal dialogs fire inside portal choosers and unfocused windows.

## Root Cause

- `crates/strata-app/src/settings.rs:29-70, 126-137, 175-189, 465-527`: `NoticeStreaks` is a field of `Saved` instead of shared `Store`.
- `crates/strata-app/src/settings_dialog/notice.rs:28-41`: `poll()` does not guard on `!app.browser.is_chooser_mode() && app.window.active` (and `App::new_chooser` mounts all `PARTS` including `SettingsDialog`).
- `main` reference: `src/ui/preferences/save_notice.rs:36-122`.

## Proposed Fix

1. Move `NoticeStreaks` from `Saved` onto the shared `Store` in `crates/strata-app/src/settings.rs` so `arm()`, `raise()`, and `take_notice()` coordinate process-wide across all windows.
2. In `crates/strata-app/src/settings_dialog/notice.rs:28-41` (and when queueing/delivering notices), gate modal dialog presentation on `!app.browser.is_chooser_mode() && app.window.active`; if no active browser window is available, log the error and leave the streak armed rather than marking it shown.
3. Add multi-window and chooser-mode unit tests covering duplicate suppression across windows, cross-window re-arming after recovery, and silent-log behavior in chooser/inactive windows (`qa/sweeps/settings.md:105-106`).

## Resolution

- Moved `NoticeStreaks` (tracking independent `Armed` / `Pending(generation)` / `Shown` streaks for `SaveSubject::Settings` and `SaveSubject::FolderViews`) from per-window `Saved` onto the process-shared `Store` in `crates/strata-app/src/settings.rs`.
- Tracked per-window eligibility (`is_chooser`, `active`, `on_screen`) in `Store` via `Saved::report_to`, `Saved::set_window_active` (`shell/chrome.rs`), and `Saved::set_window_on_screen` (`shell/presence.rs`), routing notices directly to an active, on-screen browser window and re-arming pending deliveries if the target window hides, loses focus, or closes before presentation.
- Replaced unconditional `notice::poll` with gated `settings_dialog::deliver_save_notice` (`crates/strata-app/src/settings_dialog/notice.rs`) so portal file choosers and inactive or hidden windows never open save-failure modal dialogs, leave the streak armed, and never queue stale notices for later focus.
- Added multi-window, chooser, inactive-window, hidden-window, and folder-views notice tests in `crates/strata-app/src/settings/tests.rs`.
