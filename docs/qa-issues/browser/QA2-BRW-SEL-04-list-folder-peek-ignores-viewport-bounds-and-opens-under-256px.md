---
id: QA2-BRW-SEL-04
title: "List view Folder Peek ignores visible viewport width (FolderPeek::bounds unwired), opening in < 256 px viewports and escaping viewport bounds"
status: fixed
severity: P2
area: browser
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [preview/quick-preview/folder-peek, browser/view-modes/list]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-BRW-SEL-04: List view Folder Peek ignores visible viewport width (`FolderPeek::bounds` unwired), opening in `< 256 px` viewports and escaping viewport bounds

## Summary

`crates/strata-app/src/peek.rs` never wires `FolderPeek::bounds(...)` even though `strata-components` explicitly provides `.bounds(...)` for collections wider than their visible scroll viewport (List view). Because List's inner table is `698 px` wide inside a horizontally clipped `scroll-view#list-scroll`, Folder Peek measures the `698 px` table width instead of the clipped `248 px` visible viewport at `280×400` — opening in violation of the `< 256 px` suppression spec and positioning outside the visible List viewport (overlapping the sidebar rail or clipping off the right edge of the window).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live-retested on Rune `81d3d067` (`ver-brw-sel` session, `qa2-brw-sel-04-peek-280x400.png`):
    - At `280×400` in List view (`folder_peeking=true`), the sidebar rail is `32 px` wide leaving a visible List viewport of `248 px` (`< 256 px`).
    - Hovering `alpha-folder` for `700 ms` returned `holds: {peek: true} -> true` and mounted `group#list-peek-card role="grouping" name="Folder peek" (9,98 217x146)`, overlapping the entire sidebar rail on the left (`x = 9..226`) instead of being suppressed (and when un-scrolled horizontally in Pass 2 `peek-narrow-280.png`, placing the 256 px card off the right edge of the window).
    - In Icons view at identical `280×400`, `holds: {peek: true}` correctly returns `false`.
  - Verified directly in `crates/strata-app/src/peek.rs:294-318`: `FolderPeek::new(...)` never calls `.bounds(...)` (defined in `crates/strata-components/src/folder_peek/mod.rs:239-265`).

## Reproduction Steps

1. Start Strata with `--pref folder_peeking=true --pref browser_mode=list` on a folder containing `alpha-folder`.
2. Send:
   ```json
   {"resize":{"width":280,"height":400}}
   {"wait":{"window_width":280}}
   {"move":{"sidebar":"Home"}}
   {"move":{"entry":"alpha-folder"}}
   {"sleep":700}
   {"holds":{"peek":true}}
   {"query":"tree"}
   ```
3. Observe `holds: {peek: true}` returns `true` and `group#list-peek-card` opens and escapes the `248 px` visible List viewport (overlapping the sidebar rail or clipping past `x = 280`).

## Expected vs Actual

- **Expected**: Per `features/preview/quick-preview/folder-peek.md`: *"A viewport narrower than 256 px opens no peek"*, and whenever the visible viewport is `>= 256 px`, the Folder Peek card stays wholly inside the visible List scroll viewport (never overlapping the sidebar or clipping off-window).
- **Actual**: Because `FolderPeek::bounds(...)` is unwired in `strata-app`, List view measures the unclipped `698 px` table width, opening Folder Peek in `< 256 px` viewports and placing the card outside the visible List viewport.

## Root Cause

- `crates/strata-app/src/peek.rs:294-318` (`peek()`): constructs `FolderPeek::new(...)` without chaining `.bounds(...)` (and `list/` does not feed `scroll-view#list-scroll`'s window rect into `FolderPeek::bounds`).
- `crates/strata-components/src/folder_peek/mod.rs:239-265`: `FolderPeek::viewport()` falls back to the unclipped collection `viewport` whenever `self.sh.bounds` is `None`.

## Proposed Fix

1. Capture the visible List scroll viewport rect (`scroll-view#list-scroll` / `ListTable` visible viewport in window coordinates) and pass it via `.bounds(|app: &App| ...)` in `crates/strata-app/src/peek.rs:294-318` (returning `Some(list_viewport)` when List view is active, `None` otherwise).
2. Verify `FolderPeek::follow_sideways` is also wired on `ListTable` so horizontal scrolling dismisses/tracks peeks accurately.
3. Add a hosted test in `crates/strata-app` (List view at `280×400` and `400×400`) asserting Folder Peek does not open when visible List viewport `< 256 px` and stays strictly within the visible List viewport rect when `>= 256 px`.

## Resolution

- Captured `scroll-view#list-scroll`'s full window-point viewport rect on `ListTableState` (`ListTableState::viewport`) and wired it into `FolderPeek::bounds(...)` in `crates/strata-app/src/peek.rs` when List's table is active (leaving pane-filtered List results and Icons view using their own unclipped collection viewports).
- Wired `ListTable::follow_sideways` with `FolderPeek::follow_sideways` in `crates/strata-app/src/list/view.rs` so horizontal scrolling hides and dismisses an open List Folder Peek cleanly.
- Clamped `Side::Over` placement in `strata_components::folder_peek::place` to `>= viewport.x` and added `PeekState::constrain` (wired synchronously via `Rest::on_viewport` and `ListTable::on_viewport`) so narrowing a viewport below `256 px`, collapsing to zero width, or clipping an open card dismisses the peek on that layout frame.
- Added unit and hosted offscreen regression tests in `crates/strata-components/src/folder_peek/tests.rs` and `crates/strata-app/src/peek/tests.rs`.
