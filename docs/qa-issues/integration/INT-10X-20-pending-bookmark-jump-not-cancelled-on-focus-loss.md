---
id: INT-10X-20
title: "Pending '<letter> bookmark jump is not cancelled immediately on focus loss"
status: fixed
severity: P2
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/10xer-mode/places/letter-bookmarks]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-20: Pending `'<letter>` bookmark jump is not cancelled immediately on focus loss

## Summary

When jumping to a letter bookmark (`'<letter>`), Strata runs an asynchronous folder reachability check (up to 2 s timeout). In `main`, moving keyboard focus away from the file listing immediately cancels the pending bookmark jump so refocusing the listing before the check resolves never triggers a stale jump. In `strata-next`, focus is checked only when `finish_jump` runs after the async probe completes, so blurring and refocusing the listing during the probe allows the stale jump to fire.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/tenxer/bookmarks.rs:160-194`: `jump` sets `app.tenxer.bookmark_pending = true` and spawns `resolve_jump(letter)`. `finish_jump` → `jump_target_current` (`lines 189-194`) checks `Situation::of(app, tx).in_view()` only when the async probe resolves.
  - `crates/strata-app/src/tenxer.rs:203-221` (`Tenxer::poll`) never checks whether `app.tenxer.bookmark_pending && !Situation::of(app, tx).in_view()` to cancel the pending jump on focus loss.

## Reproduction Steps

1. Save a letter bookmark `a` pointing to a slow-responding directory (e.g., an automount or delayed FUSE mount whose `probes::folder` takes ~500 ms–1.5 s).
2. In 10xer mode, press `'` then `a` to start the asynchronous bookmark jump.
3. While the probe is still pending (e.g. via mouse click), focus the header/sidebar/location bar and then return focus to the file listing before the probe completes.
4. Observe that once `resolve_jump` returns, `jump_target_current` sees `in_view() == true` and navigates to bookmark `a` even though focus left the listing in the interim.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/window/keyboard/footer_bindings.rs:94-101`), the moment keyboard focus leaves the file listing while `bookmark_pending` is true, the pending jump is cancelled (`cancel_chord`, incrementing `bookmark_revision`), so returning focus before the 2 s probe resolves never triggers a late navigation.
- **Actual**: Focus loss without a keypress does not cancel `bookmark_pending`, so blur-then-refocus during the async reachability check still executes the stale jump.

## Root Cause

- `crates/strata-app/src/tenxer/bookmarks.rs:189-194` (`jump_target_current`) only checks instantaneous `Situation::of(app, tx).in_view()` at completion time.
- `crates/strata-app/src/tenxer.rs:203-221` (`Tenxer::poll`) monitors `was_enabled` and `reference_open`, but does not monitor `!Situation::of(app, tx).in_view()` while `app.tenxer.bookmark_pending` is true.
- Reference `main`: `src/ui/window/keyboard/footer_bindings.rs:94-101`.

## Proposed Fix

- In `crates/strata-app/src/tenxer.rs::Tenxer::poll`, check:
  ```rust
  if app.tenxer.bookmark_pending && !Situation::of(app, tx).in_view() {
      changed |= cancel_chord(app);
  }
  ```
  (Because `cancel_chord` clears `bookmark_pending` and bumps `bookmark_revision`, any in-flight `finish_jump` callback is cleanly discarded.)
- Add a unit test with a delayed bookmark probe that blurs focus out of the listing, runs a poll/frame, returns focus to the listing, resolves the probe, and asserts that navigation does NOT occur.

## Resolution

- Cancelled pending `'<letter>` bookmark jumps immediately whenever keyboard focus leaves the active file listing:
  - `Tenxer::poll` (`crates/strata-app/src/tenxer.rs`) checks `app.tenxer.bookmark_pending && !Situation::of(app, tx).in_view()` and calls `cancel_chord(app)`, clearing `bookmark_pending`, incrementing `bookmark_revision`, and clearing the footer `'-` chord indicator.
  - `Placed::build` (`crates/strata-app/src/shell/chrome.rs`) attaches `on_focus_within_change` to the `Slot::View` element so focus transitions leaving the view (including programmatic `tx.focus`/`tx.blur`) cancel `bookmark_pending` immediately in the same commit without waiting for an extra frame.
- Added headless regression tests in `crates/strata-app/src/tenxer/tests.rs` covering focus loss to the sidebar, location bar, header, and window blur before probe completion, plus the control case where focus remains in the listing.
