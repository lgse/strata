# SPDX-License-Identifier: MIT

from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import integration_tests  # noqa: E402

MANIFEST = 'schema_version = 1\nid = "{id}"\nname = "X"\ndescription = "Y"\ncategory = "other"\nmaintainer = "octocat"\nruntime = "{rt}"\nentry = "provider.py"\n'


def add_integration(root: Path, id: str, *, passing: bool = True) -> Path:
    d = root / id
    (d / "tests").mkdir(parents=True)
    (d / "catalog.toml").write_text(MANIFEST.format(id=id, rt=sys.executable))
    (d / "provider.py").write_text("print('hi')\n")
    (d / "tests/test_provider.py").write_text(f"import unittest\nclass T(unittest.TestCase):\n    def test_it(self): {'pass' if passing else 'self.fail()'}\n")
    return d


class IntegrationTestsTest(unittest.TestCase):
    def test_discovery_execution_compile_only_and_empty_catalog(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self.assertEqual(integration_tests.main(["--root", str(root / "none")]), 0)
            add_integration(root, "alpha")
            (root / "alpha/tests/apt-packages.txt").write_text("python3-gi\n# comment\ndbus-daemon\n")
            add_integration(root, "_template", passing=False)
            (root / ".hidden").mkdir()
            self.assertEqual([p.name for p in integration_tests.integration_directories(root)], ["alpha"])
            self.assertEqual(integration_tests.apt_packages(root), ["python3-gi", "dbus-daemon"])
            self.assertEqual(integration_tests.main(["--root", str(root)]), 0)

            gamma = add_integration(root, "gamma")
            (gamma / "tests/test_provider.py").unlink()
            (gamma / "tests").rmdir()
            self.assertEqual(integration_tests.main(["--root", str(root)]), 0)
            (gamma / "provider.py").write_text("def broken(:\n")
            self.assertEqual(integration_tests.main(["--root", str(root)]), 1)
            (gamma / "provider.py").write_text("print('ok')\n")
            add_integration(root, "beta", passing=False)
            self.assertEqual(integration_tests.main(["--root", str(root)]), 1)


if __name__ == "__main__":
    unittest.main()
