# SPDX-License-Identifier: MIT

import importlib.util
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

SPEC = importlib.util.spec_from_file_location("headless_runner", Path(__file__).with_name("test-headless.py"))
RUNNER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(RUNNER)


class HeadlessRunnerTests(unittest.TestCase):
    def test_check_script_disables_both_desktop_backends(self):
        with tempfile.TemporaryDirectory() as d:
            tools = Path(d)
            (tools / "cargo").write_text(
                '#!/bin/sh\n[ "$1" = test ] || exit 0\n[ -z "${DISPLAY+x}" ] || exit 1\n'
                '[ "$WAYLAND_DISPLAY" = strata-test-no-wayland ] && [ -z "${WAYLAND_SOCKET+x}" ] || exit 1\n'
            )
            (tools / "cargo").chmod(0o755)
            for name in ("cargo-deny", "typos"):
                (tools / name).write_text("#!/bin/sh\nexit 0\n")
                (tools / name).chmod(0o755)
            res = subprocess.run(
                ["bash", str(Path(__file__).with_name("check.sh"))], cwd=d,
                env={**os.environ, "PATH": f"{d}:/usr/bin:/bin", "DISPLAY": ":0", "WAYLAND_DISPLAY": "wayland-1", "WAYLAND_SOCKET": "7"},
                capture_output=True, text=True,
            )
            self.assertEqual(res.returncode, 0, res.stderr)

    def test_naming_a_package_or_target_builds_only_that(self):
        for arguments, scope in (
            ("", "--workspace --all-targets"),
            ("services::operations --no-run", "--workspace --all-targets"),
            ("-p strata-fs", "--all-targets"),
            ("--package=strata-fs --test=window", ""),
            ("-p strata-app --lib i18n::", ""),
            ("--lib", "--workspace"),
            ("i18n:: -- -p --lib", "--workspace --all-targets"),
        ):
            with self.subTest(arguments):
                self.assertEqual(RUNNER.default_scope(arguments.split()), scope.split())

    def test_headless_isolation_and_test_tmpdir_validation(self):
        def run(inherited):
            with tempfile.TemporaryDirectory() as home_root:
                home, child = Mock(root=Path(home_root), variables=lambda: {"HOME": "/private/home"}), Mock(wait=lambda: 0)
                with patch.dict(os.environ, {"PATH": "/usr/bin", **inherited}, clear=True), \
                     patch.object(RUNNER, "TestEnvironment", return_value=home), \
                     patch.object(RUNNER.subprocess, "Popen", return_value=child) as spawn, \
                     patch.object(RUNNER, "terminate") as term, patch.object(RUNNER.sys, "argv", ["test-headless.py"]):
                    self.assertEqual(RUNNER.main(), 0)
                term.assert_called_once_with(child)
                home.cleanup.assert_called_once()
                return spawn.call_args.kwargs["env"]

        env = run({"DISPLAY": ":0", "WAYLAND_DISPLAY": "wayland-1", "DBUS_SESSION_BUS_ADDRESS": "unix:path=/desktop/bus", "GTK_MODULES": "x", "TMPDIR": "/desktop/tmp", "STRATA_TEST_TMPDIR": ""})
        self.assertNotIn("DISPLAY", env)
        self.assertNotIn("GTK_MODULES", env)
        self.assertNotIn("TMPDIR", env)
        self.assertEqual((env["HOME"], env["WAYLAND_DISPLAY"], env["DBUS_SESSION_BUS_ADDRESS"], env["GIO_USE_VFS"], env["NO_AT_BRIDGE"]),
                         ("/private/home", "strata-test-no-wayland", "unix:path=/nonexistent/strata-test-no-bus", "local", "1"))
        self.assertEqual(run({"TMPDIR": "/desktop/tmp", "STRATA_TEST_TMPDIR": "/mnt/lab/tmp"})["TMPDIR"], "/mnt/lab/tmp")
        with patch.dict(os.environ, {"STRATA_TEST_TMPDIR": "lab/tmp"}), patch.object(RUNNER, "TestEnvironment") as home, \
             patch.object(RUNNER.subprocess, "Popen") as spawn, self.assertRaisesRegex(SystemExit, "absolute path"):
            RUNNER.main()
        home.assert_not_called()
        spawn.assert_not_called()
