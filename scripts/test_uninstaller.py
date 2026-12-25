"""Focused tests for the standalone Bash uninstaller."""

import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

from test_installer import file_manager_binary


ROOT = pathlib.Path(__file__).resolve().parents[1]
UNINSTALLER = ROOT / "uninstall.sh"
BASH = shutil.which("bash")
DESKTOP_ID = "io.github.lgse.Strata.desktop"


class UninstallerFixture:
    def __init__(self, *, nautilus: bool = True):
        self.directory = tempfile.TemporaryDirectory(prefix="strata-uninstaller-")
        self.root = pathlib.Path(self.directory.name)
        self.home = self.root / "home"
        self.commands = self.root / "commands"
        self.calls = self.root / "calls"
        self.default_handler = self.root / "default-handler"
        self.home.mkdir()
        self.commands.mkdir()
        (self.root / "tmp").mkdir()
        for name in ("bash", "mktemp", "awk", "grep", "cut", "rm", "cat", "timeout", "dirname", "rmdir"):
            (self.commands / name).symlink_to(shutil.which(name))
        self.command(
            "xdg-mime",
            'printf "xdg-mime %s\\n" "$*" >> "$CALLS"\n'
            "case ${1:-} in\n"
            "  query)\n"
            '    handler=$(cat "$XDG_MIME_STATE" 2>/dev/null || true)\n'
            "    # Like xdg-utils, skip a handler whose program is gone.\n"
            f'    if [[ $handler == {DESKTOP_ID} && ! -x $HOME/.local/bin/strata ]]; then handler=; fi\n'
            '    printf "%s\\n" "$handler" ;;\n'
            '  default) printf "%s\\n" "$2" > "$XDG_MIME_STATE" ;;\n'
            "esac\n",
        )
        for name in ("gdbus", "update-desktop-database", "gtk-update-icon-cache"):
            self.command(name, f'printf "{name} %s\\n" "$*" >> "$CALLS"\n')
        if nautilus:
            self.command("nautilus", "exit 0\n")
        self.environment = os.environ.copy()
        for name in ("DISPLAY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "DBUS_STARTER_ADDRESS",
                     "STRATA_UNINSTALLER_TESTING", "LC_ALL", "LC_MESSAGES", "LANGUAGE"):
            self.environment.pop(name, None)
        self.environment.update({
            "HOME": str(self.home),
            "PATH": f"{self.commands}:{self.home / '.local/bin'}",
            "XDG_DATA_HOME": str(self.home / "data"),
            "XDG_CONFIG_HOME": str(self.home / "config"),
            "XDG_STATE_HOME": str(self.home / "state"),
            "XDG_CACHE_HOME": str(self.home / "cache"),
            "TMPDIR": str(self.root / "tmp"),
            "CALLS": str(self.calls),
            "XDG_MIME_STATE": str(self.default_handler),
            "LANG": "C.UTF-8",
            "TERM": "xterm-256color",
        })
        self.environment.pop("NO_COLOR", None)

    def command(self, name: str, body: str) -> None:
        path = self.commands / name
        path.write_text("#!/bin/bash\nset -euo pipefail\n" + body, encoding="utf-8")
        path.chmod(0o755)

    def install_binary(self, body: str | None = None) -> pathlib.Path:
        binary = self.home / ".local/bin/strata"
        binary.parent.mkdir(parents=True, exist_ok=True)
        binary.write_bytes(file_manager_binary(body))
        binary.chmod(0o755)
        return binary

    def add_portal(self) -> None:
        state = self.home / "data/strata/portal-install/state.toml"
        state.parent.mkdir(parents=True, exist_ok=True)
        state.write_text("[state]\n", encoding="utf-8")

    def add_udiskie(self) -> None:
        state = self.home / "data/strata/udiskie-install/state.toml"
        state.parent.mkdir(parents=True, exist_ok=True)
        state.write_text("[state]\n", encoding="utf-8")

    def add_desktop_files(self) -> None:
        for relative in (
            "data/applications/io.github.lgse.Strata.desktop",
            "data/icons/hicolor/scalable/apps/io.github.lgse.Strata.svg",
            "data/dbus-1/services/io.github.lgse.Strata.FileManager1.service",
        ):
            path = self.home / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("installed\n", encoding="utf-8")

    def add_bundled_plugins(self) -> pathlib.Path:
        plugins = self.home / ".local/share/strata/plugins"
        manifest = plugins / "strata.git-status/manifest.toml"
        manifest.parent.mkdir(parents=True, exist_ok=True)
        manifest.write_text('id = "strata.git-status"\n', encoding="utf-8")
        return plugins

    def add_bindings(self, suffix: str = "lua") -> pathlib.Path:
        prefix = "--" if suffix == "lua" else "#"
        path = self.home / f".config/hypr/bindings.{suffix}"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(
            "before\n\n"
            f"{prefix} strata-installer: file-manager start\n"
            "strata binding\n"
            f"{prefix} strata-installer: file-manager end\n\n"
            "after\n",
            encoding="utf-8",
        )
        return path

    def install_everything(self) -> None:
        self.install_binary()
        self.add_bundled_plugins()
        self.add_desktop_files()
        self.add_portal()
        self.add_udiskie()
        self.add_bindings()

    def run(self, *arguments: str, **kwargs) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [BASH, str(UNINSTALLER), *arguments],
            env=kwargs.pop("env", self.environment),
            check=False,
            capture_output=True,
            text=True,
            timeout=20,
            **kwargs,
        )

    def recorded_calls(self) -> list[str]:
        return self.calls.read_text().splitlines() if self.calls.exists() else []

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.directory.cleanup()


class UninstallerTests(unittest.TestCase):
    def test_uninstaller_has_valid_bash_syntax(self) -> None:
        result = subprocess.run(
            ["bash", "-n", str(UNINSTALLER)], capture_output=True, text=True, check=False
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_help_describes_every_option(self) -> None:
        with UninstallerFixture() as fixture:
            result = fixture.run("--help")
        self.assertEqual(result.returncode, 0, result.stderr)
        for option in ("--yes", "--dry-run", "--purge", "-h, --help"):
            self.assertIn(option, result.stdout)
        self.assertIn("Do not ask for confirmation", result.stdout)

    def test_messages_follow_the_system_locale(self) -> None:
        for locale, expected in (
            ("fr_FR.UTF-8", "Ne pas demander de confirmation"),
            ("pl_PL.UTF-8", "Nie pytaj o potwierdzenie"),
            ("sv_SE.UTF-8", "Fråga inte om bekräftelse"),
            ("cs_CZ.UTF-8", "Neptat se na potvrzení"),
            ("pt_BR.UTF-8", "Excluir também configurações, estado e caches do Strata"),
            ("pt_PT.UTF-8", "Eliminar também as definições, o estado e as caches do Strata"),
            ("nl_NL.UTF-8", "Niet om bevestiging vragen"),
            ("uk_UA.UTF-8", "Не запитувати підтвердження"),
        ):
            with self.subTest(locale=locale), UninstallerFixture() as fixture:
                environment = dict(fixture.environment, LANG=locale)
                result = fixture.run("--help", env=environment)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn(expected, result.stdout)

    def test_dry_run_changes_nothing(self) -> None:
        with UninstallerFixture() as fixture:
            fixture.install_everything()
            result = fixture.run("--dry-run")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("Uninstall plan", result.stdout)
            self.assertIn("Dry run: nothing was changed.", result.stdout)
            self.assertTrue((fixture.home / ".local/bin/strata").exists())
            plugins = fixture.home / ".local/share/strata/plugins"
            self.assertIn(f"Remove {plugins}", result.stdout)
            self.assertTrue((plugins / "strata.git-status/manifest.toml").exists())
            self.assertTrue((fixture.home / "data/applications" / DESKTOP_ID).exists())
            self.assertTrue((fixture.home / "data/strata/portal-install/state.toml").exists())
            self.assertFalse(any(call.startswith("xdg-mime default") for call in fixture.recorded_calls()))

    def test_uninstall_removes_files_and_reverts_integrations(self) -> None:
        with UninstallerFixture() as fixture:
            fixture.install_binary(
                'printf "%s %s\\n" "$0" "$*" >> "$CALLS"\n'
                "case $1 in\n"
                '  --uninstall-portal) rm -rf "$HOME/data/strata/portal-install" ;;\n'
                '  --uninstall-udiskie-unlock) rm -rf "$HOME/data/strata/udiskie-install" ;;\n'
                "esac\n"
            )
            fixture.add_bundled_plugins()
            fixture.add_desktop_files()
            fixture.add_portal()
            fixture.add_udiskie()
            fixture.add_bindings()
            binding = fixture.home / ".config/hypr/bindings.lua"
            inode = binding.stat().st_ino
            fixture.default_handler.write_text(DESKTOP_ID + "\n", encoding="utf-8")
            result = fixture.run("--yes")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            binary = fixture.home / ".local/bin/strata"
            self.assertFalse(binary.exists())
            for relative in (
                ".local/share/strata",
                "data/applications/io.github.lgse.Strata.desktop",
                "data/icons/hicolor/scalable/apps/io.github.lgse.Strata.svg",
                "data/dbus-1/services/io.github.lgse.Strata.FileManager1.service",
                "data/strata/portal-install/state.toml",
                "data/strata/udiskie-install/state.toml",
            ):
                self.assertFalse((fixture.home / relative).exists(), relative)
            self.assertEqual(binding.read_text(), "before\n\n\nafter\n")
            self.assertEqual(binding.stat().st_ino, inode)
            self.assertEqual(
                [call for call in fixture.recorded_calls() if call.startswith(str(fixture.root))],
                [
                    f"{binary} --uninstall-portal",
                    f"{binary} --uninstall-udiskie-unlock",
                ],
            )
            self.assertIn("xdg-mime default org.gnome.Nautilus.desktop inode/directory", fixture.recorded_calls())
            self.assertIn("Settings and user data were kept", result.stderr)
            self.assertIn("Strata was uninstalled.", result.stdout)

    def test_bundled_plugins_left_without_a_binary_are_removed_alone(self) -> None:
        with UninstallerFixture() as fixture:
            plugins = fixture.add_bundled_plugins()
            other = plugins.parent / "terminal/current/bin/strata"
            other.parent.mkdir(parents=True)
            other.write_text("another program\n", encoding="utf-8")
            result = fixture.run("--yes")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertFalse(plugins.exists())
            self.assertEqual(other.read_text(encoding="utf-8"), "another program\n")

    def test_integrations_are_left_alone_without_their_state(self) -> None:
        with UninstallerFixture() as fixture:
            fixture.install_binary()
            result = fixture.run("--yes")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertFalse(any("uninstall" in call for call in fixture.recorded_calls()))

    def test_uninstall_never_runs_or_removes_an_unrecognized_command(self) -> None:
        for kind in ("script", "symlink", "dangling"):
            with self.subTest(kind=kind), UninstallerFixture() as fixture:
                fixture.add_portal()
                fixture.add_desktop_files()
                binary = fixture.install_binary()
                other = binary.rename(fixture.root / "other")
                if kind == "script":
                    binary.write_text('#!/bin/bash\necho unexpected >> "$CALLS"\n')
                    binary.chmod(0o755)
                else:
                    binary.symlink_to(other)
                    if kind == "dangling":
                        other.unlink()
                result = fixture.run("--yes", "--purge")
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(str(binary), result.stderr)
                self.assertTrue(binary.exists() or binary.is_symlink())
                self.assertTrue((fixture.home / "data/applications" / DESKTOP_ID).exists())
                self.assertTrue((fixture.home / "data/strata/portal-install/state.toml").exists())
                self.assertEqual(fixture.recorded_calls(), [])

    def test_purge_only_removes_files_listed_in_the_plan(self) -> None:
        with UninstallerFixture() as fixture:
            owned = [
                "config/strata/settings.toml", "config/strata/plugins.toml",
                "data/strata/letter-bookmarks.json",
                "data/strata/file-manager-install/state.toml",
                "state/strata/folder-views.toml", "cache/strata/update-check.toml",
            ]
            # Plugins the user wrote are their files, not Strata's settings.
            other = [
                "config/strata/profiles/other.json", "config/strata/plugins/mine/init.luau",
                "data/strata/terminal/current/bin/strata",
                "state/strata/runtime/log", "cache/strata/other",
            ]
            for relative in owned + other:
                path = fixture.home / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("data")
            plan = fixture.run("--dry-run", "--purge")
            self.assertEqual(plan.returncode, 0, plan.stderr)
            for relative in owned:
                self.assertIn(relative, plan.stdout)
                self.assertTrue((fixture.home / relative).exists())
            result = fixture.run("--yes", "--purge")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            for relative in owned:
                self.assertFalse((fixture.home / relative).exists())
            self.assertFalse((fixture.home / "data/strata/file-manager-install").exists())
            for relative in other:
                self.assertNotIn(relative, plan.stdout)
                self.assertEqual((fixture.home / relative).read_text(), "data")
            again = fixture.run("--yes", "--purge")
            self.assertIn("Nothing from Strata is installed", again.stdout)

    def test_purge_does_not_follow_a_linked_strata_directory(self) -> None:
        with UninstallerFixture() as fixture:
            fixture.install_binary()
            config = fixture.home / "config"
            config.mkdir()
            (config / "strata").symlink_to(fixture.root)
            settings = fixture.root / "settings.toml"
            settings.write_text("other settings")
            result = fixture.run("--yes", "--purge")
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertTrue((config / "strata").is_symlink())
            self.assertEqual(settings.read_text(), "other settings")

    def test_package_managed_installs_are_refused(self) -> None:
        with UninstallerFixture() as fixture:
            package = fixture.root / "package"
            (package / "bin").mkdir(parents=True)
            (package / "share/strata").mkdir(parents=True)
            (package / "share/strata/install-source.toml").write_text("source = 'copr'\n", encoding="utf-8")
            managed = package / "bin/strata"
            managed.write_text("#!/bin/sh\n", encoding="utf-8")
            managed.chmod(0o755)
            fixture.install_binary()
            fixture.add_desktop_files()
            environment = dict(fixture.environment, PATH=f"{package / 'bin'}:{fixture.environment['PATH']}")
            result = fixture.run("--yes", env=environment)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("was installed by a package manager", result.stderr)
            self.assertTrue((fixture.home / ".local/bin/strata").exists())
            self.assertTrue((fixture.home / "data/applications" / DESKTOP_ID).exists())

    def test_ambiguous_keybind_markers_are_left_for_the_user(self) -> None:
        with UninstallerFixture() as fixture:
            fixture.install_binary()
            binding = fixture.home / ".config/hypr/bindings.lua"
            binding.parent.mkdir(parents=True)
            binding.write_text(
                "-- strata-installer: file-manager start\n"
                "-- strata-installer: file-manager end\n"
                "-- strata-installer: file-manager start\n"
                "-- strata-installer: file-manager end\n",
                encoding="utf-8",
            )
            result = fixture.run("--yes")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("Skipped the keybind block", result.stderr)
            self.assertEqual(len(binding.read_text().splitlines()), 4)

    def test_nothing_installed_is_reported_without_changes(self) -> None:
        with UninstallerFixture() as fixture:
            result = fixture.run("--yes")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("Nothing from Strata is installed", result.stdout)
            self.assertEqual(fixture.recorded_calls(), [])

    def test_confirmation_is_required_without_yes(self) -> None:
        with UninstallerFixture() as fixture:
            fixture.install_binary()
            result = fixture.run(stdin=subprocess.DEVNULL, start_new_session=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("rerun with --yes", result.stderr)
            self.assertTrue((fixture.home / ".local/bin/strata").exists())

    def test_failed_integration_keeps_the_binary_for_retrying(self) -> None:
        with UninstallerFixture() as fixture:
            fixture.install_binary('printf "cannot revert portal\\n" >&2\nexit 17\n')
            fixture.add_portal()
            fixture.add_desktop_files()
            result = fixture.run("--yes")
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("Could not revert", result.stderr)
            self.assertIn("cannot revert portal", result.stderr)
            self.assertTrue((fixture.home / ".local/bin/strata").exists())
            self.assertTrue((fixture.home / "data/applications" / DESKTOP_ID).exists())

    def test_folder_handler_is_reported_when_no_replacement_is_available(self) -> None:
        with UninstallerFixture(nautilus=False) as fixture:
            fixture.install_binary()
            fixture.default_handler.write_text(DESKTOP_ID + "\n", encoding="utf-8")
            result = fixture.run("--yes")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("still points to Strata", result.stderr)
            self.assertEqual(fixture.default_handler.read_text(), DESKTOP_ID + "\n")

    def test_unknown_option_fails_before_touching_anything(self) -> None:
        with UninstallerFixture() as fixture:
            fixture.install_binary()
            result = fixture.run("--bogus")
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("Unknown option: --bogus", result.stderr)
            self.assertTrue((fixture.home / ".local/bin/strata").exists())
            self.assertEqual(fixture.recorded_calls(), [])


if __name__ == "__main__":
    unittest.main()
