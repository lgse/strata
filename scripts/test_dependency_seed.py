# SPDX-License-Identifier: MIT

import contextlib
import hashlib
import io
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import dependency_seed
from dependency_seed import Cache, seed_cache

LOCK = "version = 4\n"
BUILT = 1_600_000_000


class SeedTests(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.root = Path(d.name)
        self.seed, self.qa, self.lock = self.root / "image", self.root / "workspace/target/qa-container", self.root / "workspace/Cargo.lock"
        self.write(self.lock, LOCK)
        for name in ("cargo/registry/cache/serde.crate", "cargo/registry/src/serde/lib.rs", "cargo/git/db/rune", "cargo/.global-cache", "build/debug/deps/libserde.rlib"):
            self.write(self.seed / name, name)
            os.utime(self.seed / name, (BUILT, BUILT))
        self.write(self.seed / "cache-path", f"{self.qa}\n")
        self.write(self.seed / "lock.sha256", hashlib.sha256(LOCK.encode()).hexdigest() + "\n")
        self.said = []

    @staticmethod
    def write(path, text):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def cache(self, directory=None):
        d = directory or self.qa
        return Cache(d / "cargo", d / "build")

    def files(self, d):
        return sorted(str(p.relative_to(d)) for p in d.rglob("*") if p.is_file())

    def test_empty_reused_other_path_and_non_empty_target(self):
        self.cache().home.mkdir(parents=True)
        seed_cache(self.seed, self.cache(), self.lock, self.said.append)
        self.assertEqual((self.qa / "build/debug/deps/libserde.rlib").stat().st_mtime, BUILT)
        self.assertIn("copied the fetched and the compiled crates", self.said[0])
        self.assertEqual([p.name for p in self.qa.iterdir() if "seeding" in p.name], [])

        # Already-used cache (registry or git) is untouched.
        for fetched in ("cargo/registry/cache/mine.crate", "cargo/git/db/mine"):
            with tempfile.TemporaryDirectory() as d:
                c = self.cache(Path(d) / "target/qa-container")
                self.write(c.home.parent / fetched, "mine")
                self.write(c.target / "debug/deps/libmine.rlib", "mine")
                chosen = seed_cache(self.seed, c, self.lock, self.said.append)
                self.assertEqual((chosen.sources, chosen.builds), (False, False))
                self.assertEqual(self.files(c.home.parent), sorted([fetched, "build/debug/deps/libmine.rlib"]))

        # Different path copies sources only; non-empty target keeps existing builds.
        other = self.root / "workspace/target/quality-container"
        seed_cache(self.seed, self.cache(other), self.lock, self.said.append)
        self.assertNotIn("build/debug/deps/libserde.rlib", self.files(other))
        non_empty = self.root / "workspace/target/kept"
        self.write(self.seed / "cache-path", f"{non_empty}\n")
        self.write(non_empty / "build/debug/deps/libmine.rlib", "mine")
        seed_cache(self.seed, self.cache(non_empty), self.lock, self.said.append)
        self.assertEqual(self.files(non_empty / "build"), ["debug/deps/libmine.rlib"])
        self.assertTrue((non_empty / "cargo/registry/cache/serde.crate").is_file())

    def test_lockfile_drift_missing_seed_and_interrupted_copy_recovery(self):
        self.write(self.lock, LOCK + '[[package]]\nname = "new"\n')
        seed_cache(self.seed, self.cache(), self.lock, self.said.append)
        self.assertIn("WARNING: Cargo.lock has moved past the image.", self.said[0])
        (self.seed / "lock.sha256").unlink()
        self.said.clear()
        seed_cache(self.seed, self.cache(self.root / "elsewhere"), self.lock, self.said.append)
        self.assertIn("WARNING", self.said[0])

        self.said.clear()
        chosen = seed_cache(self.root / "no-image", self.cache(self.root / "empty"), self.lock, self.said.append)
        self.assertEqual((chosen.sources, chosen.builds), (False, False))
        self.assertIn("holds none", self.said[0])

        rec = self.root / "rec/target/qa-container"
        self.write(self.seed / "cache-path", f"{rec}\n")
        self.write(rec / "cargo.seeding/registry/cache/half.crate", "half")
        dependency_seed.seed_builds(self.seed, self.cache(rec))
        seed_cache(self.seed, self.cache(rec), self.lock, self.said.append)
        self.assertNotIn("half", " ".join(self.files(rec)))
        self.assertTrue(self.cache(rec).fetched())

    def test_cli_validation_copy_failure_cleanup_and_script_ordering(self):
        err = io.StringIO()
        with patch.dict(os.environ, {"CARGO_HOME": "/x"}, clear=True), contextlib.redirect_stderr(err):
            self.assertEqual(dependency_seed.main(), 2)
        self.assertIn("CARGO_TARGET_DIR", err.getvalue())

        (self.root / "fail-img/cargo/registry").mkdir(parents=True)
        cache = Cache(self.root / "fail-cache/cargo", self.root / "fail-cache/build")
        def fail_cp(cmd, **_):
            Path(cmd[-1]).mkdir(parents=True)
            raise subprocess.CalledProcessError(1, cmd)
        err = io.StringIO()
        with patch.dict(os.environ, {"CARGO_HOME": str(cache.home), "CARGO_TARGET_DIR": str(cache.target), "PATH": os.environ["PATH"]}, clear=True), \
             patch("dependency_seed.SEED", self.root / "fail-img"), \
             patch("dependency_seed.subprocess.run", side_effect=fail_cp), contextlib.redirect_stderr(err):
            self.assertEqual(dependency_seed.main(), 0)
        self.assertEqual([p.name for p in (self.root / "fail-cache").iterdir()], [])

        scripts = Path(__file__).resolve().parent
        for name in ("qa.sh", "qa-drive.sh", "quality.sh"):
            text = (scripts / name).read_text(encoding="utf-8")
            self.assertLess(text.index("dependency_seed.py"), re.search(r"\bcargo (?:test|build|clippy) ", text).start())
        self.assertIn("fmt:*|test:shard) ;;", (scripts / "quality.sh").read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
