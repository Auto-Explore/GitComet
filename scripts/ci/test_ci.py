"""Regression coverage for failure propagation, inventory accounting, and cache isolation."""

import copy
import errno
import hashlib
import http.client
from contextlib import redirect_stderr, redirect_stdout
from functools import partial
import importlib.util
import io
from itertools import product
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import tomllib
import unittest
from unittest.mock import call, patch

import boundaries
import cache
import grammar_symbols
import identity_literals
import inventory
import report
import runtime

spec = importlib.util.spec_from_file_location("ci_runner", Path(__file__).with_name("run.py"))
runner = importlib.util.module_from_spec(spec)
spec.loader.exec_module(runner)

probe_spec = importlib.util.spec_from_file_location("application_probe", Path(__file__).resolve().parents[1] / "profiling/application-probe.py")
application_probe = importlib.util.module_from_spec(probe_spec)
probe_spec.loader.exec_module(application_probe)
local_spec = importlib.util.spec_from_file_location("local_performance", Path(__file__).resolve().parents[1] / "profiling/local-performance.py")
local_performance = importlib.util.module_from_spec(local_spec)
local_spec.loader.exec_module(local_performance)
ui_spec = importlib.util.spec_from_file_location("ui_responsiveness", Path(__file__).resolve().parents[1] / "profiling/ui-responsiveness.py")
ui_responsiveness = importlib.util.module_from_spec(ui_spec)
ui_spec.loader.exec_module(ui_responsiveness)
live_spec = importlib.util.spec_from_file_location("live_ui", Path(__file__).resolve().parents[1] / "profiling/live-ui.py")
live_ui = importlib.util.module_from_spec(live_spec)
live_spec.loader.exec_module(live_ui)
perf_metadata = live_ui.perf_metadata
lfs_spec = importlib.util.spec_from_file_location("lfs_performance", Path(__file__).resolve().parents[1] / "profiling/lfs-performance.py")
lfs_performance = importlib.util.module_from_spec(lfs_spec)
lfs_spec.loader.exec_module(lfs_performance)


GIT_REPOSITORY_ENVIRONMENT = patch.dict(os.environ)


def setUpModule():
    # Hooks and `git rebase --exec` export GIT_DIR and friends; tests run git in temporary repositories.
    GIT_REPOSITORY_ENVIRONMENT.start()
    local = subprocess.run(["git", "rev-parse", "--local-env-vars"], capture_output=True, text=True, check=True)
    for name in local.stdout.split():
        os.environ.pop(name, None)


def tearDownModule():
    GIT_REPOSITORY_ENVIRONMENT.stop()


def nextest_compile_output(name, command, *, output=None, **kwargs):
    # `cargo nextest list --cargo-message-format json-render-diagnostics`: cargo's messages, then the binary list.
    if name.endswith("-compile"):
        Path(output).write_text('{"reason": "build-finished", "success": true}\n'
                                '{"rust-build-meta": {}, "rust-binaries": {}}\n')
    return 0


class LfsFixtureTests(unittest.TestCase):
    def test_server_verifies_upload_hashes_and_download_bytes(self):
        with tempfile.TemporaryDirectory() as directory:
            payload = b"verified data"
            oid = hashlib.sha256(payload).hexdigest()
            with lfs_performance.server_at(Path(directory) / "objects", {oid: len(payload)}, 0) as server:
                connection = http.client.HTTPConnection("127.0.0.1", server.server_port)
                connection.request("POST", "/locks/verify", body=b'{"ref":{"name":"fixture"}}')
                response = connection.getresponse()
                self.assertEqual(response.status, 404)
                self.assertTrue(response.will_close)
                response.read()
                connection.request("PUT", "/objects/" + oid, body=b"corrupt! data")
                response = connection.getresponse()
                self.assertEqual(response.status, 422)
                response.read()
                connection.request("PUT", "/objects/" + oid, body=payload)
                response = connection.getresponse()
                self.assertEqual(response.status, 200)
                response.read()
                connection.request("GET", "/objects/" + oid)
                response = connection.getresponse()
                self.assertEqual(response.read(), payload)
                connection.request("GET", "/objects/" + "f" * 64)
                response = connection.getresponse()
                self.assertEqual(response.status, 404)
                response.read()
                connection.close()
            self.assertEqual([r["success"] for r in server.records], [False, True, True])

    def test_cleanup_cannot_leave_its_disposable_root(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with self.assertRaises(ValueError):
                lfs_performance.remove_owned(root, root)
            with self.assertRaises(ValueError):
                lfs_performance.remove_owned(root, root / "..")


class UiMeasurementTests(unittest.TestCase):
    def test_histograms_weight_raw_samples_and_ignore_empty_buckets(self):
        result = ui_responsiveness.histogram_distribution([(1_000_000, 99), (100_000_000, 1), (0, 0)])
        self.assertEqual(result["count"], 100)
        self.assertEqual(result["p95"], 1)
        self.assertEqual(result["max"], 100)

    def test_actions_require_same_window_render_and_report_coalescing(self):
        records = [
            {"event": "action", "kind": "typing", "phase": "begin", "id": 1, "at_ms": 10},
            {"event": "action", "phase": "applied", "id": 1, "at_ms": 11},
            {"event": "action", "phase": "rendered", "id": 1, "at_ms": 12, "detail": {"window": "A"}},
            {"event": "submit", "window": "B", "start_ms": 13},
            {"event": "submit", "window": "A", "start_ms": 17},
            {"event": "action", "kind": "typing", "phase": "begin", "id": 2, "at_ms": 11},
        ]
        group = ui_responsiveness.action_summary(records, 0, 20)["typing"]
        self.assertEqual(group["handling_to_submit_ms"]["p95"], 7)
        self.assertEqual(group["unwitnessed"], 1)
        self.assertEqual(group["submitted"], 1)

    def test_initial_search_is_measured_separately_from_warm_queries(self):
        records = [
            {"event": "action", "kind": "diff_search", "phase": "begin", "id": 1, "at_ms": 10},
            {"event": "action", "phase": "applied", "id": 1, "at_ms": 700,
             "detail": {"query_bytes": 5, "matches": 100, "target": "b.txt"}},
            {"event": "action", "phase": "rendered", "id": 1, "at_ms": 701, "detail": {"window": "A"}},
            {"event": "submit", "window": "A", "start_ms": 705},
        ]
        self.assertEqual(ui_responsiveness.initial_search_summary(records, 1000)["p50"], 695)
        with self.assertRaisesRegex(ValueError, "initial search"):
            ui_responsiveness.initial_search_summary(records, 600)

    def test_raw_frames_are_aligned_and_submission_is_not_display_latency(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            capture = {"outcome": "passed", "probe": True, "sha256": "ABC", "gpu": [], "phases": [
                {"name": "native-move", "valid": True, "start_unix_ms": 1000, "end_unix_ms": 4000,
                 "seconds": 3, "actions": 180, "cpu_seconds": 1.5, "api_ms": [1, 2],
                 "native_starts": 1, "native_ends": 1}]}
            (root / "capture.json").write_text(json.dumps(capture), encoding="utf-8")
            records = [{"event": "start", "unix_ms": 1000},
                       {"event": "draw", "start_ms": 100, "at_ms": 500, "duration_ms": 400, "dirty_ms": 50},
                       {"event": "draw", "start_ms": 500, "at_ms": 504, "duration_ms": 4, "dirty_ms": 480},
                       {"event": "submit", "start_ms": 504, "at_ms": 526, "duration_ms": 22},
                       {"event": "interval", "at_ms": 1800, "wall_ms": 1000, "wake_ms": [1, 9]},
                       {"event": "draw", "start_ms": 2700, "at_ms": 2801, "duration_ms": 101, "dirty_ms": 2650}]
            (root / "frames.jsonl").write_text("\n".join(map(json.dumps, records)), encoding="utf-8")
            summary = ui_responsiveness.summarize(root)
            phase = summary["phases"]["native-move"]
            self.assertEqual(summary["binary_sha256"], "abc")
            self.assertEqual(phase["draw_ms"]["count"], 1)
            self.assertEqual(phase["draw_ms"]["p95"], 4)
            self.assertEqual(phase["submit_ms"]["p95"], 22)
            self.assertEqual(phase["dirty_to_draw_ms"]["p95"], 24)
            self.assertEqual(phase["wake_ms"]["p95"], 9)
            self.assertEqual(phase["process_cpu_cores"], .5)
            self.assertEqual(phase["slow_frames"], 0)
            capture["phases"][0]["native_starts"] = 0
            (root / "capture.json").write_text(json.dumps(capture), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "Missing native gesture"):
                ui_responsiveness.summarize(root)
            capture["phases"][0]["name"] = "typing"
            (root / "capture.json").write_text(json.dumps(capture), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "verify filter focus"):
                ui_responsiveness.summarize(root)

    def test_empty_distribution_does_not_invent_zero_latency(self):
        self.assertIsNone(ui_responsiveness.distribution([])["p95"])
        self.assertEqual(ui_responsiveness.distribution(range(1, 101))["p95"], 95)

    def test_copied_or_failed_sessions_cannot_establish_acceptance(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            session = {"measurement_id": "same", "complete": True}
            (root / "session.json").write_text(json.dumps(session), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "copied session"):
                ui_responsiveness.report_sessions([root, root])
            session["complete"] = False
            (root / "session.json").write_text(json.dumps(session), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "completed sessions"):
                ui_responsiveness.report_sessions([root])


class LiveUiMeasurementTests(unittest.TestCase):
    """The Linux live harness must reject runs whose numbers cannot be trusted."""

    RUN_ID = "run-1"

    def write_run(self, root, records=None, capture=None, process=None):
        capture = {"run_id": self.RUN_ID, "scenario": "history-select", "binary_sha256": "abc",
                   "repository_head": "head", "outcome": "passed", "exit_code": 0, "crash_reports": [],
                   **(capture or {})}
        (root / "capture.json").write_text(json.dumps(capture), encoding="utf-8")
        if records is None:
            records = self.records()
        (root / "frames.jsonl").write_text("\n".join(map(json.dumps, records)) + "\n", encoding="utf-8")
        process = process or [
            {"unix_ms": 10_000 + 1000, "rss_kib": 100, "pss_kib": 90, "threads": 10, "fds": 20,
             "cpu_s": 1.0, "children_cpu_s": 0, "voluntary_switches": 100},
            {"unix_ms": 10_000 + 3000, "rss_kib": 120, "pss_kib": 95, "threads": 10, "fds": 20,
             "cpu_s": 1.5, "children_cpu_s": 0, "voluntary_switches": 300}]
        (root / "process.jsonl").write_text("".join(json.dumps(p) + "\n" for p in process), encoding="utf-8")

    def records(self):
        stage = lambda at, op, name, a=0, b=0, label="x": {  # noqa: E731
            "event": "stage", "at_ms": at, "op": op, "stage": name, "label": label, "a": a, "b": b,
            "thread": 1}
        return [
            {"event": "start", "unix_ms": 10_000, "run_id": self.RUN_ID, "main_tid": 7},
            {"event": "scenario_ready", "at_ms": 900, "unix_ms": 10_900, "detail": {}},
            {"event": "scenario_phase", "at_ms": 1000, "detail": {"name": "select", "state": "begin"}},
            # Scheduled at 1000 ms, dispatched 0.5 ms late, witnessed at 1012.
            stage(1000.5, 5, "input", a=1000 * 1e6, b=1),
            stage(1001.0, 5, "input_handled", a=0.2e6, b=1),
            stage(1002.0, 5, "received", a=0.1e6, label="SelectCommit"),
            stage(1003.0, 5, "reduced", a=0.05e6, b=41, label="reduce"),
            stage(1004.0, 0, "applied", a=41, b=0.3e6, label="set_state"),
            stage(1012.0, 5, "witness", a=1, label="commit_details"),
            {"event": "draw", "window": "w", "start_ms": 1013.0, "at_ms": 1016.0,
             "duration_ms": 3.0, "dirty_ms": 1012.5, "invalidations": 1},
            {"event": "submit", "window": "w", "start_ms": 1016.0, "at_ms": 1017.0, "duration_ms": 1.0},
            {"event": "interval", "at_ms": 2000, "wall_ms": 1000, "wake_ms": [0.1, 0.4],
             "main_cpu_percent": 5.0, "records_dropped": 0, "stage_records_dropped": 0},
            {"event": "scenario_phase", "at_ms": 3000, "detail": {"name": "select", "state": "end"}},
            {"event": "scenario_end", "at_ms": 3000, "detail": {"outcome": "passed", "errors": []}},
        ]

    def test_a_complete_run_reports_every_stage_of_its_inputs(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.write_run(root)
            summary = live_ui.summarize(root)
            self.assertTrue(summary["valid"], summary["problems"])
            inputs = summary["phases"]["select"]["inputs"]
            self.assertEqual((inputs["count"], inputs["witnessed"], inputs["superseded"]), (1, 1, 0))
            self.assertAlmostEqual(inputs["dispatch_delay_ms"]["p50"], 0.5)
            self.assertAlmostEqual(inputs["input_to_witness_ms"]["p50"], 12.0)
            self.assertAlmostEqual(inputs["input_to_draw_ms"]["p50"], 16.0)
            self.assertAlmostEqual(inputs["input_to_submit_ms"]["p50"], 17.0)
            self.assertAlmostEqual(inputs["apply_ms"]["p50"], 0.3)
            self.assertAlmostEqual(summary["phases"]["select"]["process_cpu_cores"], 0.25)

    def test_runs_missing_witnesses_losing_records_or_mixing_identities_are_rejected(self):
        cases = {
            "expected a witness": lambda r: [x for x in r if x.get("stage") != "witness"],
            "dropped records": lambda r: [dict(x, records_dropped=3) if x["event"] == "interval" else x for x in r],
            "another run": lambda r: [dict(x, run_id="other") if x["event"] == "start" else x for x in r],
            "did not finish": lambda r: [x for x in r if x["event"] != "scenario_end"],
        }
        for problem, mutate in cases.items():
            with self.subTest(problem), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                self.write_run(root, mutate(self.records()))
                summary = live_ui.summarize(root)
                self.assertFalse(summary["valid"])
                self.assertTrue(any(problem in p for p in summary["problems"]), summary["problems"])
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.write_run(root, capture={"outcome": "failed", "exit_code": 101})
            self.assertIn("application exited 101", live_ui.summarize(root)["problems"])

    def test_a_stall_is_retained_as_performance_evidence(self):
        # A complete visible capture of a slow frame is exactly the evidence
        # this tool must preserve; delay alone does not prove occlusion.
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.write_run(root, self.records() + [
                {"event": "draw", "window": "w", "start_ms": 2500.0,
                 "at_ms": 2501.0, "duration_ms": 1.0, "dirty_ms": 1200.0}])
            summary = live_ui.summarize(root)
            self.assertTrue(summary["valid"], summary["problems"])
            self.assertEqual(summary["long_frames"][0]["dirty_to_draw_ms"], 1301.0)

    def test_corrupted_records_are_an_error_not_a_shorter_run(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.write_run(root)
            with open(root / "frames.jsonl", "a", encoding="utf-8") as stream:
                stream.write('{"event": "draw", "start_ms"\n')
            with self.assertRaisesRegex(ValueError, "corrupt record"):
                live_ui.summarize(root)

    def test_sessions_must_be_complete_independent_and_alike(self):
        with tempfile.TemporaryDirectory() as directory:
            first, second = Path(directory) / "a", Path(directory) / "b"
            first.mkdir()
            second.mkdir()
            environment = perf_metadata.collect()
            session = {"measurement_id": "one", "complete": True, "session": "first", "pairs": 1,
                       "hashes": {"baseline": "b", "candidate": "c"}, "scenarios": ["idle"],
                       "repository_head": "h", "display": "headless", "environment": environment,
                       "samples": []}
            (first / "session.json").write_text(json.dumps(session), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "copied session"):
                live_ui.report([first, first])
            (second / "session.json").write_text(json.dumps(dict(session, measurement_id="two",
                                                                 hashes={"baseline": "x", "candidate": "c"})),
                                                  encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "disagree on hashes"):
                live_ui.report([first, second])
            (second / "session.json").write_text(json.dumps(dict(session, measurement_id="two",
                                                                 complete=False)), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "complete sessions"):
                live_ui.report([first, second])
            # Same binaries, but the candidate ran with other runtime settings.
            (second / "session.json").write_text(json.dumps(dict(
                session, measurement_id="two",
                candidate_runtime={"wrap": None, "env": {"MIMALLOC_ALLOW_THP": "0"}})), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "disagree on candidate_runtime"):
                live_ui.report([first, second])

    def test_latency_over_different_completed_inputs_is_flagged(self):
        def sample(variant, witnessed, p95):
            phase = {"inputs": {"witnessed": witnessed, "input_to_witness_ms": {"p95": p95}},
                     "draw_ms": {"p95": 3.0}}
            return {"session": "s", "pair": 1, "scenario": "diff-search", "variant": variant,
                    "summary": {"phases": {"typing": phase}}}
        result = live_ui.compare([sample("baseline", 40, 6.0), sample("candidate", 240, 19.0)],
                                 ["diff-search"])["diff-search"]["typing"]
        self.assertIn("not_comparable", result["inputs.input_to_witness_ms.p95"])
        self.assertNotIn("not_comparable", result["draw_ms.p95"])

    def test_lifecycle_cycle_count_sets_only_the_measured_phase(self):
        secondary = Path("/other")
        steps = live_ui.scenario("lifecycle", Path("/repo"), secondary=secondary, cycles=3)["steps"]
        phases = [ix for ix, step in enumerate(steps) if step["do"] == "phase"]
        opens = lambda start, end: sum(step["do"] == "open_repo" for step in steps[start:end])  # noqa: E731
        self.assertEqual((opens(phases[0], phases[1]), opens(phases[1], phases[2])), (10, 3))
        # Each open waits for the history before selecting in it.
        for ix, step in enumerate(steps):
            if step["do"] == "open_repo":
                self.assertEqual([s["do"] for s in steps[ix + 1:ix + 3]], ["wait_ready", "focus"])
            if step["do"] == "command":
                self.assertEqual(step["witness"], {"kind": "repo_closed", "path": str(secondary)})

    def test_status_touch_rewrites_the_save_file_with_its_own_bytes(self):
        with tempfile.TemporaryDirectory() as directory:
            repository = Path(directory)
            (repository / "x.txt").write_bytes(b"one\r\ntwo\n")
            steps = live_ui.scenario("status-touch", repository, save_file="x.txt")["steps"]
            write = next(step for step in steps if step["do"] == "write_files")
            self.assertEqual((write["paths"], write["contents"]), (["x.txt"], "one\r\ntwo\n"))
            # A missing file would be created untracked and deleted each round.
            with self.assertRaises(ValueError):
                live_ui.scenario("status-touch", repository, save_file="missing.txt")

    def test_diff_search_leaves_the_file_list_before_typing(self):
        steps = live_ui.scenario("diff-search", Path("."))["steps"]
        row = next(i for i, step in enumerate(steps) if step.get("witness") == {"kind": "diff_loaded"})
        first_input = next(i for i, step in enumerate(steps) if step["do"] == "type")
        self.assertEqual([step["key"] for step in steps[row + 1:first_input] if step["do"] == "keys"],
                         ["shift-f6", "secondary-f"])
        self.assertEqual(steps[first_input]["witness"], {"kind": "search_settled"})

    def test_interactions_measure_both_page_and_index_readiness(self):
        for scenario in ("history-scroll", "pane-resize", "diff-search"):
            steps = live_ui.scenario(scenario, Path("."))["steps"]
            self.assertEqual([step["do"] for step in steps[:3]], ["wait_ready", "wait_ready", "settle"])
            self.assertFalse(steps[0].get("indexed"))
            self.assertTrue(steps[1]["indexed"])

    def test_diff_navigation_requires_the_row_and_enough_hunks_for_every_repeat(self):
        with tempfile.TemporaryDirectory() as directory:
            repository = live_ui.create_fixture(Path(directory) / "repo", 2, 1)
            steps = live_ui.scenario("diff-navigation", repository)["steps"]
            self.assertEqual(sum(step["repeat"] for step in steps if step["do"] == "keys"), 240)
            live_ui.git(repository, "config", "diff.context", "999")
            with self.assertRaisesRegex(ValueError, "found 1$"):
                live_ui.scenario("diff-navigation", repository)
            live_ui.git(repository, "config", "--unset", "diff.context")
            (repository / "another.txt").write_text("untracked\n", encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "only unstaged"):
                live_ui.scenario("diff-navigation", repository)
            (repository / "another.txt").unlink()
            live_ui.git(repository, "restore", "search-target.txt")
            with (repository / "search-target.txt").open("a", encoding="utf-8") as target:
                target.write("one hunk\n")
            with self.assertRaisesRegex(ValueError, "41 hunks"):
                live_ui.scenario("diff-navigation", repository)
            live_ui.git(repository, "restore", "search-target.txt")
            target = repository / "search-target.txt"
            lines = target.read_bytes().splitlines(keepends=True)
            for index in range(0, len(lines), 1000):
                lines[index] = lines[index].replace(b"\n", b"\r\n")
            target.write_bytes(b"".join(lines))
            with self.assertRaisesRegex(ValueError, "found 0$"):
                live_ui.scenario("diff-navigation", repository)

    def test_activation_times_use_the_expected_native_window_in_each_phase(self):
        records = [self.records()[0]]
        for index in range(20):
            at = 1000 + index * 150
            name = f"activate_{index:02}"
            target = "primary" if index % 2 == 0 else "second"
            windows = [{"name": label, "window": label + "-id", "active": label != target}
                       for label in ("primary", "second")]
            records.extend([
                {"event": "scenario_windows", "at_ms": at - 1, "detail": {"windows": windows}},
                {"event": "scenario_phase", "at_ms": at, "detail": {"name": name, "state": "begin"}},
                {"event": "scenario_window_target", "at_ms": at + index + 1,
                 "detail": {"name": target, "window": target + "-id"}},
                {"event": "scenario_phase", "at_ms": at + 130, "detail": {"name": name, "state": "end"}},
            ])
        records.append(self.records()[-1])
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.write_run(root, records, capture={"scenario": "window-activation"})
            summary = live_ui.summarize(root)
            self.assertTrue(summary["valid"], summary["problems"])
            timing = summary["window_activation_ms"]
            self.assertEqual((timing["count"], timing["p50"], timing["p95"]), (20, 10, 19))
            records[3]["detail"]["window"] = "second-id"
            self.write_run(root, records, capture={"scenario": "window-activation"})
            summary = live_ui.summarize(root)
            self.assertFalse(summary["valid"])
            self.assertIn("activate_00", " ".join(summary["problems"]))
            self.assertEqual(summary["window_activation_ms"]["count"], 19)

    def test_lifecycle_growth_is_per_measured_cycle(self):
        phase = lambda at, name, state: {"event": "scenario_phase", "at_ms": at,  # noqa: E731
                                         "detail": {"name": name, "state": state}}
        records = [{"event": "start", "unix_ms": 10_000, "run_id": self.RUN_ID, "main_tid": 7},
                   {"event": "scenario_ready", "at_ms": 900, "unix_ms": 10_900, "detail": {}},
                   phase(1000, "warmup_cycles", "begin"), phase(2000, "warmup_cycles", "end"),
                   phase(2000, "cycles", "begin"), phase(4000, "cycles", "end"),
                   phase(4000, "after_cycles", "begin"), phase(5000, "after_cycles", "end"),
                   {"event": "scenario_end", "at_ms": 5000, "detail": {"outcome": "passed", "errors": []}}]
        sample = lambda at, pss: {"unix_ms": 10_000 + at, "rss_kib": pss, "pss_kib": pss,  # noqa: E731
                                  "threads": 10, "fds": 20, "cpu_s": 1.0, "children_cpu_s": 0,
                                  "voluntary_switches": 0}
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.write_run(root, records=records, capture={"scenario": "lifecycle", "cycles": 20},
                           process=[sample(1500, 1000), sample(3500, 2000), sample(4500, 3000)])
            retention = live_ui.summarize(root)["retention"]
        self.assertEqual(retention["pss_kib"]["growth_per_cycle"], 100)

    def test_launch_times_are_compared_per_run(self):
        def sample(variant, pair, ready):
            return {"session": "s", "pair": pair, "scenario": "startup", "variant": variant,
                    "summary": {"phases": {}, "startup": {"spawn_to_ready_ms": ready,
                                                           "spawn_to_first_draw_ms": ready - 30}}}
        samples = [sample(v, pair, 220 + pair + (20 if v == "candidate" else 0))
                   for pair in range(1, 4) for v in ("baseline", "candidate")]
        launch = live_ui.compare(samples, ["startup"])["startup"]["launch"]
        self.assertEqual((launch["spawn_to_ready_ms"]["baseline_median"],
                          launch["spawn_to_ready_ms"]["candidate_median"]), (222, 242))
        self.assertGreater(launch["spawn_to_first_draw_ms"]["ratio"]["ci95"][0], 1.0)

    def test_quiet_gate_waits_for_the_load_to_drop(self):
        loads = iter([["9.0", "5", "5"], ["4.0", "5", "5"], ["1.5", "5", "5"]])
        with patch.object(live_ui.perf_platform, "load_average", lambda: next(loads)), \
                patch.object(live_ui.time, "sleep", lambda _: None):
            live_ui.wait_for_quiet(2.0)
        with self.assertRaises(StopIteration):
            next(loads)
        with patch.object(live_ui.perf_platform, "load_average", lambda: ["9.0", "5", "5"]), \
                patch.object(live_ui.time, "sleep", lambda _: None), \
                self.assertRaises(TimeoutError):
            live_ui.wait_for_quiet(2.0, timeout_s=0)

    @unittest.skipUnless(sys.platform.startswith("linux"), "reads /proc")
    def test_process_sample_survives_a_thread_exiting_mid_read(self):
        real = Path.read_text

        def exited(path, *args, **kwargs):
            if "/task/" in str(path):
                raise ProcessLookupError(3, "No such process")
            return real(path, *args, **kwargs)

        with patch.object(Path, "read_text", exited):
            sample = live_ui.read_proc(os.getpid())
        self.assertIsNotNone(sample)
        self.assertEqual(sample["voluntary_switches"], 0)

    def test_live_gpu_state_does_not_split_a_pair_but_the_driver_does(self):
        gpu = lambda driver, state: {"gpu": {"cards": [], "vulkan": [],  # noqa: E731
                                             "nvidia": f"RTX, {driver}", "nvidia_state": state}}
        base = gpu("580.1", "P8, 210 MHz, 40")
        warm = gpu("580.1", "P0, 1800 MHz, 55")
        newer = gpu("590.2", "P8, 210 MHz, 40")
        self.assertNotIn("gpu.nvidia", perf_metadata.compare(base, warm)["invalidating"])
        self.assertIn("gpu.nvidia", perf_metadata.compare(base, newer)["invalidating"])


class CacheTests(unittest.TestCase):
    def test_local_worktree_manifests_do_not_change_cache_keys(self):
        # Keep the Rust probe mock separate from subprocess calls in platform.
        with tempfile.TemporaryDirectory() as directory, patch.object(cache, "ROOT", Path(directory)), \
                patch.object(cache.platform, "platform", return_value="test-platform"), \
                patch.object(cache.subprocess, "check_output", return_value=b"rustc test"):
            root = Path(directory)
            (root / "Cargo.toml").write_text('[package]\nname = "fixture"\nversion = "0.1.0"\n')
            (root / "Cargo.lock").write_text("lock")
            before = cache.cache_keys("workspace")
            checkout = root / ".worktrees/baseline"
            checkout.mkdir(parents=True)
            manifest = checkout / "Cargo.toml"
            manifest.write_text('[dependencies]\nother = "1"\n[profile.ci-test]\nopt-level = 3\n')
            self.assertEqual(before, cache.cache_keys("workspace"))
            manifest.write_text("not even valid TOML")
            self.assertEqual(before, cache.cache_keys("workspace"))

    def test_dependency_changes_reuse_only_compatible_compiled_bundles(self):
        # Windows finds no home directory in a cleared environment, so name Cargo home.
        with tempfile.TemporaryDirectory() as directory, patch.object(cache, "ROOT", Path(directory)), \
                patch.object(cache, "subprocess") as subprocess_mock, \
                patch.object(cache.platform, "platform", return_value="test-platform"), \
                patch.object(cache.platform, "system", return_value="Windows"), \
                patch.dict(os.environ, {"CARGO_HOME": "cargo-home"}, clear=True):
            # Keep the Rust probe mock separate from subprocess calls in platform.
            subprocess_mock.check_output.return_value = b"rustc test host"
            root = Path(directory)
            manifest = root / "Cargo.toml"
            manifest.write_text('[package]\nname = "fixture"\nversion = "0.1.0"\n[profile.ci-test]\nopt-level = 1\n')
            lock = root / "Cargo.lock"
            lock.write_text("dependencies v1")
            before = cache.cache_keys("windows-arm64-workspace-ci-test")
            self.assertTrue(before["source-restore-key"].startswith(f"{cache.PREFIX}sources-windows-"))
            self.assertTrue(before["source-key"].startswith(before["source-restore-key"]))
            with patch.object(cache, "PREFIX", "gitcomet-ci-next-"):
                updated = cache.cache_keys("windows-arm64-workspace-ci-test")
                self.assertFalse(updated["source-key"].startswith(before["source-restore-key"]))
                self.assertFalse(updated["key"].startswith(before["restore-key"]))
            lock.write_text("dependencies v2")
            after = cache.cache_keys("windows-arm64-workspace-ci-test")
            self.assertNotEqual(before["key"], after["key"])
            self.assertEqual(before["restore-key"], after["restore-key"])
            self.assertTrue(before["key"].startswith(after["restore-key"]))
            manifest.write_text(manifest.read_text().replace("opt-level = 1", "opt-level = 0"))
            profile = cache.cache_keys("windows-arm64-workspace-ci-test")
            self.assertNotEqual(after["restore-key"], profile["restore-key"])
            other = cache.cache_keys("windows-x64-workspace-ci-test")
            self.assertNotEqual(profile["restore-key"], other["restore-key"])
            self.assertEqual(profile["source-key"], other["source-key"])
            # Windows uppercases these names; exercise that spelling on every host.
            for name in ("ImageOS", "ImageVersion", "IMAGEOS", "IMAGEVERSION"):
                with self.subTest(image_variable=name), patch.dict(os.environ, {name: "runner image v1"}):
                    image_before = cache.cache_keys("windows-x64-workspace-ci-test")
                    self.assertNotEqual(other["restore-key"], image_before["restore-key"])
                    os.environ[name] = "runner image v2"
                    image_after = cache.cache_keys("windows-x64-workspace-ci-test")
                    self.assertNotEqual(image_before["restore-key"], image_after["restore-key"])
                    self.assertEqual(other["source-key"], image_after["source-key"])

    def test_only_relevant_build_inputs_change_the_compiled_prefix(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(cache, "ROOT", Path(directory)), \
                patch.object(cache.platform, "platform", return_value="macOS"), \
                patch.object(cache.platform, "system", return_value="Darwin"), \
                patch.object(cache.subprocess, "check_output", return_value=b"rustc test"), \
                patch.dict(os.environ, {"CARGO_HOME": "cargo-home"}, clear=True):
            root = Path(directory)
            (root / "Cargo.lock").write_text("lock")
            context = "macos15-x64-workspace-ci-test"
            original = cache.cache_keys(context)
            for name in ("scripts/windows/windows-lld-linker.cmd", "scripts/linux/mold-linker.sh",
                         "scripts/ci/run.py", "scripts/ci/cache.py"):
                tool = root / name
                tool.parent.mkdir(parents=True, exist_ok=True)
                tool.write_text("unrelated change")
                self.assertEqual(cache.cache_keys(context), original)
            for flag in ("RUSTFLAGS", "CARGO_HOME", "CARGO_PROFILE_CI_TEST_OPT_LEVEL", "MACOSX_DEPLOYMENT_TARGET",
                         "CARGO_TARGET_X86_64_APPLE_DARWIN_LINKER", "CC", "CXXFLAGS"):
                with self.subTest(flag=flag), patch.dict(os.environ, {flag: "new"}):
                    changed = cache.cache_keys(context)
                    self.assertNotEqual(changed["restore-key"], original["restore-key"])
                    self.assertEqual(changed["source-key"], original["source-key"])
            with patch.dict(cache.CONTEXTS, {"app-gui": ["--new-feature"]}):
                self.assertNotEqual(cache.cache_keys(context)["restore-key"], original["restore-key"])
            with patch.object(cache.platform, "system", return_value="Windows"):
                windows = cache.cache_keys("windows-arm64-workspace-ci-test")
                (root / "scripts/windows/windows-lld-linker.cmd").write_text("new linker")
                self.assertNotEqual(cache.cache_keys("windows-arm64-workspace-ci-test")["restore-key"],
                                    windows["restore-key"])

    def test_compatible_prefix_restore_reports_actual_bundle_mode(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(cache, "ROOT", Path(directory)), \
                patch.object(cache, "REPORTS", Path(directory) / "target/ci-reports"), \
                patch.dict(os.environ, {"CI_CACHE_HIT": "false", "CI_CACHE_RESTORED": "true",
                                       "CI_CACHE_MATCHED_KEY": "compatible-older-lockfile", "CI_COLD_CACHE": "false"}, clear=True), \
                redirect_stdout(io.StringIO()):
            root = Path(directory)
            source = root / "source"
            source.write_text("retained timestamp")
            os.utime(source, (1700000000, 1700000000))
            bundle = root / "cache.tar.zst"
            unit = "target/ci-test/build/external/0123456789abcdef/out/libexternal-0123456789abcdef.rlib"
            cache.write_bundle(bundle, [(source, "cargo/registry/src/source"), (source, unit)], mode="compiled")
            details = cache.restore(bundle, root / "cargo", root / "target")
            self.assertEqual(details["mode"], "compiled")
            self.assertEqual((root / "cargo/registry/src/source").stat().st_mtime, 1700000000)
            self.assertEqual((root / unit).stat().st_mtime, 1700000000)
            reports = root / "target/ci-reports"
            reports.mkdir()
            (reports / "cache-unpack-compiled.json").write_text(json.dumps(details))
            cache.report_restore()
            state = json.loads((reports / "cache-restore.json").read_text())
            self.assertEqual(state["mode"], "compiled")
            self.assertEqual(state["CI_CACHE_HIT"], "false")
            self.assertEqual(state["CI_CACHE_RESTORED"], "true")
            self.assertEqual(state["compiled"]["hit"], "prefix")
            self.assertEqual(state["sources"]["hit"], "miss")
            sources = dict(mode="sources", bytes=201, seconds=4.5)
            (reports / "cache-unpack-sources.json").write_text(json.dumps(sources))
            with patch.dict(os.environ, {"CI_SOURCE_MATCHED_KEY": "exact", "CI_SOURCE_HIT": "true"}):
                cache.report_restore()
                both = json.loads((reports / "cache-restore.json").read_text())
                self.assertEqual(both["mode"], "compiled")
                self.assertEqual(both["sources"]["hit"], "exact")
                self.assertEqual(both["bytes"], bundle.stat().st_size + 201)
                self.assertAlmostEqual(both["seconds"], details["seconds"] + 4.5, places=3)
            with patch.dict(os.environ, {"CI_COLD_CACHE": "true"}):
                cache.report_restore()
                self.assertEqual(json.loads((reports / "cache-restore.json").read_text())["mode"], "bypassed")

    def test_pruning_keeps_the_newest_bundle_per_scope_and_context(self):
        def entry(key, created_at, scope="refs/heads/dev"):
            return {"key": key, "ref": scope, "created_at": created_at}
        with patch.object(report, "COMPILED_BUDGETS_MIB", {"windows-x64-workspace-ci-test": 1}):
            older = entry("gitcomet-ci-v3-compiled-windows-x64-workspace-ci-test-image.compat-old", "2026-09-19")
            newer = entry("gitcomet-ci-v3-compiled-windows-x64-workspace-ci-test-image.compat-new", "2026-09-20")
            other_scope = entry("gitcomet-ci-v3-compiled-windows-x64-workspace-ci-test-image.compat-old", "2026-09-19",
                                "refs/heads/main")
            sources = entry("gitcomet-ci-v3-sources-windows-olddeps", "2026-09-19")
            relaid_sources = entry("gitcomet-ci-v3-sources-windows-newdeps", "2026-09-20")
            unrelated = entry("release-cache", "2026-09-18")
            obsolete = report.obsolete_caches([older, newer, other_scope, sources, relaid_sources, unrelated])
        self.assertCountEqual(obsolete, [older, sources])

    def test_pruning_covers_alternating_intel_images_without_reusing_an_incompatible_bundle(self):
        context = "macos15-x64-workspace-ci-test"
        def bundle(image, build, day):
            return {"key": f"gitcomet-ci-v3-compiled-{context}-{image}.{build}-deps{day}",
                    "ref": "refs/heads/dev", "created_at": f"2026-12-{day}", "size_in_bytes": 100}
        first = bundle("first", "a", 12)
        older = bundle("second", "a", 13)
        current = bundle("third", "b", 14)
        previous = bundle("second", "b", 15)
        latest = bundle("second", "b", 16)
        legacy = dict(latest, key=f"gitcomet-ci-v2-compiled-{context}-compat-deps")
        oldsource = dict(legacy, key="gitcomet-ci-v2-sources-darwin-layout-deps")
        other = dict(legacy, key="release-cache")
        entries = [first, older, current, previous, latest, legacy, oldsource, other]
        obsolete = [first, older, previous, legacy, oldsource]
        self.assertCountEqual(report.obsolete_caches(entries), obsolete)
        with patch.object(report, "CACHE_ALLOWANCE_BYTES", 150):
            self.assertCountEqual(report.obsolete_caches(entries), [*obsolete, current])
        self.assertCountEqual(report.obsolete_caches(entries, repository_limit=250), [*obsolete, current])

    def test_unknown_repository_limit_disables_only_the_optional_image(self):
        caches = [
            {"id": 1, "key": "gitcomet-ci-v3-compiled-macos15-x64-workspace-ci-test-new.compat-deps",
             "size_in_bytes": 100, "created_at": "2026-12-17"},
            {"id": 2, "key": "gitcomet-ci-v3-compiled-macos15-x64-workspace-ci-test-old.compat-deps",
             "size_in_bytes": 100, "created_at": "2026-12-16"},
            {"id": 3, "key": "release", "size_in_bytes": 200, "created_at": "2026-12-18"},
        ]
        requests = []
        def request(endpoint, method="GET"):
            requests.append((method, endpoint))
            if method == "GET":
                raise subprocess.CalledProcessError(1, ["gh", "api"])

        with patch.object(report, "pages", return_value=caches), patch.object(report, "api", side_effect=request), \
                patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": ""}), redirect_stderr(io.StringIO()) as output, \
                redirect_stdout(io.StringIO()) as summary:
            report.manage_caches("owner/repo", prune=True)
        self.assertIn("::warning::", output.getvalue())
        self.assertEqual(json.loads(summary.getvalue())["repository_cache_bytes"], 300)
        self.assertEqual(requests, [("GET", "repos/owner/repo/actions/cache/storage-limit"),
                                    ("DELETE", "repos/owner/repo/actions/caches/2")])

    def test_cache_transfer_times_are_separate_and_misses_do_not_unpack_a_stale_file(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            cargo, target, metadata = self.cache_job(root)
            bundle = root / "sources.tar.zst"
            self.run_cache(root, metadata, "pack-sources", "--bundle", str(bundle), "--cargo-home", str(cargo))
            before_upload = json.loads((target / "ci-reports/cache-sources.json").read_bytes())
            self.run_cache(root, metadata, "record-upload", "--layer", "sources",
                           "--transfer-start", str(time.monotonic() - 3))
            packed = json.loads((target / "ci-reports/cache-sources.json").read_bytes())
            self.assertGreaterEqual(packed["upload_seconds"], 3)
            self.assertEqual(packed["seconds"], before_upload["seconds"])
            for matched in ("false", "true"):
                self.run_cache(root, metadata, "restore", "--layer", "sources", "--matched", matched,
                               "--bundle", str(bundle), "--cargo-home", str(root / "restored"),
                               "--transfer-start", str(time.monotonic() - 5))
                unpacked = json.loads((target / "ci-reports/cache-unpack-sources.json").read_bytes())
                self.assertGreaterEqual(unpacked["download_seconds"], 5)
                self.assertEqual((root / "restored").exists(), matched == "true")
                self.assertEqual(unpacked["bytes"], bundle.stat().st_size if matched == "true" else 0)

    def test_actions_restore_both_layers_with_the_same_paths_on_fedora(self):
        github = Path(__file__).resolve().parents[2] / ".github"
        setup = (github / "actions/ci-setup/action.yml").read_text(encoding="utf-8")
        finish = (github / "actions/ci-finish/action.yml").read_text(encoding="utf-8")
        self.assertNotIn("lookup-only", setup)
        for layer in ("sources", "compiled"):
            path = f"target/ci-cache/{layer}.tar.zst"
            self.assertIn(f"path: {path}", setup)
            self.assertIn(f"path: {path}", finish)
            self.assertIn(f"restore --layer {layer} --bundle {path}", setup)
            self.assertIn(f"--bundle {path}", finish)
            self.assertIn(f"record-upload --layer {layer}", finish)
        workflow = (github / "workflows/cross-platform-tests.yml").read_text(encoding="utf-8")
        self.assertRegex(workflow, r"dnf -y install .*\bzstd\b")

    def test_roundtrip_preserves_dependency_and_source_but_no_credentials(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            cargo = root / "cargo-home"
            source = cargo / "registry/src/registry/demo-1.0/lib.rs"
            source.parent.mkdir(parents=True)
            source.write_text("source")
            source.chmod(0o755)
            os.utime(source, (1700000000, 1700000000))
            (cargo / "credentials.toml").write_text("never archive")
            bundle = root / "bundle.tar.zst"
            cache.write_bundle(bundle, cache.registry_entries(cargo, "src", {"demo-1.0"}), mode="compiled")
            restored = root / "restored"
            cache.restore(bundle, restored, root / "target")
            result = restored / source.relative_to(cargo)
            self.assertEqual(result.read_text(), "source")
            self.assertEqual(int(result.stat().st_mtime), 1700000000)
            self.assertFalse((restored / "credentials.toml").exists())

    def test_crate_target_modules_survive_but_checkout_builds_do_not(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            cargo = root / "cargo-home"
            # cc ships src/target/*.rs; dropping them broke every cc build restored from cache.
            module = cargo / "registry/src/index.crates.io-0000/cc-1.4.7/src/target/apple.rs"
            checkout = cargo / "git/checkouts/demo-0000/abcdef0"
            nested = checkout / "crates/demo/src/target/mod.rs"
            artifact = checkout / "target/debug/libdemo.rlib"
            for path in (module, nested, artifact):
                path.parent.mkdir(parents=True)
                path.write_text("content")
            bundle = root / "bundle.tar.zst"
            restored = root / "restored"
            cache.write_bundle(bundle, cache.registry_entries(cargo, "src", {"cc-1.4.7"}), mode="compiled")
            cache.restore(bundle, restored, root / "target")
            cache.write_bundle(bundle, cache.source_entries(cargo, set(), [checkout]), mode="sources")
            cache.restore(bundle, restored, root / "target")
            for kept in (module, nested):
                self.assertEqual((restored / kept.relative_to(cargo)).read_text(), "content")
            self.assertFalse((restored / checkout.relative_to(cargo) / "target").exists())

    def test_archive_cannot_escape_destination(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            bundle = root / "bundle.tar.zst"
            bad = root / "source"
            bad.write_text("invalid")
            for name in ("cargo/registry/src/../../../escaped", "cargo/credentials.toml", "cargo/git/db/unrelated",
                         "target/ci-test/gitcomet", "cache-manifest.json"):
                with self.subTest(member=name), self.assertRaises((ValueError, tarfile.FilterError)):
                    cache.write_bundle(bundle, [(bad, name)], mode="compiled")
                    cache.restore(bundle, root / "cargo", root / "target")
            self.assertFalse((root / "escaped").exists())
            self.assertFalse((root / "cargo/credentials.toml").exists())

    def test_cache_links_cannot_redirect_extraction_out_of_the_layer(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for path, target in (("target/ci-test/build/pkg/link", "../../unrelated"),
                                 ("cargo/registry/src/pkg/link", "../../index")):
                bundle = root / "links.tar.zst"
                with tarfile.open(bundle, "w:zst") as archive:
                    data = b'{"version":3,"mode":"compiled"}'
                    header = tarfile.TarInfo("cache-manifest.json")
                    header.size = len(data)
                    archive.addfile(header, io.BytesIO(data))
                    link = tarfile.TarInfo(path)
                    link.type = tarfile.SYMTYPE
                    link.linkname = target
                    archive.addfile(link)
                with self.subTest(path=path), self.assertRaises(tarfile.FilterError):
                    cache.restore(bundle, root / "cargo", root / "target")

    @unittest.skipIf(os.name == "nt", "Windows checkout symlinks require special privileges")
    def test_sources_preserve_relative_checkout_symlinks(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            cargo, target, metadata = self.cache_job(root)
            checkout = cargo / "git/checkouts/gpui-0000/abcdef0"
            original = checkout / "original"
            original.write_text("source")
            alias = checkout / "alias"
            alias.symlink_to("original")
            bundle = root / "bundle.tar.zst"
            self.run_cache(root, metadata, "pack-sources", "--bundle", str(bundle), "--cargo-home", str(cargo))
            restored = root / "restored"
            cache.restore(bundle, restored, target, expected="sources")
            restored_alias = restored / alias.relative_to(cargo)
            self.assertEqual(restored_alias.readlink(), Path("original"))
            self.assertEqual(restored_alias.read_text(), "source")

    def test_sources_preserve_git_hardlinks_and_require_a_matching_manifest(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            cargo, target, metadata = self.cache_job(root)
            pack = cargo / "git/db/gpui-0000/objects/pack/pack-1.pack"
            copy = cargo / "git/checkouts/gpui-0000/abcdef0/.git/objects/pack/pack-1.pack"
            copy.parent.mkdir(parents=True)
            copy.hardlink_to(pack)
            bundle = root / "bundle.tar.zst"
            self.run_cache(root, metadata, "pack-sources", "--bundle", str(bundle), "--cargo-home", str(cargo))
            self.assertEqual(bundle.read_bytes()[:4], b"\x28\xb5\x2f\xfd")
            restored = root / "restored"
            with self.assertRaisesRegex(ValueError, "manifest"):
                cache.restore(bundle, restored, target, expected="compiled")
            self.assertFalse(restored.exists())
            cache.restore(bundle, restored, target, expected="sources")
            self.assertTrue((restored / copy.relative_to(cargo)).samefile(restored / pack.relative_to(cargo)))
            with tarfile.open(bundle, "w:zst") as archive:
                archive.add(pack, arcname="cargo/git/db/foo/pack")
            with self.assertRaisesRegex(ValueError, "manifest"):
                cache.restore(bundle, restored, target)

    def test_compiled_cache_keeps_external_and_pinned_units_and_leaves_the_workspace(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(cache, "ROOT", Path(directory)), \
                patch.object(cache, "REPORTS", Path(directory) / "reports"):
            root = Path(directory)
            build = root / "target/ci-test/build"
            packages = {
                "serde": "registry+https://github.com/rust-lang/crates.io-index#serde@1.0.2",
                "gpui": "git+https://example.com/gpui.git?rev=abcdef0#gpui@0.4.0",
                "gitcomet-core": f"path+{(root / 'crates/gitcomet-core').as_uri()}#0.3.0",
                "gitcomet-fonts": f"path+{(root / 'crates/gitcomet-fonts').as_uri()}#0.3.0",
                "vendored-grammar": f"path+{(root / 'vendor/vendored-grammar').as_uri()}#0.1.0",
                # Beside the pinned directory, not inside it.
                "vendored": f"path+{(root / 'vendored').as_uri()}#0.1.0",
            }
            messages = [{"reason": "compiler-artifact", "package_id": package_id,
                         "filenames": [str(build / name / "0123456789abcdef/out/libunit-0123456789abcdef.rlib")]}
                        for name, package_id in packages.items()]
            (cache.REPORTS / "workspace").mkdir(parents=True)
            (cache.REPORTS / "workspace/cargo-messages.jsonl").write_text(
                "".join(json.dumps(message) + "\n" for message in messages))
            units, crates, pinned = cache.build_record()
            self.assertEqual(units, {"ci-test/build/serde/0123456789abcdef", "ci-test/build/gpui/0123456789abcdef"})
            self.assertEqual(crates, {"serde-1.0.2"})
            self.assertEqual(pinned, {"ci-test/build/gitcomet-fonts/0123456789abcdef",
                                      "ci-test/build/vendored-grammar/0123456789abcdef"})

    def test_a_unit_is_the_whole_directory_cargo_keeps_it_in(self):
        build = Path("/work/target/ci-test/build")
        for reported in ("libc/1fed9ae464324867/out/liblibc-1fed9ae464324867.rlib",  # a library
                         "libc/1fed9ae464324867/out/build_script_build",             # a build script: no hash in its name
                         "libc/1fed9ae464324867/out"):                                # a build script's OUT_DIR
            self.assertEqual(cache.unit_directory(build / reported), "ci-test/build/libc/1fed9ae464324867")
        # Cargo up to 1.99 kept units' files apart, in deps/, .fingerprint/ and build/<name>-<hash>/.
        for reported in ("deps/libserde-1111111111111111.rlib", "build/serde-3333333333333333/build-script-build",
                         "build/serde-4444444444444444/out", "gitcomet"):
            self.assertIsNone(cache.unit_directory(Path("/work/target/ci-test") / reported))

    def cache_job(self, root):
        # A finished CI job after a prefix restore: current and stale units, current and older crates.
        cargo, target = root / "cargo-home", root / "target"
        files = {
            "cargo-home/registry/cache/index-0000/serde-1.0.2.crate": "current crate",
            "cargo-home/registry/cache/index-0000/serde-1.0.1.crate": "older lockfile's crate",
            "cargo-home/registry/index/index-0000/.cache/se/rd/serde": "index entry",
            "cargo-home/registry/src/index-0000/serde-1.0.2/src/lib.rs": "current source",
            "cargo-home/registry/src/index-0000/serde-1.0.1/src/lib.rs": "older lockfile's source",
            "cargo-home/registry/cache/index-0000/windows-0.62.2.crate": "crate this platform never builds",
            "cargo-home/registry/src/index-0000/windows-0.62.2/src/lib.rs": "source this platform never builds",
            "cargo-home/git/db/gpui-0000/objects/pack/pack-1.pack": "git database",
            "cargo-home/git/checkouts/gpui-0000/abcdef0/src/lib.rs": "checkout",
            "cargo-home/git/checkouts/gpui-0000/1234567/src/lib.rs": "older lockfile's checkout",
            "cargo-home/git/db/dropped-0000/objects/pack/pack-2.pack": "a repository the lockfile dropped",
            "cargo-home/git/checkouts/dropped-0000/7654321/src/lib.rs": "a repository the lockfile dropped",
            "target/ci-test/build/serde/1111111111111111/out/libserde-1111111111111111.rlib": "current unit",
            "target/ci-test/build/serde/1111111111111111/fingerprint/lib-serde": "current fingerprint",
            "target/ci-test/build/serde/2222222222222222/out/libserde-2222222222222222.rlib": "stale unit",
            "target/ci-test/build/serde/2222222222222222/fingerprint/lib-serde": "stale fingerprint",
            "target/ci-test/build/serde/3333333333333333/out/build_script_build": "current build script",
            "target/ci-test/build/serde/4444444444444444/out/generated.rs": "current script output",
            "target/ci-test/build/serde/4444444444444444/run/stdout": "current script run",
            "target/ci-test/build/serde/5555555555555555/out/generated.rs": "stale script output",
            "target/ci-test/build/gitcomet-core/6666666666666666/out/libgitcomet_core-6666666666666666.rlib": "workspace unit",
            "vendor/grammar/src/parser.c": "pinned source",
            "target/ci-test/build/grammar/7777777777777777/out/libgrammar-7777777777777777.rlib": "pinned unit",
        }
        for name, text in files.items():
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            (root / name).write_text(text)
        package = "registry+https://github.com/rust-lang/crates.io-index#serde@1.0.2"
        build = target / "ci-test/build"
        messages = [
            {"reason": "compiler-artifact", "package_id": package,
             "filenames": [str(build / "serde/1111111111111111/out/libserde-1111111111111111.rlib")]},
            {"reason": "compiler-artifact", "package_id": package,
             "filenames": [str(build / "serde/3333333333333333/out/build_script_build")]},
            {"reason": "build-script-executed", "package_id": package,
             "out_dir": str(build / "serde/4444444444444444/out")},
            {"reason": "compiler-artifact", "package_id": f"path+{(root / 'crates/gitcomet-core').as_uri()}#0.3.0",
             "filenames": [str(build / "gitcomet-core/6666666666666666/out/libgitcomet_core-6666666666666666.rlib")]},
            {"reason": "compiler-artifact", "package_id": f"path+{(root / 'vendor/grammar').as_uri()}#0.1.0",
             "filenames": [str(build / "grammar/7777777777777777/out/libgrammar-7777777777777777.rlib")]},
            {"reason": "build-finished", "success": True},
        ]
        reports = target / "ci-reports/workspace"
        reports.mkdir(parents=True)
        (reports / "cargo-messages.jsonl").write_text("".join(json.dumps(message) + "\n" for message in messages))
        metadata = {"packages": [
            {"name": "serde", "version": "1.0.2", "source": "registry+https://github.com/rust-lang/crates.io-index",
             "targets": [{"name": "serde"}]},
            {"name": "windows", "version": "0.62.2", "source": "registry+https://github.com/rust-lang/crates.io-index",
             "targets": [{"name": "windows"}]},
            {"name": "gpui", "version": "0.2.2", "source": "git+https://example.com/gpui.git?rev=abcdef0#"
             "abcdef0123456789abcdef0123456789abcdef01", "targets": [{"name": "gpui"}]},
            {"name": "gitcomet-core", "version": "0.3.0", "source": None, "targets": [{"name": "gitcomet_core"}]},
        ]}
        return cargo, target, metadata

    def run_cache(self, root, metadata, *arguments):
        with patch.object(cache, "ROOT", root), patch.object(cache, "REPORTS", root / "target/ci-reports"), \
                patch.dict(os.environ, {"GITHUB_OUTPUT": ""}), \
                patch.object(sys, "argv", ["cache.py", *arguments]), \
                patch.object(cache.subprocess, "check_output", return_value=json.dumps(metadata).encode()), \
                redirect_stdout(io.StringIO()) as printed:
            cache.main()
        return printed.getvalue()

    def restored_files(self, root, bundle):
        restored = root / "restored"
        with patch.object(cache, "ROOT", root):
            cache.restore(bundle, restored / "cargo-home", restored / "target")
        return {path.relative_to(restored).as_posix() for path in restored.rglob("*") if path.is_file()}

    def test_compiled_bundle_keeps_only_this_jobs_units_and_unpacked_registry_sources(self):
        with tempfile.TemporaryDirectory() as directory, \
                patch.dict(cache.COMPILED_BUDGETS_MIB, {"fixture-workspace-ci-test": 1}, clear=True):
            root = Path(directory)
            cargo, target, metadata = self.cache_job(root)
            bundle = root / "bundle.tar.zst"
            self.run_cache(root, metadata, "pack-compiled", "--context", "fixture-workspace-ci-test", "--bundle", str(bundle),
                           "--cargo-home", str(cargo), "--target", str(target))
            self.assertEqual(self.restored_files(root, bundle), {
                "cargo-home/registry/src/index-0000/serde-1.0.2/src/lib.rs",
                "target/ci-test/build/serde/1111111111111111/out/libserde-1111111111111111.rlib",
                "target/ci-test/build/serde/1111111111111111/fingerprint/lib-serde",
                "target/ci-test/build/serde/3333333333333333/out/build_script_build",
                "target/ci-test/build/serde/4444444444444444/out/generated.rs",
                "target/ci-test/build/serde/4444444444444444/run/stdout",
                "target/ci-test/build/grammar/7777777777777777/out/libgrammar-7777777777777777.rlib",
            })

    def pack_compiled_fixture(self, root, cargo, target, metadata):
        self.run_cache(root, metadata, "pack-compiled", "--context", "fixture-workspace-ci-test",
                       "--bundle", str(root / "bundle.tar.zst"), "--cargo-home", str(cargo), "--target", str(target))

    def test_compiled_pack_refuses_a_build_directory_layout_it_does_not_know(self):
        # Rust 1.100 moved every unit into build/<package>/<unit>/. The packer of the time matched none of them,
        # and would have saved, without a word, a compiled bundle holding no compiled unit.
        with tempfile.TemporaryDirectory() as directory, \
                patch.dict(cache.COMPILED_BUDGETS_MIB, {"fixture-workspace-ci-test": 1}, clear=True):
            root = Path(directory)
            cargo, target, metadata = self.cache_job(root)
            messages = target / "ci-reports/workspace/cargo-messages.jsonl"
            earlier_layout = {"reason": "compiler-artifact",
                              "package_id": "registry+https://github.com/rust-lang/crates.io-index#serde@1.0.2",
                              "filenames": [str(target / "ci-test/deps/libserde-1111111111111111.rlib")]}
            messages.write_text(json.dumps(earlier_layout) + "\n" + messages.read_text())
            with self.assertRaisesRegex(RuntimeError, r"libserde-1111111111111111\.rlib in .* build directory layout"):
                self.pack_compiled_fixture(root, cargo, target, metadata)
            self.assertFalse((root / "bundle.tar.zst").exists())

    def test_compiled_pack_refuses_a_unit_cargo_reported_but_did_not_leave(self):
        with tempfile.TemporaryDirectory() as directory, \
                patch.dict(cache.COMPILED_BUDGETS_MIB, {"fixture-workspace-ci-test": 1}, clear=True):
            root = Path(directory)
            cargo, target, metadata = self.cache_job(root)
            shutil.rmtree(target / "ci-test/build/serde/3333333333333333")
            with self.assertRaisesRegex(RuntimeError, "ci-test/build/serde/3333333333333333, which is not a directory"):
                self.pack_compiled_fixture(root, cargo, target, metadata)
            self.assertFalse((root / "bundle.tar.zst").exists())

    def test_compiled_pack_refuses_a_job_that_built_no_external_unit(self):
        with tempfile.TemporaryDirectory() as directory, \
                patch.dict(cache.COMPILED_BUDGETS_MIB, {"fixture-workspace-ci-test": 1}, clear=True):
            root = Path(directory)
            cargo, target, metadata = self.cache_job(root)
            messages = target / "ci-reports/workspace/cargo-messages.jsonl"
            messages.write_text("".join(line + "\n" for line in messages.read_text().splitlines() if "serde" not in line))
            with self.assertRaisesRegex(RuntimeError, "report no external unit"):
                self.pack_compiled_fixture(root, cargo, target, metadata)
            self.assertFalse((root / "bundle.tar.zst").exists())

    def test_check_compiled_finds_what_a_pack_would_hold_without_packing(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            _, target, metadata = self.cache_job(root)
            printed = self.run_cache(root, metadata, "check-compiled", "--target", str(target))
            self.assertEqual(printed, "The compiled cache would hold 3 external and 1 pinned units\n")
            shutil.rmtree(target / "ci-test/build/serde/4444444444444444")
            with self.assertRaisesRegex(RuntimeError, "4444444444444444, which is not a directory"):
                self.run_cache(root, metadata, "check-compiled", "--target", str(target))

    def test_pinned_units_are_reused_only_while_their_sources_match_the_bundle(self):
        # Cargo trusts a pinned file by its time alone, so a unit built from other content must not come back.
        with tempfile.TemporaryDirectory() as directory, \
                patch.dict(cache.COMPILED_BUDGETS_MIB, {"fixture-workspace-ci-test": 1}, clear=True):
            root = Path(directory)
            cargo, target, metadata = self.cache_job(root)
            self.pack_compiled_fixture(root, cargo, target, metadata)
            pinned = "target/ci-test/build/grammar/7777777777777777/out/libgrammar-7777777777777777.rlib"
            external = "target/ci-test/build/serde/1111111111111111/out/libserde-1111111111111111.rlib"
            self.assertLessEqual({pinned, external}, self.restored_files(root, root / "bundle.tar.zst"))
            changes = {
                "same size and time": lambda source: (source.write_text("PINNED SOURCE"), cache.pin_sources()),
                "added file": lambda source: source.with_name("scanner.c").write_text("scanner"),
                "renamed file": lambda source: source.rename(source.with_name("grammar.c")),
            }
            for name, change in changes.items():
                with self.subTest(change=name), tempfile.TemporaryDirectory() as directory:
                    checkout = Path(directory)
                    shutil.copytree(root / "vendor", checkout / "vendor")
                    with patch.object(cache, "ROOT", checkout):
                        cache.pin_sources()
                        report = cache.restore(root / "bundle.tar.zst", checkout / "cargo", checkout / "target")
                        self.assertIs(report["pinned"], True)
                        shutil.rmtree(checkout / "target")
                        change(checkout / "vendor/grammar/src/parser.c")
                        report = cache.restore(root / "bundle.tar.zst", checkout / "cargo", checkout / "target")
                    self.assertIs(report["pinned"], False)
                    restored = {path.relative_to(checkout).as_posix()
                                for path in (checkout / "target").rglob("*") if path.is_file()}
                    self.assertIn(external, restored)
                    self.assertNotIn(pinned, restored)

    def test_the_helper_from_before_pinning_can_read_the_bundle(self):
        # Branches without this change restore the same caches: they know these member roots,
        # a manifest of at most 4096 bytes, and its version and mode.
        with tempfile.TemporaryDirectory() as directory, \
                patch.dict(cache.COMPILED_BUDGETS_MIB, {"fixture-workspace-ci-test": 1}, clear=True):
            root = Path(directory)
            cargo, target, metadata = self.cache_job(root)
            self.pack_compiled_fixture(root, cargo, target, metadata)
            with tarfile.open(root / "bundle.tar.zst", "r:zst") as archive:
                header, *members = archive.getmembers()
                manifest = json.load(archive.extractfile(header))
            self.assertLessEqual(header.size, 4096)
            self.assertEqual((manifest["version"], manifest["mode"]), (3, "compiled"))
            self.assertEqual(manifest["pinned"]["packages"], ["grammar"])
            for member in members:
                self.assertTrue(member.name.startswith(("cargo/registry/src/", "target/ci-test/build/")), member.name)
            with patch.object(cache, "MANIFEST_LIMIT", 64), self.assertRaisesRegex(RuntimeError, "manifest is .* over the 64"):
                self.pack_compiled_fixture(root, cargo, target, metadata)

    def test_a_malformed_pinned_manifest_is_rejected_before_anything_is_restored(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            unit = root / "target/ci-test/build/serde/1111111111111111"
            unit.mkdir(parents=True)
            (unit / "lib.rlib").write_text("unit")
            for pinned in ("digest", {"digest": "abc"}, {"digest": 1, "packages": []}, {"packages": ["serde"]},
                           {"digest": "abc", "packages": [["serde"]]}):
                with self.subTest(pinned=pinned):
                    bundle = root / "bundle.tar.zst"
                    cache.write_bundle(bundle, [(unit, "target/ci-test/build/serde/1111111111111111")],
                                       mode="compiled", pinned=pinned)
                    with self.assertRaisesRegex(ValueError, "Invalid cache manifest"):
                        cache.restore(bundle, root / "cargo", root / "restored")
                    self.assertFalse((root / "restored").exists())

    def test_pinning_gives_every_pinned_file_and_directory_one_old_time(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(cache, "ROOT", Path(directory)):
            root = Path(directory)
            files = ["vendor/grammar/src/parser.c", "vendor/grammar/bindings/rust/lib.rs",
                     "crates/gitcomet-fonts/assets/font.ttf", "crates/gitcomet-core/src/lib.rs", "vendored/lib.rs"]
            for name in files:
                (root / name).parent.mkdir(parents=True, exist_ok=True)
                (root / name).write_text(name)
            before = cache.pinned_digest()
            cache.pin_sources()
            # A build script may watch a directory, such as one holding only other directories.
            pinned = ["vendor", "vendor/grammar", "vendor/grammar/bindings", "vendor/grammar/bindings/rust",
                      "crates/gitcomet-fonts", "crates/gitcomet-fonts/assets", *files[:3]]
            self.assertEqual({name: int((root / name).stat().st_mtime) for name in pinned},
                             dict.fromkeys(pinned, cache.PINNED_MTIME))
            for name in ("crates", "crates/gitcomet-core", *files[3:]):
                self.assertGreater((root / name).stat().st_mtime, cache.PINNED_MTIME + 365 * 86400, name)
            self.assertEqual(cache.pinned_digest(), before, "times are not content")

    def test_unpacking_the_compiled_layer_pins_sources_even_on_a_miss(self):
        # The build that packs a bundle must compile against the times every later checkout is given.
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            _, target, metadata = self.cache_job(root)
            source = root / "vendor/grammar/src/parser.c"
            for layer, pinned in (("sources", False), ("compiled", True)):
                with self.subTest(layer=layer):
                    self.run_cache(root, metadata, "restore", "--layer", layer, "--bundle", str(root / "absent.tar.zst"),
                                   "--matched", "false", "--target", str(target))
                    self.assertEqual(int(source.stat().st_mtime) == cache.PINNED_MTIME, pinned)

    def test_pinned_content_changes_the_compiled_key_but_not_its_prefix_or_the_sources(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(cache, "ROOT", Path(directory)), \
                patch.object(cache.platform, "platform", return_value="test-platform"), \
                patch.object(cache.subprocess, "check_output", return_value=b"rustc test"), \
                patch.dict(cache.COMPILED_BUDGETS_MIB, {"fixture-workspace-ci-test": 1}, clear=True):
            root = Path(directory)
            (root / "Cargo.lock").write_text("lock")
            source = root / "vendor/grammar/src/parser.c"
            source.parent.mkdir(parents=True)
            source.write_text("pinned source")
            before = cache.cache_keys("fixture-workspace-ci-test")
            unbudgeted = cache.cache_keys("fixture-clippy")
            source.write_text("PINNED SOURCE")
            after = cache.cache_keys("fixture-workspace-ci-test")
            self.assertNotEqual(after["key"], before["key"])
            self.assertTrue(after["key"].startswith(before["restore-key"]))
            self.assertEqual({name: after[name] for name in ("restore-key", "source-key", "source-restore-key")},
                             {name: before[name] for name in ("restore-key", "source-key", "source-restore-key")})
            self.assertEqual(cache.cache_keys("fixture-clippy"), unbudgeted)

    def test_pinned_sources_exist_and_depend_by_path_only_on_each_other(self):
        # A pinned package that depends on other workspace code rebuilds with it on every run.
        root = Path(cache.__file__).resolve().parents[2]
        shared = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["dependencies"]
        manifests = [path for name in cache.PINNED_SOURCES for path in sorted((root / name).rglob("Cargo.toml"))]
        for name in cache.PINNED_SOURCES:
            self.assertTrue((root / name).is_dir(), name)

        def tables(manifest):
            for owner in (manifest, *manifest.get("target", {}).values()):
                for kind in ("dependencies", "dev-dependencies", "build-dependencies"):
                    yield from owner.get(kind, {}).items()

        for path in manifests:
            for name, dependency in tables(tomllib.loads(path.read_text(encoding="utf-8"))):
                if not isinstance(dependency, dict):
                    continue
                base = path.parent
                if dependency.get("workspace"):
                    dependency, base = shared[name], root
                if isinstance(dependency, dict) and "path" in dependency:
                    target = (base / dependency["path"]).resolve()
                    self.assertTrue(any(target.is_relative_to(root / pinned) for pinned in cache.PINNED_SOURCES),
                                    f"{path.relative_to(root)} depends on {target}, which is not pinned")

    def test_every_event_checks_the_units_only_the_default_branch_packs(self):
        # A toolchain change arrives as a pull request. Gated like the pack, the first build to meet a
        # build directory layout the packer cannot read would be the default branch's.
        finish = (Path(__file__).resolve().parents[2] / ".github/actions/ci-finish/action.yml").read_text(encoding="utf-8")
        gate = re.search(r"^      if: (.*)\n      shell: bash\n      run: python3 scripts/ci/cache\.py check-compiled$",
                         finish, re.MULTILINE)
        self.assertEqual(gate[1], "${{ !cancelled() && job.status == 'success' && env.CI_CACHE_COMPILED == 'true' }}")

    def test_compiled_bundle_over_budget_fails_and_leaves_nothing_to_save(self):
        with tempfile.TemporaryDirectory() as directory, \
                patch.dict(cache.COMPILED_BUDGETS_MIB, {"fixture-workspace-ci-test": 1}, clear=True):
            root = Path(directory)
            cargo, target, metadata = self.cache_job(root)
            (target / "ci-test/build/serde/1111111111111111/out/libserde-1111111111111111.rlib").write_bytes(
                os.urandom(2 * 1024**2))
            bundle = root / "bundle.tar.zst"
            with self.assertRaisesRegex(RuntimeError, "over its 1 MiB budget"):
                self.run_cache(root, metadata, "pack-compiled", "--context", "fixture-workspace-ci-test", "--bundle", str(bundle),
                               "--cargo-home", str(cargo), "--target", str(target))
            self.assertFalse(bundle.exists())
            report = json.loads((target / "ci-reports/cache-compiled.json").read_text())
            self.assertEqual(report["mode"], "compiled")
            self.assertGreater(report["bytes"], 1024**2)

    def test_compiled_pack_refuses_package_ids_it_cannot_read(self):
        # Skipping them would drop every crate's unpacked sources, and a restore would rerun their build scripts.
        with tempfile.TemporaryDirectory() as directory, \
                patch.dict(cache.COMPILED_BUDGETS_MIB, {"fixture-workspace-ci-test": 1}, clear=True):
            root = Path(directory)
            cargo, target, metadata = self.cache_job(root)
            messages = target / "ci-reports/workspace/cargo-messages.jsonl"
            messages.write_text(messages.read_text().replace(
                "registry+https://github.com/rust-lang/crates.io-index#serde@1.0.2",
                "serde 1.0.2 (registry+https://github.com/rust-lang/crates.io-index)"))
            bundle = root / "bundle.tar.zst"
            with self.assertRaisesRegex(RuntimeError, "unrecognised cargo package id 'serde 1.0.2"):
                self.run_cache(root, metadata, "pack-compiled", "--context", "fixture-workspace-ci-test",
                               "--bundle", str(bundle), "--cargo-home", str(cargo), "--target", str(target))
            self.assertFalse(bundle.exists())

    def test_compiled_pack_refuses_without_this_jobs_cargo_messages(self):
        with tempfile.TemporaryDirectory() as directory, \
                patch.dict(cache.COMPILED_BUDGETS_MIB, {"fixture-workspace-ci-test": 1}, clear=True):
            root = Path(directory)
            cargo, target, metadata = self.cache_job(root)
            (target / "ci-reports/workspace/cargo-messages.jsonl").unlink()
            bundle = root / "bundle.tar.zst"
            with self.assertRaisesRegex(RuntimeError, "cargo-messages.jsonl"):
                self.run_cache(root, metadata, "pack-compiled", "--context", "fixture-workspace-ci-test", "--bundle", str(bundle),
                               "--cargo-home", str(cargo), "--target", str(target))
            self.assertFalse(bundle.exists())

    def test_shared_source_bundle_keeps_downloads_and_locked_checkouts(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            cargo, target, metadata = self.cache_job(root)
            bundle = root / "bundle.tar.zst"
            self.run_cache(root, metadata, "pack-sources", "--bundle", str(bundle), "--cargo-home", str(cargo),
                           "--target", str(target))
            self.assertEqual(self.restored_files(root, bundle), {
                "cargo-home/registry/cache/index-0000/serde-1.0.2.crate",
                "cargo-home/registry/cache/index-0000/windows-0.62.2.crate",
                "cargo-home/registry/index/index-0000/.cache/se/rd/serde",
                "cargo-home/git/db/gpui-0000/objects/pack/pack-1.pack",
                "cargo-home/git/checkouts/gpui-0000/abcdef0/src/lib.rs",
            })

    def test_a_source_bundle_answers_to_its_own_os_family_budget(self):
        # Windows downloads more crates than the other families, so one shared budget fits none of them well.
        for system, family in (("Linux", "linux"), ("Darwin", "darwin"), ("Windows", "windows")):
            with self.subTest(system=system), tempfile.TemporaryDirectory() as directory, \
                    patch.object(cache.platform, "system", return_value=system):
                root = Path(directory)
                cargo, target, metadata = self.cache_job(root)
                arguments = ("pack-sources", "--bundle", str(root / "bundle.tar.zst"), "--cargo-home", str(cargo),
                             "--target", str(target))
                others = {name: 0 for name in cache.SOURCE_FAMILIES - {family}}
                with patch.dict(cache.SOURCES_BUDGETS_MIB, {**others, family: 1}):
                    self.run_cache(root, metadata, *arguments)
                self.assertTrue((root / "bundle.tar.zst").exists())
                with patch.dict(cache.SOURCES_BUDGETS_MIB, {name: 1 for name in others} | {family: 0}), \
                        self.assertRaisesRegex(RuntimeError, "sources cache bundle is 0 MiB, over its 0 MiB budget"):
                    self.run_cache(root, metadata, *arguments)
                self.assertFalse((root / "bundle.tar.zst").exists())

    def test_only_budgeted_contexts_restore_compiled_bundles(self):
        with tempfile.TemporaryDirectory() as directory, \
                patch.dict(cache.COMPILED_BUDGETS_MIB, {"fixture-workspace-ci-test": 1}, clear=True), \
                patch.dict(os.environ, {"GITHUB_OUTPUT": ""}):
            root = Path(directory)
            (root / "Cargo.lock").write_text("lock")
            with patch.object(cache.platform, "platform", return_value="test-platform"):
                compiled = self.run_cache(root, {}, "key", "--context", "fixture-workspace-ci-test")
                clippy = self.run_cache(root, {}, "key", "--context", "fixture-clippy")
            self.assertIn("compiled=true\n", compiled)
            self.assertIn("compiled=false\n", clippy)

    def test_ci_finish_packs_only_after_the_whole_job_succeeded(self):
        # Inside a composite, success() sees only the action's steps; a skipped compile would pack a partial bundle.
        finish = (Path(__file__).resolve().parents[2] / ".github/actions/ci-finish/action.yml").read_text(encoding="utf-8")
        gates = re.findall(r"^      if: (.*)\n      shell: bash\n      run: python3 scripts/ci/cache\.py pack", finish,
                           re.MULTILINE)
        self.assertEqual(len(gates), 2)
        for gate in gates:
            self.assertIn("!cancelled() && job.status == 'success' && ", gate)

    def test_every_python_setup_pins_one_minor_version(self):
        github = Path(__file__).resolve().parents[2] / ".github"
        pins = {(path.name, version) for path in sorted(github.rglob("*.yml"))
                for version in re.findall(r'python-version: "([^"]+)"', path.read_text(encoding="utf-8"))}
        self.assertGreaterEqual(len(pins), 3)
        self.assertEqual(len({version for _, version in pins}), 1, pins)
        for name, version in pins:
            self.assertRegex(version, r"^\d+\.\d+$",
                             f"{name}: an exact patch makes setup-python reinstall when an image caches another patch")

    def test_no_artifact_upload_asks_for_more_than_the_retention_cap(self):
        github = Path(__file__).resolve().parents[2] / ".github"
        retention = re.compile(r"^[ \t]*retention-days:[ \t]*['\"]?(\d+)", re.MULTILINE)
        requests = [
            (path, int(days))
            for path in sorted(github.rglob("*.yml"))
            for days in retention.findall(path.read_text(encoding="utf-8"))
        ]
        self.assertTrue(requests, "expected at least one explicit artifact retention period")
        for path, days in requests:
            self.assertLessEqual(days, 7, f"{path} exceeds the repository's 7-day artifact limit")

    def test_every_job_running_ci_helpers_sets_up_their_python(self):
        # The runners' system Python 3.10 has no tomllib, which cache.py (and report.py through it) imports.
        for workflow in sorted((Path(__file__).resolve().parents[2] / ".github/workflows").glob("*.yml")):
            jobs = re.split(r"^  (?=[\w-]+:\n)", workflow.read_text(encoding="utf-8").split("\njobs:\n", 1)[-1], flags=re.MULTILINE)
            for job in jobs:
                for helper in re.finditer(r"scripts/ci/(?:report|cache)\.py", job):
                    with self.subTest(workflow=workflow.name, job=job.split(":", 1)[0]):
                        setup = re.search(r"actions/setup-python@|\./\.github/actions/ci-setup", job)
                        self.assertTrue(setup and setup.start() < helper.start())

    def test_dispatch_isolates_a_lane_and_required_ci_keeps_all_hosts(self):
        workflows = Path(__file__).resolve().parents[2] / ".github/workflows"
        workflow = (workflows / "cross-platform-tests.yml").read_text(encoding="utf-8")
        reusable, manual = workflow.split("  workflow_dispatch:\n")
        self.assertNotIn("      lane:", reusable)
        choices = re.search(r"lane:.*?options: \[(.*?)\]", manual, re.DOTALL)[1].split(", ")
        expected = {
            "ubuntu22-x64": ("ubuntu-22.04", "x86_64-unknown-linux-gnu"),
            "ubuntu22-arm64": ("ubuntu-22.04-arm", "aarch64-unknown-linux-gnu"),
            "macos15-arm64": ("macos-15", "aarch64-apple-darwin"),
            "macos26-arm64": ("macos-26", "aarch64-apple-darwin"),
            "macos15-x64": ("macos-15-intel", "x86_64-apple-darwin"),
            "windows-x64": ("windows-latest", "x86_64-pc-windows-msvc"),
            "windows-arm64": ("windows-11-arm", "aarch64-pc-windows-msvc"),
        }
        self.assertCountEqual(choices, ["all", "fedora45-x64", *expected])
        self.assertIn("if: inputs.lane != 'fedora45-x64'", manual)
        self.assertIn("if: inputs.lane == '' || inputs.lane == 'all' || inputs.lane == 'fedora45-x64'", manual)
        self.assertIn("inputs.lane && inputs.lane != 'all' && format('[{0}]', toJSON(inputs.lane))", manual)
        lanes = json.loads(re.search(r"\|\| '(\[.*?\])'", manual)[1])
        self.assertCountEqual(lanes, expected)
        mappings = re.findall(r"fromJSON\('(\{[^']*\})'\)\[matrix.name\]", manual)
        self.assertEqual(len(mappings), 2)
        runners, hosts = map(json.loads, mappings)
        self.assertEqual({name: (runners[name], hosts[name]) for name in runners.keys() | hosts.keys()}, expected)

    def test_manual_experiments_cannot_save_or_prune_shared_caches(self):
        github = Path(__file__).resolve().parents[2] / ".github"
        for path, count in [("actions/ci-finish/action.yml", 2), ("workflows/ci.yml", 1), ("workflows/rust.yml", 1)]:
            workflow = (github / path).read_text(encoding="utf-8")
            gates = [line for line in workflow.splitlines() if "github.event.repository.default_branch" in line]
            self.assertEqual(len(gates), count, path)
            for gate in gates:
                self.assertIn("github.event_name == 'push'", gate)
                self.assertNotIn("workflow_dispatch", gate)
        ci = (github / "workflows/ci.yml").read_text(encoding="utf-8")
        self.assertIn("github.event_name == 'workflow_dispatch' && github.run_id || github.ref", ci)
        complete = ci.split("  complete:\n", 1)[1]
        self.assertIn("PRUNE_CACHES: ${{ inputs.cold-cache != true && github.event_name == 'push'", complete)
        for operation in ("actions/checkout@", "scripts/ci/report.py caches --prune"):
            step, = [block for block in complete.split("\n      - ") if operation in block]
            self.assertIn("if: always() && env.PRUNE_CACHES == 'true'", step)

    def test_pull_request_workflows_wait_until_a_draft_is_ready(self):
        gate = "github.event.pull_request.draft != true"
        workflows = Path(__file__).resolve().parents[2] / ".github/workflows"
        gated = set()
        for path in workflows.glob("*.yml"):
            triggers, jobs = path.read_text(encoding="utf-8").split("\njobs:\n")
            if "\n  pull_request:\n" not in triggers:
                continue
            gated.add(path.name)
            self.assertIn("\n    types: [opened, synchronize, reopened, ready_for_review]\n", triggers, path.name)
            bodies = re.split(r"^  [\w-]+:\n", jobs, flags=re.MULTILINE)[1:]
            for body in bodies:
                conditions = re.findall(r"^    if: (.+)$", body, flags=re.MULTILINE)
                self.assertIn(conditions, ([gate], [f"always() && {gate}"]), path.name)
        self.assertEqual(gated, {"ci.yml", "deployment-ci.yml"})

    def test_build_experiments_are_manual_and_packing_stays_local(self):
        github = Path(__file__).resolve().parents[2] / ".github"
        workflow = (github / "workflows/cross-platform-tests.yml").read_text(encoding="utf-8")
        reusable, manual = workflow.split("  workflow_dispatch:\n")
        self.assertNotIn("build-experiment", reusable)
        self.assertIn("options: [baseline, reduced-optimization, fingerprints, cache-packing, runner-temp]", manual)
        self.assertIn("CI_BUILD_EXPERIMENT: ${{ inputs.build-experiment || 'baseline' }}", manual)
        finish = (github / "actions/ci-finish/action.yml").read_text(encoding="utf-8")
        self.assertEqual(manual.count("measure-cache: ${{ inputs.build-experiment == 'cache-packing' }}"), 2)
        probe, = (step for step in finish.split("    - name: ") if "inputs.measure-cache" in step)
        self.assertIn("github.event_name == 'workflow_dispatch'", probe)
        self.assertIn("inputs.measure-cache == 'true'", probe)
        self.assertIn("job.status == 'success'", probe)
        self.assertIn("pack-sources", probe)
        self.assertIn("CI_CACHE_COMPILED", probe)
        self.assertIn("pack-compiled", probe)
        self.assertNotIn("uses:", probe)

    @unittest.skipIf(os.name == "nt", "uses POSIX shell fixtures")
    def test_size_probe_checks_both_layers_and_propagates_either_failure(self):
        finish = (Path(__file__).resolve().parents[2] / ".github/actions/ci-finish/action.yml").read_text(encoding="utf-8")
        probe, = (step for step in finish.split("    - name: ") if "inputs.measure-cache" in step)
        script = probe.split("run: |\n")[1]
        for fail in ("pack-sources", "pack-compiled", ""):
            with self.subTest(fail=fail):
                result = subprocess.run(
                    ["bash", "-eo", "pipefail", "-c",
                     'python3() { echo "$2"; [[ "$2" != "$FAIL" ]]; }\n' + script],
                    env=dict(os.environ, CI_CACHE_COMPILED="true", CI_CACHE_CONTEXT="fixture", FAIL=fail),
                    capture_output=True, text=True)
                self.assertEqual(result.stdout.splitlines(), ["pack-sources", "pack-compiled"])
                self.assertEqual(result.returncode, int(bool(fail)), result.stderr)

    def test_compiled_lanes_exist_and_fit_the_cache_allowance(self):
        workflow = (Path(__file__).resolve().parents[2] / ".github/workflows/cross-platform-tests.yml").read_text(encoding="utf-8")
        self.assertIn("context: ${{ matrix.name }}-workspace-ci-test", workflow)
        lanes = json.loads(re.search(r"\|\| '(\[.*?\])'", workflow)[1])
        for context in cache.COMPILED_BUDGETS_MIB:
            self.assertIn(context.removesuffix("-workspace-ci-test"), lanes)
        # GitHub evicts beyond 10 GB per repository. The audit binary is the only other owned cache (7 MB).
        self.assertLessEqual(cache.CACHE_ALLOWANCE_BYTES, 10_000_000_000)
        budgets = sum(mib * cache.compiled_copies(context) for context, mib in cache.COMPILED_BUDGETS_MIB.items())
        budgets += sum(cache.SOURCES_BUDGETS_MIB.values())
        self.assertEqual(cache.compiled_copies("macos15-x64-workspace-ci-test"), 2)
        self.assertLessEqual(budgets * 1024**2 + 64 * 1024**2, cache.CACHE_ALLOWANCE_BYTES)

    def test_native_lanes_have_time_for_cold_builds_and_gui_tests(self):
        # A miss costs these lanes a cold compile and, on the default branch, the pack as well. windows-arm64
        # had the short limit: it passed every test in an hour and was cancelled while uploading its reports.
        workflow = (Path(__file__).resolve().parents[2] / ".github/workflows/cross-platform-tests.yml").read_text(encoding="utf-8")
        long_lanes = re.search(r"^    timeout-minutes: \$\{\{ inputs\.execution-samples > 1 && 180 \|\| \((.+)\) && 120 \|\| 90 \}\}$",
                               workflow, re.MULTILINE)
        expected = {context.removesuffix("-workspace-ci-test") for context in cache.COMPILED_BUDGETS_MIB}
        expected.add("macos26-arm64")
        self.assertLessEqual(expected, set(re.findall(r"matrix\.name == '([\w-]+)'", long_lanes[1])))

    def test_budget_changes_keep_every_cache_key(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(cache, "ROOT", Path(directory)), \
                patch.object(cache.platform, "platform", return_value="test-platform"), \
                patch.object(cache.subprocess, "check_output", return_value=b"rustc test"):
            root = Path(directory)
            (root / "Cargo.lock").write_text("lock")
            budgets = root / "scripts/ci/cache-budgets.toml"
            budgets.parent.mkdir(parents=True)
            original = Path(cache.__file__).with_name("cache-budgets.toml").read_text(encoding="utf-8")
            budgets.write_text(original, encoding="utf-8")
            before = cache.cache_keys("windows-x64-workspace-ci-test")
            source_budget = cache.SOURCES_BUDGETS_MIB["linux"]
            updated = original.replace(f"\nlinux = {source_budget}\n",
                                       f"\nlinux = {source_budget + 1}\n")
            self.assertNotEqual(updated, original)
            budgets.write_text(updated, encoding="utf-8")
            self.assertEqual(cache.cache_keys("windows-x64-workspace-ci-test"), before)

    def test_misspelled_budget_tables_are_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            budgets = Path(directory) / "cache-budgets.toml"
            sources = "[sources_mib]\nlinux = 1\ndarwin = 2\nwindows = 3\n"
            budgets.write_text(f'allowance_bytes = 1\n{sources}[compiled_mb]\nfixture-workspace-ci-test = 1\n')
            with self.assertRaisesRegex(ValueError, "exactly allowance_bytes, \\[sources_mib\\] and \\[compiled_mib\\]"):
                cache.load_budgets(budgets)
            budgets.write_text(budgets.read_text().replace("[compiled_mb]", "[compiled_mib]"))
            self.assertEqual(cache.load_budgets(budgets),
                             (1, {"linux": 1, "darwin": 2, "windows": 3}, {"fixture-workspace-ci-test": 1}))
            for broken in ("sources_mib = 640\n", "[sources_mib]\nlinux = 1\ndarwin = 2\n",
                           sources + "freebsd = 4\n"):
                with self.subTest(sources=broken):
                    budgets.write_text(f"allowance_bytes = 1\n{broken}[compiled_mib]\nfixture-workspace-ci-test = 1\n")
                    with self.assertRaisesRegex(ValueError, "\\[sources_mib\\] must define exactly darwin, linux, windows"):
                        cache.load_budgets(budgets)

    def test_ci_finish_reads_only_the_cache_state_ci_setup_exports(self):
        actions = Path(__file__).resolve().parents[2] / ".github/actions"
        setup = (actions / "ci-setup/action.yml").read_text(encoding="utf-8")
        exported = set(re.search(r"for name in ([A-Z_ ]+); do\n\s+echo \"\$name=\$\{!name\}\" >> \"\$GITHUB_ENV\"",
                                 setup)[1].split())
        finish = (actions / "ci-finish/action.yml").read_text(encoding="utf-8")
        read = set(re.findall(r"env\.(CI_[A-Z_]+)", finish)) | set(re.findall(r"\$(CI_[A-Z_]+)", finish))
        self.assertTrue({"CI_CACHE_COMPILED", "CI_CACHE_KEY", "CI_SOURCE_KEY"} <= read)
        self.assertEqual(read - exported, set())

    def test_contexts_without_a_compiled_budget_lose_their_bundles(self):
        def entry(context, created_at, scope="refs/heads/dev"):
            return {"key": f"gitcomet-ci-v3-compiled-{context}-image.compat0123456789-deps0123456789",
                    "ref": scope, "created_at": created_at}
        budgeted_old = entry("fixture-workspace-ci-test", "2026-10-14")
        budgeted_new = entry("fixture-workspace-ci-test", "2026-10-15")
        orphaned = entry("ubuntu22-x64-workspace-ci-test", "2026-10-15")
        sources = {"key": "gitcomet-ci-v3-sources-linux-deps0123456789",
                   "ref": "refs/heads/dev", "created_at": "2026-10-15"}
        with patch.object(report, "COMPILED_BUDGETS_MIB", {"fixture-workspace-ci-test": 1}):
            obsolete = report.obsolete_caches([budgeted_old, budgeted_new, orphaned, sources])
        self.assertCountEqual(obsolete, [budgeted_old, orphaned])


class RunnerTests(unittest.TestCase):
    def test_build_experiments_are_recorded_and_limited_to_compile_steps(self):
        suite = {"package-id": "app", "testcases": {"example": {"ignored": False}}}
        overrides = [f"profile.ci-test.package.gitcomet-{package}.opt-level=0"
                     for package in ("state", "git-gix", "ui-media")]
        for experiment in ("baseline", "reduced-optimization", "fingerprints", "cache-packing", "runner-temp"):
            with self.subTest(experiment=experiment), tempfile.TemporaryDirectory() as directory, \
                    patch.dict(os.environ, {"CI_BUILD_EXPERIMENT": experiment}), \
                    patch.object(runner, "REPORTS", Path(directory)), \
                    patch.object(runner, "run", side_effect=nextest_compile_output) as run_mock, \
                    patch.object(runner, "windows_linker_environment", return_value={"LINK": "retained"}), \
                    patch.object(runner, "prepare_runtime_binaries"), \
                    patch.object(runner, "package_names", return_value={"app": "gitcomet"}), \
                    patch.object(runner, "inventory", return_value={"rust-suites": {"bin": suite}}), \
                    patch.object(runner.subprocess, "check_output", return_value="rust"), redirect_stdout(io.StringIO()):
                for args in (["compile"], ["doc"], ["command", "--", "cargo", "build", "--profile", "ci-test"],
                             ["command", "--", "cargo", "build", "--profile", "ci-bench"]):
                    with patch.object(sys, "argv", ["run.py", *args]):
                        runner.main()
                coverage = json.loads((Path(directory) / "workspace/coverage.json").read_text())
                self.assertEqual(coverage["build_experiment"], experiment)
                self.assertEqual(len(run_mock.call_args_list), 7)
                for call in run_mock.call_args_list:
                    name, command = call.args
                    builds = name in ("workspace-compile", "workspace-doctests") or "ci-test" in command
                    configs = [command[i + 1] for i, arg in enumerate(command) if arg == "--config"]
                    self.assertEqual(configs, overrides if builds and experiment == "reduced-optimization" else [])
                    env = call.kwargs.get("env") or {}
                    if name == "workspace-compile":
                        self.assertEqual(env["LINK"], "retained")
                    if name == "workspace-compile" and experiment == "fingerprints":
                        self.assertEqual(env["CARGO_LOG"], "cargo::compiler::fingerprint=info")
                    else:
                        self.assertNotIn("CARGO_LOG", env)

    def watcher_stress_results(self, outcomes, *, fail_inventory=False):
        selected = {"state": {"package-id": "state", "testcases": {
            "required": {"ignored": False, "filter-match": {"status": "matches"}},
            "unrelated": {"ignored": False, "filter-match": {"status": "mismatch"}},
            "manual": {"ignored": True, "filter-match": {"status": "matches"}},
        }}}
        with tempfile.TemporaryDirectory() as directory, \
                patch.object(runner, "REPORTS", Path(directory)), \
                patch.object(runner, "prepare_runtime_binaries"), \
                patch.object(runner, "reuse_args", return_value=[]), \
                patch.object(runner, "package_names", return_value={"state": "gitcomet-state"}), \
                redirect_stdout(io.StringIO()):
            junit = Path(directory) / "nextest.xml"
            junit.write_text("stale")
            root = runner.paths("workspace") / "watcher-stress"
            root.mkdir()
            (root / "summary.json").write_text('{"success": true}')
            executions = []

            def invoke(name, command, **kwargs):
                self.assertNotIn("--stress-count", command)
                if "list" in command:
                    if fail_inventory:
                        raise RuntimeError("inventory failed")
                    Path(kwargs["output"]).write_text(json.dumps({"rust-suites": selected}))
                    return 0
                self.assertFalse(junit.exists(), "stale JUnit survived between iterations")
                self.assertEqual(command[command.index("--test-threads") + 1], "4")
                outcome = outcomes[len(executions)]
                executions.append(name)
                if isinstance(outcome, BaseException):
                    raise outcome
                code, report = outcome
                if report is not None:
                    junit.write_text(report)
                if isinstance(code, BaseException):
                    raise code
                return code

            error = None
            with patch.object(runner, "nextest_junit_path", return_value=junit), \
                    patch.object(runner, "run", side_effect=invoke):
                try:
                    runner.watcher_stress(iterations=len(outcomes), nextest_threads=4)
                except (RuntimeError, KeyboardInterrupt) as caught:
                    error = caught
            root = Path(directory) / "workspace/watcher-stress"
            summary = json.loads((root / "summary.json").read_text())
            reports = {index: (root / f"iteration-{index}/junit.xml").read_text()
                       for index in range(1, len(outcomes) + 1)
                       if (root / f"iteration-{index}/junit.xml").exists()}
            return error, summary, reports

    @staticmethod
    def watcher_junit(body=""):
        return '<testsuites><testsuite name="state"><testcase name="required">' + body + \
               '</testcase></testsuite></testsuites>'

    def test_ordinary_validation_rejects_failed_junit_even_with_successful_execution(self):
        suites = {"state": {"package-id": "state", "testcases": {"required": {"ignored": False}}}}
        with tempfile.TemporaryDirectory() as directory, redirect_stdout(io.StringIO()):
            junit = Path(directory) / "junit.xml"
            junit.write_text(self.watcher_junit('<failure message="panic"/>'))
            with self.assertRaisesRegex(RuntimeError, "reported 1 failed"):
                runner.check_nextest_results("workspace", suites, {"state": "gitcomet-state"}, junit)

    def test_watcher_stress_cannot_hide_an_earlier_failure_with_a_later_pass(self):
        failed = self.watcher_junit('<failure message="panic"/>')
        passed = self.watcher_junit()
        for code in (0, 100):
            with self.subTest(returncode=code):
                error, summary, reports = self.watcher_stress_results([(code, failed), (0, passed)])
                self.assertIsInstance(error, RuntimeError)
                self.assertFalse(summary["success"])
                self.assertEqual([row["success"] for row in summary["results"]], [False, True])
                self.assertEqual(reports, {1: failed, 2: passed})

    def test_watcher_stress_rejects_missing_malformed_incomplete_and_skipped_reports(self):
        error, summary, _ = self.watcher_stress_results([None], fail_inventory=True)
        self.assertIsInstance(error, RuntimeError)
        self.assertFalse(summary["success"])
        self.assertEqual(summary["results"], [])
        reports = (None, "broken XML", '<testsuites/>', self.watcher_junit().replace('<testsuites>', '<testsuites errors="1">'), self.watcher_junit().replace('<testsuites>', '<testsuites errors="invalid">'), '<testsuites><testsuite><testcase/></testsuite></testsuites>', self.watcher_junit('<skipped/>'),
                   self.watcher_junit('<error message="crash"/>'),
                   self.watcher_junit('<system-err>skipping Git-for-Windows shell startup</system-err>'),
                   self.watcher_junit('<system-err>skipping: git-lfs is not installed</system-err>'),
                   self.watcher_junit('<system-out>skipping syntax corpus test: unavailable</system-out>'))
        for report in reports:
            with self.subTest(report=report):
                error, summary, _ = self.watcher_stress_results([(0, report), (0, self.watcher_junit())])
                self.assertIsInstance(error, RuntimeError)
                self.assertFalse(summary["success"])
                self.assertEqual(len(summary["results"]), 2)

    def test_watcher_stress_keeps_nonzero_status_and_interruption(self):
        error, summary, _ = self.watcher_stress_results([(100, self.watcher_junit())])
        self.assertIsInstance(error, RuntimeError)
        self.assertFalse(summary["success"])
        error, summary, _ = self.watcher_stress_results([(0, self.watcher_junit()), KeyboardInterrupt()])
        self.assertIsInstance(error, KeyboardInterrupt)
        self.assertFalse(summary["success"])
        self.assertFalse(summary["results"][-1]["success"])
        partial = self.watcher_junit('<error message="interrupted"/>')
        error, summary, reports = self.watcher_stress_results([(KeyboardInterrupt(), partial)])
        self.assertIsInstance(error, KeyboardInterrupt)
        self.assertFalse(summary["success"])
        self.assertEqual(reports, {1: partial})

    def test_watcher_stress_validates_selected_coverage_and_preserves_worktree_cases(self):
        error, summary, reports = self.watcher_stress_results([(0, self.watcher_junit())] * 2)
        self.assertIsNone(error)
        self.assertTrue(summary["success"])
        self.assertEqual(len(reports), 2)
        self.assertIn("::worktree_redirect::", runner.WATCHER_FILTER)
        self.assertIn("::selective::", runner.WATCHER_FILTER)

    def test_pure_batch_partition_is_explicit_and_preserves_ignored_tests(self):
        suite = {"package-name": "gitcomet-core", "package-id": "core", "kind": "lib",
                 "testcases": {"conflict_session::pure": {"ignored": False},
                               "conflict_session::ignored": {"ignored": True},
                               "process::integration": {"ignored": False}}}
        suites = {"gitcomet-core": suite, "gitcomet-core::integration": dict(suite, kind="test")}
        for platform_name in ("win32", "linux", "darwin"):
            with self.subTest(platform=platform_name), patch.object(runner.sys, "platform", platform_name):
                batches = runner.pure_batches(suites)
                expected = {("gitcomet-core", "conflict_session::pure")} if platform_name == "win32" else set()
                self.assertEqual(runner.batched_test_names(batches), expected)
                self.assertEqual(runner.pure_batches(suites, "off"), [])
                self.assertEqual(len(runner.pure_batches(suites, "on")), 1)

    def test_pure_batch_rejects_wrong_names_and_duplicate_results(self):
        suite = {"binary-path": "unused", "cwd": runner.ROOT,
                 "testcases": {"conflict_session::a": {"ignored": False},
                               "conflict_session::b": {"ignored": False}}}
        with tempfile.TemporaryDirectory() as directory, patch.object(runner, "REPORTS", Path(directory)), \
                patch.object(runner, "suite_env", return_value={}), patch.object(runner, "run", return_value=0):
            log = Path(directory) / "core-gitcomet-core-conflict_session--.log"
            for names in (("a", "a"), ("a", "wrong"), ("a", "b")):
                log.write_text("".join(f"test conflict_session::{name} ... ok\n" for name in names) +
                               "test result: ok. 2 passed; 0 failed;\n")
                if names == ("a", "b"):
                    runner.run_suite("core", "gitcomet-core", suite, test_filter="conflict_session::", verify_names=True)
                else:
                    with self.assertRaisesRegex(RuntimeError, "test-name coverage mismatch"):
                        runner.run_suite("core", "gitcomet-core", suite, test_filter="conflict_session::", verify_names=True)
            log.write_text("test conflict_session::a - should panic ... ok\n"
                           "test conflict_session::b ... ok\ntest result: ok. 2 passed; 0 failed;\n")
            runner.run_suite("core", "gitcomet-core", suite, test_filter="conflict_session::", verify_names=True)

    def test_nextest_rejects_duplicate_or_also_batched_results(self):
        suites = {"gitcomet-core": {"package-id": "core", "testcases": {
            "pure": {"ignored": False}, "isolated": {"ignored": False}}}}
        with tempfile.TemporaryDirectory() as directory, patch.object(runner, "REPORTS", Path(directory)):
            junit = Path(directory) / "junit.xml"
            for names in (("isolated", "isolated"), ("pure", "isolated"), ("isolated",)):
                junit.write_text('<testsuites><testsuite name="gitcomet-core">' +
                                 ''.join(f'<testcase name="{name}"/>' for name in names) + '</testsuite></testsuites>')
                if names == ("isolated",):
                    runner.check_nextest_results("core", suites, {"core": "gitcomet-core"}, junit,
                                                 excluded={("gitcomet-core", "pure")})
                else:
                    with self.assertRaisesRegex(RuntimeError, "coverage mismatch"):
                        runner.check_nextest_results("core", suites, {"core": "gitcomet-core"}, junit,
                                                     excluded={("gitcomet-core", "pure")})

    @unittest.skipUnless(os.name == "nt", "Windows runtime DLL search policy")
    def test_runtime_search_retains_dlls_helpers_and_unreadable_paths(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(runner, "REPORTS", Path(directory) / "reports"):
            target = Path(directory) / "target"
            for name, filename in (("static", "native.lib"), ("dynamic", "native.DLL"), ("helper", "tool.exe"), ("batch", "tool.cmd")):
                (target / name).mkdir(parents=True)
                (target / name / filename).touch()
            linked = ["static", "dynamic", "helper", "batch", "missing"]
            path = runner.paths("workspace") / "binaries.json"
            path.write_text(json.dumps({"rust-build-meta": {"target-directory": str(target), "linked-paths": linked}}))
            original = path.read_bytes()
            runner.prepare_runtime_binaries("workspace")
            self.assertEqual(set(json.loads(path.read_text())["rust-build-meta"]["linked-paths"]), {"dynamic", "helper", "batch", "missing"})
            self.assertEqual(path.with_name("binaries-original.json").read_bytes(), original)
            runner.prepare_runtime_binaries("workspace")
            self.assertEqual(path.with_name("binaries-original.json").read_bytes(), original)

    def test_ui_harness_environment_isolates_personal_settings_after_binary_relocation(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(runner, "REPORTS", Path(directory)), \
                patch.dict(os.environ, {"GITCOMET_SESSION_FILE": "personal-session.json"}), runner.ExitStack() as cleanup:
            metadata = runner.paths("ui") / "binaries.json"
            metadata.write_text(json.dumps({"rust-build-meta": {"target-directory": directory}}))
            suite = {"package-name": runner.UI, "binary-path": str(Path(directory) / "renamed.exe")}
            first = runner.suite_env("ui", suite, cleanup=cleanup)
            second = runner.suite_env("ui", suite, cleanup=cleanup)
            self.assertNotIn("GITCOMET_SESSION_FILE", first)
            self.assertEqual(first["GITCOMET_DISABLE_SESSION_PERSIST"], "1")
            self.assertEqual(os.environ["GITCOMET_SESSION_FILE"], "personal-session.json")
            if os.name == "nt":
                self.assertNotEqual(first["LOCALAPPDATA"], second["LOCALAPPDATA"])
                self.assertTrue(Path(first["LOCALAPPDATA"]).is_relative_to(directory))
                self.assertTrue(Path(first["LOCALAPPDATA"]).is_dir())

    def test_metadata_keeps_feature_switches_but_not_package_selection(self):
        self.assertEqual(runner.feature_args(runner.CONTEXTS["app"]), ["--no-default-features", "--features", "gix"])
        self.assertEqual(runner.feature_args(runner.CONTEXTS["workspace"]),
                         ["--no-default-features", "--features", "gix,gitcomet-ui-gpui?/default"])
        self.assertEqual(runner.feature_args(runner.CONTEXTS["core"]), [])
        self.assertEqual(runner.feature_args(runner.CONTEXTS["example"]), [])

    def test_the_example_product_builds_outside_the_workspace_context(self):
        workspace = runner.CONTEXTS["workspace"]
        for package in runner.EXAMPLE_PACKAGES:
            self.assertIn(package, workspace[workspace.index("--exclude"):])
            self.assertIn(package, runner.CONTEXTS["example"])

    def test_every_gpui_harness_runs_in_libtest_with_isolated_settings(self):
        packages = {"core": "gitcomet-core", "ui": runner.UI, "kit": "gitcomet-ui-kit",
                    "media": "gitcomet-ui-media", "terminal": "gitcomet-ui-terminal",
                    "example": "gitcomet-extension-example"}
        self.assertEqual(runner.gpui_packages(packages), runner.GPUI_PACKAGES)
        self.assertEqual(runner.nextest_filter([], runner.gpui_packages(packages)),
                         "not (package(=gitcomet-ui-gpui) | package(=gitcomet-ui-kit) | "
                         "package(=gitcomet-ui-media) | package(=gitcomet-ui-terminal) | "
                         "package(=gitcomet-extension-example))")
        # A package absent from the metadata cannot appear in a filterset.
        self.assertEqual(runner.gpui_packages({"core": "gitcomet-core", "ui": runner.UI}), (runner.UI,))
        self.assertIsNone(runner.nextest_filter([], ()))
        self.assertFalse(runner.uses_libtest("gitcomet-core"))
        with tempfile.TemporaryDirectory() as directory, patch.object(runner, "REPORTS", Path(directory)), \
                patch.dict(os.environ, {"GITCOMET_SESSION_FILE": "personal-session.json"}), runner.ExitStack() as cleanup:
            (runner.paths("kit") / "binaries.json").write_text(
                json.dumps({"rust-build-meta": {"target-directory": directory}}))
            for package in runner.GPUI_PACKAGES:
                with self.subTest(package=package):
                    self.assertTrue(runner.uses_libtest(package))
                    env = runner.suite_env("kit", {"package-name": package, "binary-path": str(Path(directory) / "t")},
                                           cleanup=cleanup)
                    self.assertNotIn("GITCOMET_SESSION_FILE", env)
                    self.assertEqual(env["GITCOMET_DISABLE_SESSION_PERSIST"], "1")

    def test_ui_appdata_is_removed_after_success_failure_and_interruption(self):
        # Exercise Windows appdata ownership on any host without changing
        # pathlib's platform-dependent Path implementation.
        from types import SimpleNamespace
        windows_os = SimpleNamespace(name="nt", environ=os.environ, pathsep=os.pathsep)
        for outcome in (0, 1, TimeoutError("suite timeout"), KeyboardInterrupt()):
            with self.subTest(outcome=outcome), tempfile.TemporaryDirectory() as directory, \
                    patch.object(runner, "REPORTS", Path(directory)), patch.object(runner, "os", windows_os):
                metadata = runner.paths("ui") / "binaries.json"
                metadata.write_text(json.dumps({"rust-build-meta": {"target-directory": directory}}))
                suite = {"package-name": runner.UI, "binary-path": str(Path(directory) / "ui.exe"),
                         "cwd": directory, "testcases": {"test": {"ignored": False}}}
                created = []
                def execute(name, command, **kwargs):
                    appdata = Path(kwargs["env"]["LOCALAPPDATA"])
                    self.assertTrue(appdata.is_dir())
                    self.assertEqual(kwargs["env"]["APPDATA"], str(appdata))
                    (appdata / "settings.json").write_text("{}")
                    created.append(appdata)
                    if isinstance(outcome, BaseException):
                        raise outcome
                    (Path(directory) / "ui-suite-all.log").write_text("test test ... ok\ntest result: ok. 1 passed; 0 failed;\n")
                    return outcome
                with patch.object(runner, "run", side_effect=execute):
                    if isinstance(outcome, BaseException):
                        with self.assertRaises(type(outcome)):
                            runner.run_suite("ui", "suite", suite)
                    else:
                        self.assertEqual(runner.run_suite("ui", "suite", suite), outcome)
                self.assertEqual(len(created), 1)
                self.assertFalse(created[0].exists())

    def test_locked_ui_appdata_cannot_replace_the_suite_result(self):
        # A straggling child or antivirus can hold a file in the per-suite appdata.
        from types import SimpleNamespace
        windows_os = SimpleNamespace(name="nt", environ=os.environ, pathsep=os.pathsep)
        real_unlink = os.unlink

        def locked_unlink(path, *args, **kwargs):
            if os.path.basename(path) == "locked.db":
                raise PermissionError(errno.EACCES, "file is in use by another process", path)
            return real_unlink(path, *args, **kwargs)

        for outcome in (0, 1):
            with self.subTest(outcome=outcome), tempfile.TemporaryDirectory() as directory, \
                    patch.object(runner, "REPORTS", Path(directory)), patch.object(runner, "os", windows_os):
                (runner.paths("ui") / "binaries.json").write_text(
                    json.dumps({"rust-build-meta": {"target-directory": directory}}))
                suite = {"package-name": runner.UI, "binary-path": str(Path(directory) / "ui.exe"),
                         "cwd": directory, "testcases": {"test": {"ignored": False}}}

                def execute(name, command, **kwargs):
                    (Path(kwargs["env"]["LOCALAPPDATA"]) / "locked.db").write_text("held")
                    (Path(directory) / "ui-suite-all.log").write_text("test test ... ok\ntest result: ok. 1 passed; 0 failed;\n")
                    return outcome

                with patch.object(runner, "run", side_effect=execute), patch.object(os, "unlink", locked_unlink):
                    self.assertEqual(runner.run_suite("ui", "suite", suite), outcome)

    def test_nextest_reports_use_the_configured_store_and_inherited_profile(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(runner, "ROOT", Path(directory)):
            config = Path(directory) / ".config/nextest.toml"
            config.parent.mkdir()
            config.write_text('[profile.ci.junit]\npath = "results.xml"\n'
                              '[profile.child]\ninherits = "ci"\n')
            self.assertEqual(runner.nextest_junit_path("child"),
                             Path(directory) / "target/nextest/child/results.xml")
            config.write_text('[store]\ndir = "reports"\n' + config.read_text())
            self.assertEqual(runner.nextest_junit_path("child"),
                             Path(directory) / "reports/child/results.xml")
            with self.assertRaisesRegex(ValueError, "No JUnit path"):
                runner.nextest_junit_path("unknown")

    def test_coverage_runner_labels_follow_the_executed_batching_mode(self):
        suite = {"package-id": "core", "package-name": "gitcomet-core", "kind": "lib", "binary-name": "gitcomet_core",
                 "testcases": {"conflict_session::pure": {"ignored": False}, "process::isolated": {"ignored": False}}}
        suites = {"gitcomet-core": suite}
        for platform_name, mode in product(("win32", "linux"), ("auto", "on", "off")):
            with self.subTest(platform=platform_name, mode=mode), tempfile.TemporaryDirectory() as directory, \
                    patch.object(runner, "REPORTS", Path(directory)), \
                    patch.object(runner.sys, "platform", platform_name), \
                    patch.object(runner, "package_names", return_value={"core": "gitcomet-core"}), \
                    patch.object(runner, "inventory", return_value={"rust-suites": suites}), \
                    patch.object(runner, "windows_linker_environment", return_value=None), \
                    patch.object(runner, "prepare_runtime_binaries"), \
                    patch.object(runner.subprocess, "check_output", return_value="rust"):
                target = Path(directory)
                # Compile and test are separate CLI invocations; only the latter knows the mode.
                with patch.object(runner, "run", side_effect=nextest_compile_output), redirect_stdout(io.StringIO()):
                    runner.compile_tests("workspace", "ci-test")
                (target / "nextest/ci").mkdir(parents=True)
                routed = {}

                def run_nextest(name, command, **kwargs):
                    # Without a GPUI package or a batch there is nothing to exclude.
                    expression = command[command.index("-E") + 1] if "-E" in command else ""
                    ran = ["process::isolated"] if "conflict_session" in expression else \
                          ["conflict_session::pure", "process::isolated"]
                    routed.update(dict.fromkeys(ran, "nextest"))
                    (target / "nextest/ci/junit.xml").write_text('<testsuites><testsuite name="gitcomet-core">' +
                        "".join(f'<testcase name="{name}"/>' for name in ran) + "</testsuite></testsuites>")
                    return 0

                def run_pure(context, binary_id, suite, **kwargs):
                    routed["conflict_session::pure"] = "libtest-pure"
                    return 0

                with patch.object(runner, "nextest_junit_path", return_value=target / "nextest/ci/junit.xml"), \
                        patch.object(runner, "run", side_effect=run_nextest), \
                        patch.object(runner, "run_suite", side_effect=run_pure):
                    runner.execute("workspace", batch_pure_tests=mode)
                coverage = json.loads((target / "workspace/coverage.json").read_text())
                self.assertEqual({test["test"]: test["runner"] for test in coverage["tests"]}, routed)

    @staticmethod
    def git_integration_suites():
        targets = {
            "gitcomet": ("difftool_git_integration", "mergetool_git_integration", "standalone_tool_mode_integration"),
            "gitcomet-core": ("git_tool_contracts",),
            "gitcomet-git-gix": ("submodules_integration", "remote_management_integration", "status_integration",
                                 "refs_integration", "upstream_integration", "upstream_divergence_integration", "log_integration"),
        }
        return {name: {"package-id": package, "binary-name": name, "testcases": {"required": {"ignored": False}}}
                for package, names in targets.items() for name in names}

    @staticmethod
    def write_junit(path, suites):
        path.write_text('<testsuites>' + ''.join(
            f'<testsuite name="{name}"><testcase name="required"/></testsuite>' for name in suites
        ) + '</testsuites>')

    def test_schedules_share_routing_and_cpu_budgets_on_every_platform(self):
        packages = {name: name for name in ("gitcomet", "gitcomet-git-gix", "gitcomet-core", runner.UI)}
        nextest_suites = self.git_integration_suites()
        nextest_suites["core"] = {"package-id": "gitcomet-core", "binary-name": "gitcomet_core", "testcases": {"required": {"ignored": False}}}
        ui_suites = {"ui": {"package-id": runner.UI, "binary-name": "gitcomet_ui_gpui"}}
        for platform_name, (schedule, threads, ui_threads), (cpus, group), profile in product(
                ("linux", "darwin", "win32"), (("serial", None, None), ("serial", 8, None),
                                               ("serial", None, 8), ("serial", 6, 8), ("balanced", None, None)),
                ((1, "both"), (3, "both"), (4, "both"), (4, "nextest"), (4, "libtest")), runner.NEXTEST_PROFILES):
            with self.subTest(platform=platform_name, schedule=schedule, cpus=cpus, group=group, profile=profile), \
                    tempfile.TemporaryDirectory() as directory, patch.object(runner, "REPORTS", Path(directory)), \
                    patch.object(runner.sys, "platform", platform_name), \
                    patch.object(runner, "available_cpus", return_value=cpus):
                selected = (nextest_suites | ui_suites) if group == "both" else nextest_suites if group == "nextest" else ui_suites
                parallel = schedule == "balanced" and cpus > 1 and group == "both"
                target = Path(directory)
                (target / "workspace").mkdir()
                (target / "workspace/binaries.json").write_text(json.dumps({"rust-build-meta": {"target-directory": str(target / "cargo-artifacts")}}))
                (target / "workspace/coverage.json").write_text(json.dumps(
                    dict(runner.compiled_fingerprints("workspace", selected), tests=[])))
                (target / "nextest" / profile).mkdir(parents=True)
                junit = target / "nextest" / profile / "junit.xml"
                junit.write_text("stale results must be removed before execution")
                barrier, completed = threading.Barrier(2), []

                def run_nextest(name, command, **kwargs):
                    self.assertNotEqual(group, "libtest")
                    self.assertEqual(command[command.index("-E") + 1], f"not package(={runner.UI})")
                    self.assertEqual(command[command.index("--profile") + 1], profile)
                    if parallel:
                        self.assertEqual(command[-2:], ["--test-threads", str(cpus - max(1, cpus // 2))])
                        barrier.wait(timeout=30)
                    elif threads is not None:
                        self.assertEqual(command[-2:], ["--test-threads", str(threads)])
                    else:
                        self.assertNotIn("--test-threads", command)
                    self.assertNotIn("--target-dir", command, "build flags conflict with reused metadata")
                    self.assertFalse(junit.exists(), "a previous report must not satisfy this run")
                    self.write_junit(junit, nextest_suites)
                    completed.append("nextest")
                    return 0

                def run_ui(context, binary, suite, **kwargs):
                    self.assertEqual(binary, "ui", "Git integration suites must run through nextest")
                    if parallel:
                        self.assertEqual(kwargs["threads"], max(1, cpus // 2))
                        barrier.wait(timeout=30)
                    else:
                        self.assertEqual(completed, [] if group == "libtest" else ["nextest"])
                        self.assertEqual(kwargs.get("threads"), ui_threads)
                    completed.append("ui")
                    return 0

                with patch.object(runner, "nextest_junit_path", return_value=junit), \
                        patch.object(runner, "package_names", return_value=packages), \
                        patch.object(runner, "inventory", return_value={"rust-suites": selected}), \
                        patch.object(runner, "run", side_effect=run_nextest), patch.object(runner, "run_suite", side_effect=run_ui):
                    runner.execute("workspace", schedule, threads, profile, ui_threads)
                expected = ["nextest", "ui"] if group == "both" else ["nextest"] if group == "nextest" else ["ui"]
                self.assertCountEqual(completed, expected)
                execution = json.loads((target / "workspace/execution.json").read_text())
                self.assertTrue(execution["success"])
                self.assertEqual(execution["cpus"], cpus)
                self.assertEqual(execution["nextest_profile"], profile)
                self.assertEqual(execution["effective_schedule"], "balanced" if parallel else "serial")
                self.assertEqual(execution["ui_threads"], ui_threads)
                self.assertEqual(execution["effective_ui_threads"], max(1, cpus // 2) if parallel else ui_threads or cpus)
                self.assertEqual(execution["effective_nextest_threads"], cpus - max(1, cpus // 2) if parallel else threads or cpus)

    def test_invalid_concurrency_is_rejected_before_running(self):
        for schedule, threads in [("serial", 0), ("serial", -1), ("balanced", 0)]:
            with self.subTest(schedule=schedule, threads=threads), self.assertRaises(ValueError):
                runner.execute("workspace", schedule, threads)
            with self.subTest(schedule=schedule, ui_threads=threads), self.assertRaises(ValueError):
                runner.execute("workspace", schedule, ui_threads=threads)
        with self.assertRaises(ValueError):
            runner.execute("workspace", nextest_profile="unknown")

    def test_runner_temp_trial_moves_fixtures_only_when_selected(self):
        names = ("TMP", "TEMP", "TMPDIR")
        with tempfile.TemporaryDirectory() as directory:
            system = {name: "system-temp" for name in names}
            for experiment in ("baseline", "reduced-optimization"):
                with self.subTest(experiment=experiment), \
                        patch.dict(os.environ, {**system, "CI_BUILD_EXPERIMENT": experiment, "RUNNER_TEMP": directory}):
                    runner.use_runner_temp()
                    self.assertEqual({name: os.environ[name] for name in names}, system)
            with patch.dict(os.environ, {**system, "CI_BUILD_EXPERIMENT": "runner-temp", "RUNNER_TEMP": directory}):
                runner.use_runner_temp()
                fixtures = Path(directory) / "gitcomet-ci-tmp"
                self.assertEqual({os.environ[name] for name in names}, {str(fixtures)})
                self.assertTrue(fixtures.is_dir())

    def test_runner_temp_trial_refuses_to_run_tests_without_a_runner_directory(self):
        environment = {name: value for name, value in os.environ.items() if name != "RUNNER_TEMP"}
        with patch.dict(os.environ, {**environment, "CI_BUILD_EXPERIMENT": "runner-temp"}, clear=True), \
                patch.object(runner, "prepare_runtime_binaries", side_effect=AssertionError("the tests started")), \
                self.assertRaisesRegex(RuntimeError, "RUNNER_TEMP"):
            runner.execute("workspace")

    def test_parallel_failure_cancels_a_running_process_tree_and_records_it(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(runner, "REPORTS", Path(directory)), \
                patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": ""}), redirect_stdout(io.StringIO()):
            heartbeat = Path(directory) / "heartbeat"
            second_heartbeat = Path(directory) / "second-heartbeat"
            child = ("import pathlib, sys, time\npath = pathlib.Path(sys.argv[1])\n"
                     "while True:\n    path.write_text(str(time.monotonic_ns()))\n    time.sleep(0.02)\n")
            parent = ("import subprocess, sys, time; "
                      "subprocess.Popen([sys.executable, '-c', sys.argv[1], sys.argv[2]]); time.sleep(60)")

            def fail_after_start(**kwargs):
                deadline = time.monotonic() + 30
                while not (heartbeat.exists() and second_heartbeat.exists()) and time.monotonic() < deadline:
                    time.sleep(0.02)
                self.assertTrue(heartbeat.exists(), "child did not start")
                self.assertTrue(second_heartbeat.exists(), "third family did not start")
                raise RuntimeError("inventory failure")

            with self.assertRaisesRegex(RuntimeError, "inventory failure"):
                runner.run_parallel([
                    partial(runner.run, "cancelled", [sys.executable, "-c", parent, child, str(heartbeat)], timeout=60),
                    partial(runner.run, "also-cancelled", [sys.executable, "-c", parent, child, str(second_heartbeat)], timeout=60),
                    fail_after_start,
                ])
            before = heartbeat.read_text()
            second_before = second_heartbeat.read_text()
            time.sleep(0.15)
            self.assertEqual(heartbeat.read_text(), before, "descendant survived cancellation")
            self.assertEqual(second_heartbeat.read_text(), second_before, "third family survived cancellation")
            timings = [json.loads(line) for line in (Path(directory) / "timings.jsonl").read_text().splitlines()]
            self.assertEqual(len(timings), 2)
            for timing in timings:
                self.assertTrue(timing["cancelled"])
                self.assertEqual(timing["returncode"], 130)

    def test_failed_runner_does_not_skip_other_tests_on_any_platform(self):
        packages = {"core": "gitcomet-core", "ui": runner.UI}
        suites = {"core": {"package-id": "core", "binary-name": "gitcomet_core", "testcases": {"required": {"ignored": False}}},
                  "ui": {"package-id": "ui", "binary-name": "gitcomet_ui_gpui"}}
        # A failed test as nextest reports it: exit status 100, failure counts and the failed case.
        failed_report = ('<testsuites failures="1" errors="0"><testsuite name="core" failures="1" errors="0">'
                         '<testcase name="required"><failure type="test failure"/></testcase></testsuite></testsuites>')
        for platform_name, schedule, failed in product(("linux", "darwin", "win32"), ("serial", "balanced"),
                                                       ("nextest-test", "nextest-status", "ui")):
            with self.subTest(platform=platform_name, schedule=schedule, failed=failed), \
                    tempfile.TemporaryDirectory() as directory, patch.object(runner, "REPORTS", Path(directory)), \
                    patch.object(runner.sys, "platform", platform_name), patch.object(runner, "available_cpus", return_value=4), \
                    redirect_stdout(io.StringIO()) as console:
                target = Path(directory)
                (target / "workspace").mkdir()
                (target / "workspace/binaries.json").write_text(json.dumps({"rust-build-meta": {"target-directory": directory}}))
                (target / "workspace/coverage.json").write_text(json.dumps(
                    dict(runner.compiled_fingerprints("workspace", suites), tests=[])))
                (target / "nextest/ci").mkdir(parents=True)
                completed = []

                def run_nextest(*args, **kwargs):
                    if failed == "nextest-test":
                        (target / "nextest/ci/junit.xml").write_text(failed_report)
                    else:
                        self.write_junit(target / "nextest/ci/junit.xml", ["core"])
                    completed.append("nextest")
                    return 100 if failed.startswith("nextest") else 0

                def run_ui(*args, **kwargs):
                    completed.append("ui")
                    return 1 if failed == "ui" else 0

                with patch.object(runner, "nextest_junit_path", return_value=target / "nextest/ci/junit.xml"), \
                        patch.object(runner, "package_names", return_value=packages), \
                        patch.object(runner, "inventory", return_value={"rust-suites": suites}), \
                        patch.object(runner, "run", side_effect=run_nextest), patch.object(runner, "run_suite", side_effect=run_ui):
                    with self.assertRaisesRegex(RuntimeError, "test execution failed"):
                        runner.execute("workspace", schedule)
                self.assertCountEqual(completed, ["nextest", "ui"], "one failed runner must not skip the rest")
                self.assertEqual("::error title=Test failed::workspace: core required" in console.getvalue().splitlines(),
                                 failed == "nextest-test", "a failed test is named on the run page")
                execution = json.loads((target / "workspace/execution.json").read_text())
                self.assertFalse(execution["success"])
                self.assertEqual(execution["effective_schedule"], schedule)

    def test_all_git_integration_suites_require_nextest_results_on_every_platform(self):
        suites = self.git_integration_suites()
        packages = {suite["package-id"]: suite["package-id"] for suite in suites.values()}
        with tempfile.TemporaryDirectory() as directory, patch.object(runner, "REPORTS", Path(directory)):
            junit = Path(directory) / "junit.xml"
            for platform_name in ("linux", "darwin", "win32"):
                with self.subTest(platform=platform_name), patch.object(runner.sys, "platform", platform_name):
                    self.write_junit(junit, suites)
                    runner.check_nextest_results("workspace", suites, packages, junit)
                    for missing in suites:
                        with self.subTest(missing=missing):
                            self.write_junit(junit, [name for name in suites if name != missing])
                            with self.assertRaisesRegex(RuntimeError, "1 missing, 0 unexpected"):
                                runner.check_nextest_results("workspace", suites, packages, junit)

    def test_silent_timeout_kills_descendants_and_records_failure(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(runner, "REPORTS", Path(directory)), \
                patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": ""}), redirect_stdout(io.StringIO()):
            heartbeat = Path(directory) / "heartbeat"
            child = ("import pathlib, sys, time\n"
                     "path = pathlib.Path(sys.argv[1])\n"
                     "while True:\n"
                     "    path.write_text(str(time.monotonic_ns()))\n"
                     "    time.sleep(0.02)\n")
            parent = ("import subprocess, sys, time; "
                      "subprocess.Popen([sys.executable, '-c', sys.argv[1], sys.argv[2]]); "
                      "time.sleep(60)")
            # On a loaded machine the timeout can pass before the descendant
            # runs, which proves nothing about it. Only then allow it more time.
            for timeout in (3 if os.name == "nt" else 1, 10, 30):
                with self.assertRaises(subprocess.CalledProcessError) as raised:
                    runner.run("hung-suite", [sys.executable, "-c", parent, child, str(heartbeat)], timeout=timeout)
                self.assertEqual(raised.exception.returncode, 124)
                if heartbeat.exists():
                    break
            self.assertTrue(heartbeat.exists(), "the descendant never started")
            before = heartbeat.read_text()
            time.sleep(0.15)
            self.assertEqual(heartbeat.read_text(), before, "descendant survived timeout")
            timing = json.loads((Path(directory) / "timings.jsonl").read_text().splitlines()[-1])
            self.assertTrue(timing["timed_out"])
            self.assertEqual(timing["returncode"], 124)

    def test_nonzero_child_status_is_not_masked(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(runner, "REPORTS", Path(directory)), \
                patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": ""}), redirect_stdout(io.StringIO()):
            with self.assertRaises(subprocess.CalledProcessError) as raised:
                runner.run("failure", [sys.executable, "-c", "print('failure output'); raise SystemExit(7)"])
            self.assertEqual(raised.exception.returncode, 7)
            timing = json.loads((Path(directory) / "timings.jsonl").read_text())
            self.assertEqual(timing["returncode"], 7)
            self.assertIn("failure output", (Path(directory) / "failure.log").read_text())

    def test_cli_and_imported_runner_preserve_unicode_with_legacy_stdio_encoding(self):
        stdout = "──────── nextest ────────\nPASS 日本語 🦀\n"
        stderr = "diagnostic: 中文 → 🦀\n"
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            script = root / "scripts/ci/run.py"
            script.parent.mkdir(parents=True)
            script.write_bytes(Path(runner.__file__).read_bytes())
            env = dict(os.environ, PYTHONIOENCODING="cp1252:strict", PYTHONUTF8="0", GITHUB_STEP_SUMMARY="")
            for code, imported in product((0, 7), (False, True)):
                with self.subTest(child_exit=code, imported=imported):
                    name = f"unicode-{code}-{imported}"
                    child = (f"import sys; sys.stdout.buffer.write({stdout.encode('utf-8')!r}); "
                             f"sys.stdout.buffer.flush(); sys.stderr.buffer.write({stderr.encode('utf-8')!r}); "
                             f"sys.stderr.buffer.flush(); sys.exit({code})")
                    # Success exercises log forwarding; failure also exercises
                    # a Unicode command argument in the CLI's error on stderr.
                    extra = ["日本語/🦀.txt"] if code else []
                    child_command = [sys.executable, "-c", child, *extra]
                    invocation = ([sys.executable, "-c", f"import run; run.run({name!r}, {child_command!r})"]
                                  if imported else [sys.executable, str(script), "command", "--name", name, "--", *child_command])
                    result = subprocess.run(invocation, env=env, cwd=script.parent,
                        stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=15)
                    self.assertEqual(result.returncode, 1 if code else 0,
                                     result.stderr.decode("utf-8", errors="replace"))
                    console = result.stdout.decode("utf-8").replace("\r\n", "\n")
                    self.assertIn(stdout, console)
                    self.assertIn(stderr, console)
                    reports = root / "target/ci-reports"
                    self.assertEqual((reports / f"{name}.log").read_text(encoding="utf-8"), stdout + stderr)
                    timing = json.loads((reports / "timings.jsonl").read_text(encoding="utf-8").splitlines()[-1])
                    self.assertEqual(timing["returncode"], code)
                    self.assertFalse(timing["timed_out"])
                    if code:
                        self.assertIn(extra[0], result.stderr.decode("utf-8"))

    def test_missing_smoke_selector_fails_before_execution(self):
        suite = {"testcases": {"real_test": {"ignored": False}}}
        with self.assertRaisesRegex(RuntimeError, "matches no tests"):
            runner.run_suite("app", "app::smoke", suite, test_filter="misspelled", exact=True)

    def test_only_the_full_gpui_library_gets_a_longer_timeout(self):
        suite = {"binary-path": "unused", "cwd": runner.ROOT, "testcases": {"required": {"ignored": False}}}
        cases = [
            ("win32", runner.UI, None, 900),
            ("win32", runner.UI, "required", 180),
            ("win32", "gitcomet-ui-kit", None, 600),
            ("darwin", runner.UI, None, 900),
            ("darwin", runner.UI, "required", 180),
            ("linux", runner.UI, None, 900),
            ("linux", "gitcomet-ui-kit", None, 600),
        ]
        with tempfile.TemporaryDirectory() as directory, patch.object(runner, "REPORTS", Path(directory)), \
                patch.object(runner, "suite_env", return_value={}), patch.object(runner, "run", return_value=0) as run:
            for platform_name, binary, selector, timeout in cases:
                with self.subTest(platform=platform_name, binary=binary, selector=selector), \
                        patch.object(runner.sys, "platform", platform_name):
                    log = Path(directory) / f"workspace-{binary}-{selector or 'all'}.log"
                    log.write_text("test required ... ok\ntest result: ok. 1 passed; 0 failed;\n")
                    runner.run_suite("workspace", binary, suite, test_filter=selector)
                    self.assertEqual(run.call_args.kwargs["timeout"], timeout)

    def test_libtest_uses_default_or_requested_threads_on_every_platform(self):
        suite = {"binary-path": "unused", "cwd": runner.ROOT, "testcases": {"required": {"ignored": False}}}
        for platform_name, threads in product(("linux", "darwin", "win32"), (None, 3)):
            with self.subTest(platform=platform_name, threads=threads), tempfile.TemporaryDirectory() as directory, \
                    patch.object(runner, "REPORTS", Path(directory)), patch.object(runner.sys, "platform", platform_name), \
                    patch.object(runner, "suite_env", return_value={}), patch.object(runner, "run", return_value=0) as run:
                (Path(directory) / "workspace-ui-all.log").write_text("test required ... ok\ntest result: ok. 1 passed; 0 failed;\n")
                self.assertEqual(runner.run_suite("workspace", "ui", suite, threads=threads), 0)
                command = run.call_args.args[1]
                # Captured output lands under the failing test; skip notices stay in the log.
                self.assertEqual(command[1:4], ["--format", "pretty", "--show-output"])
                self.assertNotIn("--nocapture", command)
                self.assertTrue(run.call_args.kwargs["dots"])
                if threads is None:
                    self.assertNotIn("--test-threads", command)
                else:
                    self.assertEqual(command[-2:], ["--test-threads", str(threads)])

    def test_smoke_runs_keep_uncaptured_full_console_output(self):
        suite = {"binary-path": "unused", "cwd": runner.ROOT, "testcases": {"gui_default": {"ignored": False}}}
        with tempfile.TemporaryDirectory() as directory, patch.object(runner, "REPORTS", Path(directory)), \
                patch.object(runner, "suite_env", return_value={}), patch.object(runner, "run", return_value=0) as run:
            (Path(directory) / "app-smoke-gui_default.log").write_text("test result: ok. 1 passed; 0 failed;\n")
            runner.run_suite("app", "smoke", suite, test_filter="gui_default")
        self.assertIn("--nocapture", run.call_args.args[1])
        self.assertFalse(run.call_args.kwargs["dots"])

    def dot_console(self, text, chunk):
        console = runner.DotConsole()
        with redirect_stdout(io.StringIO()) as out:
            for index in range(0, len(text), chunk):
                console.write(text[index:index + chunk])
            console.close()
        return out.getvalue()

    def test_dot_console_hides_libtest_passes_and_keeps_failure_detail(self):
        log = ("\nrunning 153 tests\n" + "".join(f"test ui::pass_{index} ... ok\n" for index in range(150)) +
               "test ui::skipped ... ignored, needs a display\n"
               "test ui::hangs has been running for over 60 seconds\n"
               "unattributed background output\n"
               "test ui::broken ... FAILED\n"
               "\nsuccesses:\n\n---- ui::pass_1 stdout ----\nskipping corpus: submodule missing\n\n"
               "successes:\n    ui::pass_0\n    ui::pass_1\n"
               "\nfailures:\n\n---- ui::broken stdout ----\n\nthread 'ui::broken' panicked at src/lib.rs:1:1:\n"
               "  left: \"ours\\r\\n\"\n\nfailures:\n    ui::broken\n\n"
               "test result: FAILED. 150 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out\n")
        # Live mode tails arbitrary chunks, so lines split mid-way must still classify.
        for chunk in (7, len(log)):
            with self.subTest(chunk=chunk):
                console = self.dot_console(log, chunk)
                self.assertIn("running 153 tests\n" + "." * 100 + " 100/153\n" + "." * 50 + "i 151/153\n"
                              "test ui::hangs has been running for over 60 seconds\n"
                              "unattributed background output\ntest ui::broken ... FAILED\n", console)
                self.assertIn("thread 'ui::broken' panicked at src/lib.rs:1:1:\n  left: \"ours\\r\\n\"\n", console)
                self.assertIn("failures:\n    ui::broken\n\ntest result: FAILED.", console)
                for hidden in ("... ok", "ui::pass_1 stdout", "skipping corpus", "    ui::pass_0"):
                    self.assertNotIn(hidden, console)

    def test_dot_console_keeps_slow_failed_and_output_bearing_nextest_results(self):
        green, reset = "\x1b[32;1m", "\x1b[0m"
        scoreboard = f"{green}        PASS{reset} [   0.200s] (  2/5) core scoreboard"
        slow = f"{green}        PASS{reset} [  12.500s] (  3/5) state slow_one"
        log = ("    Starting 5 tests across 2 binaries\n"
               f"{green}        PASS{reset} [   0.100s] (  1/5) core fast_one\n"
               f"{scoreboard}\n  stdout ───\n    running 1 test\n    budget gate: <= 105\n\n{slow}\n"
               "        SLOW [> 60.000s] (─────────) state hanging\n"
               "        FAIL [   0.300s] (  4/5) state broken\n"
               "  stderr ───\n    thread 'broken' panicked at src/lib.rs:1:1:\n"
               f"{green}        PASS{reset} [   0.100s] (  5/5) state fast_two\n"
               "────────────\n     Summary [  61.000s] 5 tests run: 4 passed (1 slow), 1 failed\n")
        console = self.dot_console(log, 5)
        self.assertEqual(console, "    Starting 5 tests across 2 binaries\n.. 2/5\n"
                         f"{scoreboard}\n  stdout ───\n    running 1 test\n    budget gate: <= 105\n\n{slow}\n"
                         "        SLOW [> 60.000s] (─────────) state hanging\n"
                         "        FAIL [   0.300s] (  4/5) state broken\n"
                         "  stderr ───\n    thread 'broken' panicked at src/lib.rs:1:1:\n. 5/5\n"
                         "────────────\n     Summary [  61.000s] 5 tests run: 4 passed (1 slow), 1 failed\n")

    def test_dot_run_filters_the_console_but_keeps_the_complete_log(self):
        output = "running 2 tests\ntest a ... ok\ntest b ... FAILED\n\nfailures:\n    b\n\ntest result: FAILED. 1 passed; 1 failed;\n"
        child = [sys.executable, "-c", f"import sys; sys.stdout.write({output!r}); sys.exit(101)"]
        for live in (True, False):
            with self.subTest(live=live), tempfile.TemporaryDirectory() as directory, \
                    patch.object(runner, "REPORTS", Path(directory)), patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": ""}), \
                    redirect_stdout(io.StringIO()) as console:
                self.assertEqual(runner.run("dots", child, check=False, live=live, dots=True), 101)
                self.assertEqual((Path(directory) / "dots.log").read_text(encoding="utf-8"), output)
            # Skip the ::group:: and echoed command lines, which quote the child's source.
            shown = console.getvalue().split("\n", 2)[2]
            self.assertTrue(shown.startswith("running 2 tests\n. 1/2\ntest b ... FAILED\n"), shown)
            self.assertNotIn("test a ... ok", shown)
            self.assertIn(str(Path(directory) / "dots.log"), shown)

    def test_failed_tests_become_error_annotations(self):
        suite = {"binary-path": "unused", "cwd": runner.ROOT, "testcases": {"broken": {"ignored": False}}}
        with tempfile.TemporaryDirectory() as directory, patch.object(runner, "REPORTS", Path(directory)), \
                patch.object(runner, "suite_env", return_value={}), patch.object(runner, "run", return_value=101), \
                redirect_stdout(io.StringIO()) as console:
            (Path(directory) / "workspace-ui-all.log").write_text(
                "test ui::broken ... FAILED\n\nfailures:\n    ui::broken\n\ntest result: FAILED. 0 passed; 1 failed;\n")
            self.assertEqual(runner.run_suite("workspace", "ui", suite), 101)
            junit = Path(directory) / "junit.xml"
            junit.write_text('<testsuites><testsuite name="core"><testcase name="passes"/>'
                             '<testcase name="fails"><failure message="panicked"/></testcase>'
                             '<testcase name="crashes"><error message="SIGSEGV"/></testcase></testsuite></testsuites>')
            runner.annotate_failures("workspace-nextest", runner.failed_junit_cases(junit))
        self.assertEqual(console.getvalue().splitlines(), [
            "::error title=Test failed::workspace-ui-all: ui::broken",
            "::error title=Test failed::workspace-nextest: core fails",
            "::error title=Test failed::workspace-nextest: core crashes",
        ])

    def test_ignored_or_unreported_test_is_not_counted_as_executed(self):
        suites = {"core": {"package-id": "core", "binary-name": "gitcomet_core",
                           "testcases": {"required": {"ignored": False}}}}
        with tempfile.TemporaryDirectory() as directory, patch.object(runner, "REPORTS", Path(directory)):
            junit = Path(directory) / "junit.xml"
            junit.write_text('<testsuites><testsuite name="core"><testcase name="required"><skipped/></testcase></testsuite></testsuites>')
            for platform_name in ("linux", "darwin", "win32"):
                with self.subTest(platform=platform_name), patch.object(runner.sys, "platform", platform_name):
                    with self.assertRaisesRegex(RuntimeError, "coverage mismatch"):
                        runner.check_nextest_results("core", suites, {"core": "gitcomet-core"}, junit)

    def test_ui_owned_tests_are_not_required_in_nextest_results(self):
        suites = {
            "core": {"package-id": "core", "binary-name": "gitcomet_core",
                     "testcases": {"required": {"ignored": False}}},
            "ui": {"package-id": "ui", "binary-name": "gitcomet_ui_gpui",
                   "testcases": {"render": {"ignored": False}}},
        }
        with tempfile.TemporaryDirectory() as directory, patch.object(runner, "REPORTS", Path(directory)):
            junit = Path(directory) / "junit.xml"
            junit.write_text('<testsuites><testsuite name="core"><testcase name="required"/></testsuite></testsuites>')
            for platform_name in ("linux", "darwin", "win32"):
                with self.subTest(platform=platform_name), patch.object(runner.sys, "platform", platform_name):
                    runner.check_nextest_results("workspace", suites, {"core": "gitcomet-core", "ui": runner.UI}, junit)

    def test_successful_nextest_exit_cannot_hide_git_prerequisite_skip(self):
        suites = {"core": {"package-id": "core", "binary-name": "gitcomet_core",
                           "testcases": {"required": {"ignored": False}}}}
        with tempfile.TemporaryDirectory() as directory, patch.object(runner, "REPORTS", Path(directory)):
            junit = Path(directory) / "junit.xml"
            junit.write_text('<testsuites><testsuite name="core"><testcase name="required">'
                             '<system-err>skipping status integration test: Git-for-Windows shell startup failed</system-err>'
                             '</testcase></testsuite></testsuites>')
            for platform_name in ("linux", "darwin", "win32"):
                with self.subTest(platform=platform_name), patch.object(runner.sys, "platform", platform_name):
                    with self.assertRaisesRegex(RuntimeError, "required Git test did not run"):
                        runner.check_nextest_results("core", suites, {"core": "gitcomet-core"}, junit)

    def test_libtest_count_cannot_hide_git_prerequisite_skip(self):
        suite = {"binary-path": "unused", "binary-name": "status_integration", "cwd": runner.ROOT,
                 "testcases": {"required": {"ignored": False}}}
        with tempfile.TemporaryDirectory() as directory, patch.object(runner, "REPORTS", Path(directory)), \
                patch.object(runner, "suite_env", return_value={}), patch.object(runner, "run", return_value=0):
            (Path(directory) / "workspace-status_integration-all.log").write_text(
                "skipping status integration test: Git-for-Windows local push shell startup failed\n"
                "test result: ok. 1 passed; 0 failed;\n")
            with self.assertRaisesRegex(RuntimeError, "required Git test did not run"):
                runner.run_suite("workspace", "status_integration", suite)

    def test_optional_and_partial_runtime_skips_are_recorded_and_warned(self):
        text = """normal output
Summary: 10 tests passed, 2 skipped
Skipping symlink fixture: Windows symlink privilege is unavailable
skipping: git-annex is not installed
No writable second Windows volume; cross-volume assertion skipped
"""
        with tempfile.TemporaryDirectory() as directory, patch.object(runner, "REPORTS", Path(directory)), \
                redirect_stdout(io.StringIO()) as console:
            runner.record_runtime_exclusions("workspace", text)
            log = (Path(directory) / "runtime-exclusions.log").read_text()
        self.assertEqual(len(log.splitlines()), 3)
        self.assertIn("cross-volume assertion skipped", log)
        self.assertIn("3 runtime skip notice(s)", console.getvalue())
        self.assertIn("::warning title=Incomplete test coverage", console.getvalue())
        self.assertIn(str(Path(directory) / "runtime-exclusions.log"), console.getvalue())

    def test_runner_supplies_its_python_and_preserves_an_explicit_interpreter(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(runner, "REPORTS", Path(directory)), \
                redirect_stdout(io.StringIO()), patch.dict(os.environ, {}, clear=True):
            command = [sys.executable, "-c", 'import os; print(os.environ["GITCOMET_TEST_PYTHON"])']
            runner.run("python-default", command)
            runner.run("python-explicit", command, env={"GITCOMET_TEST_PYTHON": "chosen"})
            self.assertEqual((Path(directory) / "python-default.log").read_text().strip(), sys.executable)
            self.assertEqual((Path(directory) / "python-explicit.log").read_text().strip(), "chosen")

    def test_only_combined_ci_reuses_the_ubuntu_x64_rust_checks(self):
        def job(workflow, name):
            body = workflow.split(f"\n  {name}:\n", 1)[1]
            return re.split(r"^  [\w-]+:\n", body, maxsplit=1, flags=re.MULTILINE)[0]

        workflows = Path(__file__).resolve().parents[2] / ".github/workflows"
        ci = (workflows / "ci.yml").read_text(encoding="utf-8")
        rust = (workflows / "rust.yml").read_text(encoding="utf-8")
        platforms = (workflows / "cross-platform-tests.yml").read_text(encoding="utf-8")
        reusable, manual = platforms.split("  workflow_dispatch:\n")
        self.assertIn("rust-checks-included: true", job(ci, "platforms"))
        self.assertRegex(reusable, r"rust-checks-included:\n(?:        [^\n]+\n)*?        default: false")
        self.assertNotIn("rust-checks-included:", manual.split("\njobs:")[0])

        helpers = "unittest discover -s scripts/ci "
        self.assertIn(helpers, job(rust, "fmt"))
        self.assertIn("run.py display --display-target git", job(rust, "headless"))
        steps = job(platforms, "native").split("\n      - ")
        helper_step, = [step for step in steps if helpers in step]
        app_step, = [step for step in steps if step.rstrip().endswith("run.py compile --context app")]
        display_step, = [step for step in steps if 'run.py display --display-target "$DISPLAY_TARGET"' in step]
        self.assertIn("if: matrix.name != 'ubuntu22-x64' || !inputs.rust-checks-included", helper_step)
        self.assertIn("if: success() && matrix.name == 'ubuntu22-x64' && !inputs.rust-checks-included", app_step)
        self.assertIn("if: success() && matrix.name == 'ubuntu22-x64'\n", display_step)
        self.assertIn("DISPLAY_TARGET: ${{ inputs.rust-checks-included && 'ui' || 'all' }}", display_step)

    def test_display_profiles_keep_all_checks_in_combined_and_standalone_ci(self):
        def display(*args):
            with patch.object(sys, "argv", ["run.py", "display", *args]), patch.object(runner, "smoke") as smoke:
                runner.main()
            return smoke.call_args_list

        standalone, git, ui = [], [], []
        self.assertEqual(set(runner.DISPLAY_PROFILES), {"x11-gnome", "wayland-gnome", "wayland-kde"})
        for values in runner.DISPLAY_PROFILES.values():
            env = dict(zip(("DISPLAY", "WAYLAND_DISPLAY", "XDG_SESSION_TYPE", "XDG_CURRENT_DESKTOP"), values))
            diff = call("app", "difftool_git_integration", "gui_default", env=env)
            render = call("workspace", "gitcomet_ui_gpui",
                          "smoke_tests::component_rendering::smoke_view_renders_without_panicking", exact=True, env=env)
            standalone.extend([call("workspace", "git_tool_contracts", "gui_default", env=env), diff, render])
            git.extend([call("core", "git_tool_contracts", "gui_default", env=env), diff])
            ui.append(render)
        self.assertEqual(display(), standalone)
        self.assertEqual(display("--display-target", "all"), standalone)
        self.assertEqual(display("--display-target", "git"), git)
        self.assertEqual(display("--display-target", "ui"), ui)


def fake_check_output(args, **kwargs):
    return "test" if kwargs.get("text") else b"test"


class RuntimeTests(unittest.TestCase):
    def test_unrecorded_thread_environment_cannot_change_acceptance_policy(self):
        for name in ("RUST_TEST_THREADS", "NEXTEST_TEST_THREADS"):
            with self.subTest(name=name), tempfile.TemporaryDirectory() as directory, \
                    patch.dict(os.environ, {name: "8"}, clear=True):
                with self.assertRaisesRegex(ValueError, "thread environment overrides"):
                    runtime.measure(Path(directory) / "result", 3, "serial", None)
                self.assertFalse((Path(directory) / "result").exists())

    def test_repetitions_keep_distinct_raw_logs_and_restore_report_directory(self):
        with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ, {}, clear=True):
            root = Path(directory)
            reports = root / "reports"
            source = reports / "workspace"
            source.mkdir(parents=True)
            (source / "coverage.json").write_text('{"profile": "ci-test", "selection": ["--workspace"]}')
            (source / "binaries.json").write_text('"compiled-once"')
            (source / "execution.json").write_text('{"success": true, "seconds": 99}')
            (source / "junit.xml").write_text("stale")
            (source / "nextest-old").mkdir()
            (source / "nextest-old/junit.xml").write_text("stale store")
            calls = []

            def execute(context, schedule, threads, profile, ui_threads, batch_pure_tests, **kwargs):
                self.assertEqual(profile, "ci-git-limited")
                self.assertEqual(ui_threads, 8)
                self.assertEqual(batch_pure_tests, "off")
                calls.append(len(calls) + 1)
                sample = runtime.runner.paths(context)
                self.assertEqual((sample / "binaries.json").read_text(), '"compiled-once"')
                self.assertFalse((sample / "execution.json").exists())
                self.assertFalse((sample / "junit.xml").exists())
                self.assertFalse((sample / "nextest-old").exists())
                for name in ("workspace-nextest.log", "workspace-ui-all.log", "timings.jsonl"):
                    (runtime.runner.REPORTS / name).write_text(str(len(calls)))
                (sample / "execution.json").write_text(json.dumps(dict(success=True, seconds=len(calls))))

            with patch.object(runtime.runner, "REPORTS", reports), \
                    patch.object(runtime.runner, "execute", side_effect=execute), \
                    patch.object(runtime.subprocess, "check_output", side_effect=fake_check_output):
                runtime.measure(root / "output", 2, "serial", None, "ci-git-limited", 8, batch_pure_tests="off")
                self.assertEqual(runtime.runner.REPORTS, reports)
            for index in (1, 2):
                for name in ("workspace-nextest.log", "workspace-ui-all.log", "timings.jsonl"):
                    self.assertEqual((root / f"output/sample-{index}" / name).read_text(), str(index))
            self.assertEqual(json.loads((source / "execution.json").read_text())["seconds"], 99)

    def test_instrumented_acceptance_run_is_rejected(self):
        for name, value in [("GIT_TRACE2_EVENT", "trace.json"), ("GIT_TRACE2", "1"),
                            ("GIT_TRACE2_PERF", "trace.perf"), ("GITCOMET_TEST_SYNC_TRACE", "")]:
            with self.subTest(name=name), tempfile.TemporaryDirectory() as directory, \
                    patch.dict(os.environ, {name: value}, clear=True):
                with self.assertRaisesRegex(ValueError, "Disable instrumentation"):
                    runtime.measure(Path(directory) / "result", 5, "serial", None)
                self.assertFalse((Path(directory) / "result").exists())

    def test_failed_sample_retains_report_and_cannot_reuse_previous_success(self):
        with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ, {}, clear=True):
            root = Path(directory)
            reports = root / "reports"
            reports.mkdir()
            (reports / "execution.json").write_text('{"success": true, "seconds": 1}')
            with patch.object(runtime.runner, "paths", return_value=reports), \
                    patch.object(runtime.runner, "execute", side_effect=RuntimeError("failed")), \
                    patch.object(runtime.subprocess, "check_output", side_effect=fake_check_output), \
                    self.assertRaisesRegex(RuntimeError, "failed"):
                runtime.measure(root / "output", 5, "serial", None)
            record = json.loads((root / "output/runtime.json").read_text())
            self.assertEqual(record["samples"], [{"success": False, "seconds": None, "schedule": "serial", "nextest_threads": None, "nextest_profile": "ci", "ui_threads": None, "pure_threads": None, "resource_stats": None}])
            self.assertTrue((root / "output/sample-1").is_dir())

    def test_source_diff_hash_matches_local_performance_for_non_utf8_and_crlf_changes(self):
        real_check_output = subprocess.check_output
        env = {key: value for key, value in os.environ.items()
               if not key.startswith(("GIT_", "GITCOMET_", "RUST_TEST_", "NEXTEST_"))}
        env.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")

        def check_output(args, **kwargs):
            return "rustc test" if args[0] == "rustc" else real_check_output(args, **kwargs)

        for name, content in (("latin-1", b"caf\xe9\n"), ("crlf", b"first\r\nsecond\r\n")):
            with self.subTest(content=name), tempfile.TemporaryDirectory() as directory, \
                    patch.dict(os.environ, env, clear=True):
                root = Path(directory)
                repo = root / "repo"
                git = ["git", "-c", "maintenance.auto=false", "-C", str(repo), "-c", "user.name=CI", "-c", "user.email=ci@example.invalid"]
                subprocess.run(["git", "-c", "maintenance.auto=false", "init", "-q", str(repo)], check=True)
                subprocess.run([*git, "config", "core.autocrlf", "false"], check=True)
                (repo / "notes.txt").write_bytes(b"base\n")
                subprocess.run([*git, "add", "notes.txt"], check=True)
                subprocess.run([*git, "commit", "-q", "-m", "base"], check=True)
                (repo / "notes.txt").write_bytes(content)
                reports = root / "reports"
                (reports / "workspace").mkdir(parents=True)

                def execute(context, *args, **kwargs):
                    (runtime.runner.paths(context) / "execution.json").write_text('{"success": true, "seconds": 1}')

                with patch.object(runtime.runner, "ROOT", repo), patch.object(runtime.runner, "REPORTS", reports), \
                        patch.object(runtime.runner, "execute", side_effect=execute), \
                        patch.object(runtime.subprocess, "check_output", side_effect=check_output):
                    runtime.measure(root / "output", 1, "serial", None)
                record = json.loads((root / "output/runtime.json").read_text())
                self.assertEqual(record["source_diff_sha256"], local_performance.revision(repo)["diff_sha256"])


class ApplicationProbeTests(unittest.TestCase):
    def test_linker_bootstrap_preserves_paths_and_rejects_incomplete_discovery(self):
        values = "LINK_EXE=C:\\Rust é\\rust-lld.exe\r\nLIB=C:\\SDK é;existing\r\nLIBPATH=C:\\SDK é\r\nINCLUDE=C:\\include é\r\nGITCOMET_TARGET_ARCH=x64\r\n"
        with patch.object(runner.os, "name", "nt"), \
                patch.dict(os.environ, {"GITCOMET_LINKER_EXE": "stale", "CUSTOM_VALUE": "keep"}, clear=True), \
                patch.object(runner, "record"), \
                patch.object(runner.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, values.encode("utf-16-le"), b"")) as process:
            environment = runner.windows_linker_environment()
            self.assertEqual(environment["GITCOMET_LINKER_EXE"], "C:\\Rust é\\rust-lld.exe")
            self.assertEqual(environment["GITCOMET_LINKER_LIB"], "C:\\SDK é;existing")
            self.assertEqual(environment["CUSTOM_VALUE"], "keep")
            self.assertNotIn("GITCOMET_LINKER_EXE", process.call_args.kwargs["env"])
            process.return_value.stdout = "LINK_EXE=incomplete\r\n".encode("utf-16-le")
            with self.assertRaisesRegex(RuntimeError, "did not return LIB"):
                runner.windows_linker_environment()

    def test_compile_keeps_cargo_messages_apart_from_the_binary_list(self):
        suite = {"package-id": "app", "testcases": {"help_flag_exits_zero": {"ignored": False}}}
        listing = {"rust-build-meta": {"target-directory": "target"}, "rust-binaries": {}}
        artifact = {"reason": "compiler-artifact",
                    "filenames": ["target/ci-test/build/serde/1111111111111111/out/libserde-1111111111111111.rlib"]}
        commands = {}

        def nextest(name, command, *, output=None, **kwargs):
            commands[name] = command
            if name == "app-compile":
                Path(output).write_text(f"{json.dumps(artifact)}\n{json.dumps(listing)}\n"
                                        '{"reason": "build-finished", "success": true}\n')
            return 0
        with tempfile.TemporaryDirectory() as directory, \
                patch.object(runner, "REPORTS", Path(directory)), \
                patch.object(runner, "run", side_effect=nextest), \
                patch.object(runner, "windows_linker_environment", return_value=None), \
                patch.object(runner, "prepare_runtime_binaries"), \
                patch.object(runner, "package_names", return_value={"app": "gitcomet"}), \
                patch.object(runner, "inventory", return_value={"rust-suites": {"smoke": suite}}), \
                patch.object(runner.subprocess, "check_output", return_value="rust"), \
                redirect_stdout(io.StringIO()):
            runner.compile_tests("app", "ci-test")
            compile_command = commands["app-compile"]
            self.assertEqual(compile_command[compile_command.index("--cargo-message-format") + 1],
                             "json-render-diagnostics")
            reports = Path(directory) / "app"
            self.assertEqual(json.loads((reports / "binaries.json").read_text()), listing)
            messages = (reports / "cargo-messages.jsonl").read_text().splitlines()
            self.assertEqual([json.loads(line)["reason"] for line in messages], ["compiler-artifact", "build-finished"])

    def test_failed_probe_retains_failure_record_and_rejects_stale_results(self):
        for failure in ("metadata", "build"):
            with self.subTest(failure=failure), tempfile.TemporaryDirectory() as directory, \
                    patch.dict(os.environ, {}, clear=True), \
                    patch.object(sys, "argv", ["application-probe.py", "--profiles", "ci-test"]), \
                    patch.object(application_probe.runner, "REPORTS", Path(directory)), \
                    patch.object(application_probe.platform, "platform", return_value="fixture-os"), \
                    patch.object(application_probe.subprocess, "check_output", return_value="fixture",
                                 side_effect=RuntimeError("metadata failed") if failure == "metadata" else None), \
                    patch.object(application_probe.runner, "run", side_effect=RuntimeError("build failed")):
                with self.assertRaisesRegex(RuntimeError, f"{failure} failed"):
                    application_probe.main()
                record = Path(directory) / "application-probe/environment.json"
                contents = record.read_text()
                self.assertFalse(json.loads(contents)["success"])
                with self.assertRaises(FileExistsError):
                    application_probe.main()
                self.assertEqual(record.read_text(), contents)

    def test_external_tracing_or_worker_overrides_cannot_contaminate_latency(self):
        for name, value in (("GIT_TRACE2_EVENT", "trace.json"), ("GITCOMET_TEST_SYNC_TRACE", ""),
                            ("GITCOMET_BENCH_STATUS_WORKERS", "1")):
            with self.subTest(name=name), tempfile.TemporaryDirectory() as directory, \
                    patch.dict(os.environ, {name: value}, clear=True), \
                    patch.object(sys, "argv", ["application-probe.py"]), \
                    patch.object(application_probe.runner, "REPORTS", Path(directory)), \
                    redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit) as error:
                    application_probe.main()
                self.assertEqual(error.exception.code, 2)
                self.assertFalse((Path(directory) / "application-probe").exists())


class InventoryTests(unittest.TestCase):
    def compare(self, old, new):
        with tempfile.TemporaryDirectory() as directory:
            paths = [Path(directory) / "old.json", Path(directory) / "new.json", Path(directory) / "map.json"]
            paths[0].write_text(json.dumps(old))
            paths[1].write_text(json.dumps(new))
            with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()) as errors:
                code = inventory.compare(paths[0], paths[1], paths[2])
            return code, json.loads(paths[2].read_text()), errors.getvalue()

    def test_moves_into_child_modules_map_one_to_one(self):
        code, mapping, _ = self.compare(
            {"ui:lib:ui": {"view::tests::a": False, "view::tests::b": True, "other::c": False}},
            {"ui:lib:ui": {"view::tests::group::a": False, "view::tests::other::b": True, "other::c": False}})
        self.assertEqual(code, 0)
        self.assertEqual(mapping["ui:lib:ui"], {"view::tests::a": "view::tests::group::a",
                                                "view::tests::b": "view::tests::other::b", "other::c": "other::c"})
        code, mapping, _ = self.compare({"exe:bin:exe": {"tests::a": False}}, {"exe:bin:exe": {"launch::tests::a": False}})
        self.assertEqual((code, mapping["exe:bin:exe"]), (0, {"tests::a": "launch::tests::a"}))

    def test_dropped_renamed_reignored_or_moved_up_tests_fail(self):
        cases = [
            ({"view::tests::a": False}, {}),
            ({"view::tests::a": False}, {"view::tests::renamed": False}),
            ({"view::tests::a": False}, {"view::tests::group::a": True}),
            ({"view::tests::group::a": False}, {"view::a": False}),
            ({"view::tests::a": False}, {"tests::view::a": False}),
            ({"view::tests::a": False}, {"view::tests::x::a": False, "view::tests::y::a": False}),
        ]
        for old, new in cases:
            with self.subTest(old=old, new=new):
                code, _, errors = self.compare({"ui:lib:ui": old}, {"ui:lib:ui": new} if new else {"ui:lib:ui": {"z": False}})
                self.assertEqual(code, 1, errors)

    def test_declared_harness_moves_and_replacements_are_accepted(self):
        with tempfile.TemporaryDirectory() as directory:
            old, new, replaced = (Path(directory) / name for name in ("old.json", "new.json", "replaced.json"))
            old.write_text(json.dumps({"exe:bin:exe": {"cli::tests::a": False, "dirs::b": False},
                                       "core:lib:core": {"x": False}}))
            new.write_text(json.dumps({"app:lib:app": {"cli::tests::a": False},
                                       "core:lib:core": {"x": False, "platform::dirs::tests::b": False}}))
            replaced.write_text(json.dumps({
                "removed": {"app:lib:app dirs::b": "covered by platform::dirs::tests::b"},
                "added": {"core:lib:core platform::dirs::tests::b": "replaces dirs::b"}}))
            with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
                self.assertEqual(inventory.compare(old, new, None, ["exe:bin:exe=app:lib:app"], replaced), 0)
                self.assertEqual(inventory.compare(old, new, None, ["exe:bin:exe=app:lib:app"]), 1)

    def test_a_test_cannot_change_harness(self):
        code, _, errors = self.compare({"a:lib:a": {"t": False}, "b:lib:b": {"u": False}},
                                       {"a:lib:a": {"u": False}, "b:lib:b": {"t": False}})
        self.assertEqual(code, 1, errors)

    def test_package_names_come_from_path_and_registry_ids(self):
        self.assertEqual(inventory.package_name("path+file:///x/crates/gitcomet-core#0.2.6"), "gitcomet-core")
        self.assertEqual(inventory.package_name("path+file:///x/crates/win32-window-utils#gitcomet-win32-window-utils@0.1.0"),
                         "gitcomet-win32-window-utils")


class BoundaryTests(unittest.TestCase):
    def test_tree_output_yields_package_names_including_repeated_subtrees(self):
        output = ("gitcomet-ui-kit v0.2.6 (/x/crates/gitcomet-ui-kit)\n"
                  "gpui-ce v0.2.2 (https://github.com/Havunen/gpui-ce.git?rev=1#1)\n"
                  "gitcomet-core v0.2.6 (/x/crates/gitcomet-core) (*)\n\n")
        self.assertEqual(boundaries.parse_tree(output), {"gitcomet-ui-kit", "gpui-ce", "gitcomet-core"})

    def test_forbidden_reachable_packages_are_reported_but_the_package_itself_is_not(self):
        rules = {package: forbidden for package, _, forbidden in boundaries.RULES}
        self.assertEqual(boundaries.violations("gitcomet-ui-kit", {"gitcomet-ui-kit", "gpui-ce", "gitcomet-ui-gpui"},
                                               rules["gitcomet-ui-kit"]), ["gitcomet-ui-gpui"])
        self.assertEqual(boundaries.violations("gitcomet", {"gitcomet", "gitcomet-core"}, rules["gitcomet"]), [])
        self.assertIn("gpui-ce", rules["gitcomet-app"])
        self.assertIn("gitcomet-ui-gpui", rules["gitcomet-extension-api"])

    def test_glob_patterns_forbid_every_matching_package(self):
        rules = {package: forbidden for package, _, forbidden in boundaries.RULES}
        reached = {"difftastic", "tree-sitter", "gitcomet", "gitcomet-core", "gitcomet-base"}
        self.assertEqual(boundaries.violations("difftastic", reached, rules["difftastic"]),
                         ["gitcomet", "gitcomet-base", "gitcomet-core"])
        self.assertEqual(boundaries.violations("difftastic", {"difftastic", "tree-sitter"}, rules["difftastic"]), [])

    def test_missing_packages_are_skipped_and_violations_fail(self):
        reached = {"gitcomet-core": {"gitcomet-core"}, "gitcomet": {"gitcomet", "gpui-ce"}}
        with patch.object(boundaries, "workspace_packages", return_value={"gitcomet-core", "gitcomet"}), \
                patch.object(boundaries, "reachable", side_effect=lambda package, features: reached[package]), \
                redirect_stdout(io.StringIO()) as out, redirect_stderr(io.StringIO()) as err:
            self.assertEqual(boundaries.main(), 1)
        self.assertIn("skip gitcomet-ui-kit", out.getvalue())
        self.assertIn("gitcomet (--no-default-features --features gix) reaches forbidden packages: gpui-ce", err.getvalue())


class GrammarSymbolTests(unittest.TestCase):
    def write_parser(self, root, relative, text):
        path = root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def package(self, root, name, version="1.0.0", source=None):
        directory = root / f"{name}-{version}-{len(list(root.iterdir()))}"
        directory.mkdir()
        (directory / "Cargo.toml").write_text("")
        return {"id": f"{name} {directory.name}", "name": name, "version": version, "source": source,
                "manifest_path": str(directory / "Cargo.toml")}

    def metadata(self, root, edges, packages):
        nodes = [{"id": package["id"], "deps": [{"pkg": target["id"], "dep_kinds": [{"kind": kind} for kind in kinds]}
                                                for source, target, kinds in edges if source is package]}
                 for package in packages]
        return {"packages": packages, "workspace_members": [root["id"]], "resolve": {"nodes": nodes}}

    def test_definitions_are_found_in_every_generated_parser_outside_target(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.write_parser(root, "src/parser.c",
                              '#include "tree_sitter/parser.h"\n'
                              "const TSLanguage *tree_sitter_declared(void);\n"
                              "TS_PUBLIC const TSLanguage *tree_sitter_alpha(void) {\n  return &language;\n}\n")
            self.write_parser(root, "tsx/src/parser.c",
                              '#include "tree_sitter/parser.h"\nextern const TSLanguage *tree_sitter_beta(void)\n{\n}\n')
            self.write_parser(root, "fish/src/parser.c",
                              '#include "tree_sitter/parser.h"\nTS_PUBLIC const TSLanguage *tree_sitter_fish() {\n}\n')
            self.write_parser(root, "runtime/lib/src/parser.c", "static void ts_parser__advance(void) {}\n")
            self.write_parser(root, "target/build/parser.c",
                              '#include "tree_sitter/parser.h"\nconst TSLanguage *tree_sitter_built(void) {}\n')
            self.assertEqual(grammar_symbols.language_functions(root),
                             ({"tree_sitter_alpha", "tree_sitter_beta", "tree_sitter_fish"}, []))

    def test_a_generated_parser_without_a_readable_definition_is_reported(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.write_parser(root, "src/parser.c",
                              '#include "tree_sitter/parser.h"\nLANGUAGE_FN(tree_sitter_hidden)\n')
            self.assertEqual(grammar_symbols.language_functions(root), (set(), [root / "src/parser.c"]))

    def test_a_function_defined_by_two_packages_clashes(self):
        found = grammar_symbols.clashes({
            "tree-sitter-perl 1.1.2 (git)": {"tree_sitter_perl"},
            "ts-parser-perl 1.2.1 (registry)": {"tree_sitter_perl"},
            "tree-sitter-rust 0.24.2 (registry)": {"tree_sitter_rust"},
        })
        self.assertEqual(found, {"tree_sitter_perl": ["tree-sitter-perl 1.1.2 (git)", "ts-parser-perl 1.2.1 (registry)"]})

    def test_linked_packages_follow_normal_dependencies_transitively(self):
        packages = {name: {"id": f"{name}-id", "name": name, "version": "1.0.0", "source": None,
                           "manifest_path": f"/x/{name}/Cargo.toml"}
                    for name in ("gitcomet", "app", "grammar", "shared", "test-grammar", "builder")}
        meta = self.metadata(packages["gitcomet"], [
            (packages["gitcomet"], packages["app"], [None]),
            (packages["app"], packages["grammar"], [None]),
            (packages["gitcomet"], packages["shared"], ["dev", None]),
            (packages["gitcomet"], packages["test-grammar"], ["dev"]),
            (packages["gitcomet"], packages["builder"], ["build"]),
        ], list(packages.values()))
        self.assertEqual([package["name"] for package in grammar_symbols.linked_packages(meta, "gitcomet")],
                         ["app", "gitcomet", "grammar", "shared"])

    def test_the_same_grammar_version_from_two_places_fails(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            app = self.package(root, "gitcomet")
            vendored = self.package(root, "tree-sitter-solidity", "1.2.13")
            registry = self.package(root, "tree-sitter-solidity", "1.2.13", source="registry+https://example")
            for package in (vendored, registry):
                self.write_parser(Path(package["manifest_path"]).parent, "src/parser.c",
                                  '#include "tree_sitter/parser.h"\nTS_PUBLIC const TSLanguage *tree_sitter_solidity(void) {}\n')
            meta = self.metadata(app, [(app, vendored, [None]), (app, registry, [None])], [app, vendored, registry])
            with patch.object(grammar_symbols, "metadata", return_value=meta), \
                    redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()) as err:
                self.assertEqual(grammar_symbols.main(), 1)
        self.assertIn("tree_sitter_solidity is defined by tree-sitter-solidity 1.2.13 (", err.getvalue())
        self.assertIn("tree-sitter-solidity 1.2.13 (registry+https://example)", err.getvalue())

    def test_distinct_functions_pass(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            app = self.package(root, "gitcomet")
            packages = [app]
            for name in ("rust", "perl"):
                package = self.package(root, f"tree-sitter-{name}")
                self.write_parser(Path(package["manifest_path"]).parent, "src/parser.c",
                                  f'#include "tree_sitter/parser.h"\nTS_PUBLIC const TSLanguage *tree_sitter_{name}(void) {{}}\n')
                packages.append(package)
            meta = self.metadata(app, [(app, package, [None]) for package in packages[1:]], packages)
            with patch.object(grammar_symbols, "metadata", return_value=meta), \
                    redirect_stdout(io.StringIO()) as out, redirect_stderr(io.StringIO()):
                self.assertEqual(grammar_symbols.main(), 0)
        self.assertIn("ok   2 language functions in 2 linked packages", out.getvalue())

    def test_an_unreadable_generated_parser_fails_the_check(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            app = self.package(root, "gitcomet")
            hidden = self.package(root, "tree-sitter-hidden")
            parser = Path(hidden["manifest_path"]).parent / "src/parser.c"
            self.write_parser(parser.parent.parent, "src/parser.c",
                              '#include "tree_sitter/parser.h"\nLANGUAGE_FN(tree_sitter_hidden)\n')
            meta = self.metadata(app, [(app, hidden, [None])], [app, hidden])
            with patch.object(grammar_symbols, "metadata", return_value=meta), \
                    redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()) as err:
                self.assertEqual(grammar_symbols.main(), 1)
        self.assertIn(f"tree-sitter-hidden 1.0.0 ({parser.parent.parent}): no tree-sitter language function found in {parser}",
                      err.getvalue())


class GitIsolationTests(unittest.TestCase):
    def test_git_location_variables_never_reach_temporary_repositories(self):
        # `git rebase --exec` and hooks export GIT_DIR; a test's `git add` would then stage into that repository.
        with tempfile.TemporaryDirectory() as directory:
            sentinel = Path(directory) / "sentinel"
            git = ["git", "-c", "maintenance.auto=false", "-C", str(sentinel)]
            subprocess.run(["git", "-c", "maintenance.auto=false", "init", "-q", str(sentinel)], check=True)
            (sentinel / "kept.txt").write_text("kept")
            subprocess.run([*git, "add", "kept.txt"], check=True)
            index = subprocess.run([*git, "ls-files", "--stage"], capture_output=True, text=True, check=True).stdout
            child = subprocess.run([sys.executable, "-B", "-m", "unittest", "test_ci.IdentityLiteralTests"],
                                   cwd=Path(__file__).parent, capture_output=True, text=True,
                                   env={**os.environ, "GIT_DIR": str(sentinel / ".git")})
            self.assertEqual(child.returncode, 0, child.stderr[-2000:])
            after = subprocess.run([*git, "ls-files", "--stage"], capture_output=True, text=True, check=True).stdout
            self.assertEqual(after, index)


class IdentityLiteralTests(unittest.TestCase):
    def test_lexer_preserves_literals_lines_and_nested_test_module_boundaries(self):
        source = '''/* outer "GitComet" /* nested */ still a comment */
const URL: &str = r##"https://example/GitComet/*not a comment*/"##;
fn chars<'a>(_: &'a str) { let _ = ('"', '{', '\\u{7d}', '\\''); }
#[cfg(test)] mod checks {
    mod nested { const RAW: &str = r#"quote " } GitComet"#; }
}
#[cfg(not(test))] mod production { const NAME: &str = "gitcomet"; }
const ESCAPED: &str = "a \\" quote // GitComet";
'''
        code = identity_literals.strip_comments_and_test_modules(source)
        self.assertEqual((len(code), code.count("\n")), (len(source), source.count("\n")))
        self.assertEqual(identity_literals.occurrences(source), [
            (2, "display-name", "https://example/GitComet/*not a comment*/"),
            (7, "identifier", "gitcomet"), (8, "display-name", 'a \\" quote // GitComet')])

    def test_scan_shares_lexical_pass_and_excludes_test_descendants(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "crates/example/src"
            source.mkdir(parents=True)
            (source / "lib.rs").write_text(
                '#[cfg(test)] mod checks;\nconst NAME: &str = "GitComet";')
            (source / "checks.rs").write_text('mod child;\nconst TEST: &str = "GitComet";')
            (source / "checks").mkdir()
            (source / "checks/child.rs").write_text('const TEST: &str = "GitComet";')
            (source / "smoke_tests.rs").write_text(
                'mod child;\n#[cfg(test)] #[path="relocated.rs"] mod relocated;\n'
                'const TEST: &str = "GitComet";')
            (source / "smoke_tests").mkdir()
            (source / "smoke_tests/child.rs").write_text('const TEST: &str = "GitComet";')
            (source / "relocated.rs").write_text('const TEST: &str = "GitComet";')
            (source / "simple_tests.rs").write_text('const TEST: &str = "GitComet";')
            subprocess.run(["git", "-c", "maintenance.auto=false", "init", "-q", directory], check=True)
            strip = identity_literals.strip_comments_and_test_modules
            with patch.object(identity_literals, "ROOT", root), \
                    patch.object(identity_literals, "strip_comments_and_test_modules", wraps=strip) as lexical_pass:
                self.assertEqual(identity_literals.scan(),
                                 {("crates/example/src/lib.rs", "display-name"): 1})
            # Each source shares its pass between discovery and counting,
            # except known tests with no cfg declarations. Test files that
            # declare modules in other directories still need discovery.
            self.assertEqual(lexical_pass.call_count, 6)

    def test_scan_includes_new_files_and_tolerates_deleted_files(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "crates/example/src"
            source.mkdir(parents=True)
            deleted = source / "deleted.rs"
            deleted.write_text('const NAME: &str = "GitComet";')
            subprocess.run(["git", "-c", "maintenance.auto=false", "init", "-q", directory], check=True)
            subprocess.run(["git", "-c", "maintenance.auto=false", "add", "."], cwd=root, check=True)
            deleted.unlink()
            (source / "new.rs").write_text('const NAME: &str = "GitComet";')
            with patch.object(identity_literals, "ROOT", root):
                self.assertEqual(identity_literals.scan(),
                                 {("crates/example/src/new.rs", "display-name"): 1})

    def test_only_production_string_literals_count(self):
        source = """
// GitComet in a comment is fine
/* "gitcomet" in a block comment too */
const A: &str = "Open GitComet";
const B: &str = r#"gitcomet.desktop"#;
const C: &str = "gitcomet_core::x GITCOMET_SESSION_FILE";
const D: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/x");
fn f() -> char { '"' }
const E: &str = "https://github.com/Auto-Explore/x";
#[cfg(test)]
mod tests {
    const T: &str = "GitComet gitcomet";
    fn g() { let _ = "}"; }
}
const F: &str = "after the test module: gitcomet-gui";
"""
        self.assertEqual(identity_literals.scan_text(source),
                         {"display-name": 1, "identifier": 2, "vendor": 1, "package-metadata": 1})

    def test_test_files_are_not_scanned(self):
        for path in ("crates/a/src/tests.rs", "crates/a/src/x_tests.rs", "crates/a/tests/it.rs",
                     "crates/a/src/view/tests/mod.rs", "crates/a/benches/b.rs", "crates/a/src/test_support.rs"):
            self.assertTrue(identity_literals.is_test_path(path), path)
        self.assertFalse(identity_literals.is_test_path("crates/a/src/testsuite.rs"))

    def test_counts_must_match_exactly(self):
        allowed = {("a.rs", "identifier"): (2, "wire format"), ("b.rs", "display-name"): (1, "x")}
        self.assertEqual(identity_literals.compare({("a.rs", "identifier"): 2, ("b.rs", "display-name"): 1}, allowed), [])
        problems = identity_literals.compare({("a.rs", "identifier"): 3, ("c.rs", "vendor"): 1}, allowed)
        self.assertEqual(len(problems), 3)
        self.assertTrue(any("1 new identifier" in problem for problem in problems))
        self.assertTrue(any("b.rs: display-name exception allows 1 but 0 remain" in problem for problem in problems))

    def test_new_literal_is_reported_with_its_line_and_text(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "a.rs").write_text('fn main() {\n    let old = "gitcomet";\n    let new = "gitcomet-tool";\n'
                                       '    let other = "GitComet";\n}\n')
            with patch.object(identity_literals, "ROOT", root):
                problems = identity_literals.compare({("a.rs", "identifier"): 2}, {("a.rs", "identifier"): (1, "x")},
                                                     identity_literals.locate)
        self.assertEqual(problems, ['a.rs: 1 new identifier literal(s) (line 2: "gitcomet", line 3: "gitcomet-tool"); '
                                    'use gitcomet_core::identity'])

    def test_allowlist_round_trips_reasons(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "allow.txt"
            path.write_text("# header\na.rs identifier 1 argv wire marker\n")
            identity_literals.write({("a.rs", "identifier"): 2, ("b.rs", "vendor"): 1},
                                    identity_literals.read_allowlist(path), path)
            entries = identity_literals.read_allowlist(path)
            self.assertEqual(entries[("a.rs", "identifier")], (2, "argv wire marker"))
            self.assertTrue(entries[("b.rs", "vendor")][1].startswith("TODO"))
            self.assertTrue(path.read_text().startswith("# header\n"))


class ReportTests(unittest.TestCase):
    def test_local_runtime_sessions_are_separate_from_hosted_acceptance(self):
        record = dict(platform="win32", machine="AMD64", cpus=12, sha="abc", job="local/test",
                      os_version="windows", runner_image=None, git="git 2", rust="rust 1",
                      profile="ci-test", selection=["--workspace"], dirty=True,
                      machine_id="desktop", source_diff_sha256="candidate",
                      samples=[dict(success=True, seconds=100, schedule="serial", nextest_threads=12)] * 3)
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name in ("first", "second"):
                (root / name).mkdir()
                local_performance.write(root / name / "runtime.json", record | dict(local_session=name, measurement_id=name))
            row, = report.runtime_statistics(root)
            self.assertTrue(row["local_enough_samples"])
            self.assertFalse(row["enough_samples"])
            self.assertEqual(row["local_sessions"], ["first", "second"])

    def test_hosted_jobs_pool_across_ephemeral_hostnames_but_local_machines_stay_separate(self):
        outputs = {"diff": "", "rev-parse": "abc\n", "status": "", "-Vv": "rustc 1", "--version": "git version 2"}
        real_check_output = subprocess.check_output

        def check_output(args, **kwargs):
            key = args[1] if isinstance(args, list) and len(args) > 1 else None
            if key not in outputs:
                return real_check_output(args, **kwargs)
            return outputs[key] if kwargs.get("text") else outputs[key].encode()

        def execute(context, *args, **kwargs):
            (runtime.runner.paths(context) / "execution.json").write_text(json.dumps(
                dict(success=True, seconds=500, schedule="serial", nextest_threads=None)))

        hosted = {"GITHUB_RUN_ATTEMPT": "1", "GITHUB_JOB": "native", "RUNNER_NAME": "GitHub Actions 1",
                  "RUNNER_ENVIRONMENT": "github-hosted", "ImageVersion": "20260915.1"}
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            reports = root / "reports"
            (reports / "workspace").mkdir(parents=True)
            (reports / "workspace/coverage.json").write_text('{"profile": "ci-test", "selection": ["--workspace"]}')
            for kind, hostname, environment in (
                    ("hosted", "fv-az123-4", dict(hosted, GITHUB_RUN_ID="101")),
                    ("hosted", "fv-az567-8", dict(hosted, GITHUB_RUN_ID="102")),
                    ("local", "desktop", {}), ("local", "laptop", {})):
                with patch.dict(os.environ, environment, clear=True), \
                        patch.object(runtime.platform, "node", return_value=hostname), \
                        patch.object(runtime.runner, "REPORTS", reports), \
                        patch.object(runtime.runner, "execute", side_effect=execute), \
                        patch.object(runtime.subprocess, "check_output", side_effect=check_output):
                    runtime.measure(root / kind / hostname, 3, "serial", None, session=hostname)
            hosted_rows = report.runtime_statistics(root / "hosted")
            self.assertEqual([(len(row["jobs"]), row["samples"], row["enough_samples"]) for row in hosted_rows],
                             [(2, 6, True)])
            local_rows = report.runtime_statistics(root / "local")
            self.assertEqual(sorted(row["machine_id"] for row in local_rows), ["desktop", "laptop"])

    def test_local_latency_evidence_requires_complete_uninstrumented_sessions(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            local_performance.write(root / "build.json", {"success": True, "environment": {"host": "local"}})
            for name in ("first", "second"):
                output = root / name
                output.mkdir()
                pairs = []
                for pair in range(3):
                    results = {"baseline": [], "candidate": []}
                    for label in results:
                        for fixture, state in local_performance.CASES:
                            path = output / f"{pair}-{label}-{fixture}-{state}.json"
                            local_performance.write(path, dict(fixture=fixture, status_state=state, diagnostics=False,
                                results=[dict(operation="status", mode="backend", median_ms=100 if label == "baseline" else 80,
                                              p95_ms=110 if label == "baseline" else 90)]))
                            results[label].append(path.name)
                    pairs.append(dict(results=results))
                local_performance.write(output / "session.json", dict(success=True, session=name, measurement_id=name,
                    environment={"host": "local"}, samples=35, warmups=5, pairs=pairs))
            rows = local_performance.summarize(root)["results"]
            self.assertTrue(all(row["passes_local_gate"] for row in rows))
            session_path = root / "second/session.json"
            session = json.loads(session_path.read_text())
            session["samples"] = 7
            local_performance.write(session_path, session)
            self.assertTrue(all(not row["passes_local_gate"] for row in local_performance.summarize(root)["results"]))
            session["success"] = False
            local_performance.write(session_path, session)
            with self.assertRaisesRegex(ValueError, "Failed session"):
                local_performance.summarize(root)

    def test_trace2_keeps_nested_processes_and_incomplete_exits(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "trace.jsonl"
            events = [dict(event="start", sid="parent", argv=["git", "status"]),
                      dict(event="start", sid="parent/child", argv=["git", "config"]),
                      dict(event="exit", sid="parent/child", t_abs=0.25, code=0)]
            path.write_text("\n".join(json.dumps(event) for event in events))
            result = report.git_trace2(path)
            self.assertEqual(result["processes"], 2)
            self.assertEqual(result["incomplete"], 1)
            self.assertEqual(result["records"][1]["seconds"], 0.25)

    def test_runtime_report_separates_hardware_and_counts_failures(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for index, (job, machine, samples) in enumerate([
                ("101/1/native/runner", "AMD64", [500, 510, 490]),
                ("102/1/native/runner", "AMD64", [505, 495]),
                ("103/1/native/runner", "ARM64", [600]),
            ]):
                target = root / str(index)
                target.mkdir()
                (target / "runtime.json").write_text(json.dumps(dict(
                    platform="win32", machine=machine, cpus=4, job=job, sha="abc",
                    os_version="windows", runner_image="2026.09", git="git 2", rust="rust 1",
                    profile="ci-test", selection=["--workspace"],
                    samples=[dict(success=True, seconds=s, schedule="serial", nextest_threads=None) for s in samples])))
            rows = report.runtime_statistics(root)
            x64 = next(row for row in rows if row["machine"] == "AMD64")
            self.assertEqual(x64["median_seconds"], 500)
            self.assertEqual(x64["p95_seconds"], 510)

            self.assertTrue(x64["enough_samples"])
            path = root / "0/runtime.json"
            record = json.loads(path.read_text())
            record["samples"].append(dict(success=False, seconds=900, schedule="serial", nextest_threads=None))
            path.write_text(json.dumps(record))
            x64 = next(row for row in report.runtime_statistics(root) if row["machine"] == "AMD64")
            self.assertFalse(x64["enough_samples"])
            self.assertEqual(x64["median_seconds"], 500)

    def test_runtime_report_does_not_mix_environments_or_count_copied_artifacts(self):
        record = dict(platform="win32", machine="AMD64", cpus=4, sha="abc", job="101/1/native/runner",
                      measurement_id="first", os_version="windows", runner_image="2026.09",
                      git="git 2", rust="rust 1", profile="ci-test", selection=["--workspace"],
                      samples=[dict(success=True, seconds=500, schedule="serial", nextest_threads=None)] * 3)
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name in ("first", "copy"):
                (root / name).mkdir()
                (root / name / "runtime.json").write_text(json.dumps(record))
            self.assertEqual(report.runtime_statistics(root)[0]["samples"], 3)
            for field in ("os_version", "runner_image", "git", "rust", "profile", "selection", "build_experiment"):
                changed = dict(record, measurement_id=field, job="102/1/native/runner")
                changed[field] = ["-p", "core"] if field == "selection" else "different"
                (root / field).mkdir()
                (root / field / "runtime.json").write_text(json.dumps(changed))
            rows = report.runtime_statistics(root)
            self.assertEqual(len(rows), 8)
            self.assertTrue(all(row["samples"] == 3 and not row["enough_samples"] for row in rows))

    def test_fixture_metrics_keep_nested_setup_and_subprocess_costs_separate(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "101.tsv").write_text("case\tsetup\tinit-repository\t1000000\ncase\tsubprocess\tinit\t600000\n")
            (root / "102.tsv").write_text("case\tsubprocess\tinit\t400000\ncase\tconfig\twrite\t2000\n")
            rows = report.fixture_timings(root)
            subprocess_row = next(row for row in rows if row["phase"] == "subprocess")
            self.assertEqual(subprocess_row["calls"], 2)
            self.assertEqual(subprocess_row["seconds"], 1)
            self.assertEqual(len(rows), 3)

    def test_runtime_report_keeps_concurrency_profiles_separate(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            record = dict(platform="win32", machine="AMD64", cpus=4, sha="abc", job="local/test",
                          samples=[dict(success=True, seconds=100, schedule="serial", nextest_threads=8),
                                   dict(success=True, seconds=300, schedule="serial", nextest_threads=8,
                                        nextest_profile="ci-git-limited")])
            (root / "runtime.json").write_text(json.dumps(record))
            rows = report.runtime_statistics(root)
            self.assertEqual({row["nextest_profile"]: row["median_seconds"] for row in rows},
                             {"ci": 100, "ci-git-limited": 300})

    def test_runtime_report_separates_requested_and_effective_ui_threads(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            samples = [dict(success=True, seconds=seconds, schedule="serial", nextest_threads=8,
                            ui_threads=requested, effective_ui_threads=effective)
                       for seconds, requested, effective in ((100, None, 4), (200, None, 8), (300, 8, 8))]
            (root / "runtime.json").write_text(json.dumps(dict(job="local/test", samples=samples)))
            rows = report.runtime_statistics(root)
            self.assertEqual(len(rows), 3)
            self.assertEqual({row["p95_seconds"] for row in rows}, {100, 200, 300})

    def test_runtime_report_separates_batched_and_process_per_test_samples(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            samples = [dict(success=True, seconds=seconds, schedule="serial", batch_pure_tests=mode)
                       for seconds, mode in ((100, "on"), (200, "off"))]
            (root / "runtime.json").write_text(json.dumps(dict(job="local/test", samples=samples)))
            rows = report.runtime_statistics(root)
            self.assertEqual({row["batch_pure_tests"]: row["median_seconds"] for row in rows}, {"on": 100, "off": 200})

    def test_renamed_platform_lanes_match_without_treating_timeouts_as_success(self):
        records = [{"jobs": [
            {"name": "Windows Tests (aarch64-windows)", "conclusion": "success", "seconds": 3300},
            {"name": "platforms / Native Tests (windows-arm64)", "conclusion": "success", "seconds": 1500},
            {"name": "macOS Tests (intel (macos-15-intel))", "conclusion": "cancelled", "seconds": 3600},
        ]}]
        lanes = report.lane_statistics(records)
        self.assertEqual(lanes["native/windows-arm64"]["median_seconds"], 2400)
        self.assertIsNone(lanes["native/macos15-x64"]["median_seconds"])
        self.assertEqual(len(lanes["native/macos15-x64"]["incomplete_samples"]), 1)

    def test_equal_counts_cannot_hide_a_missing_test_or_new_ignore(self):
        baseline = {"context": "workspace", "selection": ["--workspace"], "tests": [
            {"package": "core", "binary": "core", "test": name, "ignored": False} for name in ("a", "b")]}
        candidate = copy.deepcopy(baseline)
        candidate["tests"][0]["ignored"] = True
        candidate["tests"][1]["test"] = "replacement"
        result = report.coverage_difference(baseline, candidate)
        self.assertEqual(result["missing"], [("core", "core", "b")])
        self.assertEqual(result["newly_ignored"], [("core", "core", "a")])

    def test_workflow_wall_time_includes_queue_and_excludes_failed_samples(self):
        common = dict(sha="abc", branch="dev", event="push", conclusion="success")
        runs = [dict(common, created_at="2026-09-19T10:00:00Z", completed_at="2026-09-19T10:20:00Z", runner_seconds=600),
                dict(common, created_at="2026-09-19T10:00:00Z", completed_at="2026-09-19T10:30:00Z", runner_seconds=900),
                dict(common, sha="failed", conclusion="cancelled", created_at="2026-09-19T11:00:00Z", completed_at="2026-09-19T12:00:00Z", runner_seconds=3600)]
        summary = report.summarize(runs)
        self.assertEqual(summary["median_wall_seconds"], 1800)
        self.assertEqual(summary["median_runner_seconds"], 1500)
        self.assertEqual(len(summary["excluded_samples"]), 1)


if __name__ == "__main__":
    unittest.main()
