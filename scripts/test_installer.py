"""Focused tests for the interactive Bash installer helpers."""

import fcntl
import http.server
import io
import json
import os
import pathlib
import pty
import select
import shutil
import signal
import struct
import subprocess
import sys
import tarfile
import tempfile
import termios
import threading
import time
import unittest

import sign_update_manifest as signing
from test_sign_update_manifest import test_key

ROOT = pathlib.Path(__file__).resolve().parents[1]
INSTALLER = ROOT / "install.sh"
BASH = shutil.which("bash")
SIGNED_FIXTURES = ROOT / "tests/fixtures/signed-update"
PRODUCTION_KEYS = json.loads((ROOT / "data/update-keys.json").read_text(encoding="utf-8"))
BASE_CMDS = (
    "bash", "uname", "getconf", "awk", "sort", "head", "install", "sed", "grep", "dirname", "mkdir",
    "cp", "rm", "tar", "gzip", "sha256sum", "mktemp", "sleep", "cat", "tee", "stty", "date", "tail", "wc", "openssl", "timeout",
)


def bash(script: str, *, env: dict[str, str] | None = None) -> subprocess.CompletedProcess[str]:
    test_env = {**os.environ, "STRATA_INSTALLER_TESTING": "1", **(env or {})}
    with tempfile.TemporaryDirectory() as d:
        inst = pathlib.Path(d) / "install.sh"
        inst.write_text(INSTALLER.read_text().replace("/usr/share/omarchy/version", f"{d}/system-version"))
        return subprocess.run([BASH, "-c", f'source "$2"; {script}', "bash", str(INSTALLER), str(inst)], check=False, capture_output=True, text=True, env=test_env)


class InstallerTerminal:
    def __init__(self, installer: pathlib.Path, env: dict[str, str], stdout: pathlib.Path | None = None, *, piped: bool = False):
        self.pid, self.master = pty.fork()
        if self.pid == 0:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 88, 0, 0))
            if stdout is not None:
                with stdout.open("w") as s:
                    os.dup2(s.fileno(), 1)
            args = [BASH, "-o", "pipefail", "-c", 'cat "$1" | bash', "bash", str(installer)] if piped else [BASH, str(installer)]
            os.execve(BASH, args, env)
        self.output, self.returncode = "", None

    def read(self, timeout: float = 0.1) -> None:
        if select.select([self.master], [], [], timeout)[0]:
            try:
                self.output += os.read(self.master, 65536).decode("utf-8", errors="replace")
            except OSError:
                pass
        if self.returncode is None:
            w, st = os.waitpid(self.pid, os.WNOHANG)
            if w:
                self.returncode = os.waitstatus_to_exitcode(st)

    def expect(self, text: str, timeout: float = 10) -> None:
        end = time.monotonic() + timeout
        while text not in self.output and time.monotonic() < end and self.returncode is None:
            self.read()
        if text not in self.output:
            raise AssertionError(f"Installer did not show {text!r}:\n{self.output}")

    def send(self, keys: bytes) -> None:
        os.write(self.master, keys)

    def finish(self, timeout: float = 15) -> int:
        end = time.monotonic() + timeout
        while self.returncode is None and time.monotonic() < end:
            self.read()
        if self.returncode is None:
            raise AssertionError(f"Installer did not exit:\n{self.output}")
        self.read(0)
        return self.returncode

    def close(self) -> None:
        if self.returncode is None:
            os.killpg(self.pid, signal.SIGKILL)
            os.waitpid(self.pid, 0)
        os.close(self.master)


class InstallerFixture:
    def __init__(self, *, omarchy: bool = False, release_files: dict[str, str | None] | None = None, signing_seed: int = 7):
        self.directory = tempfile.TemporaryDirectory(prefix="strata-installer-")
        self.root = pathlib.Path(self.directory.name)
        self.home, self.commands, self.calls, self.release = self.root / "home", self.root / "commands", self.root / "calls", self.root / "release"
        self.terminals = []
        for d in (self.home, self.commands, self.release, self.root / "tmp"):
            d.mkdir()
        (self.root / "runtime").mkdir(mode=0o700)
        for n in BASE_CMDS:
            (self.commands / n).symlink_to(shutil.which(n))
        distro = self.root / "os-release"
        distro.write_text('ID=manjaro\nID_LIKE=arch\nPRETTY_NAME="Manjaro Linux"\n', encoding="utf-8")
        self.key, self.public_key = test_key(self.root, 7)
        skey, spub = (self.key, self.public_key) if signing_seed == 7 else test_key(self.root, signing_seed)
        self.installer = self.root / "install.sh"
        self.installer.write_text(
            INSTALLER.read_text(encoding="utf-8").replace("/etc/os-release", str(distro))
            .replace("/usr/share/omarchy/version", str(self.root / "system-version")).replace(PRODUCTION_KEYS[0], self.public_key),
            encoding="utf-8",
        )
        self.environment = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "DBUS_STARTER_ADDRESS", "STRATA_INSTALLER_TESTING", "NO_COLOR")}
        self.environment.update({
            "HOME": str(self.home), "PATH": f"{self.commands}:{self.home / '.local/bin'}",
            "XDG_DATA_HOME": str(self.home / "data"), "XDG_CONFIG_HOME": str(self.home / "config"),
            "XDG_STATE_HOME": str(self.home / "state"), "XDG_RUNTIME_DIR": str(self.root / "runtime"),
            "TMPDIR": str(self.root / "tmp"), "CALLS": str(self.calls),
            "LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LANGUAGE": "", "TERM": "xterm-256color", "HYPRLAND_INSTANCE_SIGNATURE": "",
        })
        target = "aarch64" if subprocess.check_output(["uname", "-m"], text=True).strip() in ("aarch64", "arm64") else "x86_64"
        self.archive_name = f"strata-1.0.0-{target}-unknown-linux-gnu.tar.gz"
        archive = self.release / self.archive_name
        files = {
            "strata": '#!/bin/bash\nprintf "%s %s\\n" "$0" "$*" >> "$CALLS"\n', "portal/strata.portal": "[portal]\n",
            "udiskie/unlock": "supported\n", "io.github.lgse.Strata.svg": "<svg/>\n",
            **{n: (ROOT / "data" / n).read_text(encoding="utf-8") for n in ("io.github.lgse.Strata.desktop", "io.github.lgse.Strata.FileManager1.service")},
            **(release_files or {}),
        }
        with tarfile.open(archive, "w:gz") as bundle:
            for name, content in files.items():
                if content is None:
                    continue
                m = tarfile.TarInfo(f"{self.archive_name.removesuffix('.tar.gz')}/{name}")
                enc = content.encode()
                m.size, m.mode = len(enc), (0o755 if name == "strata" else 0o644)
                bundle.addfile(m, io.BytesIO(enc))
        other = "aarch64" if target == "x86_64" else "x86_64"
        (self.release / f"strata-1.0.0-{other}-unknown-linux-gnu.tar.gz").write_bytes(b"other\n")
        manifest = signing.manifest_bytes(self.release, "1.0.0", "b" * 40)
        (self.release / signing.MANIFEST_NAME).write_bytes(manifest)
        (self.release / signing.SIGNATURES_NAME).write_bytes(signing.sign_manifest(manifest, [skey], [spub]))
        self.environment.update({"FIXTURE_ARCHIVE": str(archive), "FIXTURE_RELEASE": str(self.release)})
        self.command("curl", 'output=""\nwhile (($#)); do case $1 in --output|-o) output=$2; shift 2 ;; --max-filesize|-w) shift 2 ;; -*) shift ;; *) url=$1; shift ;; esac; done\nprintf "curl %s\\n" "$url" >> "$CALLS"\ncase $url in */latest) printf "https://github.com/lgse/strata/releases/tag/v1.0.0" ;; *.tar.gz) cp "$FIXTURE_ARCHIVE" "$output" ;; *) [[ -f $FIXTURE_RELEASE/${url##*/} ]] || exit 22; cp "$FIXTURE_RELEASE/${url##*/}" "$output" ;; esac\n')
        self.command("pacman", 'if [[ $1 == -Q ]]; then [[ $2 != libxkbcommon && $2 != dcraw && $2 != gvfs-smb && $2 != xdg-desktop-portal ]]; else printf "pacman %s\\n" "$*" >> "$CALLS"; fi\n')
        self.command("sudo", 'printf "sudo %s\\n" "$*" >> "$CALLS"\n[[ ${1:-} != -n ]] || shift\nexec "$@"\n')
        self.command("xdg-mime", 'printf "xdg-mime %s\\n" "$*" >> "$CALLS"\n[[ $1 != query ]] || printf "io.github.lgse.Strata.desktop\\n"\n')
        for n in ("gdbus", "update-desktop-database", "gtk-update-icon-cache"):
            self.command(n, f'printf "{n} %s\\n" "$*" >> "$CALLS"\n')
        if omarchy:
            self.command("omarchy", "printf '4.0.4\\n'\n")

    def command(self, name: str, body: str) -> None:
        p = self.commands / name
        p.write_text("#!/bin/bash\nset -euo pipefail\n" + body, encoding="utf-8")
        p.chmod(0o755)

    def run(self, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run([BASH, str(self.installer), *args], env=self.environment, check=False, capture_output=True, text=True, timeout=20)

    def terminal(self, stdout: pathlib.Path | None = None, *, piped: bool = False) -> InstallerTerminal:
        t = InstallerTerminal(self.installer, self.environment, stdout, piped=piped)
        self.terminals.append(t)
        return t

    def recorded_calls(self) -> list[str]:
        return self.calls.read_text().splitlines() if self.calls.exists() else []

    def app_calls(self) -> list[str]:
        return [c for c in self.recorded_calls() if c.startswith(str(self.root))]

    def __enter__(self):
        return self

    def __exit__(self, *_):
        for t in self.terminals:
            t.close()
        self.directory.cleanup()


class InstallerTests(unittest.TestCase):
    def test_helpers_locales_args_defaults_and_omarchy(self) -> None:
        self.assertEqual(subprocess.run(["bash", "-n", str(INSTALLER)], capture_output=True, text=True).returncode, 0)
        pkgs = bash('printf "%s\\n" "${REQUIRED_PACKAGES[@]}"').stdout.splitlines()
        self.assertTrue("gvfs" in pkgs and "gvfs-smb" not in pkgs and "github-cli" not in pkgs)
        self.assertEqual(bash('printf "%s\\n" "${RELEASE_PUBLIC_KEYS[@]}"').stdout.split(), PRODUCTION_KEYS)
        nc = bash('setup_terminal; show_banner; info ok; warn w; die fail', env={"NO_COLOR": "1"})
        self.assertEqual(nc.returncode, 1)
        self.assertNotIn("\033", nc.stdout + nc.stderr)
        self.assertIn('sudo pacman -S --needed -- "$@" </dev/tty', INSTALLER.read_text(encoding="utf-8"))
        for ver, ok in (("2.39", True), ("2.40", True), ("2.38", False)):
            self.assertEqual(bash(f'version_at_least "{ver}" 2.39').returncode == 0, ok)
        with tempfile.TemporaryDirectory() as d:
            (pathlib.Path(d) / "sudo").write_text('#!/bin/sh\nprintf "%s\\n" "$@"\n')
            (pathlib.Path(d) / "sudo").chmod(0o755)
            self.assertEqual(bash("NON_INTERACTIVE=yes; run_pacman gvfs-smb", env={"PATH": f"{d}:{os.environ['PATH']}"}).stdout.splitlines(),
                             ["-n", "pacman", "-S", "--needed", "--noconfirm", "--", "gvfs-smb"])

        path = "/tmp/literal & %{version} [file]"
        for lang, loc, want in (("zz:fr", "C.UTF-8", f"Installer dans {path}"), ("fr", "C", f"Install to {path}"), ("ja", "C.UTF-8", f"インストール先: {path}"), ("zh-Hant-HK", "C.UTF-8", f"安裝到 {path}")):
            r = bash('text destination "path=$VALUE"', env={"LANGUAGE": lang, "LC_ALL": loc, "VALUE": path})
            self.assertEqual((r.returncode, r.stdout), (0, want))
        self.assertEqual(subprocess.run([sys.executable, str(ROOT / "scripts/installer_messages.py")], capture_output=True, text=True).returncode, 0)

        fmt = 'printf "%s %s %s %s %s %s %s %s %s" "$NON_INTERACTIVE" "$WITH_SMB" "$WITH_RAW" "$WITH_DESKTOP_ENTRY" "$WITH_FOLDER_ASSOCIATION" "$WITH_FILE_MANAGER" "$WITH_FILE_CHOOSER" "$WITH_OMARCHY_KEYBINDS" "$WITH_UDISKIE_UNLOCK"'
        for args, want in (
            ("--non-interactive", "yes ask ask ask ask ask ask ask ask"),
            ("--with-folder-association --with-raw", "yes ask yes yes yes yes ask ask ask"),
            ("--with-file-chooser", "yes ask ask ask ask ask yes ask ask"),
            ("--without-desktop-entry", "yes ask ask no no ask ask ask ask"),
            ("--without-file-manager", "yes ask ask ask no no ask ask ask"),
            ("--with-udiskie-unlock", "yes ask ask ask ask ask ask ask yes"),
            ("--without-udiskie-unlock", "yes ask ask ask ask ask ask ask no"),
        ):
            self.assertEqual(bash(f"parse_args {args}; {fmt}").stdout, want, args)
        self.assertIn("Unknown option", bash("parse_args --definitely-unknown").stderr)
        for arch, om, ud, want in (("no", "", False, "yes yes yes yes ask ask ask ask"), ("yes", "4", True, "yes yes yes yes yes yes yes yes")):
            r = bash(f'udiskie_on_path() {{ {"true" if ud else "false"}; }}; resolve_default_integrations {arch} "{om}"; printf "%s %s %s %s %s %s %s %s" "$WITH_DESKTOP_ENTRY" "$WITH_FOLDER_ASSOCIATION" "$WITH_FILE_MANAGER" "$WITH_FILE_CHOOSER" "$WITH_SMB" "$WITH_RAW" "$WITH_OMARCHY_KEYBINDS" "$WITH_UDISKIE_UNLOCK"')
            self.assertEqual(r.stdout, want)

        for txt, want in (("3.8.5", "3"), ("1:4.0.0-1", "4"), ("4.0.0.alpha", "4"), ("Omarchy 2.3.1", ""), ("dev (b280f130)", "")):
            r = bash(f'omarchy_major_from "{txt}"')
            self.assertEqual((r.returncode, r.stdout.strip()), (0 if want else 1, want))
        for fdir, want in (("omarchy3", "3"), ("omarchy4", "4"), ("omarchy-dev", "")):
            with tempfile.TemporaryDirectory() as h:
                self.assertEqual(bash("detect_omarchy_major", env={"HOME": h, "PATH": f"{ROOT / 'scripts/testdata' / fdir}:{os.environ['PATH']}"}).stdout.strip(), want)
        with tempfile.TemporaryDirectory() as h:
            v = pathlib.Path(h) / ".local/share/omarchy/version"
            v.parent.mkdir(parents=True)
            v.write_text("4.0.0.alpha\n")
            r = bash('BIN_PATH="$HOME/.local/bin/strata"; m=$(detect_omarchy_major); configure_omarchy_bindings "$m"; configure_omarchy_bindings "$m"',
                     env={"HOME": h, "HYPRLAND_INSTANCE_SIGNATURE": "", "PATH": f"{ROOT / 'scripts/testdata/omarchy-dev'}:{os.environ['PATH']}"})
            self.assertEqual(r.returncode, 0, r.stderr)
            body = (pathlib.Path(h) / ".config/hypr/bindings.lua").read_text()
            self.assertEqual(body.count("strata-installer: file-manager start"), 1)
            self.assertEqual(bash('BIN_PATH="$HOME/.local/bin/strata"; configure_omarchy_bindings 3; configure_omarchy_bindings 3', env={"HOME": h, "HYPRLAND_INSTANCE_SIGNATURE": ""}).returncode, 0)
            self.assertEqual((pathlib.Path(h) / ".config/hypr/bindings.conf").read_text().count("strata-installer: file-manager start"), 1)

    def test_release_signatures_artifacts_and_e2e_rejections(self) -> None:
        key = (SIGNED_FIXTURES / "public-key.hex").read_text().strip()
        manifest = (SIGNED_FIXTURES / signing.MANIFEST_NAME).read_bytes()
        sigs = (SIGNED_FIXTURES / signing.SIGNATURES_NAME).read_bytes()
        for name, k, m, s, ok in (
            ("fixture", key, manifest, sigs, True), ("rotation", f"{'f' * 64} {key}", manifest, sigs, True),
            ("tampered", key, manifest.replace(b"0.12.0", b"0.12.1"), sigs, False), ("reserialized", key, manifest.rstrip(b"\n"), sigs, False),
            ("untrusted", "f" * 64, manifest, sigs, False), ("non-canonical", key, manifest, json.dumps(json.loads(sigs), indent=2).encode(), False),
            ("empty", key, manifest, b'{"schema":1,"signatures":[]}\n', False),
        ):
            with self.subTest(name), tempfile.TemporaryDirectory() as d:
                pathlib.Path(d, "m").write_bytes(m)
                pathlib.Path(d, "s").write_bytes(s)
                r = bash('RELEASE_PUBLIC_KEYS=($KEYS); TEMP_DIR=$DIR; verify_release_signature "$DIR/m" "$DIR/s"', env={"KEYS": k, "DIR": d})
                self.assertEqual(r.returncode, 0 if ok else 1, r.stderr)
        mpath = str(SIGNED_FIXTURES / signing.MANIFEST_NAME)
        digest = "9e08fb7fa1ad03d91a140c2c89dc9be65ff0c4fecb7cc2bbc16f81e6bc7e556d 22"
        for ver, tgt, want in (("0.12.0", "x86_64-unknown-linux-gnu", digest), ("0.12.0", "aarch64-unknown-linux-gnu", digest),
                               ("0.12.1", "x86_64-unknown-linux-gnu", "does not describe"), ("0.12.0", "riscv64gc-unknown-linux-gnu", "does not list")):
            r = bash('read_signed_artifact "$M" "$V" "$T" "strata-$V-$T.tar.gz"; printf "%s %s" "$SIGNED_ARCHIVE_SHA256" "$SIGNED_ARCHIVE_SIZE"', env={"M": mpath, "V": ver, "T": tgt})
            self.assertEqual(r.returncode == 0, not want.startswith("does not"))
            self.assertIn(want, r.stderr if want.startswith("does not") else r.stdout)

        for mode, seed, msg in (
            ("untrusted", 8, "No trusted release key signed"), ("missing-manifest", 7, ""), ("missing-sigs", 7, ""),
            ("oversized", 7, "larger than 8192 bytes"), ("corrupt", 7, "the signed manifest expects"),
            ("truncated", 7, "the signed manifest expects"), ("no-openssl", 7, "Required command not found: openssl"),
        ):
            with self.subTest(mode=mode), InstallerFixture(signing_seed=seed) as fx:
                arc = pathlib.Path(fx.environment["FIXTURE_ARCHIVE"])
                if mode == "missing-manifest": (fx.release / signing.MANIFEST_NAME).unlink()
                elif mode == "missing-sigs": (fx.release / signing.SIGNATURES_NAME).unlink()
                elif mode == "oversized":
                    p = fx.release / signing.SIGNATURES_NAME
                    p.write_bytes(p.read_bytes() + b" " * 8192)
                elif mode == "corrupt":
                    raw = arc.read_bytes()
                    arc.write_bytes(raw[:-1] + bytes([raw[-1] ^ 1]))
                elif mode == "truncated": arc.write_bytes(arc.read_bytes()[:-1])
                elif mode == "no-openssl": (fx.commands / "openssl").unlink()
                r = fx.run("--non-interactive")
                self.assertNotEqual(r.returncode, 0)
                if msg: self.assertIn(msg, r.stderr)
                self.assertFalse((fx.home / ".local/bin/strata").exists())
                self.assertFalse(any(c.startswith("sudo") for c in fx.recorded_calls()))
                if mode not in ("corrupt", "truncated"):
                    self.assertFalse(any(c.endswith(".tar.gz") for c in fx.recorded_calls()))

    def test_file_manager_service_reload_timeout_and_guards(self) -> None:
        script = 'TEMP_DIR="$HOME/tmp"; mkdir -p "$TEMP_DIR"; BIN_PATH="$HOME/.local/bin/strata"; install_file_manager_service "$(dirname "$1")/data"; printf "ok\\n"'
        for st in (0, 1, None, "hang"):
            with self.subTest(st=st), tempfile.TemporaryDirectory() as home:
                root, cmds = pathlib.Path(home), pathlib.Path(home) / "cmds"
                cmds.mkdir()
                for n in ("mkdir", "dirname", "install", "sed", "grep", "head", "timeout", "sleep"):
                    (cmds / n).symlink_to(shutil.which(n))
                calls = root / "calls"
                if st is not None:
                    g = cmds / "gdbus"
                    g.write_text("#!/bin/sh\nexec sleep 20\n" if st == "hang" else f'#!/bin/sh\nprintf "%s\\n" "$@" > "$CALLS"\n[ -r "$XDG_DATA_HOME/dbus-1/services/io.github.lgse.Strata.FileManager1.service" ] || exit 91\nexit {st}\n')
                    g.chmod(0o755)
                t0 = time.monotonic()
                r = bash(script, env={"HOME": home, "XDG_DATA_HOME": f"{home}/data", "PATH": str(cmds), "CALLS": str(calls)})
                self.assertEqual((r.returncode, time.monotonic() - t0 < 15), (0, True), r.stderr)
                self.assertIn(f"Exec={home}/.local/bin/strata --gapplication-service", (root / "data/dbus-1/services/io.github.lgse.Strata.FileManager1.service").read_text())
                if st == 0:
                    self.assertIn("org.freedesktop.DBus.ReloadConfig", calls.read_text())
                    self.assertEqual(r.stderr, "")
                else:
                    self.assertIn("Log out and back in", r.stderr)
        with tempfile.TemporaryDirectory() as home:
            svc = pathlib.Path(home) / "data/dbus-1/services"
            svc.mkdir(parents=True)
            (svc / "other.service").write_text("[D-BUS Service]\nName=org.freedesktop.FileManager1\nExec=/usr/bin/other\n")
            r = bash('TEMP_DIR="$HOME/tmp"; mkdir -p "$TEMP_DIR"; BIN_PATH="$HOME/.local/bin/strata"; gdbus() { echo BAD >&2; }; install_file_manager_service "$(dirname "$1")/data"', env={"HOME": home, "XDG_DATA_HOME": f"{home}/data"})
            self.assertTrue(r.returncode != 0 and "Another per-user FileManager1 provider" in r.stderr and "BAD" not in r.stderr)
            r2 = bash('TEMP_DIR="$HOME/tmp"; mkdir -p "$TEMP_DIR"; BIN_PATH="$HOME/.local/bin/strata"; install() { [[ $1 == -Dm644 ]] && return 9 || command install "$@"; }; gdbus() { echo BAD >&2; }; install_file_manager_service "$(dirname "$1")/data"', env={"HOME": home, "XDG_DATA_HOME": f"{home}/data/other"})
            self.assertTrue(r2.returncode == 9 and "BAD" not in r2.stderr)

    def test_unattended_interactive_and_capability_flows(self) -> None:
        with InstallerFixture() as fx:
            home = fx.home / "with spaces"
            home.mkdir()
            fx.environment["HOME"] = str(home)
            r = fx.run("--non-interactive")
            self.assertEqual(r.returncode, 0, r.stderr)
            calls = fx.recorded_calls()
            dl = "https://github.com/lgse/strata/releases/download/v1.0.0"
            self.assertEqual([c for c in calls if c.startswith("curl")], [
                "curl https://github.com/lgse/strata/releases/latest", f"curl {dl}/{signing.MANIFEST_NAME}",
                f"curl {dl}/{signing.SIGNATURES_NAME}", f"curl {dl}/{fx.archive_name}",
            ])
            txns = [c for c in calls if c.startswith("pacman -S")]
            self.assertEqual(len(txns), 1)
            self.assertTrue(all(p in txns[0] for p in ("libxkbcommon", "gvfs-smb", "dcraw", "xdg-desktop-portal")))
            self.assertLess(calls.index(f"curl {dl}/{fx.archive_name}"), calls.index(txns[0]))
            self.assertEqual(fx.app_calls(), [f"{home}/.local/bin/strata --install-portal"])
            # Reinstall without consent refuses before downloading.
            fx.calls.unlink()
            (home / ".local/bin/strata").write_text("prev")
            self.assertNotEqual(fx.run("--non-interactive").returncode, 0)
            self.assertEqual((home / ".local/bin/strata").read_text(), "prev")
            self.assertEqual(fx.recorded_calls(), [])

        with InstallerFixture() as fx:
            r = fx.run("--without-desktop-entry", "--without-file-manager", "--without-file-chooser", "--without-smb", "--without-raw")
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertFalse((fx.home / "data/applications/io.github.lgse.Strata.desktop").exists())
            self.assertEqual(fx.app_calls(), [f"{fx.home}/.local/bin/strata --dismiss-portal-prompt"])
        with InstallerFixture() as fx:
            r = fx.run("--with-omarchy-keybinds")
            self.assertTrue(r.returncode != 0 and "requires Omarchy 3 or 4" in r.stderr and not fx.recorded_calls())

        # Piped recommended + Omarchy; custom deselections + no stray logs; dumb TERM; redirected; NO_COLOR; Escape.
        with InstallerFixture(omarchy=True) as fx:
            t = fx.terminal(piped=True)
            t.expect("Enter continue"); t.send(b"\r")
            self.assertEqual(t.finish(), 0, t.output)
            self.assertTrue((fx.home / ".config/hypr/bindings.lua").exists())
        with InstallerFixture() as fx:
            t = fx.terminal()
            t.expect("Enter continue"); t.send(b"\033[B\r"); t.expect("Space toggle")
            self.assertNotIn("Omarchy file-manager shortcuts", t.output)
            t.send(b" \033[B\033[B\033[B \033[B \r")
            self.assertEqual(t.finish(), 0, t.output)
            self.assertFalse((fx.home / "data/applications/io.github.lgse.Strata.desktop").exists())
            self.assertTrue((fx.home / "data/dbus-1/services/io.github.lgse.Strata.FileManager1.service").is_file())
            self.assertEqual(list((fx.root / "tmp").glob("*.log")), [])
        with InstallerFixture() as fx:
            fx.environment["TERM"] = "dumb"
            t = fx.terminal()
            t.expect("Choose [1]"); t.send(b"2\n"); t.expect("Toggle an option by number"); t.send(b"1\n\n")
            self.assertEqual(t.finish(), 0, t.output)
            self.assertNotIn("\033", t.output)
        with InstallerFixture() as fx:
            out = fx.root / "out"
            t = fx.terminal(stdout=out)
            t.expect("Customize installation"); t.send(b"\n")
            self.assertEqual(t.finish(), 0, t.output)
            self.assertNotIn("\033", out.read_text())
        with InstallerFixture() as fx:
            fx.environment["NO_COLOR"] = "1"
            t = fx.terminal()
            t.expect("Enter continue"); t.send(b"\r")
            self.assertEqual(t.finish(), 0, t.output)
            self.assertNotRegex(t.output, r"\x1b\[[0-9;]*m")
        with InstallerFixture() as fx:
            b = fx.home / ".local/bin/strata"
            b.parent.mkdir(parents=True); b.write_text("prev")
            t = fx.terminal()
            t.expect("Enter continue"); t.send(b"\033")
            self.assertEqual((t.finish(), b.read_text(), fx.recorded_calls()), (0, "prev", []))

        # Udiskie unlock & old release capability checks.
        for args, ud, marker, ok, want in (
            (("--with-udiskie-unlock",), True, True, True, ["--install-portal", "--install-udiskie-unlock"]),
            (("--without-udiskie-unlock",), True, True, True, ["--install-portal"]),
            (("--with-udiskie-unlock",), False, True, False, []),
            (("--with-udiskie-unlock",), True, False, False, []),
        ):
            with InstallerFixture(release_files={"udiskie/unlock": "supported\n" if marker else None, "strata": '#!/bin/bash\n# --install-udiskie-unlock\nprintf "%s %s\\n" "$0" "$*" >> "$CALLS"\n'}) as fx:
                if ud: fx.command("udiskie", "exit 0\n")
                r = fx.run(*args)
                self.assertEqual(r.returncode == 0, ok, r.stderr)
                self.assertEqual(fx.app_calls(), [f"{fx.home}/.local/bin/strata {a}" for a in want])
                if not ok: self.assertFalse(any(c.startswith("sudo") for c in fx.recorded_calls()))
        for args, ok in ((("--non-interactive",), True), (("--with-file-chooser",), False)):
            with InstallerFixture(release_files={"portal/strata.portal": None}) as fx:
                r = fx.run(*args)
                self.assertEqual((r.returncode == 0, fx.app_calls(), (fx.home / ".local/bin/strata").exists()), (ok, [], ok))

    def test_download_progress_sigint_logging_and_password_redaction(self) -> None:
        with InstallerFixture() as fx:
            body = pathlib.Path(fx.environment["FIXTURE_ARCHIVE"]).read_bytes()
            class H(http.server.BaseHTTPRequestHandler):
                def do_GET(self):
                    self.send_response(200); self.send_header("Content-Length", str(len(body))); self.end_headers()
                    for i in range(0, len(body), max(1, len(body) // 40)):
                        self.wfile.write(body[i:i + max(1, len(body) // 40)]); self.wfile.flush(); time.sleep(0.03)
                def log_message(self, *_): pass
            with http.server.ThreadingHTTPServer(("127.0.0.1", 0), H) as srv:
                w = threading.Thread(target=srv.serve_forever, daemon=True)
                fx.environment.update({"REAL_CURL": shutil.which("curl"), "DOWNLOAD_URL": f"http://127.0.0.1:{srv.server_port}/a"})
                c = fx.commands / "curl"
                c.write_text(c.read_text().replace('*.tar.gz) cp "$FIXTURE_ARCHIVE" "$output" ;;', '*.tar.gz) exec "$REAL_CURL" --noproxy "*" --fail --progress-bar --output "$output" "$DOWNLOAD_URL" ;;'))
                t = fx.terminal(); w.start()
                try:
                    t.expect("Enter continue"); t.send(b"\r"); t.expect("%")
                    self.assertFalse((fx.home / ".local/bin/strata").exists())
                    self.assertEqual(t.finish(), 0, t.output)
                    self.assertTrue((fx.home / ".local/bin/strata").is_file())
                finally:
                    srv.shutdown(); w.join(timeout=5)

        with InstallerFixture() as fx:
            pf = fx.root / "dl-pid"
            fx.environment["DOWNLOAD_PID"] = str(pf)
            c = fx.commands / "curl"
            c.write_text(c.read_text().replace('*.tar.gz) cp "$FIXTURE_ARCHIVE" "$output" ;;', '*.tar.gz) printf "%s" "$$" > "$DOWNLOAD_PID"; exec sleep 30 ;;'))
            t = fx.terminal(); t.expect("Enter continue"); t.send(b"\r"); t.expect("Download Strata 1.0.0")
            end = time.monotonic() + 3
            while not pf.exists() and time.monotonic() < end: t.read()
            self.assertTrue(pf.exists()); t.send(b"\x03")
            self.assertEqual(t.finish(), 130, t.output)
            with self.assertRaises(ProcessLookupError): os.kill(int(pf.read_text()), 0)
            self.assertFalse((fx.home / ".local/bin/strata").exists())

        for flag, code, xdg in (("--with-folder-association", 17, "exit 17\n"), ("--with-file-chooser", 1, None)):
            with InstallerFixture(release_files={"strata": '#!/bin/bash\nprintf "fail\\n" >&2\nexit 17\n'}) as fx:
                if xdg: fx.command("xdg-mime", xdg)
                r = fx.run(flag)
                self.assertEqual(r.returncode, code, r.stderr)
                self.assertIn("Strata is installed, but setup did not finish.", r.stderr)
        with InstallerFixture(release_files={"strata": '#!/bin/bash\nprintf "notice out\\n"\nprintf "notice err\\n" >&2\n'}) as fx:
            r = fx.run("--with-file-chooser")
            self.assertTrue(r.returncode == 0 and "Installed — review setup details" in r.stdout)
            log = next((fx.root / "tmp").glob("*.log")).read_text()
            self.assertTrue("notice out" in log and "notice err" in log)

        # Password redaction: prompts preserved in log, sudo password never recorded in log or terminal output.
        with InstallerFixture() as fx:
            fx.command("sudo", 'printf "Fixture sudo password: " >/dev/tty\nIFS= read -rs pw </dev/tty\n[[ $pw == fixture-secret ]] || exit 19\nexec "$@"\n')
            fx.command("pacman", '[[ $1 == -Q ]] && exit 1\nprintf "Proceed with fixture packages? [Y/n] "\nIFS= read -r ans\n[[ $ans == n ]] || exit 18\nprintf "fixture package operation cancelled\\n" >&2\nexit 23\n')
            t = fx.terminal(piped=True)
            t.expect("Enter continue"); t.send(b"\r")
            t.expect("Fixture sudo password:"); t.send(b"fixture-secret\n")
            t.expect("Proceed with fixture packages?"); t.send(b"n\n")
            self.assertEqual(t.finish(), 23, t.output)
            log = next((fx.root / "tmp").glob("*.log")).read_text()
            self.assertIn("Proceed with fixture packages?", log)
            self.assertIn("fixture package operation cancelled", log)
            self.assertNotIn("fixture-secret", log + t.output)
            self.assertFalse((fx.home / ".local/bin/strata").exists())


if __name__ == "__main__":
    unittest.main()
