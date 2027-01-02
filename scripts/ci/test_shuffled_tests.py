"""Verify that a shuffled pass covers the requested Cargo suite."""

import importlib.util
import json
from pathlib import Path
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location(
    "shuffled_tests", Path(__file__).resolve().parents[1] / "dev" / "shuffled_tests.py"
)
runner = importlib.util.module_from_spec(spec)
spec.loader.exec_module(runner)


class ShuffledTests(unittest.TestCase):
    def test_workspace_is_opt_in_and_keeps_the_seeded_runner(self):
        default = runner.cargo_command(42)
        workspace = runner.cargo_command(42, workspace=True)
        self.assertNotIn("--workspace", default)
        self.assertIn("--workspace", workspace)
        self.assertIn("--locked", workspace)
        config = workspace[workspace.index("--config") + 1]
        self.assertEqual(json.loads(config.split("=", 1)[1])[-2:], ["--harness", "42"])

    def test_random_runs_get_distinct_seeds_and_explicit_runs_can_replay(self):
        with patch.object(runner.secrets, "randbits", side_effect=[42, 42, 7, 0]):
            self.assertEqual(list(runner.run_seeds(3, None)), [42, 7, 0])
        self.assertEqual(list(runner.run_seeds(3, 42)), [42, 43, 44])
        self.assertEqual(list(runner.run_seeds(2, 2**64 - 1)), [2**64 - 1, 0])

    def test_an_incomplete_or_unshuffled_run_cannot_count_as_a_pass(self):
        output = """    Running unittests src/lib.rs (target/debug/unit)
running 1 test (shuffle seed: 42)
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;
   Doc-tests example
test result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out;
"""
        self.assertEqual(runner.results(output, 42), (1, 1, 1, 1))
        for invalid in (
            output.replace(" (shuffle seed: 42)", ""),
            output.replace("seed: 42", "seed: 43"),
            output.replace("0 filtered", "1 filtered"),
            output.rsplit("test result:", 1)[0],
        ):
            with self.subTest(output=invalid), self.assertRaises(ValueError):
                runner.results(invalid, 42)
