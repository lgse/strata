# Strata planned features

> **Note:** Every feature currently listed on this page has been implemented. Future planned features will be tracked here as they are scoped.

Features and enhancements tracked for Strata on Rune, alongside the optimization
work recorded in [performance/large-directory-open.md](performance/large-directory-open.md)
and [performance-baseline.md](performance-baseline.md).

## Variable surface transparency

**Status:** Implemented.

### Goal

Allow users to dial the transparency of Strata's window background surfaces live — without
washing out text, file icons, thumbnails, selection highlights, or image/video previews — so
translucent themes and compositors with native backdrop blur (such as Hyprland on Omarchy)
look sharp and readable.

### How it fits Rune

- **Transparent swapchain at window creation:** `WindowOptions::transparent(true)` is
  passed for choosers, X11 windows and Wayland browser windows opened with transparency on
  (`crates/strata-app/src/host/windowed.rs` and `chooser_window.rs`). On Wayland/Vulkan this
  selects `PreMultiplied` alpha when the compositor supports it and falls back cleanly to
  `Opaque` on uncomposited surfaces. A Wayland browser window opened with transparency off
  starts opaque instead, so Rune can paint its first frame on the CPU before the GPU is ready.
- **Zero-restart live adjustment:** Turning transparency on in an opaque Wayland window calls
  `Tx::set_window_transparent(true)`, and the window keeps its alpha surface from then on.
  Turning it off again keeps every surface at 100% opacity (pixel-identical to an opaque
  window), and adjusting any slider or toggling focus updates live without recreating the
  window.
- **Layered surface-only alpha scaling:** `strata_kit::transparency` scales main background
  surfaces (`bg_base`, `page`) and raised chrome surfaces (`bg_deep`, `surface_raised`,
  sidebar, header, tab strip, footer) independently, keeps floating overlays above a legibility
  floor, and leaves foreground text, icons, thumbnails, media frames, and selection fills at
  full opacity. Regions paint their own surface once to avoid double-compositing.
- **Frosted glass & unfocused multiplier:** When enabled, floating overlays (dialogs, context
  menus, popovers, progress cards) apply Rune's GPU `El::backdrop_blur` alongside a subtle
  frosted border sheen that pairs with native Wayland/Hyprland compositor blur behind
  translucent chrome bands. Losing window focus (`app.window.active`) applies a live multiplier
  to transparency percentages on the fly.
- **Preferences & UI:** All five controls (**Transparency effects**, **Background
  transparency**, **Raised surface transparency**, **Frosted glass**, and **Unfocused window
  multiplier**) live under **Settings → Appearance → TRANSPARENCY**, persist in `settings.toml`
  via `strata_desktop::settings::TransparencyPreferences`, and are localized across all 13
  `data/locales/` catalogs.
