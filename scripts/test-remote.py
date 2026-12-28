#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Run the live remote file-operation tests against disposable servers on 127.0.0.1.

Every protocol and test case gets its own server, HOME, runtime directory and D-Bus
session, so neither the desktop's GVfs mounts nor ~/.ssh are touched."""

import argparse
import getpass
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

REPOSITORY = Path(__file__).resolve().parents[1]
SCRIPTS = REPOSITORY / "scripts"

from headless.environment import TestEnvironment, process_environment  # noqa: E402

MODULE = "adapters::local_operations::tests::live_remote"
CASES = ("transfers", "cancelled", "lost_upload", "lost_download", "lost_new_download", "write_access")
PROTOCOLS = ("smb", "sftp", "ftp", "ftps", "dav", "davs")
PORTS_PER_SESSION = 4
START_SECONDS = 60
SESSION_SECONDS = 300


class Server:
    """A fixture script serving one writable directory."""

    def __init__(self, protocol: str, port: int, scratch: Path) -> None:
        self.protocol = protocol
        self.scratch = scratch
        self.log = scratch / "server.log"
        self.many = protocol in ("ftp", "ftps", "dav", "davs")
        environment = {
            **os.environ,
            "TMPDIR": str(scratch),
            "STRATA_SMB_PASSWORD": "strata",
            "STRATA_FTP_WEBDAV_USER": "strata",
            "STRATA_FTP_WEBDAV_PASSWORD": "strata",
        }
        root = scratch / "served"
        if self.many:
            command = [str(SCRIPTS / "ftp-webdav-fixture.py"), "--port", str(port)]
        else:
            root.mkdir()
            command = [str(SCRIPTS / f"{protocol}-fixture.sh"), "--port", str(port), "--root", str(root)]
        with self.log.open("wb") as log:
            self.process = subprocess.Popen(
                command, stdin=subprocess.PIPE, stdout=log, stderr=log, env=environment, start_new_session=True
            )
        text = self.wait_for("Press Ctrl-C")
        self.served = Path(re.search(r"Served files: +(\S+)", text)[1]) if self.many else root
        offset = PROTOCOLS.index(protocol) - PROTOCOLS.index("ftp")
        user = getpass.getuser()
        self.uri = {
            "smb": f"smb://{user}@127.0.0.1:{port}/strata",
            "sftp": f"sftp://{user}@127.0.0.1:{port}{root}",
        }.get(protocol, f"{protocol}://strata@127.0.0.1:{port + offset}")

    def wait_for(self, marker: str) -> str:
        deadline = time.monotonic() + START_SECONDS
        while marker not in (text := self.log.read_text(errors="replace")):
            if self.process.poll() is not None or time.monotonic() > deadline:
                self.close()
                raise RuntimeError(f"the {self.protocol} server did not answer:\n{text}")
            time.sleep(0.05)
        return text

    def recent_log(self) -> str:
        """The end of what the server logged, for a failure report."""
        names = ("smbd.log", "sshd.log", f"{self.protocol}.log")
        logs = [path for name in names for path in self.scratch.glob(f"strata-*/{name}")]
        return "".join(f"\n{path.name}:\n{path.read_text(errors='replace')[-6000:]}" for path in logs)

    def drop(self) -> None:
        """Ends the server and its connections, keeping the served files."""
        if self.many:
            self.process.stdin.write(f"stop {self.protocol}\n".encode())
            self.process.stdin.flush()
            self.wait_for(f"{self.protocol} stopped")
        else:
            self.close()

    def close(self) -> None:
        if self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(timeout=15)
            except subprocess.TimeoutExpired:
                os.killpg(self.process.pid, signal.SIGKILL)
                self.process.wait()


def private_ssh(server: Server, directory: Path) -> None:
    """GVfs runs the first `ssh` in PATH, which would otherwise read and write ~/.ssh."""
    key = next(server.scratch.glob("strata-sftp-*/client_ed25519"))
    directory.mkdir()
    config = directory / "config"
    config.write_text(
        f"IdentityFile {key}\nIdentitiesOnly yes\nIdentityAgent none\n"
        f"UserKnownHostsFile {directory / 'known_hosts'}\nStrictHostKeyChecking no\n"
    )
    wrapper = directory / "ssh"
    wrapper.write_text(f'#!/bin/sh\nexec {shutil.which("ssh")} -F {config} "$@"\n')
    wrapper.chmod(0o755)


def answers(protocol: str) -> str:
    return {"smb": "\nstrata\n", "sftp": "", "ftps": "1\nstrata\n", "davs": "1\nstrata\n"}.get(protocol, "strata\n")


def session_environment(server: Server, home: TestEnvironment, control: Path) -> dict[str, str]:
    runtime = home.root / "runtime"
    runtime.mkdir(mode=0o700)
    local = home.root / "local"
    local.mkdir()
    environment = {
        **process_environment(),
        **home.variables(),
        "XDG_RUNTIME_DIR": str(runtime),
        "NO_AT_BRIDGE": "1",
        "STRATA_REMOTE_TEST_URI": server.uri,
        "STRATA_REMOTE_TEST_SERVED": str(server.served),
        "STRATA_REMOTE_TEST_LOCAL": str(local),
        "STRATA_REMOTE_TEST_CONTROL": str(control),
    }
    del environment["GIO_USE_VFS"]
    if "GVFS_MOUNTABLE_DIR" in os.environ:
        environment["GVFS_MOUNTABLE_DIR"] = os.environ["GVFS_MOUNTABLE_DIR"]
    if server.protocol == "sftp":
        private_ssh(server, home.root / "ssh")
        environment["PATH"] = f"{home.root / 'ssh'}:{environment['PATH']}"
    return environment


def unmount(home: TestEnvironment) -> None:
    """Deleting the runtime directory through a live FUSE mount would reach the served files."""
    mount = home.root / "runtime/gvfs"
    for _ in range(50):
        if not os.path.ismount(mount):
            home.cleanup()
            return
        subprocess.run(["fusermount3", "-u", "-z", str(mount)], stderr=subprocess.DEVNULL, check=False)
        time.sleep(0.1)
    print(f"Left {home.root} in place: {mount} is still mounted", file=sys.stderr)


def run_session(binary: Path, protocol: str, case: str, port: int) -> tuple[bool, str]:
    with tempfile.TemporaryDirectory(prefix="strata-remote-", dir="/tmp") as name:
        scratch = Path(name)
        home = TestEnvironment()
        server = None
        child = None
        output = scratch / "session.log"
        try:
            server = Server(protocol, port, scratch)
            control = scratch / "control"
            control.mkdir()
            mount_and_test = (
                'printf "$0" | timeout 60 gio mount "$STRATA_REMOTE_TEST_URI" && '
                'exec "$1" --exact "$2" --ignored --nocapture --test-threads 1'
            )
            with output.open("wb") as log:
                child = subprocess.Popen(
                    ["dbus-run-session", "--", "sh", "-c", mount_and_test]
                    + [answers(protocol), str(binary), f"{MODULE}::{case}"],
                    stdin=subprocess.DEVNULL,
                    stdout=log,
                    stderr=log,
                    cwd=REPOSITORY / "crates/strata-fs",
                    env=session_environment(server, home, control),
                    start_new_session=True,
                )
            deadline = time.monotonic() + SESSION_SECONDS
            while child.poll() is None and time.monotonic() < deadline:
                if (control / "drop").exists() and not (control / "dropped").exists():
                    server.drop()
                    (control / "dropped").touch()
                time.sleep(0.02)
            text = output.read_text(errors="replace")
            passed = child.poll() == 0 and "1 passed" in text
            return passed, text if passed else text + server.recent_log()
        except RuntimeError as error:
            return False, str(error)
        finally:
            if child is not None and child.poll() is None:
                os.killpg(child.pid, signal.SIGKILL)
                child.wait()
            if server is not None:
                server.close()
            unmount(home)


def build_test_binary() -> Path:
    command = ["cargo", "test", "-p", "strata-fs", "--lib", "--all-features", "--locked", "--no-run"]
    built = subprocess.run(
        [*command, "--message-format=json-render-diagnostics"], cwd=REPOSITORY, stdout=subprocess.PIPE, check=True
    )
    messages = [json.loads(line) for line in built.stdout.splitlines()]
    return Path(next(message["executable"] for message in messages if message.get("executable")))


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("protocols", nargs="*", metavar="PROTOCOL", help=f"any of {', '.join(PROTOCOLS)} (default: all)")
    parser.add_argument("--case", choices=CASES, action="append", help="run only this case (repeatable)")
    parser.add_argument("--port", type=int, default=24400, help="first of the ports the servers use (default 24400)")
    parser.add_argument("--jobs", type=int, default=6, help="sessions to run at once (default 6)")
    arguments = parser.parse_args()
    if unknown := set(arguments.protocols) - set(PROTOCOLS):
        parser.error(f"unknown protocol: {', '.join(sorted(unknown))}")
    binary = build_test_binary()
    sessions = [
        (protocol, case) for protocol in arguments.protocols or PROTOCOLS for case in arguments.case or CASES
    ]
    with ThreadPoolExecutor(max_workers=arguments.jobs) as pool:
        running = [
            pool.submit(run_session, binary, protocol, case, arguments.port + index * PORTS_PER_SESSION)
            for index, (protocol, case) in enumerate(sessions)
        ]
        failed = 0
        for (protocol, case), session in zip(sessions, running):
            passed, text = session.result()
            print(f"{protocol:<5} {case:<14} {'ok' if passed else 'FAILED'}", flush=True)
            if not passed:
                failed += 1
                print(text, file=sys.stderr, flush=True)
    print(f"{len(sessions) - failed} passed, {failed} failed")
    return 1 if failed else 0


def interrupted(_number, _frame):
    raise SystemExit(143)


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, interrupted)
    sys.exit(main())
