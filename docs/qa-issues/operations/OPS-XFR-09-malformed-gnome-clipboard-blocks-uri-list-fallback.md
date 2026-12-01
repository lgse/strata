---
id: OPS-XFR-09
title: "Malformed x-special/gnome-copied-files with unparsable URI lines blocks text/uri-list + KDE fallback"
status: fixed
severity: P3
area: operations
source_pass: pass1
category: "Parity Gap"
feature_nodes: [operations/clipboard/file-manager-formats]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-XFR-09: Malformed `x-special/gnome-copied-files` with unparsable URI lines blocks `text/uri-list` + KDE fallback

## Summary

When an external application offers both `x-special/gnome-copied-files` and `text/uri-list` on the clipboard, and the GNOME payload begins with a valid `cut` or `copy` header followed only by non-URI text lines, `strata-next` treats the GNOME payload as valid and discards `text/uri-list` + `application/x-kde-cutselection`. Downstream URI filtering then produces an empty location list, causing `Ctrl+V` to do nothing instead of falling back to `text/uri-list`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-platform/src/clipboard/files.rs:63-76`, `crates/strata-platform/src/transfer/mime.rs:180-189`, and `crates/strata-app/src/clipboard.rs:457-460`. `decode_gnome_copied_files` accepts any non-empty UTF-8 line after `cut`/`copy` without validating that it is a URI.

## Reproduction Steps

1. Place a clipboard offer exposing both:
   - `x-special/gnome-copied-files`: `b"copy\nnot a valid uri"`
   - `text/uri-list`: `b"file:///tmp/example.txt\r\n"`
   - `application/x-kde-cutselection`: `b"1"`
2. Invoke `Files::decode(Some(gnome), Some(uri_list), Some(kde))` (or press `Ctrl+V` in a writable local folder in Strata).
3. Observe that `Files::decode` returns `Files { uris: ["not a valid uri"], cut: false }`, which `paths::locations_from_files` filters to an empty list, so paste silently fails.

## Expected vs Actual

- **Expected**: In `main` (`src/ui/browser/clipboard/formats.rs:50-69, 89-102`), `parse_gnome_copied_files` validates each URI through `location_for_file(&gio::File::for_uri(uri))` before accepting the GNOME payload; if no line yields a valid location, it returns `None` and `read_files` falls back to the file list + `application/x-kde-cutselection`.
- **Actual**: `mime::decode_gnome_copied_files` (`crates/strata-platform/src/transfer/mime.rs:180-189`) collects every trimmed non-empty line verbatim, so `Files::decode` (`crates/strata-platform/src/clipboard/files.rs:68-70`) returns early and never consults `uri_list` or `kde`.

## Root Cause

- `crates/strata-platform/src/transfer/mime.rs:180-189`: `decode_gnome_copied_files` checks only the `"cut"`/`"copy"` header and `!uris.is_empty()`, performing zero URI syntax validation on subsequent lines.
- `crates/strata-platform/src/clipboard/files.rs:63-76`: `Files::decode` returns `Some(Files { uris, cut })` unconditionally whenever `decode_gnome_copied_files` returns `Some`, skipping the `decode_uri_list` + `decode_kde_cut` fallback.
- `crates/strata-app/src/clipboard.rs:457-460`: `paths::locations_from_files` discards the invalid entries too late for fallback to occur.

## Proposed Fix

- Filter lines in `mime::decode_gnome_copied_files` (and similarly validate URI shape in `decode_uri_list` where appropriate) to require a URI scheme (e.g., `uri.contains(":/")` or RFC 3986 scheme prefix) so payloads with no parseable URI lines return `None` and let `Files::decode` fall back to `uri_list` + `kde`.
- Add a regression unit test in `crates/strata-platform/src/clipboard/files/tests.rs` covering malformed `x-special/gnome-copied-files` falling back cleanly to `text/uri-list` + `application/x-kde-cutselection`.

## Resolution

Validated URI syntax (RFC 3986 scheme, non-empty scheme-specific part without whitespace/control characters, valid percent-escapes, and absolute path/authority checks for `file:` URIs) in `crates/strata-platform/src/transfer/mime.rs` for `decode_gnome_copied_files`, `decode_uri_list`, and `file_path`. Payloads whose `x-special/gnome-copied-files` body contains no valid URI lines now return `None`, allowing `Files::decode` to fall back to `text/uri-list` + `application/x-kde-cutselection`, while mixed payloads retain valid local and remote URIs. Added regression unit tests in `crates/strata-platform/src/transfer/mime/tests.rs` and `crates/strata-platform/src/clipboard/files/tests.rs`.
