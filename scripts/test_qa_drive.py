# SPDX-License-Identifier: MIT

"""Drift checks between tests/qa.rs and scripts/qa-drive.{sh,py}, plus prefs/screenshot validation."""

import io
import os
import re
import tempfile
import tomllib
import unittest
from pathlib import Path
from unittest import mock

import qa_drive

REPOSITORY = Path(__file__).resolve().parent.parent
RUNNER = (REPOSITORY / "tests/qa.rs").read_text(encoding="utf-8")
DRIVE = (REPOSITORY / "scripts/qa-drive.sh").read_text(encoding="utf-8")
SEED = (REPOSITORY / "scripts/qa_drive.py").read_text(encoding="utf-8")
SAVED = (
    'browser_mode = "columns"\nlist_column_order = [\n    "name",\n    "size",\n]\nshow_hidden = false\n\n'
    '[keymap.default]\ncopy = ["ctrl+c"]\n\n[folder_customization."/tmp/fixture/pictures"]\nicon = "camera"\n'
)


class QaDriveTests(unittest.TestCase):
    def test_qa_drive_matches_runner_constants_and_seeding(self):
        for const, var in (("QA_ENVIRONMENT", "qa_environment"), ("XDG_DIRECTORIES", "xdg_directories")):
            m = re.search(rf"^const {const}: \[\(&str, &str\); \d+\] = \[(.*?)\];", RUNNER, re.M | re.S)
            dm = re.search(rf"^{var}=\((.*?)\)$", DRIVE, re.M)
            self.assertEqual(dm.group(1).split(), [f"{k}={v}" for k, v in re.findall(r'\("([^"]*)", "([^"]*)"\)', m.group(1))])
        self.assertEqual(re.search(r"^no_session_bus=(\S+)$", DRIVE, re.M).group(1), re.search(r'launch\s*\.runtime\s*\.join\("([^"]+)"\)', RUNNER).group(1))
        self.assertEqual(
            re.search(r"^session_bus_config='(.*?)'$", DRIVE, re.M | re.S).group(1),
            re.search(r'^const SESSION_BUS_CONFIG: &str = r#"(.*?)"#;', RUNNER, re.M | re.S).group(1),
        )
        for const in ("LAUNCH_TIMEOUT", "COMMAND_TIMEOUT", "WAIT_MARGIN", "EXIT_TIMEOUT", "TERMINATE_GRACE"):
            self.assertEqual(
                int(re.search(rf"^{const.lower()}=(\S+)$", DRIVE, re.M).group(1)),
                int(re.search(rf"^const {const}: Duration = Duration::from_secs\((\d+)\);", RUNNER, re.M).group(1)),
            )
        self.assertEqual(re.search(r"^fixture_prefix=(\S+)$", DRIVE, re.M).group(1), re.search(r'None => fixture\.prefix\("([^"]+)"\)', RUNNER).group(1))
        for runner, drive in (
            ('writeln!(output, "{key} = {}", render_value(value))', 'f"{key} = {toml(value)}\\n"'),
            ('fs::write(strata.join(&manifest.portal_offer_marker), "1\\n")', 'file.write("1\\n")'),
            ("from_mode(0o755)", "os.chmod(path, 0o755)"),
            ("from_mode(0o644)", "os.chmod(path, 0o644)"),
            (".current_dir(launch.fixture)", '--chdir="$(cat "$session/fixture")"'),
            ('.env("STRATA_INPUT_LOG"', "STRATA_INPUT_LOG="),
            (".env(SHADER_CACHE_VARIABLE", "MESA_SHADER_CACHE_DIR="),
        ):
            self.assertIn(runner, RUNNER)
            self.assertIn(drive, DRIVE + SEED)

    def test_preferences_merge_roundtrip_and_cli_validation(self):
        merged = tomllib.loads(qa_drive.merge(SAVED, [
            ("list_column_order", ["size", "name"]),
            ("keymap", {"default": {"copy": ["ctrl+shift+c"]}, "vim": {"left": ["h"]}}),
            ("text_size", "large"),
        ]))
        self.assertEqual(merged["list_column_order"], ["size", "name"])
        self.assertEqual(merged["keymap"], {"default": {"copy": ["ctrl+shift+c"]}, "vim": {"left": ["h"]}})
        self.assertEqual(merged["folder_customization"], {"/tmp/fixture/pictures": {"icon": "camera"}})
        self.assertEqual(merged["text_size"], "large")
        self.assertNotIn("text_size", merged["keymap"]["default"])
        with self.assertRaises(qa_drive.PreferenceError):
            qa_drive.merge("list_column_order = [\n", [("show_hidden", True)])

        for val in (True, 7, 1.5, 'q " \\', "a\nb\tc\x7f\x01", "Ünïcode 名前", [], ["a", 2, [False]], {}, {"needs quotes": 1}, [{"name": "a"}]):
            self.assertEqual(tomllib.loads(f"k = {qa_drive.toml(val)}\n")["k"], val)
            self.assertEqual(tomllib.loads(qa_drive.dumps({"k": val}))["k"], val)
        self.assertEqual(
            list(qa_drive.parse_prefs('n=1\nt=large\nk={"a":[1]}\nl=a=b\n')),
            [("n", 1), ("t", "large"), ("k", {"a": [1]}), ("l", "a=b")],
        )
        for bad in ("show_hidden=null", "show_hidden", "=true", "show hidden=true", "a.b=1"):
            with self.assertRaises(qa_drive.PreferenceError):
                list(qa_drive.parse_prefs(bad))

        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "settings.toml"
            p.write_text(SAVED, encoding="utf-8")
            for prefs, code in (("show_hidden=null\ntext_size=large", 1), ('list_column_order=["size"]', 0)):
                with mock.patch.dict(os.environ, {"QA_DRIVE_PREFS": prefs}), mock.patch("sys.stderr", io.StringIO()):
                    self.assertEqual((qa_drive.main(["check"]), qa_drive.main(["prefs", str(p)])), (code, code))
            s = tomllib.loads(p.read_text(encoding="utf-8"))
            self.assertEqual(s["list_column_order"], ["size"])
            self.assertNotIn("text_size", s)

    def test_screenshot_args_auto_number_scale_and_safety_rejections(self):
        with tempfile.TemporaryDirectory() as outer:
            shots = Path(outer) / "screenshots"
            shots.mkdir()
            self.assertEqual(qa_drive.parse_screenshot_args(str(shots), []), ("shot-001.png", {"snap": f"{shots}/shot-001.png"}))
            (shots / "shot-004.png").write_bytes(b"")
            self.assertEqual(qa_drive.parse_screenshot_args(str(shots), ["--scale", "2"]), ("shot-005.png", {"snap": {"path": f"{shots}/shot-005.png", "scale": 2.0}}))
            for args in (["view.png", "--scale", "1.5"], ["--scale", "1.5", "view.png"]):
                self.assertEqual(qa_drive.parse_screenshot_args(str(shots), args), ("view.png", {"snap": {"path": f"{shots}/view.png", "scale": 1.5}}))
            outside = Path(outer) / "outside.png"
            outside.write_bytes(b"")
            (shots / "link.png").symlink_to(outside)
            for bad in (
                ["../escape.png"], ["/tmp/abs.png"], ["sub/view.png"], ["view.jpg"], [".png"], [".hidden.png"],
                ["a\nb.png"], ["a\x00b.png"], ["link.png"], ["--scale"], ["--scale", "0"], ["--scale", "-2"],
                ["--scale", "9"], ["--scale", "nan"], ["--scale", "1", "--scale", "2"], ["--unknown"], ["a.png", "b.png"],
            ):
                with self.subTest(bad=bad), self.assertRaises(qa_drive.PreferenceError):
                    qa_drive.parse_screenshot_args(str(shots), bad)


if __name__ == "__main__":
    unittest.main()
