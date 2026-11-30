---
id: INT-10X-11
title: "Slash filter descent (/) has four parity regressions (empty query, non-local locations, blur-then-refocus, and loading wait)"
status: fixed
severity: P1
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/10xer-mode/search/filter-descent]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-11: Slash filter descent (`/`) has four parity regressions (empty query, non-local locations, blur-then-refocus, and loading wait)

## Summary

Slash folder descent (`/`) in both 10xer `f` and default `Ctrl+F` filter prompts exhibits four parity regressions relative to `main`: (1) typing `/` into an empty or whitespace-only query inserts a literal `/` instead of swallowing it; (2) non-local locations (`trash:///`, `recent:///`, remote mounts) cannot descend because descent reads only the local fuzzy worker index (`app.filter.found`); (3) blurring and refocusing the filter prompt before results settle fails to cancel a pending descent; and (4) descent does not wait while a slow folder is still in `Load::Listing`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-int-10x`, Columns view, `tenxer_mode = true`):
    - Sending `{"key":"f"}`, `{"type":"/"}` left `text-input#prompt-field` with `text: "/"` (`caret: 1`) instead of suppressing `/`.
    - Sending `{"key":"f"}`, `{"type":"   /"}` left `text-input#prompt-field` with `text: "   /"` (`caret: 4`) instead of keeping `"   "`.
  - Source verified for all 4 regressions:
    1. `crates/strata-app/src/filter/descent.rs:8-11`: `slash_over` returns `None` when `before.trim().is_empty()`, so `tenxer/prompts.rs:287` and `filter/mod.rs:348` do not strip `/` on empty/spaces-only input.
    2. `crates/strata-app/src/filter/descent.rs:36, 44-51` and `crates/strata-app/src/filter/tenxer.rs:379-385` read only `app.filter.session.is_active()` and `app.filter.found`, which are inactive/empty for non-local in-place filtering (`open.folder.native_path().is_none()`).
    3. `crates/strata-app/src/tenxer/prompts.rs:307-331` (`finish_filter_descent`) checks `app.tenxer.prompt.focused()` only when the next filter batch arrives, not on focus loss in `Tenxer::poll`.
    4. Neither `filter/descent.rs:31-51` nor `filter/tenxer.rs:369-386` checks whether the active column load state is still `Load::Listing`. (Additionally, restoring `before` on `/` unconditionally calls `set_caret(before.len())` at `tenxer/prompts.rs:289` and `filter/mod.rs:352`, losing mid-query caret positions.)

## Reproduction Steps

1. Start `strata --qa` in 10xer mode (`--pref tenxer_mode=true`).
2. Press `{"key":"f"}` and type `{"type":"/"}`. Inspect `app.field.text` — observe `"/"` instead of `""`.
3. Press `{"key":"Escape"}`, then `{"key":"f"}`, then `{"type":"   /"}`. Observe `"   /"` instead of `"   "`.
4. Navigate to a non-local location (e.g. `sftp://` or `trash:///`) containing a subfolder, open `f` (or `Ctrl+F`), type the subfolder's name, and type `/`. Observe it never descends into the folder.
5. In a slow-listing folder or debounced query, type a query + `/`, move focus out of the prompt and back before the filter settles, and observe that the stale pending descent still fires.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/window/keyboard/prompts.rs:55-181`, `src/ui/browser/listing_filter.rs:603-645`, `src/ui/window/keyboard/footer_bindings.rs:94-106`):
  1. Typing `/` over an empty or whitespace-only query swallows `/` without inserting it (and restores the original caret position when cancelled mid-query).
  2. Slash descent works on non-local locations (remote mounts, Trash, Recent) by resolving the top matching directory from the in-place filtered listing when no local fuzzy worker is active.
  3. Any focus loss from the filter prompt immediately cancels a pending descent, even if focus returns before results arrive.
  4. Pending descent waits while the active folder is still listing (`Load::Listing`) before concluding there is no matching folder.
- **Actual**: Empty/whitespace `/` inserts a literal `/`, non-local locations never descend, blur-then-refocus executes stale descents, and `Load::Listing` folders fail immediately instead of waiting.

## Root Cause

- `crates/strata-app/src/filter/descent.rs:8-29` (`slash_over`) bails early with `if before.trim().is_empty() { return None; }`, conflating "strip `/` from text" with "attempt folder descent".
- `crates/strata-app/src/filter/descent.rs:31-51` (`finish`) and `crates/strata-app/src/filter/tenxer.rs:369-386` (`settled_descent_folder`) only query `app.filter.session` / `app.filter.found` and ignore in-place filtered entries and `Load::Listing`.
- `crates/strata-app/src/tenxer/prompts.rs:282-331` and `crates/strata-app/src/tenxer.rs:203-221` never clear `prompt_state.filter_descent` on focus loss during `poll`, and hardcode `set_caret(before.len())`.
- Reference `main`: `src/ui/window/keyboard/prompts.rs:55-181`, `src/ui/browser/listing_filter.rs:603-645`, `src/ui/window/keyboard/footer_bindings.rs:94-106`.

## Proposed Fix

- Update `filter/descent.rs::slash_over` to return the prefix position where `/` was inserted even when `before.trim().is_empty()` so callers always strip `/` and restore the caret at the insertion offset, while only scheduling a descent when `!before.trim().is_empty()`.
- When `open.folder.native_path().is_none()` (in-place non-local filter), resolve the descent candidate from the active pane's filtered entries rather than `app.filter.found`.
- Clear `app.tenxer.prompt_state.filter_descent` and `app.filter.descent` inside `Tenxer::poll` / `Filter::poll` as soon as the prompt/filter field loses focus.
- Gate `settled_descent_folder` and `descent::finish` on the active column not being in `Load::Listing`, retrying when `LoadFinished` arrives.
- Add unit/offscreen tests covering all four scenarios (`/` on empty & spaces-only query, non-local folder descent, blur-then-refocus cancellation, and descent while `Load::Listing`).

## Resolution

Fixed all four slash filter descent parity regressions and mid-query caret restoration across both 10xer `f` and default `Ctrl+F` filter prompts:

- `filter::descent::slash_over` now returns `SlashEdit { before, caret }` even for empty/whitespace-only queries (and ignores pure deletions before an existing `/` as well as multi-character pasted text), so both `Ctrl+F` (`filter/mod.rs`) and 10xer `f` (`tenxer/prompts.rs`) swallow `/` and restore the exact caret position while only scheduling a descent when `!before.trim().is_empty()`. Preserved whitespace-only text in `app.filter.typed` on `FilterIntent::ShowListing`.
- Completed non-local (`Shows::InPlace`) slash descent parity: updates `FilterState::shows` to match the descended destination, ensures `at_cursor` in `settled_descent_folder` reads only visible filtered rows (`selection.cursor_index`), and resolves non-local directory entries across Columns, List, Icons, SFTP, and Trash.
- Added focus-loss cancellation (`descent::cancel_stale` in `Filter::poll` and `prompts::cancel_stale_filter_descent` in `Tenxer::poll`, plus clearing on view switch / tab hide / blur) checking navigation generation, prompt/field focus, and `tx.focused()`, so blurring and refocusing before results settle never fires a stale descent.
- Gated both `descent::finish` and `settled_descent_folder` while the active column is loading (`Column::is_loading()`) or the local search worker is still indexing (`Session::has_pending()`), retrying via `Filter::listen` when listing entries, `LoadFinished`, `LoadFailed`, or `SortingFinished` arrive, and clearing pending descent cleanly on empty completion or load failure.
- Added unit and hosted offscreen regression tests in `crates/strata-app/src/filter/tests.rs` and `crates/strata-app/src/filter/tests/descent.rs`.
