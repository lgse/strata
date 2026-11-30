---
id: DEV-13
title: "SMB mounts of the same share by `DOMAIN;alice` and `DOMAIN;bob` collapse into one Devices row"
status: fixed
severity: P2
area: devices
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [devices/volumes]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# DEV-13: SMB mounts of the same share by `DOMAIN;alice` and `DOMAIN;bob` collapse into one Devices row

## Summary

In both `main` and `strata-next`, `sanitize_uri_credentials` treats GLib's `auth_params` (everything after `;` in URI userinfo) as credentials to strip. For GVfs SMB URIs of the form `smb://DOMAIN;alice@host/share` and `smb://DOMAIN;bob@host/share`, GLib parses `user = "DOMAIN"` and `auth_params = "alice"` / `"bob"`, so stripping `auth_params` rewrites both URIs to `smb://DOMAIN@host/share`. Sidebar device listing then deduplicates by `Location`, silently dropping the second user's mount row and losing the username from the `Location` URI.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-dev` session on Rune `81d3d067` with fake `RemoteVolumeMonitor`:
    - Added two volume-less mounts:
      - `smb_alice`: `name="Domain Alice"`, `root="smb://DOMAIN;alice@corp.local/share"`
      - `smb_bob`: `name="Domain Bob"`, `root="smb://DOMAIN;bob@corp.local/share"`
    - `query: tree` rendered only **one** row:
      ```text
      button#sidebar-device-smb://DOMAIN;alice@corp.local/share role="button" name="Domain Alice" description="smb://DOMAIN@corp.local/share" (4,402 193x24)
      ```
    - Notice `description` is `smb://DOMAIN@corp.local/share` (`;alice` stripped) and `Domain Bob` was dropped entirely by `seen.insert(location.clone())`.

## Reproduction Steps

1. Start a QA session with `--bus` and `GVFS_MONITOR_DIR=/workspace/tests/qa/volume_monitors` (with `GIO_USE_VFS` and `GIO_USE_VOLUME_MONITOR` unset) and a fake `RemoteVolumeMonitor` (or mount two real Samba domain shares on the same host as `DOMAIN;alice` and `DOMAIN;bob`).
2. Add both volume-less mounts:
   - `{"id":"smb_alice","kind":"mount_only","drive":false,"name":"Domain Alice","root":"smb://DOMAIN;alice@corp.local/share","can_unmount":true}`
   - `{"id":"smb_bob","kind":"mount_only","drive":false,"name":"Domain Bob","root":"smb://DOMAIN;bob@corp.local/share","can_unmount":true}`
3. Run `{"query":"tree"}` and inspect `group#sidebar-section-devices`.
4. Observe only one SMB row appears, with `description="smb://DOMAIN@corp.local/share"`.

## Expected vs Actual

- **Expected**: `smb://DOMAIN;alice@corp.local/share` and `smb://DOMAIN;bob@corp.local/share` preserve their non-password `DOMAIN;user` identity in `Location`, appearing as two distinct rows under `DEVICES` and navigating to their respective user mounts.
- **Actual**: `sanitize_uri_credentials` strips `;alice` and `;bob` as `auth_params`, collapsing both mounts to `smb://DOMAIN@corp.local/share` and hiding the second mount row.

## Root Cause

- `crates/strata-fs/src/services/file_source.rs:280-330` (`sanitize_uri_credentials`): parses URIs with `GIO_URI_PARSE_FLAGS` (which includes `glib::UriFlags::HAS_AUTH_PARAMS`). For `smb://DOMAIN;alice@corp.local/share`, GLib places `"DOMAIN"` in `uri.user()` and `"alice"` in `uri.auth_params()`. Lines `312-323` rebuild the URI passing `None` for `auth_params` (line `317`), unconditionally discarding `;alice` and `;bob`.
- `crates/strata-fs/src/adapters/gio_location.rs:20-23` (`location_for_file`): calls `sanitize_uri_credentials(&uri)` for every non-native GIO mount root.
- `crates/strata-app/src/sidebar/devices/listing.rs:158-179` (`mounts_without_volumes`): deduplicates volume-less mounts via `seen.insert(location.clone())` (line `176`), discarding the second mount once both share `Location::uri("smb://DOMAIN@corp.local/share")`.
- Identical bug in `main` (`crates/strata-fs/src/services/file_source.rs:303-347`).

## Proposed Fix

1. In `crates/strata-fs/src/services/file_source.rs:280-330` (`sanitize_uri_credentials`):
   - Distinguish password-bearing `auth_params` (e.g., `password=...`, or `:password` in `uri.password()`) from GVfs SMB `DOMAIN;user` userinfo.
   - For `smb` URIs (or whenever `auth_params` is a plain username without `password=`), preserve `auth_params` in `glib::Uri::build_with_user(..., auth_params, ...)` (stripping only any `:password` segment if present, e.g., `smb://DOMAIN;alice:secret@host/share` -> `smb://DOMAIN;alice@host/share` with `UriCredentials { username: "DOMAIN;alice", password: "secret" }`), and do not flag passwordless `smb://DOMAIN;alice@host/share` as containing secrets in `uri_contains_credentials`.
2. Add unit tests in `crates/strata-fs/src/services/file_source` verifying:
   - `smb://DOMAIN;alice@host/share` and `smb://DOMAIN;bob@host/share` remain distinct and unchanged.
   - `smb://DOMAIN;alice:secret@host/share` strips `:secret` while preserving `smb://DOMAIN;alice@host/share`.
   - Non-SMB `;password=...` parameters are still stripped cleanly.

## Resolution

- Added `is_plain_smb_userinfo_part` and `is_smb_domain_user` in `strata-core::model` so passwordless GVfs `smb://DOMAIN;user@host/share` userinfo (non-empty domain and username with no `:`, `;`, or `=` and no password) is not treated as embedded credentials by `uri_contains_credentials`, while SMB URIs with `:password` (including `%3A`) or `=value` / extra `;` parameters and all non-SMB `;auth_params` continue to be flagged.
- Preserved `auth_params` (with `HAS_AUTH_PARAMS` in build flags) in `Location::parent` when the URI has no credentials, and updated `sanitize_uri_credentials` (`strata-fs`) to preserve `smb://DOMAIN;user@host/share`, strip `:password` from `smb://DOMAIN;user:secret@host/share` into `UriCredentials { username, domain, password }` (wired into `MountCredentials::from_uri`), and continue stripping all credential-bearing `auth_params`.
- Added unit tests across `strata-core`, `strata-fs`, `strata-desktop`, and `strata-app` covering `uri_contains_credentials`, `Location::parent`, `Location::display_path`, `sanitize_uri_credentials`, `validate_uri_credentials`, `location_for_file`, `location_input`, `credentials_from_location_input`, `tabs_session`, and sidebar device mount deduplication.
