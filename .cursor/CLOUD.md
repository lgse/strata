# Cursor Cloud Agent: running tests

Machine-specific notes for running Strata's checks in a Cursor Cloud Agent VM.
All product and workflow rules in `AGENTS.md` apply.

Never run UI or QA tests against the Cloud Agent desktop display (`DISPLAY=:1`).

## Fetching latest integration branch

Cloud snapshots may lag behind remote branches. Fetch the target branch (e.g.
`strata-next` or `main`) before branching:

```bash
git fetch origin strata-next
git checkout -B <branch> origin/strata-next
```

## Headless Rust checks

Follow `AGENTS.md`'s risk-based validation policy (targeted tests first, full
lint/format at the pre-push checkpoint):

```bash
mise run test <filter>                                                    # targeted headless Rust tests
cargo fmt --all --check                                                   # pre-push checkpoint
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
```

`mise run test` and `./scripts/test-headless.py` both run headless with
`--workspace --all-targets --all-features --locked` without touching the desktop
display or session bus. If `cargo-deny` or `typos` are absent locally, note them
as skipped (never passed); CI still runs them.

For compositor/window tests when `sway` and `Xwayland` are installed:

```bash
mise run test-platform <filter>
```

## QA container suite (Docker without bridge network)

`./scripts/qa.sh` runs QA scenarios inside the pinned container image from
`tests/container/Dockerfile`.

If the VM's Docker daemon runs with `bridge: none` / `iptables: false`, put a
temporary host-network Docker wrapper on `PATH` (do not commit it):

```bash
mkdir -p /tmp/docker-hostnet
cat > /tmp/docker-hostnet/docker <<'EOF'
#!/bin/bash
set -euo pipefail
real=/usr/bin/docker
case "${1:-}" in
  build) shift; exec "$real" build --network=host "$@" ;;
  run)   shift; exec "$real" run --network=host "$@" ;;
  *)     exec "$real" "$@" ;;
esac
EOF
chmod +x /tmp/docker-hostnet/docker

export PATH="/tmp/docker-hostnet:$PATH"
./scripts/qa.sh --smoke                  # critical-path smoke set
./scripts/qa.sh <scenario-name>          # targeted scenario
```

`qa.sh` auto-selects Docker when Podman is absent and reuses `target/qa-container`.
Failure artifacts land in `target/qa-artifacts`.

## What not to do

- Never run tests or QA against `DISPLAY=:1`.
- Never set `STRATA_CONTAINER_ENGINE=podman` on a Docker-only VM.
- Do not modify `/etc/docker/daemon.json` to enable `bridge` or `iptables`.
