---
id: QA2-PRV-06
title: "Corrupt and lying-extension image previews display duplicate \"Preview unavailable\" heading and body text"
status: fixed
severity: P3
area: preview
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [preview/preview-panel]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-PRV-06: Corrupt and lying-extension image previews display duplicate "Preview unavailable" heading and body text

## Summary

When a corrupt or lying-extension image fails to decode and its error message is `"Preview unavailable"`, the preview failure card displays `"Preview unavailable"` twice stacked vertically — once as the primary heading and once as the secondary muted detail line.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-prv` reproduction on repinned Rune `81d3d067` with `corrupt_hdr.png` (`\x89PNG\r\n\x1a\nbroken`):
    ```text
    group#preview-body role="panel" (751,72 449x656)
      group#preview-message role="panel" (751,72 449x656)
        label role="label" name="Preview unavailable" (901,377 148x20)
        label role="label" name="Preview unavailable" (901,403 148x20)
    ```
  - Source verified at `crates/strata-app/src/preview/load.rs:448-452`.

## Reproduction Steps

1. Create a corrupt PNG file with valid PNG magic bytes so GIO classifies it as `image/png`:
   ```bash
   python3 -c 'open("corrupt_hdr.png", "wb").write(b"\x89PNG\r\n\x1a\nbroken")'
   ```
2. Preview `corrupt_hdr.png` in Strata:
   ```bash
   export STRATA_QA_REPO=/home/wmfeht/dev/strata-next
   "$QA" ver-prv send '{"select":{"entry":"corrupt_hdr.png"}}' '{"sleep":300}' '{"query":"tree"}'
   ```
3. Observe two identical `label name="Preview unavailable"` elements stacked inside `group#preview-message`.

## Expected vs Actual

- **Expected**: When the failure detail string is empty or identical to the primary heading `"Preview unavailable"`, the card omits the duplicate `detail` line (or shows a distinct explanatory reason such as `"The file could not be decoded as an image"`).
- **Actual**: Both `title` and `detail` render `"Preview unavailable"`, creating redundant visual and screen-reader output.

## Root Cause

- `crates/strata-app/src/preview/load.rs:448-452` (`render_failed`):
  ```rust
  app.preview.viewer = Viewer::Message {
      title: tr("Preview unavailable"),
      detail: Some(tr(message)),
      can_open: offers_open,
  };
  ```
  `detail` is unconditionally set to `Some(tr(message))` even when `message == "Preview unavailable"` (or `tr(message) == title`).

## Proposed Fix

1. In `crates/strata-app/src/preview/load.rs:448-452`, compute `let title = tr("Preview unavailable"); let detail_text = tr(message); let detail = (!detail_text.is_empty() && detail_text != title).then_some(detail_text);`.
2. Add a unit test in `crates/strata-app/src/preview/` verifying that calling `render_failed` with `"Preview unavailable"` produces `detail: None`, while distinct failure messages still populate `detail: Some(...)`.

## Resolution

Added `Viewer::unavailable` and `Viewer::unavailable_message` helpers in `crates/strata-app/src/preview/viewer.rs` (plus matching render-time filtering in `message_view`) so `Viewer::Message` omits `detail` whenever the detail text is empty, whitespace-only, or duplicates the `"Preview unavailable"` heading, while preserving distinct failure messages. Updated `load::render_failed`, `pictures::{unavailable, rasterized}`, `pdf::viewer`, and `route::show` to construct unavailable message cards through these helpers, and added behavioral regression tests in `crates/strata-app/src/preview/tests/unavailable_message.rs`.
