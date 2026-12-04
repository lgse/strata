# SPDX-License-Identifier: MIT

import json
import re
import subprocess
import tempfile
import unittest
from pathlib import Path

import qa_mutation
from qa_mutation import Mutation, PatchTarget, baseline_verdict, chosen_patches, mutated_verdict, parse_qa_log

REPOSITORY = Path(__file__).resolve().parents[1]


class QaMutationTests(unittest.TestCase):
    def test_log_parsing_and_verdicts(self):
        parsed = parse_qa_log("\n".join([
            "RUN copy/columns", "RUN copy/icons", "RUN copy/list", "RUN copy/list-ru", "RUN other/columns",
            "PASS copy/columns", "copy/icons failed:", "  line 4: timed out",
            "copy/list could not run:", "KNOWN BUG other/columns still fails as expected (#1)",
        ]))
        self.assertEqual(parsed, {"copy/columns": "pass", "copy/icons": "fail", "copy/list": "error", "copy/list-ru": "missing", "other/columns": "known bug"})
        self.assertEqual(qa_mutation.own_runs("other", parsed), {"other/columns": "known bug"})
        self.assertTrue(baseline_verdict({"s/columns": "pass", "s/list": "pass"}).caught)
        for bad in ("fail", "error", "missing", "known bug"):
            self.assertFalse(baseline_verdict({"s/columns": "pass", "s/list": bad}).caught)
        self.assertFalse(baseline_verdict({}).caught)
        self.assertTrue(mutated_verdict({"s/columns": "fail", "s/list": "pass"}, 101).caught)
        for runs, code in (({"s/c": "pass"}, 0), ({"s/c": "fail"}, 0), ({"s/c": "fail", "s/l": "error"}, 101), ({"s/c": "fail", "s/l": "missing"}, 101), ({}, 101)):
            self.assertFalse(mutated_verdict(runs, code).caught)

    def test_patch_selection_and_committed_mutations_apply_cleanly(self):
        with tempfile.TemporaryDirectory() as d:
            sc, mut = Path(d) / "scenarios", Path(d) / "mutations"
            (sc / "clipboard").mkdir(parents=True); mut.mkdir()
            for n in ("alpha", "beta", "gamma"):
                (sc / "clipboard" / f"{n}.jsonl").write_text(json.dumps({"scenario": n, "modes": ["columns"]}) + "\n")
            for p in ("alpha.patch", "alpha.extra.patch", "gamma.patch"):
                (mut / p).write_text("--- a/x\n+++ b/x\n")
            self.assertEqual(chosen_patches(["alpha"], sc, mut), [PatchTarget("alpha", "alpha"), PatchTarget("alpha", "alpha.extra")])
            self.assertEqual(chosen_patches(["alpha.extra", "gamma.patch"], sc, mut), [PatchTarget("alpha", "alpha.extra"), PatchTarget("gamma", "gamma")])
            self.assertEqual(len(chosen_patches([], sc, mut)), 3)
            for bad in ("beta", "delta", "alpha.missing"):
                with self.assertRaises(SystemExit): chosen_patches([bad], sc, mut)

        patches = sorted(qa_mutation.MUTATIONS.glob("*.patch"))
        self.assertGreater(len(patches), 0)
        self.assertEqual([t.patch for t in chosen_patches([])], sorted(p.stem for p in patches))
        failures = [f"{p.name}:\n{r.stderr.strip()}" for p in patches if (r := qa_mutation.git("apply", "--check", "-p1", str(p), repository=REPOSITORY)).returncode]
        self.assertEqual(failures, [], "\n\n".join(failures))

    def test_mutation_context_and_ci_workflows(self):
        with tempfile.TemporaryDirectory() as d:
            repo, mut = Path(d) / "repo", Path(d) / "mutations"
            (repo / "src").mkdir(parents=True); mut.mkdir()
            src = repo / "src/main.rs"
            src.write_text("fn main() {}\n")
            for cmd in (["init", "-q"], ["add", "."], ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "base"]):
                subprocess.run(["git", "-C", str(repo), *cmd], check=True)
            (mut / "panic.patch").write_text("--- a/src/main.rs\n+++ b/src/main.rs\n@@ -1 +1 @@\n-fn main() {}\n+fn main() { panic!() }\n")
            with Mutation("panic", repo, mut): self.assertEqual(src.read_text(), "fn main() { panic!() }\n")
            self.assertEqual(src.read_text(), "fn main() {}\n")
            src.write_text("fn main() { work() }\n")
            with self.assertRaises(SystemExit):
                with Mutation("panic", repo, mut): pass
            self.assertEqual(src.read_text(), "fn main() { work() }\n")

        ci = (REPOSITORY / ".github/workflows/ci.yml").read_text()
        jobs = dict(re.findall(r"^  ([\w-]+):\n(.*?)(?=^  [\w-]+:\n|\Z)", ci.split("\njobs:\n", 1)[1], re.M | re.S))
        qa_src = (REPOSITORY / "crates/strata-app/src/qa.rs").read_text()
        usage = re.search(r'^const USAGE: &str = "([^"]+)";$', qa_src, re.M).group(1)
        rel = (REPOSITORY / ".github/workflows/release.yml").read_text()
        chk = rel.split("- name: Check the release binary has no QA mode", 1)[1].split("\n      - name:", 1)[0]
        pat = re.search(r'if strings "target/\$TARGET/release/strata" \| grep -F "([^"]+)"; then', chk).group(1)
        self.assertTrue('eprintln!("{USAGE}");' in qa_src and usage.startswith(pat))
        self.assertTrue(f'| grep -F "{pat}"' in jobs["qa"] and f'| grep -F "{pat}"' in jobs["qa-smoke"])
        for needle in ("needs: quality-build", "github.event_name != 'push'", "github.event_name != 'workflow_dispatch'", "run: ./scripts/qa.sh --smoke"):
            self.assertIn(needle, jobs["qa-smoke"])


if __name__ == "__main__":
    unittest.main()
