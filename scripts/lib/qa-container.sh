# shellcheck shell=bash
# Sourced by scripts/qa.sh and scripts/qa-drive.sh; $repository must name the checkout.

qa_container_engine() {
  engine="${STRATA_CONTAINER_ENGINE:-}"
  if [[ -z "$engine" ]]; then
    if command -v podman >/dev/null 2>&1; then engine=podman; else engine=docker; fi
  fi
}

qa_container_prepare() {
  qa_container_engine
  if ! command -v "$engine" >/dev/null 2>&1; then
    echo "QA scenarios require Docker or Podman; see docs/testing.md" >&2
    exit 1
  fi

  cargo_cache="$(realpath -m --relative-to="$repository" "${STRATA_TEST_CARGO_CACHE:-$repository/target/qa-container}")"
  if [[ "$cargo_cache" != target/* ]]; then
    echo "STRATA_TEST_CARGO_CACHE must name a directory under the checkout's target/." >&2
    exit 1
  fi

  image="${STRATA_TEST_IMAGE:-}"
  if [[ -z "$image" ]]; then
    image="$(python3 "$repository/scripts/image_base.py" ensure --engine "$engine")"
  else
    image="$(python3 "$repository/scripts/image_base.py" verify "$image" --engine "$engine")"
  fi

  user_id="$(id -u)"
  group_id="$(id -g)"
  mkdir -p "$repository/$cargo_cache"
  accounts="$repository/$cargo_cache/accounts-$user_id-$group_id"
  mkdir -p "$accounts"
  printf 'root:x:0:0:root:/root:/bin/sh\n' > "$accounts/passwd"
  printf 'root:x:0:\n' > "$accounts/group"
  if [[ "$user_id" != 0 ]]; then
    printf 'strata-test:x:%s:%s:Strata test:/tmp/strata-build-home:/bin/sh\n' "$user_id" "$group_id" >> "$accounts/passwd"
  fi
  if [[ "$group_id" != 0 ]]; then
    printf 'strata-test:x:%s:\n' "$group_id" >> "$accounts/group"
  fi
}

qa_container_options() {
  # /tmp is a tmpfs; artifacts and the Cargo cache must live under /workspace or /cache.
  # Podman caps a container at 2048 tasks by default; parallel QA/test runs can exceed that.
  options=("$@" --platform=linux/amd64 --user "$user_id:$group_id" --shm-size=512m --pids-limit=-1
    --tmpfs /tmp:rw,exec,nosuid,nodev,size=2g,mode=1777)
  if [[ -z "${CI:-}" || -n "${STRATA_CONTAINER_CPU_SHARES:-}" ]]; then
    local cpu_shares="${STRATA_CONTAINER_CPU_SHARES:-128}"
    if [[ "$cpu_shares" != 0 ]]; then
      options+=(--cpu-shares="$cpu_shares")
    fi
  fi
  local cpus="${STRATA_CONTAINER_CPUS:-}"
  if [[ -z "$cpus" && -z "${CI:-}" ]]; then
    local host_cpus
    host_cpus="$(nproc 2>/dev/null || echo 0)"
    if ((host_cpus >= 6)); then
      cpus="$((host_cpus * 2 / 3))"
    fi
  fi
  if [[ -n "$cpus" && "$cpus" != 0 ]]; then
    options+=(--cpus="$cpus")
  fi
  if [[ "$(basename "$engine")" == podman ]]; then
    options+=(--userns=keep-id --passwd=false --security-opt 'unmask=/proc/*')
  else
    options+=(--security-opt systempaths=unconfined --security-opt seccomp=unconfined --security-opt apparmor=unconfined)
  fi
}

qa_container_mounts() {
  mounts=(
    --mount "type=bind,source=$repository,target=/workspace"
    --mount "type=bind,source=$repository/$cargo_cache,target=/cache"
    --mount "type=bind,source=$accounts/passwd,target=/etc/passwd,readonly"
    --mount "type=bind,source=$accounts/group,target=/etc/group,readonly"
    --workdir /workspace
    --env HOME=/tmp/strata-build-home
    --env CARGO_HOME=/cache/cargo
    --env CARGO_TARGET_DIR=/cache/build
    --env CARGO_PROFILE_DEV_DEBUG=0 --env CARGO_INCREMENTAL=0
    --env STRATA_QA_CONTAINER=1
  )
}
