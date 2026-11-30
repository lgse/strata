---
id: INT-10X-03
title: "Preview Message Open-button keyboard navigation and Archive G / rebound first/last keys are missing"
status: fixed
severity: P1
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/10xer-mode/preview-keys]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-03: Preview Message Open-button keyboard navigation and Archive G / rebound first/last keys are missing

## Summary

Two preview-surface keyboard navigation behaviors from `main` are missing in `strata-next` under 10xer mode: (1) inside a focused Archive preview, pressing `G` (`LAST_ITEM`) or user-rebound `first_item`/`last_item` keys does nothing; and (2) on a `Viewer::Message` preview that exposes an `Open` button, `j`/`l`/Down/Right do not move focus onto the button and arrow/hjkl keys on that button are not trapped inside the preview. (Note: live verification confirmed that `h` already leaves Image and other non-document previews via structural `LEFT` aliasing in `preview/keys.rs:95-101`.)

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-int-10x`, Columns view, `tenxer_mode = true`):
    - Opening `sample.zip` with `l` focused `list-box-option role="list item" name="inner/"`; pressing `{"key":"G"}` left focus stuck on `inner/` instead of jumping to `top.txt`.
    - Partial refutation of Pass 1 claim #1: opening `pic.png` (Image preview) with `l` focused `image role="image" name="pic.png"`, and pressing `{"key":"h"}` **did** return focus to `list-box-option role="list item" name="pic.png"` because `LEFT` (`crates/strata-desktop/src/keys/bindings/navigation.rs:11`) is a structural command `[Key::Left, Key::h]` and `Matcher::matches_structural` (`crates/strata-desktop/src/keys/command.rs:251-252`) matches aliased `h` at `crates/strata-app/src/preview/keys.rs:95-101` whenever `Viewer::leaves_on_left()` (`crates/strata-app/src/preview/viewer.rs:171-178`) returns `true`.
  - Source verified: `crates/strata-app/src/preview/viewer.rs:1037-1073` (`message_view` has no Open-button focus/trap key handler) and `crates/strata-components/src/viewers/archive/controllers.rs:17-51` (`key_map`/`key_settings` lacks `G` and catalog-rebound `FIRST_ITEM`/`LAST_ITEM`).

## Reproduction Steps

1. Start `strata --qa` in 10xer mode (`--pref tenxer_mode=true --pref view_mode=columns`) in a directory containing a multi-entry zip archive `sample.zip` (`inner/a.txt`, `mid.txt`, `top.txt`).
2. Move cursor to `sample.zip` and press `{"key":"l"}` to focus the archive tree on `inner/`.
3. Send `{"key":"G"}` (`Shift+g`) and run `{"query":"tree"}`.
4. Observe that focus stays on `inner/` instead of moving to the last item (`top.txt`).
5. On a file whose preview renders `Viewer::Message { can_open: true, .. }` (such as a message card with an external `Open` button), focus the preview and press `j`/`l`/Down/Right to reach the `Open` button, then press `j`/`k`/`l`/Up/Down/Right on the button.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/window/keyboard/preview.rs:96-112, 176-180, 204-224`):
  - Inside an archive preview in 10xer mode, `G` (`LAST_ITEM`) jumps to the last item, and user-rebound `first_item` / `last_item` bindings move to the first/last item.
  - On a message preview with an `Open` action button, `j`/`l`/Down/Right focus the `Open` button, `h`/Left returns to the listing, and `j`/`k`/`l`/Up/Down/Right while focused on the button keep focus on it instead of letting focus escape the drawer.
- **Actual**:
  - Pressing `G` in a focused archive preview is ignored, leaving focus on the current item (`inner/`).
  - `Viewer::Message` provides no `j`/`l`/Down/Right handoff to `"preview-open-external"` and no arrow-key trapping on that button.

## Root Cause

- `crates/strata-components/src/viewers/archive/controllers.rs:17-51` (`key_map`, `key_settings`) overlays `Letters::Arrows` (`h`/`j`/`k`/`l`) onto `KeyMap::default_map()`, which binds only `Home`/`End` and never binds `Shift+g` (`LAST_ITEM`) or user-rebound `FIRST_ITEM`/`LAST_ITEM` commands from `strata-desktop`'s key catalog.
- `crates/strata-app/src/tenxer/preview_keys.rs:37-61` only dispatches `document_motion` when `preview::in_document_body(app, at)` (`Viewer::Code | Viewer::Document | Viewer::Pdf`, `crates/strata-app/src/preview/mod.rs:684-689`), so `Viewer::Archive` and `Viewer::Message` receive none of `main`'s `preview_archive_key` or `feedback_action_focused` handling.
- `crates/strata-app/src/preview/viewer.rs:1037-1073` (`message_view`) renders `"preview-open-external"` with `buttons::on_return` but installs no 10xer/arrow focus navigation or trap handlers.
- Reference `main`: `src/ui/window/keyboard/preview.rs:96-112, 176-180, 204-224`.

## Proposed Fix

- In `crates/strata-app/src/tenxer/preview_keys.rs` (and/or `crates/strata-app/src/preview/archive.rs`), dispatch `FIRST_ITEM`/`HOME_KEY` and `LAST_ITEM`/`END_KEY` (resolved from `strata-desktop` catalog bindings, including `G` in 10xer mode) to the archive tree's first/last navigation when `Viewer::Archive` is focused.
- Add `Viewer::Message` Open-button focus handling in `preview_keys::in_preview`: when `can_open` is true, move focus to `"preview-open-external"` on `DOWN.or_alternates()` / `RIGHT.or_alternates()`, return to the listing on `LEFT.or_alternates()`, and swallow `UP`/`DOWN`/`RIGHT` (and alternates) while `"preview-open-external"` is focused.
- Add offscreen tests covering `G` and rebound `first_item`/`last_item` in Archive preview, and `j`/`k`/`l`/`h` navigation on a `Viewer::Message` preview with `can_open = true`.

## Resolution

- Added `ArchiveState::select_edge` and `ArchiveView::before_keys` in `crates/strata-components/src/viewers/archive/mod.rs`, wired `ArchiveView` in `crates/strata-app/src/preview/archive.rs` through `commands::before_view`, and routed `HOME_KEY`/`FIRST_ITEM` and `END_KEY`/`LAST_ITEM` (including `G` in 10xer mode and live user-rebound `[keymap.tenxer]` / `[keymap.default]` bindings) to `preview::select_archive_edge` in both `crates/strata-app/src/tenxer/preview_keys.rs` and `crates/strata-app/src/preview/keys.rs` (plus updating `preview::to_top` for `gg`).
- Added `Viewer::Message` external Open-button (`"preview-open-external"`) navigation and trapping in `crates/strata-app/src/tenxer/preview_keys.rs` and `crates/strata-app/src/preview/keys.rs`, while preserving `Enter`/`Space` activation and chooser-mode hiding.
- Added behavioral tests in `crates/strata-components/src/viewers/archive/tests.rs` and `crates/strata-app/src/tenxer/preview_keys/tests.rs`.
