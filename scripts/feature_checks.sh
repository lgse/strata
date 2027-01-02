#!/usr/bin/env bash
# Builds Strata with features turned off, inside the quality container: run it through
# `./scripts/quality.sh features`. Checks that UnRAR, the qa crates, and optional minimal-build
# crates stay out of the builds that leave them out, that each strata-platform feature compiles
# alone, and that the UnRAR-free, minimal, and updater-disabled builds compile and pass their tests.
set -euo pipefail

unrar_free="$(mktemp)"
minimal="$(mktemp)"
default_dependencies="$(mktemp)"
trap 'rm -f "$unrar_free" "$minimal" "$default_dependencies"' EXIT

cargo tree --locked --no-default-features --features free -e normal,build --prefix none > "$unrar_free"
if grep -E "^unrar(_sys)? v" "$unrar_free"; then
  echo "UnRAR must not be in the UnRAR-free dependency graph" >&2
  exit 1
fi
cargo tree --locked --no-default-features -e normal,build --prefix none > "$minimal"
if grep -E "^(unrar(_sys)?|ureq|mlua|rune-media-av|x11rb|rune-x11|rune-cpu-boot) v" "$minimal"; then
  echo "Optional crates (unrar, ureq, mlua, rune-media-av, x11rb, rune-x11, rune-cpu-boot) must not be in the minimal dependency graph" >&2
  exit 1
fi
cargo tree --locked -e normal,build --prefix none > "$default_dependencies"
if grep -E "^(strata-qa|wayland-protocols-misc) v" "$unrar_free" "$minimal" "$default_dependencies"; then
  echo "strata-qa and wayland-protocols-misc, the qa feature crates, must not be in a default or feature-disabled build" >&2
  exit 1
fi

# The exact default release feature set: `online`, `previews`, `plugins`, `rar`, without qa,
# invariant-checks or test-support.
cargo check --locked -p strata

# Each strata-platform feature on its own, as `mise run compile-features` checks it.
cargo check -p strata-platform --all-targets --no-default-features --locked
features="$(awk '/^\[features\]/{s=1;next} /^\[/{s=0} s && /^[A-Za-z0-9_-]+ *=/{print $1}' \
  crates/strata-platform/Cargo.toml | grep -vx default)"
for feature in $features; do
  cargo check -p strata-platform --all-targets --no-default-features --features "$feature" --locked
done

# UnRAR-free checks and tests (matching Fedora/COPR and default Nix builds).
cargo check --locked --workspace --all-targets --no-default-features --features strata/free,strata/test-support,strata/qa
cargo test --locked -p strata-fs --no-default-features --features online,previews,test-support -- \
  services::operations::tests rar_archives_report_unsupported_format
cargo test --locked -p strata-preview --no-default-features --features previews,test-support -- rar_disabled
cargo test --locked -p strata-app --no-default-features --features free,test-support,qa -- \
  launch::tests settings_dialog::diagnostics::tests

# Portable minimal (`platform-all`) and bare minimal build checks and tests;
# STRATA_UPDATER=disabled goes last so it adds no rebuilds. The gallery and strata-platform's
# tests turn Rune's optional backends on for a `--workspace` build, so only `-p strata` checks
# the binary without them.
cargo check --locked -p strata --no-default-features --features platform-all
cargo check --locked -p strata --no-default-features
cargo check --locked --workspace --all-targets --no-default-features --features strata/test-support,strata/qa
cargo test --locked -p strata-app --lib --no-default-features --features test-support,qa -- \
  launch::tests settings_dialog::diagnostics::tests settings_dialog::search_index::tests thumbnails::kind::tests
STRATA_UPDATER=disabled cargo check --locked --workspace --no-default-features
