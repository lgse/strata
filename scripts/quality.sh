#!/usr/bin/env bash
set -euo pipefail

unset DISPLAY WAYLAND_DISPLAY NOTIFY_SOCKET DBUS_SESSION_BUS_ADDRESS DBUS_STARTER_ADDRESS
repository="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
usage='Usage: scripts/quality.sh [all|fmt|clippy|test|features] [--jobs N] [--refresh-timings]'
phase="${1:-all}"
case "$phase" in all|fmt|clippy|test|features) ;; *) echo "$usage" >&2; exit 2 ;; esac
shift $(($# > 0))
# Options for the Rust test phase; they never select or skip tests.
test_options=()
# CI's build task runs no tests, and only a local run may rewrite the timings.
task="${STRATA_QUALITY_TASK:-test}"
while (($#)); do
  case "$1" in
    --jobs)
      [[ "${2:-}" =~ ^[1-9][0-9]*$ && "$task" != build ]] || { echo "$usage" >&2; exit 2; }
      test_options+=(--lanes "$2"); shift 2 ;;
    --refresh-timings)
      [[ "$task" == test ]] || { echo "$usage" >&2; exit 2; }
      test_options+=(--refresh-timings); shift ;;
    *) echo "$usage" >&2; exit 2 ;;
  esac
done
if ((${#test_options[@]})) && [[ "$phase" != all && "$phase" != test ]]; then
  echo "$usage" >&2; exit 2
fi
engine="${STRATA_CONTAINER_ENGINE:-}"
if [[ -z "$engine" ]]; then
  if command -v podman >/dev/null 2>&1; then engine=podman; else engine=docker; fi
fi
image="${STRATA_QUALITY_IMAGE:-}"
if [[ -z "$image" ]]; then
  image="$(python3 "$repository/scripts/image_base.py" ensure --engine "$engine")"
else
  image="$(python3 "$repository/scripts/image_base.py" verify "$image" --engine "$engine")"
fi
user_id="$(id -u)"
group_id="$(id -g)"
accounts="$repository/target/quality-container/accounts-$user_id-$group_id"
mkdir -p "$accounts"
printf 'root:x:0:0:root:/root:/bin/sh\n' > "$accounts/passwd"
printf 'root:x:0:\n' > "$accounts/group"
if [[ "$user_id" != 0 ]]; then
  printf 'strata-quality:x:%s:%s:Quality:/tmp/strata-quality-home:/bin/sh\n' "$user_id" "$group_id" >> "$accounts/passwd"
fi
if [[ "$group_id" != 0 ]]; then
  printf 'strata-quality:x:%s:\n' "$group_id" >> "$accounts/group"
fi
# Tests need O_TMPFILE in their temporary folders, which an overlay /tmp may refuse. Podman caps a
# container at 2048 tasks by default; concurrent test lanes and their isolated children can exceed
# that and fail to spawn threads with EAGAIN.
options=(--rm --platform=linux/amd64 --user "$user_id:$group_id" --shm-size=512m --pids-limit=-1
  --tmpfs /tmp:rw,exec,nosuid,nodev,size=2g,mode=1777)
if [[ -z "${CI:-}" || -n "${STRATA_CONTAINER_CPU_SHARES:-}" ]]; then
  cpu_shares="${STRATA_CONTAINER_CPU_SHARES:-128}"
  if [[ "$cpu_shares" != 0 ]]; then
    options+=(--cpu-shares="$cpu_shares")
  fi
fi
cpus="${STRATA_CONTAINER_CPUS:-}"
if [[ -z "$cpus" && -z "${CI:-}" ]]; then
  host_cpus="$(nproc 2>/dev/null || echo 0)"
  if ((host_cpus >= 6)); then
    cpus="$((host_cpus * 2 / 3))"
  fi
fi
if [[ -n "$cpus" && "$cpus" != 0 ]]; then
  options+=(--cpus="$cpus")
fi
if [[ "$(basename "$engine")" == podman ]]; then
  options+=(--userns=keep-id --passwd=false)
fi
if [[ -n "${STRATA_REQUIRE_DEVICE_TESTS:-}" ]]; then
  options+=(--env STRATA_REQUIRE_DEVICE_TESTS)
fi
for variable in STRATA_QUALITY_TASK STRATA_QUALITY_SHARD; do
  if [[ -n "${!variable:-}" ]]; then options+=(--env "$variable"); fi
done
# The image carries gvfs for the QA runner's fake devices. The Rust tests keep GIO's local VFS,
# as the image had before, so a URI with no backend stays a stand-in file.
exec "$engine" run "${options[@]}" \
  --mount "type=bind,source=$repository,target=/workspace" \
  --mount "type=bind,source=$repository/target/quality-container,target=/cache" \
  --mount "type=bind,source=$accounts/passwd,target=/etc/passwd,readonly" \
  --mount "type=bind,source=$accounts/group,target=/etc/group,readonly" \
  --workdir /workspace \
  --env HOME=/tmp/strata-quality-home \
  --env CARGO_HOME=/cache/cargo \
  --env CARGO_TARGET_DIR=/cache/build \
  --env CARGO_PROFILE_DEV_DEBUG=0 --env CARGO_INCREMENTAL=0 \
  --env GIO_USE_VFS=local \
  --env "STRATA_QUALITY_COMMIT=$(git -C "$repository" rev-parse HEAD)" \
  "$image" bash -euc '
    mkdir -p "$HOME" "$CARGO_HOME"
    # An empty cache takes the crates the image holds; a used one is left alone. Formatting
    # needs none, and a shard runs the binaries its build task compiled.
    case "$1:${STRATA_QUALITY_TASK:-test}" in
      fmt:*|test:shard) ;;
      *) python3 scripts/dependency_seed.py ;;
    esac
    rustc --version
    case "$1" in all|fmt) cargo fmt --all --check ;; esac
    case "$1" in all|clippy)
      cargo clippy --locked --workspace --all-targets --all-features -- -D warnings ;;
    esac
    # Not part of `all`: CI runs it beside the test shards.
    case "$1" in features) scripts/feature_checks.sh ;; esac
    case "$1" in all|test)
      case "${STRATA_QUALITY_TASK:-test}" in
        build) python3 scripts/quality_ci.py build ;;
        # Each lane runs headless with no display and an unreachable session bus.
        shard) STRATA_REQUIRE_DEVICE_TESTS=1 python3 scripts/quality_ci.py run "${@:2}" ;;
        test) python3 scripts/quality_ci.py local "${@:2}" ;;
        *) echo "Invalid STRATA_QUALITY_TASK" >&2; exit 2 ;;
      esac
      ;;
    esac
  ' bash "$phase" "${test_options[@]}"
