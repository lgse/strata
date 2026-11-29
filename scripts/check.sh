#!/usr/bin/env bash
set -euo pipefail

repository="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings

# Check each strata-platform feature in isolation, matching `mise run compile-features`.
cargo check -p strata-platform --all-targets --no-default-features --locked
features=$(awk '/^\[features\]/{s=1;next} /^\[/{s=0} s && /^[A-Za-z0-9_-]+ *=/{print $1}' \
  "$repository/crates/strata-platform/Cargo.toml" | grep -vx default)
for f in $features; do
  cargo check -p strata-platform --all-targets --no-default-features --features "$f" --locked
done

# Run tests headless: no X display, and a Wayland socket and session bus that do not exist.
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
env -u DISPLAY -u WAYLAND_SOCKET -u XDG_RUNTIME_DIR \
  WAYLAND_DISPLAY=strata-test-no-wayland \
  DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent/strata-test-no-bus \
  NO_AT_BRIDGE=1 \
  GIO_USE_VFS=local \
  CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" \
  RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" \
  HOME="$tmp" \
  XDG_CONFIG_HOME="$tmp/config" \
  XDG_DATA_HOME="$tmp/data" \
  XDG_CACHE_HOME="$tmp/cache" \
  XDG_STATE_HOME="$tmp/state" \
  STRATA_REQUIRE_DEVICE_TESTS=1 \
  cargo test --workspace --all-targets --all-features --locked

if command -v cargo-deny >/dev/null 2>&1; then
  cargo deny --all-features --workspace check
else
  echo "note: cargo-deny is not installed; skipping dependency policy checks" >&2
fi

if command -v typos >/dev/null 2>&1; then
  typos
else
  echo "note: typos is not installed; skipping spell checks" >&2
fi
