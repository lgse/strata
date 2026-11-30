---
id: INT-DSK-05
title: "Open With chooser renders a hardcoded generic icon for every application"
status: fixed
severity: P2
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/open-with]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# INT-DSK-05: Open With chooser renders a hardcoded generic icon for every application

## Summary

Every application row in the **Open With…** chooser renders the exact same generic `FileCode` (`</>`) icon instead of resolving each application's `.desktop` icon (`gio::AppInfo::icon()`). This makes visual scanning of applications in the chooser significantly harder and regresses visual parity with `main`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**: Verified in `crates/strata-app/src/open_with/view.rs:397-401`, which unconditionally constructs `icon(look.icon(IconName::FileCode), look.icon_size.lg)` without consulting `entry.app.icon()`. Visually confirmed in Pass 2 live screenshots (`open-with-dark.png`, `open-with-light.png`, `open-with-narrow-dark.png`, `open-with-2x-dark.png`) where all 6 listed applications rendered the identical `</>` (`IconName::FileCode`) glyph.

## Reproduction Steps

1. Start Strata on a host (or QA container) with multiple `.desktop` handlers installed for `text/plain` that declare distinct `Icon=` entries (themed icon names or file paths).
2. Right-click a `.txt` file and select **Open With…**.
3. Inspect the icons displayed beside each application in the **Open With** dialog.
4. Observe that every row displays the identical generic `</>` (`IconName::FileCode`) icon.

## Expected vs Actual

- **Expected**: On `main` (`src/ui/open_with/dialog.rs:98-110, 120-122`), `application_icon` resolves each application's `gio::AppInfo::icon()` (loading `gio::FileIcon` image paths and themed `GIcon` entries from the active freedesktop icon theme) and falls back to `icons::FILE_CODE` only when resolution fails.
- **Actual**: `crates/strata-app/src/open_with/view.rs:397-401` ignores `entry.app.icon()` completely and hardcodes `look.icon(IconName::FileCode)` for every row.

## Root Cause

- `crates/strata-app/src/open_with/view.rs:397-401`:
  ```rust
  .child(
      icon(look.icon(IconName::FileCode), look.icon_size.lg)
          .color(kit.c.icon_base)
          .a11y_hidden(),
  )
  ```
- Neither `open_with/apps.rs` nor `open_with/view.rs` resolves `gio::AppInfo::icon()` (`gio::ThemedIcon` / `gio::FileIcon`) into a rasterized image/icon for Rune's `ImageCache`.
- `main` reference: `src/ui/open_with/dialog.rs:98-110, 120-122`.

## Proposed Fix

- Add an application-icon resolver for `gio::AppInfo::icon()` (handling `gio::FileIcon` direct file paths and `gio::ThemedIcon` lookup across XDG icon themes / pixmaps directories, rasterizing SVG/PNG at `look.icon_size.lg * scale` into the window's `rune::ImageCache` asynchronously or lazily per visible app ID).
- Fall back to `look.icon(IconName::FileCode)` only when `app.icon()` is `None` or cannot be resolved/decoded.
- Add a unit test with a `.desktop` fixture specifying a `FileIcon` PNG/SVG path verifying the resolved icon is loaded rather than falling back to `IconName::FileCode`.

## Resolution

Added `crates/strata-app/src/open_with/icons.rs` (`IconSpec` and `IconStore`) to resolve each application's `gio::AppInfo::icon()` (`gio::FileIcon`, `gio::ThemedIcon` across freedesktop icon themes/`hicolor`/`pixmaps`, and `gio::BytesIcon`) off the UI thread through `rune::ImageCache` at `look.icon_size.lg` and the window's display scale. Resolved icons are cached per `(spec, size, scale)` and rendered full-color via `El::pixels_fit(..., SurfaceFit::Fit)` without monochrome tinting; `view.rs` falls back to `look.icon(IconName::FileCode)` only when `app.icon()` is absent or fails to resolve/decode. Added headless behavioral tests in `crates/strata-app/src/open_with/tests.rs` covering `FileIcon` (PNG/SVG), `ThemedIcon` (PNG/SVG in `hicolor`), `BytesIcon`, HiDPI 2x SVG rasterization, missing/absent fallbacks, distinct pixel buffers, and cache reuse across rebuilds.
