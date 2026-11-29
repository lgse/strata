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


class QaLogTests(unittest.TestCase):
    def test_result_lines_give_each_run_its_status(self):
        log = "\n".join([
            "RUN copy-leaves-source/columns",
            "RUN copy-leaves-source/icons",
            "RUN copy-leaves-source/list",
            "RUN copy-leaves-source/list-ru",
            "RUN other/columns",
            "PASS copy-leaves-source/columns",
            "thread 'copy_leaves_source' panicked at tests/qa.rs:1:1:",
            "copy-leaves-source/icons failed:",
            "  line 4 {...}: timed out",
            "copy-leaves-source/list could not run:",
            "  launch: no window",
            "KNOWN BUG other/columns still fails as expected (#1)",
            "error: test failed, to rerun pass `--test qa`",
        ])
        self.assertEqual(parse_qa_log(log), {
            "copy-leaves-source/columns": "pass",
            "copy-leaves-source/icons": "fail",
            "copy-leaves-source/list": "error",
            "copy-leaves-source/list-ru": "missing",
            "other/columns": "known bug",
        })
        self.assertEqual(qa_mutation.own_runs("other", parse_qa_log(log)), {"other/columns": "known bug"})


class VerdictTests(unittest.TestCase):
    def test_the_unmodified_runs_must_all_pass(self):
        self.assertTrue(baseline_verdict({"s/columns": "pass", "s/list": "pass"}).caught)
        for status in ("fail", "error", "missing", "known bug"):
            self.assertFalse(baseline_verdict({"s/columns": "pass", "s/list": status}).caught, status)
        self.assertFalse(baseline_verdict({}).caught)

    def test_a_mutation_is_caught_only_by_a_failing_step_and_a_failing_exit(self):
        self.assertTrue(mutated_verdict({"s/columns": "fail", "s/list": "pass"}, 101).caught)
        self.assertFalse(mutated_verdict({"s/columns": "pass", "s/list": "pass"}, 0).caught)
        self.assertFalse(mutated_verdict({"s/columns": "fail"}, 0).caught)
        self.assertFalse(mutated_verdict({"s/columns": "fail", "s/list": "error"}, 101).caught)
        self.assertFalse(mutated_verdict({"s/columns": "fail", "s/list": "missing"}, 101).caught)
        self.assertFalse(mutated_verdict({}, 101).caught, "a build failure runs nothing")


class PatchChoiceTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        self.scenarios = root / "scenarios"
        (self.scenarios / "clipboard").mkdir(parents=True)
        for name in ("alpha", "beta", "gamma"):
            (self.scenarios / "clipboard" / f"{name}.jsonl").write_text(
                json.dumps({"scenario": name, "modes": ["columns"]}) + "\n"
            )
        self.mutations = root / "mutations"
        self.mutations.mkdir()
        for patch in ("alpha.patch", "alpha.extra-case.patch", "gamma.patch"):
            (self.mutations / patch).write_text("--- a/x\n+++ b/x\n")

    def test_names_select_whole_scenarios_or_individual_labelled_patches(self):
        self.assertEqual(
            chosen_patches(["alpha"], self.scenarios, self.mutations),
            [PatchTarget("alpha", "alpha"), PatchTarget("alpha", "alpha.extra-case")],
        )
        self.assertEqual(
            chosen_patches(["alpha.extra-case", "gamma.patch"], self.scenarios, self.mutations),
            [PatchTarget("alpha", "alpha.extra-case"), PatchTarget("gamma", "gamma")],
        )
        self.assertEqual(
            chosen_patches([], self.scenarios, self.mutations),
            [
                PatchTarget("alpha", "alpha"),
                PatchTarget("alpha", "alpha.extra-case"),
                PatchTarget("gamma", "gamma"),
            ],
        )
        for name in ("beta", "delta", "alpha.missing"):
            with self.assertRaises(SystemExit):
                chosen_patches([name], self.scenarios, self.mutations)

    def test_every_committed_mutation_is_well_named_and_belongs_to_a_scenario(self):
        chosen = chosen_patches([])
        self.assertGreater(len(chosen), 0)
        self.assertEqual(
            [target.patch for target in chosen],
            sorted(path.stem for path in qa_mutation.MUTATIONS.glob("*.patch")),
        )

    def test_every_committed_mutation_applies_cleanly(self):
        patches = sorted(qa_mutation.MUTATIONS.glob("*.patch"))
        self.assertGreater(len(patches), 0)
        failures = []
        for patch in patches:
            result = qa_mutation.git("apply", "--check", "-p1", str(patch), repository=REPOSITORY)
            if result.returncode:
                failures.append(f"{patch.name}:\n{result.stderr.strip()}")
        self.assertEqual(failures, [], "\n\n".join(failures))


class MutationTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.repository = self.root / "repository"
        (self.repository / "src").mkdir(parents=True)
        (self.repository / "src/main.rs").write_text("fn main() {}\n")
        for command in (["init", "-q"], ["add", "."],
                        ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "base"]):
            subprocess.run(["git", "-C", str(self.repository), *command], check=True)
        self.mutations = self.root / "mutations"
        self.mutations.mkdir()
        (self.mutations / "panic.patch").write_text(
            "--- a/src/main.rs\n+++ b/src/main.rs\n@@ -1 +1 @@\n-fn main() {}\n+fn main() { panic!() }\n")

    def test_a_patch_applies_for_the_block_and_is_restored_after(self):
        source = self.repository / "src/main.rs"
        with Mutation("panic", self.repository, self.mutations):
            self.assertEqual(source.read_text(), "fn main() { panic!() }\n")
        self.assertEqual(source.read_text(), "fn main() {}\n")

    def test_a_patch_never_overwrites_uncommitted_changes(self):
        source = self.repository / "src/main.rs"
        source.write_text("fn main() { work() }\n")
        with self.assertRaises(SystemExit):
            with Mutation("panic", self.repository, self.mutations):
                pass
        self.assertEqual(source.read_text(), "fn main() { work() }\n")


class CiWorkflowTests(unittest.TestCase):
    def jobs(self):
        workflow = (REPOSITORY / ".github/workflows/ci.yml").read_text()
        return dict(re.findall(r"^  ([\w-]+):\n(.*?)(?=^  [\w-]+:\n|\Z)",
                               workflow.split("\njobs:\n", 1)[1], re.M | re.S))

    def test_both_release_marker_checks_grep_a_prefix_of_the_qa_usage_constant(self):
        source = (REPOSITORY / "crates/strata-app/src/qa.rs").read_text()
        usage = re.search(r'^const USAGE: &str = "([^"]+)";$', source, re.M).group(1)
        self.assertIn('eprintln!("{USAGE}");', source)
        release = (REPOSITORY / ".github/workflows/release.yml").read_text()
        check = release.split("- name: Check the release binary has no QA mode", 1)[1].split("\n      - name:", 1)[0]
        pattern = re.search(r'if strings "target/\$TARGET/release/strata" \| grep -F "([^"]+)"; then', check).group(1)
        self.assertTrue(usage.startswith(pattern), (usage, pattern))
        self.assertIn(f'| grep -F "{pattern}"', self.jobs()["qa"])
        self.assertIn(f'| grep -F "{pattern}"', self.jobs()["qa-smoke"])

    def test_qa_smoke_job_runs_the_smoke_selection_on_pull_requests(self):
        smoke = self.jobs()["qa-smoke"]
        self.assertIn("needs: quality-build", smoke)
        self.assertIn("github.event_name != 'push'", smoke)
        self.assertIn("github.event_name != 'workflow_dispatch'", smoke)
        self.assertIn("run: ./scripts/qa.sh --smoke", smoke)


if __name__ == "__main__":
    unittest.main()
