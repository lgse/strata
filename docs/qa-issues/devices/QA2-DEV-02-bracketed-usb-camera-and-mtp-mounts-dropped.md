---
id: QA2-DEV-02
title: "Bracketed USB GVfs camera (`gphoto2://[usb:BUS,DEV]/`) and MTP (`mtp://[usb:BUS,DEV]/`) mounts are silently dropped from `DEVICES`"
status: fixed
severity: P1
area: devices
source_pass: pass2
category: "Main Bug (Still Present)"
feature_nodes: [devices/volumes/camera, devices/volumes]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-DEV-02: Bracketed USB GVfs camera (`gphoto2://[usb:BUS,DEV]/`) and MTP (`mtp://[usb:BUS,DEV]/`) mounts are silently dropped from `DEVICES`

## Summary

Standard GVfs USB camera (`gphoto2://[usb:001,003]/`) and MTP phone (`mtp://[usb:001,002]/`) mounts use bracketed `[usb:BUS,DEV]` host syntax that is not valid RFC 3986 IPv6 syntax. Because `location_for_file` unconditionally passes every non-native URI through `sanitize_uri_credentials` → `glib::Uri::parse`, GLib rejects those URIs (`Invalid IPv6 address '[usb:001,002]' in URI`), `location_for_file` returns `None`, and `mounts_without_volumes` silently drops real USB cameras and MTP phones from the sidebar `DEVICES` section. This bug exists in both `main` and `strata-next`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-dev` session on Rune `81d3d067` with fake `RemoteVolumeMonitor` exposing four volume-less mounts:
    - `mtp1`: `Pixel Phone` (`mtp://[usb:001,002]/`) → **silently absent from `DEVICES`**.
    - `cam1`: `Canon Camera` (`gphoto2://[usb:001,003]/`) → **silently absent from `DEVICES`**.
    - `mtp2`: `Pixel Phone 2` (`mtp://Pixel_7/`) → listed (`button#sidebar-device-mtp://Pixel_7/` with `Unmount`).
    - `cam2`: `Canon Camera 2` (`gphoto2://Canon_EOS/`) → listed (`button#sidebar-device-gphoto2://Canon_EOS/` with `Unmount`).
  - GLib verification (`GLib.Uri.parse`):
    - Raw `mtp://[usb:001,002]/` fails with `Invalid IPv6 address '[usb:001,002]' in URI`.
    - Percent-encoded `mtp://%5Busb:001,002%5D/` fails with `Could not parse port '001,002%5D' in URI`.

## Reproduction Steps

1. Start an isolated QA session with `--bus`, `GVFS_MONITOR_DIR=/workspace/tests/qa/volume_monitors` (with `GIO_USE_VFS` and `GIO_USE_VOLUME_MONITOR` unset), and a fake `RemoteVolumeMonitor` (or attach a real USB MTP/PTP device whose GVfs mount root is `mtp://[usb:BUS,DEV]/` or `gphoto2://[usb:BUS,DEV]/`).
2. Add two bracketed USB mounts and two non-bracketed control mounts:
   ```json
   {"id":"mtp1","kind":"mount_only","drive":false,"name":"Pixel Phone","root":"mtp://[usb:001,002]/","can_unmount":true}
   {"id":"cam1","kind":"mount_only","drive":false,"name":"Canon Camera","root":"gphoto2://[usb:001,003]/","can_unmount":true}
   {"id":"mtp2","kind":"mount_only","drive":false,"name":"Pixel Phone 2","root":"mtp://Pixel_7/","can_unmount":true}
   {"id":"cam2","kind":"mount_only","drive":false,"name":"Canon Camera 2","root":"gphoto2://Canon_EOS/","can_unmount":true}
   ```
3. Run `{"query":"tree"}` and inspect `group#sidebar-section-devices`.
4. Observe `Pixel Phone 2` and `Canon Camera 2` appear immediately, while `Pixel Phone` (`mtp://[usb:001,002]/`) and `Canon Camera` (`gphoto2://[usb:001,003]/`) are completely missing.

## Expected vs Actual

- **Expected**: GVfs `gphoto2://[usb:BUS,DEV]/` and `mtp://[usb:BUS,DEV]/` (as well as child paths beneath them) are accepted by `location_for_file`, listed under `DEVICES` with `Unmount` buttons, and openable in Strata's camera/MTP browser views.
- **Actual**: `location_for_file` returns `None`, so `mounts_without_volumes` (and `volume_row` mount-root resolution, `reveal_target_for_file`, and directory listing entries under bracketed USB roots) silently drop the mount/path.

## Root Cause

- `crates/strata-fs/src/adapters/gio_location.rs:20-23` (`location_for_file`): calls `sanitize_uri_credentials(&uri).ok()?` on every non-native `gio::File`.
- `crates/strata-fs/src/services/file_source.rs:280-285` (`sanitize_uri_credentials`): unconditionally invokes `glib::Uri::parse(input, GIO_URI_PARSE_FLAGS).map_err(|_| LocationValidationError::InvalidUri)?`. GLib's RFC 3986 URI parser rejects `[usb:001,002]` as an invalid IPv6 literal (`[...]`), and also fails if percent-encoded because `,` / `:` triggers port parsing.
- `crates/strata-app/src/sidebar/devices/listing.rs:81-83,174`: both `volume_row` and `mounts_without_volumes` call `location_for_file(&mount.root())`, dropping any mount returning `None`.
- Identical root cause in `main` (`crates/strata-fs/src/adapters/gio_location.rs:22-31`, `crates/strata-fs/src/services/file_source.rs:303-308`).

## Proposed Fix

1. In `crates/strata-fs/src/services/file_source.rs` (`sanitize_uri_credentials`), detect non-credential GVfs USB/device URI schemes whose authority uses GVfs bracketed host syntax (such as `gphoto2://[...]` and `mtp://[...]`, and `afc://` / `obex://` if applicable — specifically schemes that never carry `user:pass@` credentials and whose authority starts with `[` without `@`): validate scheme + bracketed authority cleanly and return `Ok((input.to_owned(), None))` without passing them through `glib::Uri::parse` (also verify `Location::parent`, `Location::is_camera_photo_root`, `display_path`, and `gio_file_for_location` round-trip `gphoto2://[usb:001,003]/DCIM/100CANON/IMG_0001.JPG` cleanly without calling `glib::Uri::parse` on the bracketed host!).
2. Audit all callers of `glib::Uri::parse` in `strata-core` and `strata-fs` (including `Location::parent` and `camera_photos`) to confirm bracketed `[usb:BUS,DEV]` URIs work end-to-end from sidebar listing through flat camera photo loading and thumbnailing.
3. Add unit tests in `crates/strata-fs/src/services/file_source` and `crates/strata-fs/src/adapters/gio_location/tests.rs` for `gphoto2://[usb:001,003]/`, `gphoto2://[usb:001,003]/DCIM/IMG_0001.JPG`, and `mtp://[usb:001,002]/Internal%20storage/`.

## Resolution

Added `BracketedDeviceUri` in `crates/strata-core/src/model/gvfs_uri.rs` to recognize non-credential GVfs device URIs (`gphoto2`, `mtp`, `afc`, `obex`) with raw (`[...]`) or percent-encoded (`%5B...%5D`) bracketed host authorities, validate their path/query/fragment via `glib::Uri::parse` with a placeholder host, and restore the bracketed authority verbatim. Wired this into `sanitize_uri_credentials` and `reveal_target_for_file` (fixing `location_for_file` and sidebar `DEVICES` listing while keeping credential scrubbing and validation unchanged for network schemes), `Location` (`parent`, `child`, `rebase`, `is_within`, `display_path`, `diagnostic_uri`, `uri_leaf_name`), `camera_preview::root_uri`, and `mount_lanes::authority`. Added behavioral regression tests in `strata-core`, `strata-fs`, and `strata-preview`.
