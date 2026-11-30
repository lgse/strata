---
id: APP-20
title: "URI host punycode, credential-copying Location::parent, replacen corruption, and mount_lanes IDNA bugs remain from main"
status: fixed
severity: P2
area: app
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [app/infrastructure]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# APP-20: URI host punycode, credential-copying Location::parent, replacen corruption, and mount_lanes IDNA bugs remain from main

## Summary

All four known shared URI bugs in `strata-core` and `strata-fs` from `main` (`lgse/strata#1846`, `#2072`) remain verbatim in `strata-next`: `Location::parent` copies credentials into the returned URI, `Location::parent` and `parse_display_uri` punycode non-ASCII hosts (breaking GVfs MTP matching and location-bar/Properties display), `to_str_preserving_host` uses `replacen` (corrupting usernames matching the punycoded host), and `mount_lanes` collapses IDNA-rejected devices onto a single lane per scheme.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-core/src/model/mod.rs:285-326`: `Location::parent` parses without `UriFlags::NON_DNS` and copies `parsed.user()`, `parsed.password()`, and `parsed.auth_params()` into the returned URI; `parse_display_uri` (`model/mod.rs:111-123`) likewise omits `UriFlags::NON_DNS`.
  - `crates/strata-fs/src/services/file_source.rs:270-278`: `to_str_preserving_host` performs `normalized.replacen(norm_host, raw_host, 1)`, rewriting the first occurrence anywhere in the URI and failing on bracketed camera hosts (`gphoto2://[usb:001,002]/`) or IDNA-rejected MTP hosts.
  - `crates/strata-fs/src/adapters/volume/mount_lanes.rs`: parses hosts with DNS rules, collapsing IDNA-rejected devices onto one lane per scheme.

## Reproduction Steps

1. Construct a `Location::uri("sftp://user:secret@büro.local/dir/file")` and call `.parent()`: observe credentials (`user:secret`) are retained and the host is punycoded to `xn--bro-hoa.local`.
2. Navigate to an MTP/SMB/SFTP URI with a non-ASCII host (e.g., `mtp://München_Phone/DCIM`) and navigate Up or open Properties: observe `xn--...` punycode host mismatching GVfs mounts.
3. Pass a URI where the username matches the punycoded host (e.g., `sftp://xn--bro-hoa.local@büro.local/`) to `to_str_preserving_host`: observe the username is corrupted instead of the host.
4. Mount two IDNA-rejected MTP/camera devices on the same scheme: observe `mount_lanes` serializes them onto a single lane.

## Expected vs Actual

- **Expected**:
  - `Location::parent` strips credentials and preserves non-ASCII hostnames without punycoding.
  - `parse_display_uri` displays decoded non-ASCII hosts rather than `xn--…` punycode.
  - Host preservation rewrites only the authority host component (never the userinfo), and handles bracketed USB/IDNA-rejected hosts cleanly.
  - `mount_lanes` keys distinct IDNA-rejected devices onto separate lanes.
- **Actual**: All four `main` URI bugs persist unchanged in shared `strata-core` and `strata-fs`.

## Root Cause

- `crates/strata-core/src/model/mod.rs:111-123,285-326` (`parse_display_uri`, `Location::parent`): parses URIs without `UriFlags::NON_DNS`, drops raw non-ASCII hosts, and forwards user/password/auth_params.
- `crates/strata-fs/src/services/file_source.rs:270-278` (`to_str_preserving_host`): string-based `replacen` across the full normalized URI rather than structured authority rebuilding.
- `crates/strata-fs/src/adapters/volume/mount_lanes.rs`: DNS-only host parsing collapses non-DNS/IDNA-rejected authorities.

## Proposed Fix

- In `crates/strata-core/src/model/mod.rs`, strip credentials (`user`/`password`/`auth_params`) in `Location::parent`, parse with `UriFlags::NON_DNS` (or preserve raw host bytes/authority span), and update `parse_display_uri` accordingly.
- Replace `normalized.replacen(...)` in `crates/strata-fs/src/services/file_source.rs:270-278` with structured authority-component replacement that safely preserves non-ASCII and bracketed `[usb:...]` hosts (coordinating with `QA2-DEV-02`).
- Update `crates/strata-fs/src/adapters/volume/mount_lanes.rs` to extract raw authority hosts when DNS parsing rejects an MTP/camera URI.
- Add unit tests in `strata-core` and `strata-fs` covering credential stripping, non-ASCII hosts, username==punycode-host, bracketed USB hosts, and dual IDNA-rejected mount lanes.

## Resolution

- Added structured authority-host span helpers (`authority_host_span`, `restore_authority_host`) in `crates/strata-core/src/model/gvfs_uri.rs` to extract and splice only the host component of a URI authority (never user-info, port, or path, and skipping raw `@`/space/control hosts).
- Updated `uri_parent` in `crates/strata-core/src/model/mod.rs` to parse and build with `GIO_URI_PARSE_FLAGS | UriFlags::NON_DNS` and `GIO_URI_BUILD_FLAGS | UriFlags::NON_DNS`, omit user-info whenever `uri_contains_credentials` is true (preserving plain usernames for SFTP/SMB navigation), and restore the verbatim host via `restore_authority_host`.
- Updated `parse_display_uri` in `crates/strata-core/src/model/mod.rs` to pass `UriFlags::NON_DNS`, so `Location::display_path` and `diagnostic_uri` show decoded non-ASCII and IDNA-rejected hosts instead of `xn--` punycode or `<invalid-uri>`.
- Replaced `host_text`/`replacen` in `to_str_preserving_host` (`crates/strata-fs/src/services/file_source.rs`) with `restore_authority_host` and enabled `UriFlags::NON_DNS` in `sanitize_uri_credentials`, preventing username corruption when usernames match punycoded hosts and accepting IDNA-rejected MTP device hosts.
- Updated `mount_lanes::authority` in `crates/strata-fs/src/adapters/volume/mount_lanes.rs` to parse with `GIO_URI_BUILD_FLAGS | UriFlags::NON_DNS`, lowercase scheme and host, and fall back to `authority_host_span` when GLib still rejects a host, keeping distinct IDNA-rejected devices on separate mount lanes.
- Added behavioral unit tests in `crates/strata-core/src/model/tests.rs`, `crates/strata-fs/src/services/file_source/tests.rs`, and `crates/strata-fs/src/adapters/volume/mount_lanes/tests.rs`.
