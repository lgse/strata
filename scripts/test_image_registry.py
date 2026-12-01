# SPDX-License-Identifier: MIT

from contextlib import redirect_stderr, redirect_stdout
import io
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import Mock, patch

from image_inputs import IMAGE_INPUTS, dependency_key
from image_registry import check_image_labels, main, references, resolve


class ImageRegistryTests(unittest.TestCase):
    def test_identity_tags_validation_and_dependency_key_sensitivity(self):
        refs = references("Example/Strata", "a" * 64, "b" * 64, 1001, 1001)
        self.assertTrue(all(r.startswith("ghcr.io/example/strata-test-image:") and r.endswith("-linux-amd64-1001-1001") and len(r.split(":")[-1]) <= 128 for r in refs.values()))
        self.assertIn("b" * 64, refs["build"])
        self.assertIn("a" * 64, refs["environment_image"])
        self.assertNotEqual(refs, references("Example/Strata", "a" * 64, "b" * 64, 1000, 1000))
        for repo, key in (("../strata", "a" * 64), ("example/strata;cmd", "a" * 64), ("example/strata", "latest")):
            with self.assertRaises(ValueError):
                references(repo, key, "b" * 64, 1001, 1001)

        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            files = (*IMAGE_INPUTS, "Cargo.toml", "Cargo.lock", ".dockerignore", "crates/ex/Cargo.toml", "crates/ex/tests/support/peer/Cargo.toml")
            for name in files:
                (root / name).parent.mkdir(parents=True, exist_ok=True)
                (root / name).write_text(name)
            orig = dependency_key(root)
            (root / "application.rs").write_text("changed")
            self.assertEqual(dependency_key(root), orig)
            for name in files:
                (root / name).write_text(name + "!")
                self.assertNotEqual(dependency_key(root), orig, name)
                (root / name).write_text(name)

    def test_resolve_label_verification_and_publisher_cli(self):
        manifest = {"digest": "sha256:" + "a" * 64, "manifests": [{"digest": "sha256:" + "b" * 64}]}
        with patch("image_registry.subprocess.run", return_value=Mock(returncode=0, stdout=json.dumps(manifest))) as run:
            self.assertEqual(resolve("ghcr.io/example/strata-test-image:inputs"), "ghcr.io/example/strata-test-image@sha256:" + "a" * 64)
        self.assertEqual(run.call_args.kwargs["timeout"], 20)
        self.assertNotIn("shell", run.call_args.kwargs)

        with patch("image_registry.subprocess.run", return_value=Mock(returncode=1)):
            self.assertIsNone(resolve("ghcr.io/example/build:missing"))
        for bad in ({}, [], {"digest": "latest"}, {"digest": "sha256:bad\ncache_from=other"}):
            with patch("image_registry.subprocess.run", return_value=Mock(returncode=0, stdout=json.dumps(bad))), self.assertRaises(ValueError):
                resolve("ghcr.io/example/build:bad")

        labels = {"org.strata.test.inputs": "a" * 64}
        good = {"os": "linux", "architecture": "amd64", "config": {"Labels": labels}}
        results = [Mock(returncode=0, stdout=json.dumps({"digest": "sha256:" + "b" * 64})), Mock(returncode=0, stdout=json.dumps({"linux/amd64": good}))]
        with patch("image_registry.subprocess.run", side_effect=results) as run:
            pinned = resolve("ghcr.io/example/build:inputs", expected_labels=labels)
        self.assertIn(pinned, run.call_args.args[0])
        check_image_labels(good, labels)
        check_image_labels({"linux/amd64": good}, labels)
        for bad in ([], {}, {**good, "architecture": "arm64"}, {**good, "config": {}}, {**good, "config": {"Labels": {"org.strata.test.inputs": "wrong"}}}):
            with self.assertRaises(ValueError):
                check_image_labels(bad, labels)

        for cmd, want_labels, side_eff in (
            ("environment", {"org.strata.test.inputs"}, None),
            ("build", {"org.strata.test.inputs", "org.strata.test.dependencies"}, None),
            ("build", None, subprocess.TimeoutExpired("inspect", 20)),
        ):
            out, err = io.StringIO(), io.StringIO()
            kw = {"side_effect": side_eff} if side_eff else {"return_value": None}
            with patch.dict("os.environ", {"GITHUB_REPOSITORY": "example/strata"}), patch("sys.argv", ["image_registry.py", cmd]), \
                 patch("image_registry.resolve", **kw) as lookup, redirect_stdout(out), redirect_stderr(err), self.assertRaises(SystemExit) as ex:
                main()
            self.assertEqual(ex.exception.code, 1)
            if want_labels:
                self.assertEqual(set(lookup.call_args.kwargs["expected_labels"]), want_labels)
                self.assertIn("unavailable anonymously", err.getvalue())


if __name__ == "__main__":
    unittest.main()
