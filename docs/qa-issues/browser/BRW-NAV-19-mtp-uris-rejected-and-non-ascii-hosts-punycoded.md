---
id: BRW-NAV-19
title: "Typed `mtp://` addresses are rejected and non-ASCII hosts with query/fragment are converted to punycode"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [browser/navigation/location-bar]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-19: Typed `mtp://` addresses are rejected and non-ASCII hosts with query/fragment are converted to punycode

## Summary

Two `main` bugs (`lgse/strata#2072`) in `strata-fs`'s location-bar URI parser remain unchanged in `strata-next`: (1) `mtp://` is missing from the accepted URI scheme allowlist, so editing or re-submitting a connected phone's address fails with `"The mtp:// scheme isn't supported."`; and (2) stripping `?query` or `#fragment` rebuilds the URI through `glib::Uri::build_with_user`, converting non-ASCII hostnames to punycode and mismatching GVfs mount specs.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-nav` run on Rune `81d3d067`: submitting `mtp://host/phone` in `Ctrl+L` opened `dialog#error-dialog name="Unable to open location"` with body `"The mtp:// scheme isn't supported. Use an absolute local path or one of: smb://, sftp://, ftp://, ftps://, dav://, davs://, admin://, or recent:///."`.
  - Source check: `crates/strata-fs/src/app/browser/location_input/uri.rs:18-34` omits `"mtp"` from `matches!(normalized.as_str(), ...)`, and `without_query_or_fragment` (`uri.rs:54-75`) calls `glib::Uri::build_with_user(GIO_URI_BUILD_FLAGS, ..., parsed.host().as_deref(), ...)`, which punycodes non-ASCII hosts (e.g., `sftp://h%C3%A9/x?q` → `sftp://xn--h-bga/x`).

## Reproduction Steps

1. Start a live QA session and submit an `mtp://` URI in the location bar:
   ```bash
   "$QA" ver-brw-nav send '{"key":"ctrl+l"}' '{"type":"mtp://host/phone"}' '{"key":"Return"}'
   "$QA" ver-brw-nav send '{"query":"tree"}' | jq -r .result | grep -E "dialog#error-dialog|mtp"
   ```
2. Submit a URI with a non-ASCII host and a query string (e.g., `sftp://hé/x?q` or `sftp://h%C3%A9/x?q`) and inspect the normalized `Location` URI produced by `without_query_or_fragment`.

## Expected vs Actual

- **Expected**: `mtp://` is accepted as a valid scheme in the location bar (allowing users browsing an MTP device to edit/resubmit its path), and stripping `?query`/`#fragment` preserves the original host spelling without converting non-ASCII hosts to punycode.
- **Actual**: `mtp://` fails with `"The mtp:// scheme isn't supported."`, and `without_query_or_fragment` rewrites non-ASCII hosts to punycode (`xn--...`).

## Root Cause

- `strata-next` (shared `strata-fs`, identical to `main`):
  - `crates/strata-fs/src/app/browser/location_input/uri.rs:18-34`: `"mtp"` is omitted from the scheme allowlist.
  - `crates/strata-fs/src/app/browser/location_input/uri.rs:54-75`: `without_query_or_fragment` rebuilds the full URI with `glib::Uri::build_with_user`, which applies IDNA punycode encoding to `parsed.host()`.

## Proposed Fix

1. Add `"mtp"` to the accepted scheme list in `crates/strata-fs/src/app/browser/location_input/uri.rs:18-30` (and update the unsupported-scheme hint text if appropriate).
2. In `without_query_or_fragment` (`uri.rs:54-75`), strip the `?query` / `#fragment` suffix directly from the validated URI string (finding the first `?` or `#` after the authority/path start) instead of round-tripping the host through `glib::Uri::build_with_user`.
3. Add unit tests in `crates/strata-fs/src/app/browser/tests/location_input.rs` covering `mtp://` acceptance and non-ASCII host preservation when `?query` or `#fragment` is stripped.

## Resolution

- Added `"mtp"` to the accepted URI scheme allowlist in `crates/strata-fs/src/app/browser/location_input/uri.rs` so typed or edited `mtp://` locations (including bracketed USB device authorities and mixed-case `MTP://`) are accepted.
- Updated `without_query_or_fragment` in `crates/strata-fs/src/app/browser/location_input/uri.rs` to truncate the already-validated URI string before the first literal `?` or `#` after `://`, instead of rebuilding through `glib::Uri::build_with_user`. This preserves non-ASCII hostnames (literal UTF-8 and percent-encoded) without IDNA punycode conversion, strips queries/fragments on bracketed GVfs device URIs, and keeps percent-encoded `%3F`/`%23` sequences intact.
- Added unit tests in `crates/strata-fs/src/app/browser/tests/location_input.rs` covering `mtp://` acceptance/validation and non-ASCII host, bracketed-host, and encoded-character preservation when stripping queries and fragments.
