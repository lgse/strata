---
id: REM-02
title: "Provider menu icons (heading, per-action PNG, and category fallback) are missing"
status: fixed
severity: P1
area: remote
source_pass: pass1
category: "Parity Gap"
feature_nodes: [remote/file-providers/external, remote/file-providers/kde-connect, remote/file-providers/localsend]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# REM-02: Provider menu icons (heading, per-action PNG, and category fallback) are missing

## Summary

External file provider context menu sections and items omit all icons in `strata-next`: manifest heading icons (`manifest.icon`), per-action PNG icons (`action.icon`), and category fallback icons (`cloud`, `devices`, `version-control`, `other`) are never stored or rendered. Users see plain text section headings and blank left gutters beside provider actions—affecting custom providers as well as bundled KDE Connect and LocalSend integrations.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-rem` session with `mockcloud` provider declaring `"icon": "logo"`, `"category": "cloud"`, `"icons": {"logo": "logo.png", "ok": "ok.png"}`, and action `{"id": "sync", "label": "Sync Now", "icon": "ok"}`:
    - Badges and Settings → Integrations logo tile render `ok.png` and `logo.png` accurately.
    - Opening item context menu (`{"key":"Shift+F10"}`) renders `group#menu-label-section-MockCloud Sync` (`label "MockCloud Sync"`) with no heading icon and `menu-item#menu-item-provider:0:sync` (`"Sync Now"`) with an empty left icon gutter (`rem02-live-menu.png`).

## Reproduction Steps

1. Create a valid external file provider in `$XDG_CONFIG_HOME/strata/providers/mockcloud/` (`mode 0755`) containing `logo.png`, `ok.png` (16×16 PNG images, `mode 0644`), `provider.json` (`version: 1`, `id: "mockcloud"`, `name: "MockCloud Sync"`, `icon: "logo"`, `category: "cloud"`, `icons: {"logo": "logo.png", "ok": "ok.png"}`), and `provider.py` returning `{"id": "sync", "label": "Sync Now", "icon": "ok"}` for `"menu"`.
2. Start Strata in a folder containing `alpha.txt`:
   ```bash
   qa-agent.sh ver-rem start --tree '{"alpha.txt":"hello"}'
   ```
3. Open the context menu on `alpha.txt` and capture a screenshot:
   ```json
   {"key":"Shift+F10"}
   {"wait":300}
   {"query":"tree"}
   ```
4. Inspect the `MockCloud Sync` section heading and `Sync Now` menu row.

## Expected vs Actual

- **Expected**: Matching `main`, context menus display:
  1. The manifest `icon` (14 px PNG) beside the provider's section heading in item and background menus.
  2. Each action's declared PNG `action.icon` in the leading icon slot.
  3. On `Send to…` submenus/entries without an explicit icon, the manifest `icon` or category fallback icon (`cloud` → `strata-cloud`, `devices` → `strata-smartphone`, `version-control` → `strata-git-branch`, `other`/absent/unknown → `strata-blocks`).
- **Actual**: `MockCloud Sync` heading has no icon, `Sync Now` renders a blank `icon-spacer`, and category icons are completely absent from menus.

## Root Cause

- `crates/strata-app/src/file_providers/hub.rs:32-42,127-150`: `hub::Provider` does not store `heading_icon: Option<Pixels>` (decoded from `manifest.icon`) or `category` (from `manifest.category`).
- `crates/strata-app/src/file_providers/menus.rs:152-189`: `build_sections_and_leaves` calls `Section::new(built).labelled(info.name.clone())` without any heading icon, and `build_item` ignores `action.icon` completely.
- `crates/strata-components/src/context_menu/model.rs:64-105`: `Section` has no icon field, and `Item.icon` is `Option<IconName>` only (no `Pixels` / custom artwork enum).
- `crates/strata-components/src/context_menu/view.rs:559-568,611-624`: `leading_icon` only handles `Option<IconName>` (rendering `icon-spacer` otherwise), and `label_row` only renders plain `text(label)`.
- **Main reference**: `src/ui/file_providers.rs:36-48,123-130,280-296`, `src/ui/file_providers/menus.rs:117-125,421-493`.

## Proposed Fix

1. Extend `strata_components::context_menu::model` with a `MenuIcon` enum (`Named(IconName)`, `Asset(&'static str)` or `&'static Icon`, `Pixels(rune::Pixels)`) used on `Item` and optionally on `Section` (for section heading icons).
2. Render `MenuIcon::Pixels` via `.pixels_fit(px, SurfaceFit::Fit)` (14–16 px) in `leading_icon` and before the heading text in `label_row` (`crates/strata-components/src/context_menu/view.rs`), updating `sections_equal` / `ItemKey` in `crates/strata-app/src/file_providers/menus.rs` so icon changes trigger menu refresh.
3. Retain `heading_icon: Option<Pixels>` and `category: Option<Category>` on `hub::Provider` (`hub.rs:32-42,127-150`), attach them in `build_sections_and_leaves` / `build_item`, and reuse `category_icon` fallback logic (shared with `settings_dialog/integrations/view.rs:140-149`).
4. Add unit/render tests in `crates/strata-components/src/context_menu/` and `crates/strata-app/src/file_providers/tests.rs` covering manifest heading icons, per-action PNG icons, and all four category fallbacks.

## Resolution

- Registered semantic `IconName::{Cloud, Smartphone, GitBranch, Blocks}` in `crates/strata-kit/src/icons.rs` and `crates/strata-kit/src/icons/lucide/semantic.rs` for the bundled `strata-cloud`, `strata-smartphone`, `strata-git-branch`, and `strata-blocks` Lucide assets, and shared `file_providers::category_icon` with `settings_dialog::integrations::view`.
- Extended `strata_components::context_menu` with `MenuIcon::{Named, Pixels}` (with `Pixels::signature()` equality), optional heading icon on `Section`, and rendering in `leading_icon` and `label_row` (14 px heading icon, `.a11y_hidden()`, accounted for in menu width calculation).
- Retained `heading_icon: Option<Pixels>` and `category: Option<Category>` on `file_providers::hub::Provider`, wired manifest heading icons, per-action PNG icons (leaves and submenus), and `Send to…` manifest/category fallback icons in `file_providers::menus`, and switched `OpenMenu::refresh` equality to `self.sections == sections` so icon updates trigger live menu refreshes.
- Added unit and offscreen render tests in `strata-kit`, `strata-components`, and `strata-app` covering manifest heading PNG icons, per-action PNG icons, nested submenus, all four category fallbacks, and icon-change refreshes.
