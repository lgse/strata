# strata-platform

Linux platform shims for [Rune](https://github.com/anomalyco/rune) apps: the Wayland and X11
pieces Rune does not ship yet, or ships only in part. Of Rune's crates it depends on `rune` only, and each shim adds
optional dependencies of its own behind its own cargo feature. Its API carries no app-specific
names.

In Strata's workspace the crate is a workspace member pinned to the same Rune rev as the root
`Cargo.toml` (`8eabe2830725da471791ab04661f953c8d23b04d`). Most shims correspond to upstream
Rune asks and are deprecated once Rune ships the capability natively; the GLib shims are outside
Rune's scope.

## Features

None is enabled by default. Verify feature isolation with `mise run compile-features`.

| Feature | Module | What the shim covers, and what Rune still lacks on Linux | Upstream issue |
| --- | --- | --- | --- |
| `dnd` | `dnd` | System drag and drop on Wayland (`wl_data_device`) and X11 (XDND): drag sources and drop targets with arbitrary MIME types (lazy writers), copy/move/ask/link actions, image or snapshot icons, outcomes, and typed intra-app payloads. Rune supports lazy sources, bounded MIME reads and URI hover previews. `mise run test-platform native_mixed_uri_offer` verifies that the native component source survives refusal (Wayland `Cancelled`, X11 `NotAccepted`) and then sends a complete mixed URI list to a copy target. For windowed use, migrate source and target together: two data devices can refuse a drag ([#10115](https://github.com/anomalyco/rune/issues/10115)). Before switching, verify same-app identity, nested hover, cross-window teardown, icon hotspots, ambiguous moves and exactly-once delivery. Keep larger offers on the shim: Rune caps lazy transfers at 32 MiB. Use MIME-only targets for mixed URI lists: local file targets take precedence and may omit remote entries. | Shipped: [#10645](https://github.com/anomalyco/rune/issues/10645), [#13077](https://github.com/anomalyco/rune/issues/13077), [#13108](https://github.com/anomalyco/rune/issues/13108), [#13109](https://github.com/anomalyco/rune/issues/13109), [#10644](https://github.com/anomalyco/rune/issues/10644), [#12139](https://github.com/anomalyco/rune/issues/12139) (X11 target actions), [#12138](https://github.com/anomalyco/rune/issues/12138) (starting a drag from the app) ([#171](https://github.com/anomalyco/rune/issues/171), [#526](https://github.com/anomalyco/rune/issues/526) and [#532](https://github.com/anomalyco/rune/issues/532) shipped) |
| `clipboard` | `clipboard` | Multi-format copies and typed reads with limits, `PRIMARY`, change/loss notices, file-manager `Files` formats, and X11 clipboard-manager hand-off on exit, over Wayland data control, Rune's own `wl_data_device` where data control is missing (GNOME), or X11 selections. On the shared device `Tx::read_clipboard_format_with` enforces byte and idle limits during transfer. Rune also supports lazy offers, change notices, `PRIMARY` reads and X11 hand-off. Clearing a copy there withdraws its own Rune offer by token, so a newer copy stays. Keep GNOME/KDE file parsing, non-text `PRIMARY` writes and the configurable hand-off wait here. | Shipped: [#10646](https://github.com/anomalyco/rune/issues/10646), [#12136](https://github.com/anomalyco/rune/issues/12136) (taking back an offer), [#12137](https://github.com/anomalyco/rune/issues/12137) (detailed change notices), [#12840](https://github.com/anomalyco/rune/issues/12840) (withdrawing one offer); shipped but not used here yet: [#12841](https://github.com/anomalyco/rune/issues/12841) (non-text `PRIMARY` writes), [#12842](https://github.com/anomalyco/rune/issues/12842) (the hand-off wait) (`Files` helpers unfiled upstream; [#523](https://github.com/anomalyco/rune/issues/523) shipped) |
| `foreign-parent` | `foreign_parent` | Parenting a portal/dialog window to another app's exported `wayland:` (`zxdg_importer_v2`) or `x11:` (`WM_TRANSIENT_FOR` / `_NET_WM_STATE_MODAL`) handle. Wayland portal choosers use Rune's `TransientParent` before map and `on_transient_parent_lost` afterwards, without a second import. The shim sets the X11 dialog window type, reasserts the modal hint under XWayland, centers the window when an X11 parent is invalid, and can parent a window that is already mapped. | Shipped: [#10647](https://github.com/anomalyco/rune/issues/10647) ([#524](https://github.com/anomalyco/rune/issues/524) shipped) |
| `single-instance` | `single_instance` | Extends Rune's `org.freedesktop.Application` (`Activate`/`Open`, shipped in `#22`) with opt-in `org.freedesktop.FileManager1`, arbitrary `OsString` (byte-string) arguments and forwarded `cwd`, activation tokens, and `org.gtk.Application` `CommandLine` wire interop with remote exit status. | [#22](https://github.com/anomalyco/rune/issues/22) (base `org.freedesktop.Application` shipped; `FileManager1`, `OsString`/`cwd`, and `CommandLine` extensions unfiled upstream) |
| `glib-bridge` | `glib_bridge` | Dedicated GLib `GMainContext` worker thread for GIO async operations, signals, and monitors, delivering results back for `poll`. | Outside Rune's scope |
| `glib-loop` | `glib_loop` | Embedding the UI thread's GLib `GMainContext` into Rune's loop via a descriptor-waiting helper thread and `AppHandle::update_if` so covered Wayland windows keep dispatching immediately without polling. | Outside Rune's scope |

Each module's Rustdoc documents its exact contract and limits.

## Supported systems

On Wayland, shared-display shims (`dnd`, `clipboard`, `foreign-parent`) reach
the window's `wl_display` directly through Rune's `WindowHandle::with_raw_display_handle` and
dispatch their secondary queue on the UI thread via `rune::watch_display_queue`, working
across `libwayland-client` versions (including 1.22 on Ubuntu 24.04).

A window that binds the `dnd` shim must turn Rune's own text drag-and-drop off with
`WindowOptions::text_drag_and_drop(false)`. Left on, a mounted text field makes Rune bind a
second data device, which refuses a drag that offers text with its files after the shim
accepted it ([#10115](https://github.com/anomalyco/rune/issues/10115)).

## Supported Rune rev

| Workspace | Rune rev | Rust |
| --- | --- | --- |
| `strata` | [`8eabe2830725da471791ab04661f953c8d23b04d`](https://github.com/anomalyco/rune/commit/8eabe2830725da471791ab04661f953c8d23b04d) | 1.99.1 |

## Shim lifecycle

When Rune ships a feature natively that a module shims:

1. Move the workspace's pinned Rune rev and deprecate the replaced shim items, naming the
   native Rune API to use instead.
2. Migrate callers in `strata-app` and remove the deprecated shim and feature in a follow-up.

## License

MIT, like Rune.
