---
id: QA2-SET-15
title: "`system_appearance::decode_reply_message` panics on the main thread via `gio::DBusMessage::to_gerror()` on any portal D-Bus error"
status: fixed
severity: P1
area: settings
source_pass: pass2
category: "Rune Bug"
feature_nodes: [settings/themes/follow-system, app/infrastructure]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: [QA2-INT-DSK-02, QA2-REM-07]
---

# QA2-SET-15: `system_appearance::decode_reply_message` panics on the main thread via `gio::DBusMessage::to_gerror()` on any portal D-Bus error

## Summary

On any D-Bus error reply from `org.freedesktop.portal.Desktop` — including any desktop without `xdg-desktop-portal` running (`ServiceUnknown`) OR any older portal where `Settings.ReadOne` returns `UnknownMethod` before falling back to legacy `Settings.Read` — `strata_app::theme::system_appearance::decode_reply_message()` calls `gio::DBusMessage::to_gerror()`, which panics on the main thread due to an inverted `debug_assert_eq!` in `gio-0.22.11`. In `StartupMode::AsyncOnly`, the panic aborts the local async task before `apply_async_probe_result`, wedging `PortalAvailability::Probing` forever and breaking legacy `Read` fallback; in `StartupMode::WaitForInitial` (default browser launch with `mode = "system"` on debug builds), it panics synchronously on the main thread and aborts startup.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-set start --bus` (`strata.log` immediately on launch):
    ```text
    thread 'main' (33) panicked at /cache/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gio-0.22.11/src/auto/dbus_message.rs:415:13:
    assertion `left == right` failed
      left: false
     right: true
    stack backtrace:
       0: __rustc::rust_begin_unwind
       1: core::panicking::panic_fmt
       2: core::panicking::assert_failed_inner
       3: core::panicking::assert_failed::<bool, bool>
       4: <gio::auto::dbus_message::DBusMessage>::to_gerror
       5: strata_app::theme::system_appearance::decode_reply_message
       6: strata_app::theme::system_appearance::send_settings_async::{closure#0}
       7: strata_app::theme::system_appearance::read_portal_color_scheme_async::{closure#0}
       8: strata_app::theme::system_appearance::probe_portal_async::{closure#0}
       9: strata_app::theme::system_appearance::spawn_portal_connect::{closure#0}
    ```

## Reproduction Steps

1. Start Strata with a private session D-Bus that has no `org.freedesktop.portal.Desktop` service (or any portal returning an error to `ReadOne`):
   ```bash
   export STRATA_QA_REPO=/home/wmfeht/dev/strata-next
   "$QA" ver-set start --bus
   "$QA" ver-set log
   ```
2. Observe the main-thread panic and 40-frame backtrace inside `<gio::auto::dbus_message::DBusMessage>::to_gerror` called from `strata_app::theme::system_appearance::decode_reply_message`.
3. Launch with `--pref mode='"system"'` under `--bus` on a debug build to trigger the synchronous `connect_portal_sync` → `decode_reply_message` path on the main thread.

## Expected vs Actual

- **Expected**: Portal D-Bus error replies (`ServiceUnknown`, `UnknownMethod` on `ReadOne`, etc.) are decoded cleanly into `Err(glib::Error)` (or an error enum) without panicking, allowing `read_portal_color_scheme_*` to fall back cleanly from `ReadOne` to legacy `Read` and transition `PortalAvailability` from `Probing` to `Unavailable` when no portal exists.
- **Actual**: Every D-Bus error reply panics inside `gio::DBusMessage::to_gerror()`, unwinding the async future (leaving `PortalAvailability::Probing` wedged forever) or aborting synchronous `WaitForInitial` startup on debug builds.

## Root Cause

- `crates/strata-app/src/theme/system_appearance.rs:553-559`:
  ```rust
  fn decode_reply_message(
      result: Result<gio::DBusMessage, glib::Error>,
  ) -> Result<Option<glib::Variant>, glib::Error> {
      let reply = result?;
      reply.to_gerror()?;
      Ok(reply.body())
  }
  ```
- In `gio-0.22.11/src/auto/dbus_message.rs:411-422`, GLib's `g_dbus_message_to_gerror()` returns `TRUE` (`!= 0`) when the message **is** an error (and populates `GError`), and `FALSE` (`0`) when the message is **not** an error. However, `gio-0.22.11`'s auto-generated Rust binding contains an inverted `debug_assert_eq!(is_ok == glib::ffi::GFALSE, !error.is_null())`, which panics on **every** D-Bus error message in debug builds (and mishandles the return convention!).

## Proposed Fix

1. Stop calling broken `gio::DBusMessage::to_gerror()` in `decode_reply_message()` (`crates/strata-app/src/theme/system_appearance.rs:553-559`). Instead, inspect `reply.message_type() == gio::DBusMessageType::Error` directly and extract `reply.error_name()` + the first string argument of `reply.body()` (or use `connection.call_sync` / `connection.call_future` directly instead of raw `DBusMessage`, which already decodes D-Bus errors safely in GLib/gio without `to_gerror()`).
2. Audit the entire workspace for any other call sites of `.to_gerror()` and replace them as well.
3. Add a unit test feeding a `DBusMessageType::Error` reply (both `ServiceUnknown` and `UnknownMethod` for `ReadOne` → `Read` fallback) into `decode_reply_message()` and verifying zero panics and proper `PortalAvailability::Unavailable` / legacy `Read` fallback behavior.

## Resolution

Replaced `gio::DBusMessage::to_gerror()` in `crates/strata-app/src/theme/system_appearance.rs::decode_reply_message()` with explicit inspection of `reply.message_type() == gio::DBusMessageType::Error`, constructing a `glib::Error` via `gio::DBusError::new_for_dbus_error()` from `reply.error_name()` and `reply.arg0()` (falling back to `"org.freedesktop.DBus.Error.Failed"` and `""` if omitted). Audited the workspace and confirmed no other `.to_gerror()` call sites exist. Added unit tests in `crates/strata-app/src/theme/tests.rs` covering `MethodReturn`, `ServiceUnknown`, `UnknownMethod` → legacy `Read` fallback, `NoReply`, malformed error messages, and transport timeouts through `decode_reply_message()`.
