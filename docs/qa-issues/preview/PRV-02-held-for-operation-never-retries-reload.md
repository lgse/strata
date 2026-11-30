---
id: PRV-02
title: "File-operation refusal (HELD_FOR_OPERATION) never retries or defers reload"
status: fixed
severity: P1
area: preview
source_pass: pass1
category: "Parity Gap"
feature_nodes: [preview/preview-panel]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-02: File-operation refusal (HELD_FOR_OPERATION) never retries or defers reload

## Summary

When a move, delete, or trash operation is actively releasing file handles via `strata_core::file_activity`, preview loads are refused with `file_activity::HELD_FOR_OPERATION`. Instead of retrying or deferring the preview reload until the operation completes, `strata-next` renders a permanent `"Preview unavailable"` error card.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/preview/load.rs:435-453`: `render_failed` checks only `INCORRECT_ARCHIVE_PASSWORD` and `PDF_PASSWORD_PROTECTED`, never checks `strata_core::file_activity::HELD_FOR_OPERATION`, and never writes `app.preview.released_from` (field exists at `crates/strata-app/src/preview/mod.rs:217`).

## Reproduction Steps

1. Open the preview panel (`Space`) on a folder with multiple files.
2. Start a file operation (move, trash, or delete) on another file or directory that triggers `file_activity` handle release, and immediately select an uncached previewable file while `file_activity::is_releasing()` is active.
3. Wait for the file operation to complete.
4. Observe the preview panel for the selected file.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/preview/loading.rs:230-242`, `src/ui/preview/drawer.rs:163-173`), `render_failed` intercepts `HELD_FOR_OPERATION`: if releasing has already ended it immediately retries the preview load; if releasing is still in progress it stores `released_from` so `resume_after_operation` reloads the preview automatically once the operation ends.
- **Actual**: `load::render_failed` falls straight through to `Viewer::Message { title: tr("Preview unavailable"), detail: Some(tr(message)), can_open: false }`, leaving the preview permanently stuck on an error card even after the file operation finishes.

## Root Cause

- `crates/strata-app/src/preview/load.rs:435-453` (`render_failed`) omits the `message == strata_core::file_activity::HELD_FOR_OPERATION` branch.
- `crates/strata-app/src/preview/mod.rs:217` defines `released_from` on `Preview`, and `ensure_operations_watch` / operation resume plumbing exists, but `render_failed` never records `released_from` or reschedules loading when `HELD_FOR_OPERATION` arrives.
- Reference `main`: `src/ui/preview/loading.rs:230-242` and `src/ui/preview/drawer.rs:163-173`.

## Proposed Fix

1. At the top of `crates/strata-app/src/preview/load.rs::render_failed`, check `if message == strata_core::file_activity::HELD_FOR_OPERATION`.
2. If `!strata_core::file_activity::is_releasing()`, immediately reschedule loading for `entry` (matching `main`'s `show_after_focus_change` path).
3. If `is_releasing()` is still true, record `app.preview.released_from = Some(entry.clone())` (without overwriting the viewer with an error card) so `resume_after_operation` reloads `entry` once releasing completes.
4. Add a unit test in `strata-app` simulating `HELD_FOR_OPERATION` both during and after a `file_activity` release scope and asserting automatic reload without sticking on `Viewer::Message`.

## Resolution

Intercepted `strata_core::file_activity::HELD_FOR_OPERATION` in `crates/strata-app/src/preview/load.rs` (and secondary viewer failure paths in `media/mod.rs`, `model.rs`, and `pdf.rs`) via `load::handle_held_for_operation`:

- When `file_activity::is_releasing()` is active, stops the viewer into a clean empty awaiting state (never rendering a permanent `"Preview unavailable"` card), ensures `ensure_operations_watch` is active, and records `Released::Entry` in `app.preview.released_from` so `resume_after_operation` reloads the file once `Notice::Lifted` arrives (waking Rune via `host::queues::wake_pending()`).
- When `!file_activity::is_releasing()` (post-lift race), immediately retries loading the entry with a bounded retry budget (`MAX_HELD_RETRIES`) to avoid infinite loops.
- Clears stale `released_from` when switching files, starting a new load, or closing the preview so lifting an operation never clobbers the new preview state.
- Added behavioral offscreen tests in `crates/strata-app/src/preview/tests/held_operation.rs`.
