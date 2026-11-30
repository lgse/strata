---
id: INT-10X-08
title: "Leaving 10xer mode (end_session) leaves keyboard folder peeks open and fails to release preview focus"
status: fixed
severity: P1
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/10xer-mode, integration/10xer-mode/preview-keys]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-08: Leaving 10xer mode (`end_session`) leaves keyboard folder peeks open and fails to release preview focus

## Summary

Disabling 10xer mode (`Ctrl+Shift+M` or via Settings) calls `tenxer::end_session`, which cleans up chords, prompts, filters, and visual ranges, but fails to close an open keyboard folder peek (`i` on a folder in List/Icons) and fails to return keyboard focus from a focused preview drawer back to the file listing. Both remain stranded after leaving 10xer mode.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-int-10x`, `tenxer_mode = true`):
    - **Focused preview**: Entered `sample.zip` preview with `{"key":"l"}` (`focus: list-box-option role="list item" name="inner/"`), pressed `{"key":"ctrl+shift+m"}`. 10xer mode disabled (preview close button changed to `Close preview (Space)`), yet focus remained stranded on `list-box-option role="list item" name="inner/"` inside the preview.
    - **Folder peek**: Switched to List view (`{"key":"ctrl+2"}`), pressed `{"key":"i"}` on `alpha_folder` to open `Folder peek`, then pressed `{"key":"ctrl+shift+m"}`. The peek card (`group#icons-peek-card role="grouping" name="Folder peek"`) remained open.
  - Source verified at `crates/strata-app/src/tenxer.rs:273-285`.

## Reproduction Steps

1. Start `strata --qa` in 10xer mode (`--pref tenxer_mode=true --pref view_mode=columns`) in a directory containing `sample.zip` and `alpha_folder`.
2. Move cursor to `sample.zip` and press `{"key":"l"}` so the preview drawer owns keyboard focus (`inner/`).
3. Press `{"key":"ctrl+shift+m"}` and run `{"query":"tree"}`. Observe keyboard focus stays inside the preview drawer instead of returning to the file list.
4. Re-enable 10xer mode (`{"key":"ctrl+shift+m"}`), switch to List view (`{"key":"ctrl+2"}`), focus `alpha_folder`, press `{"key":"i"}` to open the folder peek, then press `{"key":"ctrl+shift+m"}` and run `{"query":"tree"}`. Observe the peek card stays mounted.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/window/keyboard/footer_bindings.rs:14-35`), disabling 10xer mode closes any open keyboard folder peek and returns keyboard focus from the preview pane back to the file listing.
- **Actual**: `tenxer::end_session` leaves keyboard folder peeks open and leaves keyboard focus stranded inside a focused preview drawer.

## Root Cause

- `crates/strata-app/src/tenxer.rs:273-285` (`end_session`):
  ```rust
  pub(crate) fn end_session(app: &mut App, tx: &mut Tx) {
      cancel_chord(app);
      crate::open_with::cancel_target_lookup(app);
      app.tenxer.prompt_state.reset_all();
      let prompt_had_focus = app.tenxer.prompt.focused();
      let polled = app.tenxer.prompt.close();
      prompts::prompt_builder(app).route(app, polled, tx);
      filter::end_tenxer_filters(app, tx);
      end_all_ranges(app);
      if prompt_had_focus && let Some(view) = shell::view_focus(app) {
          tx.focus_when_shown(view, true);
      }
  }
  ```
- Neither `crate::peek::close(app)` nor preview focus release (`crate::preview::return_to_files(app)`) is invoked.
- Reference `main`: `src/ui/window/keyboard/footer_bindings.rs:14-35`.

## Proposed Fix

- In `crates/strata-app/src/tenxer.rs::end_session`:
  - Call `crate::peek::close(app);`.
  - Check whether keyboard focus is currently within `"preview"` (`Situation::of(app, tx).within("preview")` or `app.preview.viewer.is_prompt_focused()` / `app.preview.drawer.is_find_focused()`), and if so call `crate::preview::return_to_files(app)` and wake/focus `shell::view_focus(app)` so the preview drawer stays open while focus returns to the file list.
- Add offscreen tests verifying that `Ctrl+Shift+M` closes an open folder peek and returns focus from a focused preview (code, archive, image) back to the active file listing.

## Resolution

- `crates/strata-app/src/tenxer.rs` (`end_session`) now clears `app.tenxer.was_enabled`, closes any open folder peek via `crate::peek::close(app)`, and releases preview focus via `crate::preview::release_focus_on_mode_exit(app, tx)`.
- `crates/strata-app/src/preview/mod.rs` (`release_focus_on_mode_exit`) clears in-flight preview focus handoff / load-focus flags and returns keyboard focus to `shell::view_focus(app)` while keeping the preview drawer open whenever focus is inside the preview drawer (including preview viewers, header controls, preview find input, archive password prompt, and PDF page-number input) and no modal, popover, or menu holds the keyboard.
- Added offscreen behavioral tests in `crates/strata-app/src/peek/tests.rs` and `crates/strata-app/src/tenxer/preview_keys/tests.rs`.
