---
id: APP-03
title: "Installed-release notes expander is missing and available notes render raw truncated Markdown"
status: open
severity: P1
area: app
source_pass: pass1
category: "Parity Gap"
feature_nodes: [app/updates, app/accessibility]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# APP-03: Installed-release notes expander is missing and available notes render raw truncated Markdown

## Summary

Settings → Updates is missing the **Release notes** section and collapsed **"What's new in vX"** expander for the installed version (`fetch_release_notes` has zero callers in `strata-app`). Additionally, available-release notes render raw Markdown truncated at 600 characters, exposing GitHub HTML comments verbatim and omitting formatted headings, lists, inline code, and clickable accessible links.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**: Verified live in Settings → Updates (no `"What's new in v..."` expander present) and in `crates/strata-app/src/settings_dialog/updates/view.rs:218-222,583-640` where `release_notes_preview` passes `&release.notes` through `truncated_notes` (`MAX_PREVIEW_NOTES_CHARS = 600` at line 42) into a plain `text(...)` widget without calling `parse_release_notes`.

## Reproduction Steps

1. Open Settings (`Ctrl+,`) → **Updates**.
2. Observe that no **Release notes** section or `"What's new in vX"` expander is present.
3. Trigger an available update whose release body contains `<!-- Release notes generated ... -->`, Markdown headings/lists, and named links `[details](https://example.com)` (or is comment-only / >600 chars).
4. Observe raw truncated Markdown text including HTML comments, no clickable links, and an omitted card when notes are empty/comment-only.

## Expected vs Actual

- **Expected**:
  - Settings → Updates includes a collapsed **"What's new in vX"** expander that lazily loads installed-release notes via `fetch_release_notes` (with 6-hour missing-tag caching in `release-notes.toml` and GitHub link fallback).
  - Both installed and available release notes parse Markdown via the shared release-notes parser (`main` `src/ui/settings/release_notes.rs`), stripping HTML comments, showing change count and publication date, rendering headings/lists/code/rules and clickable `role("link")` buttons named after their link text (`app/accessibility`), and showing `"No release notes were provided for this release."` when empty or comment-only.
- **Actual**:
  - `strata_desktop::services::fetch_release_notes` has zero callers in `crates/strata-app/`.
  - `updates/view.rs:218-222` skips the card whenever `release.notes.trim().is_empty()`, and `updates/view.rs:583-640` renders raw 600-char truncated text with unstripped HTML comments and zero links.

## Root Cause

- `crates/strata-app/src/settings_dialog/updates/view.rs:42,218-222,583-640` uses a placeholder `release_notes_preview` / `truncated_notes` helper instead of porting `main`'s `src/ui/settings/release_notes.rs:1-380` and `src/ui/settings/updates.rs:100-144`.

## Proposed Fix

- Add a release-notes renderer component in `crates/strata-app/src/settings_dialog/updates/` (or `strata-components`) powered by `strata-preview`'s release-notes Markdown parser that strips HTML comments, renders structured blocks, and emits focusable `role("link")` controls named after their link text.
- Wire the collapsed `"What's new in vX"` expander in `updates/view.rs` calling `strata_desktop::services::fetch_release_notes`, and display `"No release notes were provided for this release."` for empty or comment-only bodies.
- Add unit tests covering HTML comment stripping, named links in headings/paragraphs/lists, 404 caching, and empty/comment-only notes.
