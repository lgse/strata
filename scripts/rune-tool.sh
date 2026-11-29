#!/usr/bin/env bash
# Runs `strata --rune` inside the pinned QA container with an isolated HOME,
# fixture, and lavapipe/ffmpeg toolchain, writing outputs under /workspace.
#   ./scripts/rune-tool.sh [OPTIONS...] -- <rune-flags...>
#
# Options:
#   --tree JSON|@FILE|NAME    fixture tree (manifest name, JSON object, or @FILE)
#   --pref KEY=VALUE          seed a preference in settings.toml (repeatable)
#   --env NAME=VALUE          pass an extra environment variable to strata (repeatable)
#   --dir PATH                open a directory inside the repository instead of a fixture
#   --perf                    build with `--profile perf --features rune-tooling`
#   --bus                     start a private session D-Bus for this run
#   --no-wait-ready           skip waiting for the initial folder listing before frame 0
#   --wait-ready-ms MS        wait budget in ms for the initial listing (default 10000)
#   -h, --help                print this usage message (pass `-- --help` for Rune flags)
#
# Examples:
#   ./scripts/rune-tool.sh -- --snap target/rune-tool/view.png --size 1200x760 --scale 2
#   ./scripts/rune-tool.sh --pref browser_mode=list -- --tree target/rune-tool/tree.json --settle
#   ./scripts/rune-tool.sh -- --theme light --snap target/rune-tool/light.png
#
# Shares ./scripts/qa.sh's Cargo cache; never run concurrently with qa.sh or qa-drive.sh.
set -euo pipefail

unset DISPLAY WAYLAND_DISPLAY NOTIFY_SOCKET DBUS_SESSION_BUS_ADDRESS AT_SPI_BUS_ADDRESS
repository="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
session=/tmp/rune-tool
shared=/workspace/target/rune-tool

xdg_directories=(HOME=home XDG_CONFIG_HOME=config XDG_DATA_HOME=data XDG_CACHE_HOME=cache XDG_STATE_HOME=state)
fixture_prefix=strata-rune-fixture-
no_session_bus=no-session-bus
max_wait_ready_ms=600000
session_bus_config='<!DOCTYPE busconfig PUBLIC
 "-//freedesktop//DTD D-BUS Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path={socket}</listen>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
'

usage() {
  sed -n '2,22s/^# \{0,1\}//p' "${BASH_SOURCE[0]}"
}

inside() {
  [[ "${STRATA_QA_CONTAINER:-}" == 1 ]] || {
    echo "rune-tool.sh $1 runs only inside its container" >&2
    exit 2
  }
}

session_variables() {
  local pair
  for pair in "${xdg_directories[@]}"; do
    printf '%s\n' "${pair%%=*}=$session/home/${pair#*=}"
  done
  printf '%s\n' "XDG_RUNTIME_DIR=$session/runtime" \
    "DBUS_SESSION_BUS_ADDRESS=$(cat "$session/bus")"
}

resolve_dir() {
  local raw="$1" rel
  if [[ "$raw" == *$'\n'* ]]; then
    echo "--dir cannot contain newlines" >&2
    exit 2
  fi
  if [[ "$raw" == /workspace || "$raw" == /workspace/* ]]; then
    rel="$(realpath -m --relative-to=/workspace "$raw")"
  elif [[ "$raw" == /* ]]; then
    rel="$(realpath -m --relative-to="$repository" "$raw")"
  else
    rel="$(realpath -m --relative-to="$repository" "$PWD/$raw")"
  fi
  if [[ "$rel" == .. || "$rel" == ../* ]]; then
    echo "--dir must lie inside the repository (/workspace): $raw" >&2
    exit 2
  fi
  if [[ "$rel" == "." ]]; then
    printf '/workspace\n'
  else
    printf '/workspace/%s\n' "$rel"
  fi
}

if [[ "${1:-}" == "_run" ]]; then
  inside "$1"
  shift
  if [[ "${1:-}" == "--" ]]; then
    shift
  fi
  mkdir -p "$HOME" "$CARGO_HOME" "$shared"
  (cd /workspace && python3 scripts/dependency_seed.py) >&2
  if [[ "${RUNE_TOOL_PERF:-0}" == 1 ]]; then
    echo "building strata --rune (perf, log: target/rune-tool/build.log)" >&2
    if ! cargo build --locked --profile perf --features rune-tooling --bin strata > "$shared/build.log" 2>&1; then
      tail -n 40 "$shared/build.log" >&2
      exit 1
    fi
    binary="${CARGO_TARGET_DIR:?}/perf/strata"
  else
    echo "building strata --rune (debug, log: target/rune-tool/build.log)" >&2
    if ! cargo build --locked --features qa,invariant-checks --bin strata > "$shared/build.log" 2>&1; then
      tail -n 40 "$shared/build.log" >&2
      exit 1
    fi
    binary="${CARGO_TARGET_DIR:?}/debug/strata"
  fi

  rm -rf "$session"
  mkdir -p "$session/runtime" "$session/shaders"
  chmod 700 "$session/runtime"
  for pair in "${xdg_directories[@]}"; do
    mkdir -p "$session/home/${pair#*=}"
  done
  fixture="$(mktemp -d "/tmp/${fixture_prefix}XXXXXX")"
  python3 /workspace/scripts/qa_drive.py seed "$session" "$fixture"
  printf '%s\n' "${RUNE_TOOL_ENV:-}" | sed '/^$/d' >> "$session/app.env"
  if [[ "${RUNE_TOOL_PINNED_THEME:-0}" == 1 ]]; then
    printf 'STRATA_RUNE_PINNED_THEME=1\n' >> "$session/app.env"
  fi

  bus_pid=""
  cleanup_bus() {
    if [[ -n "$bus_pid" ]]; then
      kill "$bus_pid" 2> /dev/null || true
    fi
  }
  trap cleanup_bus EXIT

  if [[ "${RUNE_TOOL_BUS:-0}" == 1 ]]; then
    socket="$session/runtime/bus"
    printf '%s' "${session_bus_config//\{socket\}/$socket}" > "$session/session-bus.conf"
    dbus-daemon --nofork --nopidfile --config-file="$session/session-bus.conf" \
      < /dev/null > "$session/dbus-daemon.log" 2>&1 &
    bus_pid="$!"
    for _ in $(seq 600); do
      [[ -S "$socket" ]] && break
      sleep 0.05
    done
    [[ -S "$socket" ]] || {
      echo "the private session bus did not start:" >&2
      cat "$session/dbus-daemon.log" >&2
      exit 1
    }
    echo "unix:path=$socket" > "$session/bus"
  else
    echo "unix:path=$session/runtime/$no_session_bus" > "$session/bus"
  fi

  launch_target="$fixture"
  if [[ -n "${RUNE_TOOL_DIR:-}" ]]; then
    if [[ ! -d "$RUNE_TOOL_DIR" ]]; then
      echo "--dir does not exist inside the container: $RUNE_TOOL_DIR" >&2
      exit 2
    fi
    launch_target="$RUNE_TOOL_DIR"
  fi

  strata_args=(--rune "$launch_target")
  if [[ "${RUNE_TOOL_WAIT_MODE:-default}" == "none" ]]; then
    strata_args+=(--no-wait-ready)
  elif [[ "${RUNE_TOOL_WAIT_MODE:-default}" == "ms" ]]; then
    strata_args+=(--wait-ready-ms "${RUNE_TOOL_WAIT_MS:?}")
  fi
  strata_args+=(-- "$@")

  mapfile -t environment < "$session/app.env"
  mapfile -t variables < <(session_variables)
  env -i --chdir=/workspace PATH="$PATH" \
    NO_AT_BRIDGE=1 GIO_USE_VFS=local GIO_USE_VOLUME_MONITOR=unix \
    "${environment[@]}" "${variables[@]}" \
    MESA_SHADER_CACHE_DIR="$session/shaders" \
    "$binary" "${strata_args[@]}"
  exit $?
fi

prefs=""
extra_env=""
tree=""
target_dir=""
perf=0
bus=0
wait_mode="default"
wait_ms=""
pref_theme_set=0
pref_mode_val=""
rune_args=()

while (($#)); do
  case "$1" in
    --)
      shift
      rune_args=("$@")
      break
      ;;
    --pref)
      entry="${2:?--pref needs KEY=VALUE}"
      prefs+="$entry"$'\n'
      pref_key="${entry%%=*}"
      pref_val="${entry#*=}"
      if [[ "$pref_key" == "theme" ]]; then
        pref_theme_set=1
      elif [[ "$pref_key" == "mode" ]]; then
        pref_mode_val="${pref_val#"${pref_val%%[![:space:]]*}"}"
        pref_mode_val="${pref_mode_val%"${pref_mode_val##*[![:space:]]}"}"
        pref_mode_val="${pref_mode_val%\"}"
        pref_mode_val="${pref_mode_val#\"}"
      fi
      shift 2
      ;;
    --env)
      entry="${2:?--env needs NAME=VALUE}"
      if [[ ! "$entry" =~ ^[A-Za-z_][A-Za-z0-9_]*= ]] || [[ "$entry" == *$'\n'* ]]; then
        echo "--env needs NAME=VALUE with a valid variable name and no newlines: $entry" >&2
        exit 2
      fi
      extra_env+="$entry"$'\n'
      shift 2
      ;;
    --tree)
      tree="${2:?--tree needs JSON, @FILE, or NAME}"
      if [[ "$tree" == @* ]]; then
        tree="$(cat "${tree#@}")"
      fi
      shift 2
      ;;
    --dir)
      target_dir="$(resolve_dir "${2:?--dir needs PATH}")"
      shift 2
      ;;
    --perf)
      perf=1
      shift
      ;;
    --bus)
      bus=1
      shift
      ;;
    --no-wait-ready)
      wait_mode="none"
      wait_ms=""
      shift
      ;;
    --wait-ready-ms)
      wait_ms="${2:?--wait-ready-ms needs MS}"
      if [[ ! "$wait_ms" =~ ^[1-9][0-9]*$ ]] || ((${#wait_ms} > ${#max_wait_ready_ms} || 10#$wait_ms > max_wait_ready_ms)); then
        echo "--wait-ready-ms must be an integer in 1..=$max_wait_ready_ms, got $wait_ms" >&2
        exit 2
      fi
      wait_mode="ms"
      shift 2
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      echo "unknown option $1 (pass Rune flags after --)" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if ((${#rune_args[@]} == 0)); then
  echo "pass Rune flags after -- (for example: ./scripts/rune-tool.sh -- --snap target/rune-tool/view.png)" >&2
  usage >&2
  exit 2
fi

if [[ -n "$target_dir" && -n "$tree" ]]; then
  echo "--dir and --tree cannot be combined" >&2
  exit 2
fi

pinned_theme=0
if [[ "$pref_mode_val" == "system" ]]; then
  pinned_theme=0
elif ((pref_theme_set)) || [[ -n "$pref_mode_val" ]]; then
  pinned_theme=1
fi

# shellcheck source=lib/qa-container.sh
source "$repository/scripts/lib/qa-container.sh"
qa_container_prepare
qa_container_options --rm --init
qa_container_mounts

mkdir -p "$repository/target/rune-tool"
"$engine" run "${options[@]}" "${mounts[@]}" \
  --env "QA_DRIVE_PREFS=$prefs" \
  --env "QA_DRIVE_TREE=$tree" \
  --env "RUNE_TOOL_ENV=$extra_env" \
  --env "RUNE_TOOL_DIR=$target_dir" \
  --env "RUNE_TOOL_PERF=$perf" \
  --env "RUNE_TOOL_BUS=$bus" \
  --env "RUNE_TOOL_WAIT_MODE=$wait_mode" \
  --env "RUNE_TOOL_WAIT_MS=$wait_ms" \
  --env "RUNE_TOOL_PINNED_THEME=$pinned_theme" \
  "$image" bash /workspace/scripts/rune-tool.sh _run -- "${rune_args[@]}"
