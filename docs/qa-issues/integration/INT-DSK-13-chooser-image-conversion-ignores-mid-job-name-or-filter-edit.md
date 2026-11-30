---
id: INT-DSK-13
title: "Editing `Name` or changing the filter during chooser image check/conversion does not stop the running job"
status: fixed
severity: P1
area: integration
source_pass: pass1
category: "Rune Bug"
feature_nodes: [integration/portal-file-chooser/image-conversion]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# INT-DSK-13: Editing `Name` or changing the filter during chooser image check/conversion does not stop the running job

## Summary

While a file chooser is running a sandboxed image inspection or PNG conversion job, editing the `Name` field or switching the active file-type filter does not cancel the running worker thread/process. Instead, the progress indicator continues spinning and the **Open** button stays disabled until the background conversion finishes, only then noticing the mismatch.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/chooser/image_conversion.rs:180-232`. The 40 ms `glib::timeout_add_local` loop (lines `180-209`) returns `glib::ControlFlow::Continue` whenever `receiver.try_recv()` yields `TryRecvError::Empty` (line `192`), and never inspects `active.selected_filter()` or `active.name_text()` until the job finishes and `finish_image_job` runs at lines `228-232`.

## Reproduction Steps

1. Trigger a portal **OpenFile** chooser with a PNG-only filter (`*.png` / `image/png`) over a folder containing a large non-PNG image (e.g., a large JPEG/WebP/HEIC file).
2. Select the image and click **Open** (confirming PNG conversion when prompted) so the sandboxed image conversion job starts.
3. While conversion is actively running, edit the `Name` field or switch the file-type filter dropdown to another filter.
4. Observe that the running sandbox worker is not cancelled, the progress spinner keeps running, and **Open** remains disabled until the worker finishes on its own.

## Expected vs Actual

- **Expected**: Per `features/integration/portal-file-chooser/image-conversion.md` (`lgse/strata#1387`) and `main` (`src/ui/chooser/image_conversion.rs:166-175`), changing `Name` or the selected filter while checking or converting **immediately** sets the cancellation flag, stops the sandboxed worker, clears the progress indicator, re-enables **Open**, and shows `"The name or filter changed. Press Open to try again."`.
- **Actual**: The 40 ms poll loop ignores `Name` and filter changes while `receiver.try_recv()` is `Empty`; cancellation and the error message are deferred until the worker completes.

## Root Cause

- `crates/strata-app/src/chooser/image_conversion.rs:180-209`: unlike `main`'s poll timer (`src/ui/chooser/image_conversion.rs:166-175`), which checks `selected_filter() != filter || filename != name` on every 40 ms tick before `receiver.try_recv()`, `strata-next` moved the check into `finish_image_job` (`image_conversion.rs:228-232`), which only executes after the worker sends its final result over the channel.
- Neither `chooser::choose_filter` nor `chooser::state::name_changed` cancels an in-flight image job when invoked.
- `main` reference: `src/ui/chooser/image_conversion.rs:166-175`.

## Proposed Fix

- Cancel any active image job immediately when `chooser::choose_filter` or `chooser::state::name_changed` mutates the selected filter or `Name` text (flipping the job's `cancelled: Arc<AtomicBool>`, clearing `download_progress`, re-enabling `accept_sensitive = true`, and showing `tr("The name or filter changed. Press Open to try again.")` whenever the in-flight job is an image check/conversion).
- Keep the final guard in `finish_image_job` (`image_conversion.rs:228-232`) as defense in depth against races.
- Add unit tests in `crates/strata-app/src/chooser/tests.rs` with a blocked image job: edit `Name` (and separately switch the filter), and assert the cancellation `AtomicBool` flips immediately and the error message appears without unblocking the worker.

## Resolution

Tracked the active image inspection/conversion job's `(expected_filter, expected_name)` snapshot in `ActiveChooser::image_job` (`ImageJobGuard`) and added `ActiveChooser::cancel_stale_image_job()`. Editing `Name` (`state::name_changed`, `ActiveChooser::fill_filename`, `ActiveChooser::clear_filename`) or switching the active filter (`chooser::choose_filter`) now immediately cancels any running image job when the text or filter actually changed—flipping the job's cancellation `AtomicBool`, stopping the 40 ms poll loop, clearing `download_progress`, re-enabling `accept_sensitive`, and displaying `"The name or filter changed. Press Open to try again."`—while preserving no-op edits/re-selections, remote URL downloads, and the defense-in-depth guard in `finish_image_job`. Added offscreen behavioral tests in `crates/strata-app/src/chooser/tests.rs`.
