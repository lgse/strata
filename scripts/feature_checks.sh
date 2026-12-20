#!/usr/bin/env bash
# Builds Strata with features turned off, inside the quality container: run it through
# `./scripts/quality.sh features`. Checks that UnRAR and the qa crates stay out of the builds that
# leave them out, that each strata-platform feature compiles alone, and that the UnRAR-free
# and updater-disabled builds compile and pass their tests.
set -euo pipefail

dependencies="$(mktemp)"
default_dependencies="$(mktemp)"
trap 'rm -f "$dependencies" "$default_dependencies"' EXIT

cargo tree --locked --no-default-features -e normal,build --prefix none > "$dependencies"
if grep -E "^unrar(_sys)? v" "$dependencies"; then
  echo "UnRAR must not be in the feature-disabled dependency graph" >&2
  exit 1
fi
cargo tree --locked -e normal,build --prefix none > "$default_dependencies"
if grep -E "^(strata-qa|wayland-protocols-misc) v" "$dependencies" "$default_dependencies"; then
  echo "strata-qa and wayland-protocols-misc, the qa feature crates, must not be in a default or feature-disabled build" >&2
  exit 1
fi

# The exact default release feature set: `rar`, without qa, invariant-checks or test-support.
cargo check --locked -p strata

# Each strata-platform feature on its own, as `mise run compile-features` checks it.
cargo check -p strata-platform --all-targets --no-default-features --locked
features="$(awk '/^\[features\]/{s=1;next} /^\[/{s=0} s && /^[A-Za-z0-9_-]+ *=/{print $1}' \
  crates/strata-platform/Cargo.toml | grep -vx default)"
for feature in $features; do
  cargo check -p strata-platform --all-targets --no-default-features --features "$feature" --locked
done

# UnRAR-free checks and tests; STRATA_UPDATER=disabled goes last so it adds no rebuilds.
cargo check --locked --workspace --all-targets --no-default-features --features strata/test-support,strata/qa
cargo test --locked -p strata-fs --no-default-features --features test-support -- \
  services::operations::tests rar_archives_report_unsupported_format
cargo test --locked -p strata-preview --no-default-features --features test-support -- rar_disabled
cargo test --locked -p strata-app --no-default-features --features test-support,qa -- \
  launch::tests settings_dialog::diagnostics::tests
STRATA_UPDATER=disabled cargo check --locked --workspace --no-default-features
