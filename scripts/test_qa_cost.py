# SPDX-License-Identifier: MIT

import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path

from qa_cost import durations, scores, with_cost, write


class QaCostTests(unittest.TestCase):
    def test_scores_and_log_durations(self):
        self.assertEqual(
            scores({"a/columns": [10.0, 30.0, 11.0], "b/columns": [5.0, 6.0, 4.0], "c/list": [2.0, 2.2], "d/icons": [0.01, 0.02, 0.01], "e/icons": [5.5]}),
            {"a/columns": 2.2, "b/columns": 1.0, "c/list": 0.4, "d/icons": 0.1, "e/icons": 1.1},
        )
        log = "running 4 tests\ntest a_unit_test ... ok <0.001s>\ntest copy/columns ... ok <12.345s>\ntest copy/list-ru ... FAILED <3.5s>\ntest copy/icons ... ignored\n"
        self.assertEqual(durations(log), {"copy/columns": (12.345, True), "copy/list-ru": (3.5, False)})

    def test_header_cost_patching_and_write(self):
        base = '{"scenario":"x","modes":["columns","list"],"note":"ü","nested":{"cost":1}}'
        self.assertEqual(with_cost(base, {"columns": 1.5, "list": 0.1}), base[:-1] + ',"cost":{"columns":1.5,"list":0.1}}')
        self.assertEqual(
            with_cost('{ "scenario" : "x", "cost" : {"columns": 9.9} ,"modes":["columns"], "z":"}"}', {"columns": 0.4}),
            '{ "scenario" : "x", "cost" : {"columns":0.4} ,"modes":["columns"], "z":"}"}',
        )
        for bad in ('["x"]', '{"a":1', '{"a" 1}', '{"a":1 "b":2}'):
            with self.assertRaises(ValueError):
                with_cost(bad, {"columns": 1.0})

        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            sc = root / "scenarios/test_a"
            sc.mkdir(parents=True)
            steps = '{"key":"Escape"}\n\n{"wait":{"panes":1}}'
            one, two = sc / "one.jsonl", sc / "two.jsonl"
            one.write_text('{"scenario":"one","modes":["columns","list"],"quality":{"score":25}}\n' + steps)
            two.write_text('{"scenario":"two","modes":["columns"],"variants":[{"id":"us"},{"id":"ru"}],"cost":{"columns-us":7.0}}\n' + steps + "\n")
            log = root / "qa.log"
            log.write_text("test one/columns ... ok <2.000s>\ntest one/list ... ok <4.000s>\ntest two/columns-us ... ok <4.000s>\n")
            with contextlib.redirect_stderr(io.StringIO()), contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(write([log], root / "scenarios"), 1)
                self.assertNotIn("cost", one.read_text())
                with log.open("a") as f:
                    f.write("test two/columns-ru ... FAILED <8.000s>\n")
                self.assertEqual(write([log, log], root / "scenarios"), 0)
            self.assertEqual(one.read_text(), '{"scenario":"one","modes":["columns","list"],"quality":{"score":25},"cost":{"columns":0.5,"list":1.0}}\n' + steps)
            self.assertEqual(two.read_text(), '{"scenario":"two","modes":["columns"],"variants":[{"id":"us"},{"id":"ru"}],"cost":{"columns-us":1.0,"columns-ru":2.0}}\n' + steps + "\n")
            self.assertEqual(json.loads(two.read_text().splitlines()[0])["scenario"], "two")


if __name__ == "__main__":
    unittest.main()
