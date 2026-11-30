---
id: SET-02
title: "Interface font picker is hardcoded to 6 families with no system font discovery or search"
status: fixed
severity: P1
area: settings
source_pass: pass1
category: "Parity Gap"
feature_nodes: [settings/themes/interface-font]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# SET-02: Interface font picker is hardcoded to 6 families with no system font discovery or search

## Summary

In Settings → Appearance → Text → `Interface font`, `strata-next` renders a plain dropdown hardcoded to 6 font families (`JetBrains Mono`, `Inter`, `Cantarell`, `Noto Sans`, `DejaVu Sans`, `Liberation Sans`) plus `Default` (and any already-saved custom string). Users cannot discover or select other installed system typefaces (e.g., `DejaVu Serif`, `Fira Sans`, `IBM Plex Sans`, `Noto Sans CJK`), and there is no `"Search fonts"` input or `"No fonts match"` empty state.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-set` Accessibility tree after clicking `Interface font`:
    ```text
    menu#settings-choice-interface-font-menu role="menu" name="Interface font" (932,460 196x220)
      menu-item-radio#settings-choice-interface-font-opt-0 role="radio menu item" name="Default" [focused] (936,464 180x28)
      menu-item-radio#settings-choice-interface-font-opt-1 role="radio menu item" name="JetBrains Mono" (936,494 180x28)
      menu-item-radio#settings-choice-interface-font-opt-2 role="radio menu item" name="Inter" (936,524 180x28)
      menu-item-radio#settings-choice-interface-font-opt-3 role="radio menu item" name="Cantarell" (936,554 180x28)
      menu-item-radio#settings-choice-interface-font-opt-4 role="radio menu item" name="Noto Sans" (936,584 180x28)
      menu-item-radio#settings-choice-interface-font-opt-5 role="radio menu item" name="DejaVu Sans" (936,614 180x28)
      menu-item-radio#settings-choice-interface-font-opt-6 role="radio menu item" name="Liberation Sans" (936,644 180x28)
    ```
  - Rune `81d3d067` already exposes `rune::text::installed_families()` (`crates/rune-text/src/fonts/system_fonts/fontconfig.rs:235`, sorted and deduplicated) — this is purely a Strata-side wiring gap.

## Reproduction Steps

1. Launch Strata via `qa-drive.sh` or `qa-agent.sh`:
   ```json
   {"key":"ctrl+comma"}
   {"wait":{"dialog":"Settings"}}
   {"click":{"role":"button","name":"Appearance settings"}}
   {"reveal_control":{"role":"toggle button","name":"Interface font"}}
   {"click":{"role":"toggle button","name":"Interface font"}}
   {"query":"tree"}
   ```
2. Observe only `Default` and 6 hardcoded font families in `menu#settings-choice-interface-font-menu`, with no search input.

## Expected vs Actual

- **Expected**: Opening `Interface font` enumerates all installed system font families (sorted case-insensitively without duplicates, with `Default` first), presents a searchable popover containing a `"Search fonts"` input that clears and receives focus on open, and shows `"No fonts match"` when the query matches nothing (`main`: `src/ui/theme/font.rs:1-140`, `src/ui/settings/theme.rs:425-560`).
- **Actual**: Only `Default` and 6 hardcoded families appear in a non-searchable `choice_menu`, making all other installed system fonts unreachable from the UI.

## Root Cause

- `crates/strata-app/src/settings_dialog/appearance_page.rs:661-702` (`interface_font_menu`) builds a static `Vec<Option<String>>` containing `None`, `Some(FAMILY)`, and 5 literal strings (`"Inter"`, `"Cantarell"`, `"Noto Sans"`, `"DejaVu Sans"`, `"Liberation Sans"`), then passes it to `choice_menu(...)` with no system font discovery and no search input.
- `main` reference: `src/ui/theme/font.rs:1-140`, `src/ui/settings/theme.rs:425-560`.

## Proposed Fix

1. Query installed system font families off the UI thread (cached on first open, using Rune's built-in `rune::text::installed_families()`), sorted case-insensitively and deduplicated with `Default` first.
2. Replace `choice_menu` for `interface-font` in `crates/strata-app/src/settings_dialog/appearance_page.rs` with a searchable popover containing a `"Search fonts"` input (cleared and focused on open), virtualized/scrollable family list, and `"No fonts match"` empty state.
3. Preserve monospace fonts in file previews and remove `interface_font` from `settings.toml` when `Default` is selected, syncing live across windows.
4. Add unit/offscreen tests covering installed family enumeration, case-insensitive filtering, `"No fonts match"`, selecting `Default`, and cross-window sync.

## Resolution

Replaced the hardcoded 6-family `choice_menu` for `Interface font` with a dedicated searchable font picker popover (`crates/strata-app/src/settings_dialog/font_picker.rs`) that discovers installed system font families off the UI thread via `gio::spawn_blocking` and `rune::text::installed_families()`, caches the case-insensitively sorted and deduplicated list with `Default` first (preserving any uninstalled saved custom family), clears and focuses the `"Search fonts"` input on open, filters case-insensitively with a `"No fonts match"` empty state, virtualizes scrolling for large font libraries, supports keyboard navigation (`Up`/`Down`/`Tab`/`Shift+Tab`/`Enter`/`Escape` returning focus to the trigger without closing Settings), restores the localized strings across all 13 locales, and verifies the full behavior including monospace preservation, `settings.toml` cleanup on `Default`, and cross-window live sync in offscreen tests.
