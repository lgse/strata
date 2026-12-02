# ISSUE-016: Bind `Peer` in `tests/window/qa.rs` so Wayland clipboard selection survives until `Ctrl+V`

- **Status:** Open
- **Severity:** P2
- **Category:** Test bug
- **Area / Feature node(s):** `app/window`, `integration/portal-file-chooser`, `operations/clipboard`
- **Reproduced at:** `strata-next` @ `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`
- **Reproduction tools:** `mise run test-platform`
- **Origin QA sweep:** `01-app` / `06-integration` / `07-operations-1`

## Summary

The compositor-backed platform integration test `window::qa::qa_session_window_input_clipboard_capture_and_floating_chooser` in `tests/window/qa.rs` fails deterministically on every run. Lines 101–102 call `s.peer(Display::Wayland).set_selection(...)` without binding the returned `Peer`, so `Proc::drop` immediately kills `strata-test-peer` at the semicolon and causes `sway` to clear the Wayland clipboard before `Ctrl+V` runs. Because the consolidated test aborts on the rename paste assertion at line 108, all subsequent assertions for file-manager clipboard formats, `query elements`, screencopy PNG `snap`, and `Copy to` floating chooser `app_id`/focus/close behavior are never reached.

## Reproduction

### Preconditions & Setup

- Linux host with `sway`, `xwayland`, `dbus-daemon`, and Rust toolchain (`mise`) installed for `mise run test-platform`.
- Clean `strata-next` checkout at `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`. No manual desktop session or fixture setup is needed; `Session::start()` starts a private headless `sway` compositor and session D-Bus.

### Exact Commands

```sh
mise run test-platform window::qa
```

After the failure, inspect the preserved session logs:

```sh
cat target/tmp/session/window-qa-qa_session_window_input_clipboard_capture_and_floating_chooser/peer-wayland.stdout.log
cat target/tmp/session/window-qa-qa_session_window_input_clipboard_capture_and_floating_chooser/input.stdout.log
tail -n 3 target/tmp/session/window-qa-qa_session_window_input_clipboard_capture_and_floating_chooser/strata-qa.stdout.log
```

### Observed Output (Actual)

`mise run test-platform window::qa` fails deterministically (exit code `101`, `0 passed; 1 failed` in ~16.85s):

```text
running 1 test
test window::qa::qa_session_window_input_clipboard_capture_and_floating_chooser ... FAILED

failures:

---- window::qa::qa_session_window_input_clipboard_capture_and_floating_chooser stdout ----

thread 'window::qa::qa_session_window_input_clipboard_capture_and_floating_chooser' panicked at tests/window/qa.rs:43:5:
assertion `left == right` failed: {"wait":{"field":{"text":"pasted.txt"}}}: {...,"failures":[{"predicate":{"field":{"text":"pasted.txt"}},"actual":{"caret":9,"focused":true,"name":"Rename","selection":[0,9],"text":"notes.txt"}}],"error":"timed out after 15000 ms"}
  left: Bool(false)
 right: true
```

In `target/tmp/session/window-qa-qa_session_window_input_clipboard_capture_and_floating_chooser/peer-wayland.stdout.log`, the temporary peer sets the clipboard via `ext_data_control_v1`, observes its own offer, replies `ok: true`, and stops immediately:

```json
{"event":"selection-changed","selection":"clipboard","via":"data-control","mimes":null}
{"event":"selection-changed","selection":"primary","via":"data-control","mimes":null}
{"event":"ready","backend":"wayland","pid":694034,"globals":[...],"data_control":"ext"}
{"event":"selection-changed","selection":"clipboard","via":"data-control","mimes":["text/plain;charset=utf-8"]}
{"id":1,"ok":true}
```

In `target/tmp/session/window-qa-qa_session_window_input_clipboard_capture_and_floating_chooser/input.stdout.log` (the session's long-lived Wayland input peer, which monitors `ext_data_control_device_v1`), `sway` broadcasts the clipboard offer and then immediately clears it to `mimes: null` before `Ctrl+A` updates the primary selection:

```json
{"event":"selection-changed","selection":"clipboard","via":"data-control","mimes":["text/plain;charset=utf-8"]}
{"event":"selection-changed","selection":"clipboard","via":"data-control","mimes":null}
{"event":"selection-changed","selection":"primary","via":"data-control","mimes":["text/plain;charset=utf-8","text/plain","UTF8_STRING"]}
```

In `strata-qa.stdout.log`, line 9 (`ctrl+a`) updates `Rename` selection to `[0, 9]`, line 10 (`ctrl+v`) produces `"changed":[]` with `"text":"notes.txt"`, and line 11 (`{"wait":{"field":{"text":"pasted.txt"}}}`) times out after 15,000 ms.

### Expected Behavior

Per `tests/window/qa.rs:100-171` and `docs/testing.md:389,739-748`, `mise run test-platform window::qa` must:
1. Keep the Wayland selection source (`"pasted.txt"`) alive while Strata receives `ctrl+a` and `ctrl+v`, replacing the Rename field text with `"pasted.txt"`.
2. Proceed through `Escape`, `ctrl+c` (`x-special/gnome-copied-files` copy offer), `clipboard_set` cut offer, `Files on clipboard` status bar badge, `ctrl+v` file paste/move, `query elements`, screencopy PNG `snap` validation, rejection of `snap` scale override and `step_ms`, and the `Copy to…` floating chooser (`app_id == "io.github.lgse.Strata.FileChooser"`, re-focus without duplicate window, and clean shutdown when the browser window is killed).

## Root Cause Analysis

### Primary Code Locations

- `tests/window/qa.rs:100-108` (`qa_session_window_input_clipboard_capture_and_floating_chooser`) — invokes `s.peer(Display::Wayland).set_selection(...)` on a temporary `Peer` without binding it to a local variable, dropping it before `ctrl+v` runs.
- `crates/strata-platform/tests/support/peer.rs:17-22,282-288` (`Peer`, `Peer::set_selection`) — `Peer` owns a `Proc` (`proc: Proc`) and serves Wayland selection `Send` requests only while that child process stays alive; `set_selection` takes `&self` and returns `()`.
- `crates/strata-platform/tests/support/process.rs:234-244` (`impl Drop for Proc`) — closes stdin and calls `child.kill()` (`SIGKILL`) and `child.wait()` as soon as `Proc` is dropped.
- `crates/strata-platform/tests/support/strata-test-peer/src/wayland/data.rs:134-164,58-64` (`DataControl::set`, `Source::send`) — registers an `ext_data_control_source_v1` / `zwlr_data_control_source_v1` owned by the peer's Wayland client connection; there is no compositor-side persistence once the client disconnects.
- Regression introduced in commit `b8eefe92bcc6322b31b0bdd6d842e005e99db4dd` (`test(qa-scripts): consolidate and trim root integration and script tests (#3272)`), which inlined the former `let source = s.peer(Display::Wayland);` binding while consolidating three tests into `qa_session_window_input_clipboard_capture_and_floating_chooser`.

### Causal Chain

1. `tests/window/qa.rs:100-102` executes:
   ```rust
   let offer = Offer::text("text/plain;charset=utf-8", "pasted.txt");
   s.peer(Display::Wayland)
       .set_selection(Selection::Clipboard, Via::DataControl, &[offer]);
   ```
2. `Session::peer(&self, Display::Wayland)` (`crates/strata-platform/tests/support/mod.rs:339-346`) spawns a `strata-test-peer` child process (`peer-wayland`) wrapped in `Peer { proc: Proc, ... }` and waits for `Event::Ready`.
3. `Peer::set_selection` sends `Command::SelectionSet` (`Via::DataControl`, `Selection::Clipboard`) and waits for `{"id":1,"ok":true}` after `sway` echoes the new offer (`["text/plain;charset=utf-8"]`) back to `peer-wayland` (`St::settle_pending` in `crates/strata-platform/tests/support/strata-test-peer/src/wayland/mod.rs:400-412`).
4. Because `s.peer(Display::Wayland)` is an unbound temporary in a statement expression, Rust drops the `Peer` immediately at the semicolon on line 102.
5. Dropping `Peer` drops `Proc`, whose `Drop::drop` (`crates/strata-platform/tests/support/process.rs:234-244`) closes stdin and sends `SIGKILL` to `peer-wayland`, waiting until it exits.
6. When `peer-wayland`'s Wayland socket closes, `sway` destroys its `ext_data_control_source_v1` and clears the seat's clipboard selection, emitting `selection(NULL)` (`{"event":"selection-changed","selection":"clipboard","via":"data-control","mimes":null}` observed in `input.stdout.log`).
7. On lines 105–108, the test sends `ctrl+a` (selecting `"notes.txt"` in `text-input#rename-field`) and `ctrl+v`. With no active Wayland clipboard offer, paste is a no-op, the Rename field remains `"notes.txt"`, and `{"wait":{"field":{"text":"pasted.txt"}}}` times out after 15 s.

### Contrasting Working Code Paths & Related Callers

- **Pre-regression code in `tests/window/qa.rs` (prior to `b8eefe92b`)** bound the peer to a local variable so it remained alive across the `ctrl+v` step:
  ```rust
  let source = s.peer(Display::Wayland);
  source.set_selection(
      Selection::Clipboard,
      Via::DataControl,
      &[Offer::text("text/plain;charset=utf-8", "pasted.txt")],
  );
  ```
- **Audit of all other `.peer(` call sites across `tests/` and `crates/` (25 other call sites):** Every other call site binds the returned `Peer` to a variable or struct field (`tests/window.rs:100`, `crates/strata-gallery/tests/x2.rs:224`, `crates/strata-gallery/tests/x3.rs:101`, `crates/strata-platform/tests/session/{main.rs:161,p0.rs:95,134,409,443,p1.rs:201,p2.rs:418,439,521,534,542,578,p4.rs:79,139,206-208,p8.rs:560,w3.rs:68,84,92,180,wake.rs:29}`). The only early drops (`p2.rs:520-524`, `p2.rs:540`, `p4.rs:214`) are explicit and intentional (testing dead X11 clipboard manager / stale XID handling). No other test drops a temporary `Peer` holding a selection or offer.
- **Session QA `clipboard_set` (`crates/strata-app/src/qa/session/clipboard.rs:220-258`)** stays alive by holding a `ClipboardOwner` background thread on the QA session state until replaced or shut down.

### Why Existing Tests Missed It

- `qa_session_window_input_clipboard_capture_and_floating_chooser` is marked `#[ignore = "needs a private session: mise run test-platform"]` (`tests/window/qa.rs:73`).
- GitHub Actions CI (`.github/workflows/ci.yml`) runs `quality.sh fmt`, `quality.sh clippy`, feature compilation checks, headless Rust test shards (`quality.sh test`), and `qa.sh --smoke`, none of which execute `mise run test-platform` or `--ignored` tests in `tests/window.rs`.
- Rust's `#[must_use]` on `Session::peer` would not have warned either, because calling `.set_selection(...)` consumes/uses the temporary return value in the expression.
- Consequently, commit `b8eefe92b` passed all CI checks and `cargo clippy -- -D warnings` while breaking `tests/window/qa.rs` deterministically.

## Suggested Fix Direction

- **Minimal fix in `tests/window/qa.rs:100-102`:** Bind the Wayland peer to a local variable (`let _source = ...` or `let source = s.peer(Display::Wayland);`) so it remains alive until at least after `{"wait":{"field":{"text":"pasted.txt"}}}` (or the end of the test):
  ```rust
  let source = s.peer(Display::Wayland);
  let offer = Offer::text("text/plain;charset=utf-8", "pasted.txt");
  source.set_selection(Selection::Clipboard, Via::DataControl, &[offer]);
  ```
  (Alternatively, `drop(source);` right after `{"wait":{"field":{"text":"pasted.txt"}}}` or letting it drop at function exit; keeping `source` alive through line 110 is harmless because `ctrl+c` immediately replaces the Wayland clipboard selection with Strata's own offer.)
- **Optional defensive harness improvement (nice-to-have, low risk):** Add a brief doc comment on `Session::peer` and `Peer::set_selection` (`crates/strata-platform/tests/support/{mod.rs,peer.rs}`) noting that the returned `Peer` must remain bound for as long as its selections/windows/offers are needed because `Drop` kills the process. Avoid switching to `s.input().set_selection(...)` unless intentionally merging roles, since keeping the external clipboard owner separate from the virtual input peer matches `p0`/`p2`/`w3`/`x3` conventions and avoids conflating `input.stdout.log` diagnostics.
- **Invariants & edge cases to preserve:**
  - Confirm that `source` does not interfere with later `ctrl+c`, `clipboard_set`, `Files on clipboard`, `ctrl+v`, `snap`, or `Copy to` floating chooser assertions in the same test.
  - Follow `AGENTS.md`: no production code changes are required; keep the change confined to `tests/window/qa.rs` (and optional doc comments in `crates/strata-platform/tests/support/`).

## Recommended Verification & Regression Tests

- **Platform test (direct fix verification):**
  ```sh
  mise run test-platform window::qa
  ```
  Verify `window::qa::qa_session_window_input_clipboard_capture_and_floating_chooser` passes (`1 passed; 0 failed`), exercising all four phases (input/rename paste, file clipboard copy/cut/paste, `elements`/screencopy `snap`, and `Copy to` floating chooser).
- **Full windowed platform suite (regression check):**
  ```sh
  mise run test-platform window::
  ```
  Confirm all 4 windowed tests in `tests/window.rs` (including `window::qa`) pass (`4 passed; 0 failed`).
- **Formatting & lint:**
  ```sh
  cargo fmt --all --check
  cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
  ```
- **Visual / interactive check:** N/A (test-only fix; verified via `mise run test-platform window::qa`, which itself validates live screencopy PNG dimensions and IHDR header).
