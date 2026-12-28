#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.10"
# dependencies = [
#   "cheroot==11.1.2",
#   "pyftpdlib[ssl]==2.2.0",
#   "trustme==1.2.1",
#   "wsgidav==4.4.1",
# ]
# ///
"""Disposable FTP, FTPS, WebDAV and secure WebDAV servers on 127.0.0.1."""

import argparse
import datetime
import logging
import multiprocessing
import os
import shutil
import signal
import socket
import sys
import tempfile
import time
from dataclasses import dataclass
from pathlib import Path

ADDRESS = "127.0.0.1"
SCHEMES = ("ftp", "ftps", "dav", "davs")
CERTIFICATES = {
    "valid": "trusted once the CA is trusted (default)",
    "expired": "no longer valid, even with the CA trusted",
    "wrong-host": "issued for another host name",
}


@dataclass(frozen=True)
class Settings:
    root: Path
    read_only: bool
    user: str
    password: str
    certificate: Path
    logs: Path


def serve_ftp(scheme: str, port: int, settings: Settings) -> None:
    from pyftpdlib.authorizers import DummyAuthorizer
    from pyftpdlib.handlers import FTPHandler, TLS_FTPHandler
    from pyftpdlib.servers import ThreadedFTPServer

    authorizer = DummyAuthorizer()
    permissions = "elr" if settings.read_only else "elradfmwMT"
    authorizer.add_user(settings.user, settings.password, str(settings.root), perm=permissions)

    class Handler(TLS_FTPHandler if scheme == "ftps" else FTPHandler):
        pass

    Handler.authorizer = authorizer
    Handler.banner = "Strata disposable fixture"
    if scheme == "ftps":
        Handler.certfile = str(settings.certificate)
        Handler.tls_control_required = True
        Handler.tls_data_required = True
    ThreadedFTPServer((ADDRESS, port), Handler).serve_forever()


def serve_dav(scheme: str, port: int, settings: Settings) -> None:
    from cheroot.ssl.builtin import BuiltinSSLAdapter
    from cheroot.wsgi import Server
    from wsgidav.fs_dav_provider import FilesystemProvider
    from wsgidav.wsgidav_app import WsgiDAVApp

    app = WsgiDAVApp({
        "provider_mapping": {"/": FilesystemProvider(str(settings.root), readonly=settings.read_only)},
        "simple_dc": {"user_mapping": {"*": {settings.user: {"password": settings.password}}}},
        "logging": {"enable": False},
        "verbose": 3,
    })
    server = Server((ADDRESS, port), app)
    if scheme == "davs":
        certificate = str(settings.certificate)
        server.ssl_adapter = BuiltinSSLAdapter(certificate, certificate)
    server.start()


def run_server(scheme: str, port: int, settings: Settings) -> None:
    # Ctrl-C reaches the whole process group; the parent stops its servers itself.
    signal.signal(signal.SIGINT, signal.SIG_IGN)
    log = open(settings.logs / f"{scheme}.log", "a", buffering=1)
    os.dup2(log.fileno(), sys.stdout.fileno())
    os.dup2(log.fileno(), sys.stderr.fileno())
    logging.basicConfig(level=logging.DEBUG, format="%(asctime)s %(message)s")
    (serve_ftp if scheme.startswith("ftp") else serve_dav)(scheme, port, settings)


def is_listening(port: int) -> bool:
    with socket.socket() as probe:
        probe.settimeout(1)
        return probe.connect_ex((ADDRESS, port)) == 0


class Servers:
    def __init__(self, first_port: int, settings: Settings) -> None:
        self.ports = {scheme: first_port + index for index, scheme in enumerate(SCHEMES)}
        self.settings = settings
        self.running: dict[str, multiprocessing.Process] = {}

    def start(self, scheme: str) -> None:
        port = self.ports[scheme]
        if scheme in self.running:
            raise RuntimeError(f"{scheme} is already running")
        if is_listening(port):
            raise RuntimeError(f"port {port} is already in use")
        process = multiprocessing.Process(target=run_server, args=(scheme, port, self.settings))
        process.start()
        self.running[scheme] = process
        deadline = time.monotonic() + 10
        while not is_listening(port):
            if not process.is_alive() or time.monotonic() > deadline:
                self.stop(scheme)
                log = (self.settings.logs / f"{scheme}.log").read_text()
                raise RuntimeError(f"the {scheme} server did not start:\n{log}")
            time.sleep(0.05)

    def stop(self, scheme: str) -> None:
        process = self.running.pop(scheme, None)
        if process is not None:
            process.kill()
            process.join()

    def stop_all(self) -> None:
        for scheme in SCHEMES:
            self.stop(scheme)


def issue_certificate(kind: str, fixture: Path) -> Path:
    import trustme

    # The CA may be trusted system-wide for a test, so its private key never reaches the disk.
    authority = trustme.CA(organization_name="Strata disposable fixture")
    (fixture / "ca").mkdir()
    authority.cert_pem.write_to_path(fixture / "ca/ca.pem")
    names = ["wrong-host.invalid"] if kind == "wrong-host" else ["localhost", ADDRESS]
    lifetime = datetime.timedelta(days=-1 if kind == "expired" else 30)
    leaf = authority.issue_cert(
        *names, not_after=datetime.datetime.now(datetime.timezone.utc) + lifetime
    )
    path = fixture / "server.pem"
    path.touch(mode=0o600)
    leaf.private_key_and_cert_chain_pem.write_to_path(path)
    return path


def make_sample_tree(root: Path) -> None:
    for folder in ("documents", "images", "nested/deeper"):
        (root / folder).mkdir(parents=True)
    (root / "readme.txt").write_text("hello from the disposable ftp and webdav fixture\n")
    (root / "documents/sample.json").write_text('{"fixture": true}\n')
    (root / "nested/deeper/leaf.txt").write_text("plain text\n")
    (root / "images/blob.bin").write_bytes(os.urandom(4096))


def summary(servers: Servers, kind: str, fixture: Path) -> str:
    settings = servers.settings
    addresses = "\n".join(
        f"  {scheme + ':':<17}{scheme}://{settings.user}@{ADDRESS}:{port}/"
        for scheme, port in servers.ports.items()
    )
    access = "read-only" if settings.read_only else "writable"
    return f"""\
Disposable FTP and WebDAV fixture is listening on {ADDRESS}

{addresses}
  Password:        {settings.password}
  Certificate:     {kind}
  CA certificate:  {fixture / "ca/ca.pem"}
  Served files:    {settings.root} ({access})
  Server logs:     {settings.logs}

Type "stop NAME" to drop a server and "start NAME" to bring it back, where NAME
is {", ".join(SCHEMES[:-1])} or {SCHEMES[-1]}. Press Ctrl-C to stop everything and delete the fixture."""


def follow_commands(servers: Servers) -> None:
    for line in sys.stdin:
        match line.split():
            case []:
                continue
            case ["stop", scheme] if scheme in SCHEMES:
                servers.stop(scheme)
                print(f"{scheme} stopped", flush=True)
            case ["start", scheme] if scheme in SCHEMES:
                try:
                    servers.start(scheme)
                    print(f"{scheme} started", flush=True)
                except RuntimeError as error:
                    print(error, file=sys.stderr)
            case _:
                print(f"Expected stop or start, then one of: {', '.join(SCHEMES)}", file=sys.stderr)


def port_number(text: str) -> int:
    last = 65535 - len(SCHEMES) + 1
    if not text.isdecimal() or not 1 <= int(text) <= last:
        raise argparse.ArgumentTypeError(f"must be between 1 and {last}")
    return int(text)


def existing_directory(text: str) -> Path:
    path = Path(text)
    if not path.is_dir():
        raise argparse.ArgumentTypeError(f"{text} is not a directory")
    return path.resolve()


def parse_arguments() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description=__doc__,
        epilog="Sign in as $STRATA_FTP_WEBDAV_USER with $STRATA_FTP_WEBDAV_PASSWORD, both "
        '"strata" by default.',
    )
    parser.add_argument(
        "--port",
        type=port_number,
        default=2121,
        help=f"first of {len(SCHEMES)} consecutive ports: {', '.join(SCHEMES)} (default 2121)",
    )
    parser.add_argument(
        "--root",
        type=existing_directory,
        help="directory to serve read-only (default: a writable sample tree)",
    )
    parser.add_argument(
        "--cert",
        choices=CERTIFICATES,
        default="valid",
        help="certificate for ftps and davs, signed by a CA made for this run: "
        + "; ".join(f"{kind} is {meaning}" for kind, meaning in CERTIFICATES.items()),
    )
    parser.add_argument("--keep", action="store_true", help="leave the fixture directory in place on exit")
    return parser.parse_args()


def main() -> int:
    arguments = parse_arguments()
    cleaning_up = False

    def stop_on_signal(number: int, _frame: object) -> None:
        # A closed terminal fails the read of standard input before its hang-up is handled, so
        # the signal can arrive once the cleanup has begun. It must not interrupt it.
        if not cleaning_up:
            sys.exit(128 + number)

    for stop in (signal.SIGTERM, signal.SIGHUP):
        # Under nohup the hang-up arrives ignored, and stays that way.
        if signal.getsignal(stop) != signal.SIG_IGN:
            signal.signal(stop, stop_on_signal)
    # pyftpdlib makes multiprocessing locks when imported. Forked servers unlink them at once;
    # Python 3.14's default start method reports each as leaked once its server is killed.
    multiprocessing.set_start_method("fork")
    fixture = Path(tempfile.mkdtemp(prefix="strata-ftp-webdav-"))
    servers = None
    try:
        root = arguments.root or fixture / "served"
        if arguments.root is None:
            make_sample_tree(root)
        settings = Settings(
            root=root,
            read_only=arguments.root is not None,
            user=os.environ.get("STRATA_FTP_WEBDAV_USER") or "strata",
            password=os.environ.get("STRATA_FTP_WEBDAV_PASSWORD") or "strata",
            certificate=issue_certificate(arguments.cert, fixture),
            logs=fixture,
        )
        servers = Servers(arguments.port, settings)
        for scheme in SCHEMES:
            servers.start(scheme)
        print(summary(servers, arguments.cert, fixture), flush=True)
        follow_commands(servers)
        # Standard input closed without Ctrl-C, as when run in the background.
        signal.pause()
    except KeyboardInterrupt:
        return 130
    except RuntimeError as error:
        print(error, file=sys.stderr)
        return 1
    finally:
        cleaning_up = True
        if servers is not None:
            servers.stop_all()
        if arguments.keep:
            print(f"Fixture kept at {fixture}", file=sys.stderr)
        else:
            shutil.rmtree(fixture, ignore_errors=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
