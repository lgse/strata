---
id: APP-21
title: "CLI parsing diverges for trailing --version (strata <dir> --version) and --qa on non-qa builds"
status: fixed
severity: P3
area: app
source_pass: pass1
category: "Parity Gap"
feature_nodes: [app/packaging, app/infrastructure]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# APP-21: CLI parsing diverges for trailing --version (strata <dir> --version) and --qa on non-qa builds

## Summary

CLI argument parsing in `strata-next`'s `launch.rs` diverges from `main` in two edge cases: passing a trailing `--version` after a directory (`strata ~/Documents --version`) prints the version and exits instead of opening the directory, and passing `--qa` to a build without the `qa` feature exits with code 2 (`"unknown option --qa"`) instead of falling through to a plain launch.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: `crates/strata-app/src/launch.rs:62-99` (`parse`) loops over all arguments before `--`, returning `Ok(Command::Version)` whenever `--version`/`-V` appears at any position (line 75) and returning `Err("unknown option ...")` for any unrecognized `-*` flag (line 84, which catches `--qa` when compiled without the `qa` feature).

## Reproduction Steps

1. Run `strata ~/Documents --version` (without `--`).
2. Observe Strata prints its version string and exits `0` without launching a window.
3. On a default build compiled without `--features qa`, run `strata --qa`.
4. Observe Strata exits with status `2` and `"unknown option --qa"` instead of a plain launch.

## Expected vs Actual

- **Expected** (`main` `src/main.rs:64-81`, `lgse/strata#918`, `#1771`): `launch_mode` inspects only `arguments.get(1)`, so `strata ~/Documents --version` launches normally, and `--qa` on non-`qa` builds is not rejected as an unknown option.
- **Actual**: `launch.rs:62-99` performs full getopt-style scanning before `--`, handling `--version` at any position and rejecting `--qa` on non-`qa` builds with exit code 2.

## Root Cause

- `crates/strata-app/src/launch.rs:62-87` replaced `main`'s `argv[1]`-only check with a full-loop option parser that treats any `-*` token before `--` as an option.

## Proposed Fix

- Confirm with maintainers whether `strata-next`'s stricter getopt-style CLI parsing is an intentional UX improvement (in which case update the `app/packaging` and `app/infrastructure` specs/probes — users can pass `strata -- --version` for literal filenames) or restrict `--version` matching to `argv[1]` (when `paths.is_empty()`) to match `main` verbatim.
- Ensure unit tests in `crates/strata-app/src/launch.rs` explicitly assert the chosen behavior for `strata --version <dir>`, `strata <dir> --version`, `strata -- --version`, and `strata --qa` on non-`qa` builds.

## Resolution

- Restricted `--version` / `-V` recognition in `crates/strata-app/src/launch.rs` (`parse`) to `argv[1]` so `strata --version` and `strata --version <dir>` print the version and exit `0`, `strata -- --version` treats `--version` as a literal path, and trailing `strata <dir> --version` (or `--version` after another option) is rejected as an unknown option with `ExitCode::FAILURE` (`1`). This matches `main`'s actual runtime behavior (`src/main.rs:69-86, 264-267, 361-374, 438`), where `launch_mode` only recognizes `--version` at `argv[1]` and `gtk::Application::run_with_args_os` / GLib `GOptionContext` rejects any trailing `--version` before `--` with `Unknown option --version` and exit code `1`.
- Confirmed `strata --qa` on builds without the `qa` feature already matches `main`'s runtime behavior: in `main` (`src/main.rs:82-84, 438`), `launch_mode` returns `LaunchMode::Application` and GLib `GOptionContext` then rejects `--qa` as `Unknown option --qa` with exit code `1` (rather than falling through to a plain launch); `launch::run` likewise rejects `--qa` with `unknown option --qa` and `ExitCode::FAILURE` (`1`).
- Added behavioral tests in `crates/strata-app/src/launch/tests.rs` covering `strata --version <dir>`, `strata <dir> --version`, `strata -- --version`, `strata <dir> --qa`, `strata -- --qa`, and feature-gated `strata --qa` under both `#[cfg(not(feature = "qa"))]` and `#[cfg(feature = "qa")]`.
