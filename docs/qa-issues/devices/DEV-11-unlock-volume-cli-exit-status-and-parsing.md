---
id: DEV-11
title: "`--unlock-volume` CLI usage error exit status (`2` vs `1`), `=` syntax, and duplicate-flag error diverge from `main`"
status: fixed
severity: P3
area: devices
source_pass: pass1
category: "Parity Gap"
feature_nodes: [devices/volumes/udiskie-unlock]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# DEV-11: `--unlock-volume` CLI usage error exit status (`2` vs `1`), `=` syntax, and duplicate-flag error diverge from `main`

## Summary

`strata-next`'s hand-rolled CLI parser in `launch.rs` diverges from `main`'s GLib option parser for `--unlock-volume` in three ways: usage errors exit with status `2` instead of `1`, `--unlock-volume=VALUE` (`=` form) is rejected as an unknown option, and passing `--unlock-volume` twice without any file arguments prints the inaccurate error `"cannot combine --unlock-volume with file arguments"`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/launch.rs:78-84`: matches only exact `Some(UNLOCK_VOLUME)` (`"--unlock-volume"`), so `--unlock-volume=/dev/sdb1` falls into `Some(unknown) => return Err(format!("unknown option {unknown}"))`.
  - `crates/strata-app/src/launch.rs:88-95`: `(0, 1, false, true) => Ok(Command::Unlock)`, whereas `(0, 2, false, true)` falls into `(0, _, false, _) => Err(format!("cannot combine {UNLOCK_VOLUME} with file arguments"))`.
  - `crates/strata-app/src/launch.rs:336-339`: `Err(error)` prints the error and returns `ExitCode::from(2)` instead of `ExitCode::FAILURE` (`1`).

## Reproduction Steps

1. Run `strata --unlock-volume=/dev/sdb1`: fails with `strata: unknown option --unlock-volume=/dev/sdb1` and exit status `2`.
2. Run `strata --unlock-volume /dev/sda1 --unlock-volume /dev/sdb1`: fails with `strata: cannot combine --unlock-volume with file arguments` (even though no file arguments were passed) and exit status `2`.
3. Run `strata --unlock-volume not-a-device`: fails with exit status `2` instead of `1` (as specified in `features/devices/volumes/udiskie-unlock.md` and `main` `src/main.rs:511`).

## Expected vs Actual

- **Expected**:
  - Both `--unlock-volume VALUE` and `--unlock-volume=VALUE` are accepted (matching GLib `add_main_option` in `main` `src/main.rs:361-368,451-514`).
  - Repeated `--unlock-volume` either follows GLib last-wins semantics or prints an accurate error (e.g., `"--unlock-volume may only be specified once"`).
  - Usage/operand errors exit with status `1` (`ExitCode::FAILURE`, matching `main` `glib::ExitCode::FAILURE` and `udiskie-unlock.md`).
- **Actual**:
  - `--unlock-volume=VALUE` is rejected as `unknown option`.
  - Duplicate `--unlock-volume` prints `"cannot combine --unlock-volume with file arguments"`.
  - Usage errors return exit code `2`.

## Root Cause

- `crates/strata-app/src/launch.rs:62-99` (`parse`): manually matches exact string literals without handling `option.strip_prefix("--unlock-volume=")` and conflates `unlocks > 1` with `!paths.is_empty()` in the `(0, _, false, _)` match arm (`launch.rs:93-95`).
- `crates/strata-app/src/launch.rs:336-339` (`run`): returns `ExitCode::from(2)` on parse errors.
- **`main` reference (`53fbf4034`)**: `src/main.rs:361-368,451-514` (`glib::ExitCode::FAILURE`).

## Proposed Fix

1. In `crates/strata-app/src/launch.rs:62-99`, also match `Some(opt) if opt.starts_with("--unlock-volume=")` and validate the suffix after `=` via `UnlockTarget::parse` (also forwarding the parsed target cleanly to the secondary/primary invocation).
2. Separate `unlocks > 1` from `!paths.is_empty()` in the final match (either last-wins matching GLib, or a dedicated `"duplicate --unlock-volume option"` error).
3. Align usage-error exit status (`ExitCode::FAILURE` / `1`) with `main` and `udiskie-unlock.md` (and update `crates/strata-app/src/launch/tests.rs` with cases for `--unlock-volume=/dev/sdb1`, repeated `--unlock-volume`, and exit code `1`).

## Resolution

- Accepted both `--unlock-volume VALUE` and `--unlock-volume=VALUE` (including empty `--unlock-volume=` validation and literal `-- --unlock-volume=...` handling) in `crates/strata-app/src/launch.rs` and `crates/strata-app/src/application.rs`.
- Aligned repeated `--unlock-volume` flags with `main`'s GLib last-wins semantics in both CLI parsing and single-instance command-line dispatch, avoiding the inaccurate file-argument error when no file arguments are passed.
- Changed `launch::run` CLI parse error exit status from `ExitCode::from(2)` to `ExitCode::FAILURE` (`1`) to match `main`, and added behavioral tests in `launch/tests.rs` and `application/tests.rs`.
