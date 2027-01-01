#!/usr/bin/env python3
"""Repeat the full cargo test suite with a different libtest shuffle seed each time."""

import argparse
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
SEED_LIMIT = 1 << 64


def run_harness(seed, executable, *args):
    # The pinned stable libtest gates --shuffle-seed behind -Z. Enable it
    # only in the test process, never in Cargo, rustc or build scripts.
    command = [executable, "-Z", "unstable-options", "--shuffle-seed", seed, *args]
    # Background workers can write diagnostics mid-line in libtest's output.
    # Preserve the diagnostics after their harness without corrupting results.
    # A test binary can leave process-lifetime caches and Git homes behind.
    # Start clean for every binary and release only its own scratch directory.
    with tempfile.TemporaryDirectory(prefix="gc-") as scratch, tempfile.TemporaryFile() as diagnostics:
        env = dict(os.environ, RUSTC_BOOTSTRAP="1", TEMP=scratch, TMP=scratch,
                   TMPDIR=Path(scratch).as_posix())
        status = subprocess.call(command, env=env, stderr=diagnostics)
        diagnostics.seek(0)
        shutil.copyfileobj(diagnostics, sys.stderr.buffer)
    return status


def run_seeds(runs, first):
    if first is not None:
        for offset in range(runs):
            yield (first + offset) % SEED_LIMIT
        return

    used = set()
    while len(used) < runs:
        seed = secrets.randbits(64)
        if seed not in used:
            used.add(seed)
            yield seed


def cargo_command(seed, *, workspace=False):
    runner = [sys.executable, str(Path(__file__).resolve()), "--harness", str(seed)]
    command = ["cargo", "test", "--locked", "--color", "never"]
    if workspace:
        command.append("--workspace")
    return [*command, "--config", f"target.'cfg(all())'.runner = {json.dumps(runner)}"]


def results(output, seed):
    # A target-specific runner can take precedence over our cfg runner.
    # Never count an unshuffled run, or a run with missing target results.
    binaries = len(re.findall(r"^\s*Running (?:unittests|tests[/\\])", output, re.M))
    docs = len(re.findall(r"^\s*Doc-tests ", output, re.M))
    shuffled = re.findall(r"^running \d+ tests? \(shuffle seed: (\d+)\)", output, re.M)
    summaries = re.findall(
        r"^test result: ok\. (\d+) passed; 0 failed; (\d+) ignored; \d+ measured; 0 filtered out;",
        output, re.M,
    )
    if not binaries or shuffled != [str(seed)] * binaries:
        raise ValueError(f"expected {binaries} shuffled binaries with seed {seed}, saw {len(shuffled)}")
    if len(summaries) != binaries + docs:
        raise ValueError(f"expected {binaries + docs} unfiltered results, saw {len(summaries)}")
    passed, ignored = (sum(map(int, column)) for column in zip(*summaries))
    if not passed:
        raise ValueError("no tests passed")
    return binaries, docs, passed, ignored


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=1, help="stop on the first failure (default 1 run)")
    parser.add_argument("--workspace", action="store_true", help="include all workspace members")
    parser.add_argument("--seed", type=int, help="start at this u64 seed and increment, otherwise draw fresh seeds")
    args = parser.parse_args()
    if not 1 <= args.runs <= SEED_LIMIT:
        parser.error("--runs must be positive and cannot exceed the number of unique seeds")
    if args.seed is not None and not 0 <= args.seed < SEED_LIMIT:
        parser.error("--seed must be an unsigned 64-bit integer")

    parent = ROOT / "target" / "shuffled-tests"
    parent.mkdir(parents=True, exist_ok=True)
    logs = Path(tempfile.mkdtemp(dir=parent, prefix=time.strftime("%Y%m%d-%H%M%S-")))
    print(f"Logs in {logs}", flush=True)
    baseline = None
    for number, seed in enumerate(run_seeds(args.runs, args.seed), start=1):
        log = logs / f"{number:02d}-{seed}.log"
        print(f"Run {number}/{args.runs} with seed {seed} -> {log.name}", flush=True)
        start = time.monotonic()
        with log.open("xb") as stream:
            command = cargo_command(seed, workspace=args.workspace)
            status = subprocess.call(command, cwd=ROOT, stdout=stream, stderr=subprocess.STDOUT)
        output = log.read_text(encoding="utf-8", errors="replace")
        if status:
            # A noisy worker can leave hundreds of warnings after the panic.
            _, marker, failures = output.partition("\nfailures:\n")
            excerpt = failures.strip().splitlines()[:25] if marker else output.splitlines()[-25:]
            print("\n".join(excerpt), file=sys.stderr)
            print(f"Failed with seed {seed}. See {log}", file=sys.stderr)
            return status
        try:
            counts = results(output, seed)
            if baseline is not None and counts != baseline:
                raise ValueError(f"suite counts changed from {baseline} to {counts}")
        except ValueError as error:
            print(f"Run {number} cannot be counted: {error}. See {log}", file=sys.stderr)
            return 1
        baseline = counts
        binaries, docs, passed, ignored = counts
        print(f"Pass {number}/{args.runs} in {time.monotonic() - start:.1f}s, "
              f"{binaries} shuffled binaries, {docs} doc targets, {passed} passed, {ignored} ignored",
              flush=True)
    return 0


if __name__ == "__main__":
    if sys.argv[1:2] == ["--harness"]:
        sys.exit(run_harness(*sys.argv[2:]))
    sys.exit(main())
