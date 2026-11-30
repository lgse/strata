---
id: INT-10X-06
title: "go › prompt discards URI credentials and rejects relative paths as NotAbsolute"
status: fixed
severity: P1
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/10xer-mode/places]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-06: `go ›` prompt discards URI credentials and rejects relative paths as `NotAbsolute`

## Summary

Submitting a typed path or URI in the 10xer `go ›` prompt (`g Space`) fails in two ways compared to `main`: embedded URI credentials (such as `sftp://user:pass@host/share`) are stripped and discarded without being queued for mount authentication, and relative paths that do not match a folder-picker candidate (such as `documents/notes.txt` or `../sibling`) are rejected with `"Enter an absolute path."` because `base = None` is passed to `navigate_input_located`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-int-10x`, Columns view, `tenxer_mode = true`): sending `{"key":"g"}`, `{"key":"space"}`, `{"type":"documents/notes.txt"}`, `{"key":"Return"}` opened `dialog#error-dialog` with title `"Unable to open location"` and body `"Enter an absolute path."`.
  - Source verified at `crates/strata-app/src/tenxer/prompts/folder.rs:534-543`: `sanitize_uri_credentials(uri).map(|(sanitized, _)| sanitized)` drops the extracted credentials tuple field, and `app.browser.navigate_input_located(&cleaned, None)` hardcodes `None` as the base directory.

## Reproduction Steps

1. Start `strata --qa` in 10xer mode (`--pref tenxer_mode=true`) in a directory containing `documents/notes.txt`.
2. Open `go ›` (`{"key":"g"}`, `{"key":"space"}`).
3. Type `{"type":"documents/notes.txt"}` and press `{"key":"Return"}`.
4. Observe `dialog#error-dialog` (`"Unable to open location"` / `"Enter an absolute path."`).
5. Similarly, submit an authenticated remote URI such as `sftp://user:secret@host/path` in `go ›` and observe that the embedded password is dropped before mounting.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/window/keyboard/prompts.rs:649` → `src/ui/browser/location.rs:171-196`), `go ›` resolves relative paths against the active folder's native path and forwards extracted URI credentials to the mount flow so authenticated remote URIs mount without losing credentials.
- **Actual**: `go ›` drops extracted URI credentials (`(sanitized, _)`) and passes `base = None` to `navigate_input_located`, causing relative paths to fail with `LocationInputError::NotAbsolute` (`"Enter an absolute path."`).

## Root Cause

- `crates/strata-app/src/tenxer/prompts/folder.rs:534-543` (`submit_go`):
  ```rust
  let input = match typed_location_uri(text).filter(|uri| uri.contains("://")) {
      Some(uri) => sanitize_uri_credentials(uri).map(|(sanitized, _)| sanitized),
      None => Ok(text.to_owned()),
  };
  let result = input.and_then(|cleaned| app.browser.navigate_input_located(&cleaned, None));
  ```
- Unlike `crates/strata-app/src/location/intents.rs`, `submit_go` never calls `open_failed::set_pending_credentials` with the extracted credentials and never passes the active folder's `native_path()` as the `base` argument (`crates/strata-fs/src/app/browser/navigate.rs:40-43` returns `LocationInputError::NotAbsolute` when `base` is `None`).
- Reference `main`: `src/ui/window/keyboard/prompts.rs:649`, `src/ui/browser/location.rs:171-196`.

## Proposed Fix

- In `crates/strata-app/src/tenxer/prompts/folder.rs::submit_go`:
  - Retain `credentials` from `sanitize_uri_credentials(uri)` and register them via `crate::open_failed::set_pending_credentials` (matching `location/intents.rs`) before navigating.
  - Resolve the active folder's native path (`crate::tenxer::focused_listing_depth(app)` → `location_at(depth)` → `native_path()`) and pass `base.as_deref()` into `app.browser.navigate_input_located(&cleaned, base.as_deref())`.
- Add unit/offscreen tests in `crates/strata-app/src/tenxer/prompts/tests.rs` verifying relative file/folder navigation (e.g. `documents/notes.txt`, `../sibling`) and pending credential preservation for `sftp://user:pass@host/share`.

## Resolution

Updated `crates/strata-app/src/tenxer/prompts/folder.rs`:
- `submit_go` now extracts embedded URI credentials via `credentials_from_location_input`, resolves relative paths against the active folder's native path (`active_folder(app)` via `focused_listing_depth`), registers one-shot pending mount credentials with `open_failed::set_pending_credentials`, and clears pending credentials on active-location reopen, folder pick, or validation error.
- Added offscreen behavioral tests in `crates/strata-app/src/tenxer/prompts/tests.rs` covering relative file navigation (`documents/notes.txt`), relative parent directory navigation (`../sibling` including from a descended column), authenticated remote URI mount credential forwarding (`sftp://alice:secret@host.example/share`), and credential clearing on reopen or error.
