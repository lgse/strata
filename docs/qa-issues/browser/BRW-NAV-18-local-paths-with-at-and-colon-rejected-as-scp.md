---
id: BRW-NAV-18
title: "Absolute local paths containing `@` then `:` are falsely rejected as SCP shorthand"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [browser/navigation/location-bar]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-18: Absolute local paths containing `@` then `:` are falsely rejected as SCP shorthand

## Summary

Any valid absolute local path containing `@` followed later by `:` without an intervening `/` (for example, `/tmp/a@b:c` or standard Maildir filenames like `/home/user/Mail/cur/12345.host@domain:2,S`) is falsely rejected by the location bar as unsupported SCP shorthand. This is a `main` bug (`lgse/strata#2692`) in shared `strata-fs` that remains identically present in `strata-next`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-nav` run on Rune `81d3d067`: pressing `Ctrl+L`, typing `/tmp/a@b:c`, and pressing `Return` opened `dialog#error-dialog name="Unable to open location"` with body `"UNC paths (\\\\host\\share) and SCP-style addresses (user@host:path) aren't supported. Use a URI instead, such as smb://host/share, sftp://host/path, ftp://host/path, or dav://host/path."`.
  - Source check: `crates/strata-fs/src/app/browser/location_input/shorthand.rs:33-44` (`looks_like_scp_shorthand`) ignores `_user` completely.

## Reproduction Steps

1. Start a live QA session:
   ```bash
   "$QA" ver-brw-nav send '{"key":"ctrl+l"}' '{"type":"/tmp/a@b:c"}' '{"key":"Return"}'
   "$QA" ver-brw-nav send '{"query":"tree"}' | jq -r .result | grep -E "dialog#error-dialog|SCP-style"
   ```

## Expected vs Actual

- **Expected**: Absolute local paths (`/...`) and tilde paths (`~/...`) containing `@` and `:` are parsed as local filesystem paths rather than rejected as SCP shorthand (`alice@host:path`).
- **Actual**: The location bar rejects `/tmp/a@b:c` with the UNC/SCP shorthand error dialog before attempting local path resolution.

## Root Cause

- `strata-next` (shared `strata-fs`, identical to `main`): `crates/strata-fs/src/app/browser/location_input/shorthand.rs:33-44`:
  ```rust
  fn looks_like_scp_shorthand(input: &str) -> bool {
      if is_uri_like(input) { return false; }
      let Some((_user, after_at)) = input.split_once('@') else { return false; };
      let Some(host) = after_at.split(':').next() else { return false; };
      !host.is_empty() && after_at.contains(':') && !host.contains('/') && !host.contains('\\')
  }
  ```
  Because `_user` is never checked, `/tmp/a@b:c` splits into `_user = "/tmp/a"`, `after_at = "b:c"`, `host = "b"`, which matches as SCP shorthand.

## Proposed Fix

1. In `crates/strata-fs/src/app/browser/location_input/shorthand.rs:33-44`, reject SCP detection if `input.starts_with('/')`, `input.starts_with('~')`, or if `user` is empty or contains `/` or `\`.
2. Add unit tests in `crates/strata-fs/src/app/browser/tests/location_input.rs` verifying `/home/a@b:c` and `/home/user/Mail/cur/12345.host@domain:2,S` parse as local paths while `alice@host:path` still triggers the SCP shorthand error.

## Resolution

Updated `looks_like_scp_shorthand` in `crates/strata-fs/src/app/browser/location_input/shorthand.rs` to ignore inputs starting with `/` or `~` and to validate both the `user` and `host` tokens (rejecting empty tokens, `/`, `\`, whitespace, and `:` or quotes in `user`), while continuing to reject real SCP shorthand (`alice@host:path`, `alice@host:/srv/data`, `alice@host:`, `user.name@10.0.0.1:dir`). Added regression tests in `crates/strata-fs/src/app/browser/tests/location_input.rs`.
