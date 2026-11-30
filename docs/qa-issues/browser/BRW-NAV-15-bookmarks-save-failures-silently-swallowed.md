---
id: BRW-NAV-15
title: "Bookmarks save failures are silently swallowed on sidebar Unpin, pin drag-reorder, and Connect-to-server Pin"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/sidebar/pins, browser/sidebar/connect-to-server]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-15: Bookmarks save failures are silently swallowed on sidebar Unpin, pin drag-reorder, and Connect-to-server Pin

## Summary

When `$XDG_CONFIG_HOME/gtk-3.0/bookmarks` cannot be read or saved (for example, read-only permissions, dangling symlink, or symlink owned by another user), three pin mutation paths silently swallow the error with only a `tracing::warn!` log instead of showing the `"Unable to update pinned folders"` error dialog.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified all three silent callers at `8c235cb5c`:
  - `crates/strata-app/src/sidebar/menu.rs:338-342` (`unpin_location`): logs `tracing::warn!(%error, "the pinned folders could not be saved")` with no dialog.
  - `crates/strata-app/src/sidebar/reorder.rs:155-159` (`move_pin`): logs `tracing::warn!(%error, "the pinned folders could not be saved")` with no dialog.
  - `crates/strata-app/src/connect_server.rs:574-578` (`pin_location`): logs `tracing::warn!(%error, "the pinned folders could not be saved")` with no dialog.
  - By contrast, `sidebar/drops.rs:196-205`, `tenxer/go.rs:266-330`, and `properties/actions.rs:157-165` properly present `Error::new(tr("Unable to update pinned folders"), io_error_message(&error))`.

## Reproduction Steps

1. Make `$XDG_CONFIG_HOME/gtk-3.0/bookmarks` unwritable (e.g., `chmod 444` or replace with a dangling symlink) while at least two folders are pinned.
2. Perform each of the following actions:
   - Right-click a pinned folder in the sidebar and choose **Unpin**.
   - Drag one pinned folder above another to reorder pins.
   - Open **Connect to Server**, check **Pin to sidebar**, and connect to a share.
3. Observe that no error dialog appears (only a warning in stderr logs).

## Expected vs Actual

- **Expected**: All bookmark-update failures present an `"Unable to update pinned folders"` error dialog with the localized refusal reason (`io_error_message(&error)`) and leave the displayed pins unchanged (`lgse/strata#674`, `#1544`).
- **Actual**: Sidebar Unpin, pin drag-reorder, and Connect-to-server Pin fail silently with no user-visible error dialog.

## Root Cause

- `strata-next`: `sidebar/menu.rs:331-343`, `sidebar/reorder.rs:138-160`, and `connect_server.rs:560-579` each spawn `bookmarks::update(edit).await` directly and handle `Err(error)` with `tracing::warn!` instead of routing the error back through `later` to `error_dialog::show`.
- `main` reference: `src/ui/window/bookmarks.rs` (`lgse/strata#674`, `#1544`).

## Proposed Fix

1. Extract a shared helper (e.g., `bookmarks_update_or_report(later, edit)`) that calls `bookmarks::update(edit).await` and, on `Err(error)`, dispatches `Error::new(tr("Unable to update pinned folders"), io_error_message(&error))` via `later`.
2. Use that helper across `sidebar/menu.rs:331-343`, `sidebar/reorder.rs:138-160`, `connect_server.rs:560-579`, and the new `"pin"` action (`BRW-NAV-05`).
3. Add unit/offscreen tests with a read-only or dangling-symlink `gtk-3.0/bookmarks` verifying that Unpin and pin reorder open the `"Unable to update pinned folders"` error dialog.

## Resolution

Extracted `sidebar::update_bookmarks_or_report` in `crates/strata-app/src/sidebar.rs` to run `bookmarks::update(edit).await` and, on failure, dispatch `Error::new(tr("Unable to update pinned folders"), io_error_message(&error))` through `later` + `wake_pending()` to `error_dialog::show` while leaving displayed pins unchanged. Routed `sidebar/menu.rs` (`unpin_location`), `sidebar/reorder.rs` (`move_pin`), `connect_server.rs` (`pin_location`), `sidebar/drops.rs` (`save_pinned_folders`), `sidebar/pin.rs` (`save_pin`), and `properties/actions.rs` (`update_bookmarks`) through the shared helper, and added offscreen regression tests for Unpin, pin drag-reorder, and Connect-to-server Pin save failures.
