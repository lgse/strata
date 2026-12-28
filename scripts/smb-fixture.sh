#!/usr/bin/env bash
set -euo pipefail

port="${STRATA_SMB_PORT:-4445}"
password="${STRATA_SMB_PASSWORD:-strata}"
root="${STRATA_SMB_ROOT:-}"
keep=""

usage() {
  cat >&2 <<'USAGE'
usage: scripts/smb-fixture.sh [--port PORT] [--root DIR] [--keep]

Starts smbd on 127.0.0.1 without root and prints the smb:// URIs to open in
Strata. Press Ctrl-C to stop it and delete everything it created.

  --port PORT  listen port (default 4445, or $STRATA_SMB_PORT)
  --root DIR   directory to serve (default: a generated sample tree)
  --keep       leave the fixture directory in place on exit

Sign in with your own account name and $STRATA_SMB_PASSWORD ("strata" by
default). The password belongs to this server alone.
USAGE
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --port) port="$2"; shift 2 ;;
    --root) root="$2"; shift 2 ;;
    --keep) keep="yes"; shift ;;
    -h|--help) usage; exit 0 ;;
    *) usage; exit 2 ;;
  esac
done

if [[ ! "$port" =~ ^[0-9]+$ ]] || (( 10#$port < 1 || 10#$port > 65535 )); then
  echo "Port must be between 1 and 65535." >&2
  exit 2
fi

smbd="$(command -v smbd || true)"
[[ -z "$smbd" && -x /usr/sbin/smbd ]] && smbd=/usr/sbin/smbd
if [[ -z "$smbd" ]] || ! command -v pdbedit >/dev/null; then
  echo "smbd or pdbedit not found. Install your distribution's Samba server package." >&2
  exit 1
fi

fixture="$(mktemp -d -t strata-smb-XXXXXX)"
chmod 700 "$fixture"
server=""

cleanup() {
  if [[ -n "$server" ]]; then
    # Every client has a process of its own, in the group smbd makes for itself.
    kill -- "-$server" 2>/dev/null || kill "$server" 2>/dev/null || true
    wait "$server" 2>/dev/null || true
    for _ in {1..50}; do
      kill -0 -- "-$server" 2>/dev/null || break
      sleep 0.1
    done
  fi
  if [[ -z "$keep" ]]; then
    rm -rf -- "$fixture"
  else
    echo "Fixture kept at $fixture" >&2
  fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

if [[ -z "$root" ]]; then
  root="$fixture/served"
  mkdir -p "$root/documents" "$root/images" "$root/nested/deeper"
  printf 'hello from the disposable smb fixture\n' > "$root/readme.txt"
  printf '{"fixture": true}\n' > "$root/documents/sample.json"
  printf 'plain text\n' > "$root/nested/deeper/leaf.txt"
  head -c 4096 /dev/urandom > "$root/images/blob.bin"
fi
root="$(cd "$root" && pwd)"

user="$(id -un)"
mkdir -m 700 "$fixture/private" "$fixture/state"
cat > "$fixture/smb.conf" <<CONFIG
[global]
  server role = standalone server
  workgroup = WORKGROUP
  smb ports = $port
  interfaces = 127.0.0.1
  bind interfaces only = yes
  disable netbios = yes
  load printers = no
  printcap name = /dev/null
  passdb backend = tdbsam:$fixture/private/passdb.tdb
  private dir = $fixture/private
  state directory = $fixture/state
  cache directory = $fixture/state
  lock directory = $fixture/state
  pid directory = $fixture/state
  ncalrpc dir = $fixture/state/ncalrpc
  log file = $fixture/smbd.log
  log level = 1

[strata]
  path = $root
  valid users = $user
  read only = no

[strata-read-only]
  path = $root
  valid users = $user
  read only = yes
CONFIG

if ! printf '%s\n%s\n' "$password" "$password" |
  pdbedit -s "$fixture/smb.conf" -a -u "$user" -t >"$fixture/pdbedit.log" 2>&1; then
  cat "$fixture/pdbedit.log" >&2
  exit 1
fi

"$smbd" --foreground -s "$fixture/smb.conf" </dev/null >"$fixture/smbd.out" 2>&1 &
server=$!
for _ in {1..100}; do
  (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null && break
  if ! kill -0 "$server" 2>/dev/null; then
    cat "$fixture/smbd.out" "$fixture/smbd.log" >&2 2>/dev/null || true
    echo "smbd stopped. Its sockets need a short path, so check \$TMPDIR if it is long." >&2
    exit 1
  fi
  sleep 0.1
done

cat <<SUMMARY
Disposable SMB fixture is listening on 127.0.0.1:$port

  Open in Strata:   smb://$user@127.0.0.1:$port/strata
  Read-only share:  smb://$user@127.0.0.1:$port/strata-read-only
  Password:         $password
  Served files:     $root
  Server log:       $fixture/smbd.log

Press Ctrl-C to stop the server and delete the fixture.
SUMMARY

wait "$server"
