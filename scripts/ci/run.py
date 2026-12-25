#!/usr/bin/env python3
"""Build once, inventory every test, then run nextest + the GPUI libtest harness."""

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor, as_completed
from contextlib import ExitStack
from datetime import datetime, timezone
import json
import hashlib
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import threading
import time
import tempfile
import tomllib
import xml.etree.ElementTree as ET
import uuid

ROOT = Path(__file__).resolve().parents[2]
REPORTS = Path(os.environ.get("GITCOMET_CI_REPORT_DIR", ROOT / "target" / "ci-reports"))
REPORT_LOCK = threading.RLock()
CONSOLE_LOCK = threading.RLock()
UI = "gitcomet-ui-gpui"
# Packages whose tests mount GPUI windows. GPUI test contexts share
# process-global platform state, so each of these harnesses runs as one libtest
# process on every platform instead of nextest's process per test.
GPUI_PACKAGES = (UI, "gitcomet-ui-kit", "gitcomet-ui-media", "gitcomet-ui-terminal",
                 "gitcomet-extension-example")
NEXTEST_PROFILES = ("ci", "ci-git-limited", "ci-watch-first", "ci-watch-limited-4", "ci-watch-limited-8", "ci-throughput")
WATCHER_FILTER = ('package(=gitcomet-fs-watch) | (package(=gitcomet-state) & '
                  '(test(native_sync_) | test(native_barrier_) | test(::selective::synchronization::) | '
                  'test(::selective::native_lifecycle::) | test(::selective::path_identities::) | '
                  'test(::selective::efficiency::) | test(::selective::setup_recovery::) | '
                  'test(::worktree_redirect::)))')
# Audited in-memory tests: no process-global environment, filesystem, or native
# resources. Keep this an explicit binary/prefix allowlist, not all unit tests.
PURE_BATCHES = {
    "gitcomet-core": ("conflict_session::", "text_search::", "text_format::", "word_diff::"),
    UI: ("view::history_graph::walk::tests::",),
}
# The example product builds alone, so it never relies on (or leaks) the
# workspace's feature unification: it enables the application's GUI, which the
# headless workspace context must not inherit.
EXAMPLE_PACKAGES = ("gitcomet-extension-example", "gitcomet-extension-example-app")
CONTEXTS = {
    # `gitcomet-ui-gpui?/default` gives the UI host its own default features
    # back. The `?` keeps the application crates headless: without it the same
    # switch also turns on their optional UI host dependency, with no runtime
    # feature to use it.
    "workspace": ["--workspace", *(arg for package in EXAMPLE_PACKAGES for arg in ("--exclude", package)),
                  "--no-default-features", "--features", "gix,gitcomet-ui-gpui?/default"],
    "core": ["-p", "gitcomet-core"],
    "diagrams": ["-p", "gitcomet-diagrams"],
    "state": ["-p", "gitcomet-state"],
    "backend": ["-p", "gitcomet-git-gix"],
    # The executable's integration tests and the launch library's unit tests.
    "app": ["-p", "gitcomet", "-p", "gitcomet-app", "--no-default-features", "--features", "gix"],
    "app-gui": ["-p", "gitcomet", "-p", "gitcomet-app"],
    "ui": ["-p", UI],
    "example": [arg for package in EXAMPLE_PACKAGES for arg in ("-p", package)],
}
DISPLAY_PROFILES = {
    "x11-gnome": (":99", "", "x11", "GNOME"),
    "wayland-gnome": ("", "wayland-1", "wayland", "GNOME"),
    "wayland-kde": ("", "wayland-1", "wayland", "KDE"),
}
GIT_PREREQUISITE_SKIP = re.compile(
    r"\bskipping\b[^\n]*(?:Git-for-Windows|git-lfs|syntax corpus|(?:git|posix|sh).*shell|shell.*(?:unavailable|startup))",
    re.IGNORECASE,
)
RUNTIME_SKIP = re.compile(r"\bskipping\b|\b(?:assertion|test|fixture)\s+skipped\b", re.IGNORECASE)
ANSI_ESCAPE = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
LIBTEST_RESULT = re.compile(r"test \S+(?: - should panic)? \.\.\. (ok|FAILED|ignored(?:, .*)?)")
LIBTEST_FAILED = re.compile(r"^test (\S+)(?: - should panic)? \.\.\. FAILED\s*$", re.MULTILINE)
NEXTEST_PASS = re.compile(r"\s*PASS \[\s*(\d+(?:\.\d+)?)s\]")
NEXTEST_COUNTER = re.compile(r"\s*[A-Z][A-Z0-9 -]*\[[^\]]*\] \(\s*(\d+)/(\d+)\)")
NEXTEST_OUTPUT = re.compile(r"\s*(?:stdout|stderr|output) ─")
TEST_TOTAL = re.compile(r"running (\d+) tests?$|\s+Starting (\d+) tests? across")
# Passes at least this slow print in full; nextest reports its own SLOW at 60s.
SLOW_PASS_SECONDS = 10
MARKS_PER_LINE = 100


def uses_libtest(package):
    # Run each GPUI harness in one process on every platform.
    return package in GPUI_PACKAGES


def gpui_packages(packages):
    """GPUI harness packages that exist in this build's Cargo metadata."""
    present = set(packages.values())
    return tuple(package for package in GPUI_PACKAGES if package in present)


def batch_pure_enabled(mode="auto"):
    if mode not in ("auto", "on", "off"):
        raise ValueError(f"Unsupported pure-test batching mode: {mode}")
    return mode == "on" or (mode == "auto" and sys.platform == "win32")


def pure_batches(suites, mode="auto"):
    if not batch_pure_enabled(mode):
        return []
    return [(binary_id, suite, prefix)
            for binary_id, suite in suites.items() if suite.get("kind") == "lib"
            for prefix in PURE_BATCHES.get(binary_id, ())
            if any(name.startswith(prefix) and not test["ignored"]
                   for name, test in suite["testcases"].items())]


def batched_test_names(batches):
    return {(binary_id, name) for binary_id, suite, prefix in batches
            for name, test in suite["testcases"].items()
            if name.startswith(prefix) and not test["ignored"]}


def runner_label(package, binary_id, name, batched):
    return ("libtest-pure" if (binary_id, name) in batched else
            "libtest" if uses_libtest(package) else "nextest")


def nextest_filter(batches, libtest_packages=(UI,)):
    # `binary` matches the Cargo binary name; `binary_id` also distinguishes
    # library and integration harnesses. Inventory verification below remains
    # the authority for the actual partition. A `package()` predicate must name
    # a package in the metadata, so only present GPUI packages are excluded.
    exclusions = [f"package(={package})" for package in libtest_packages]
    for _, suite, prefix in batches:
        exclusions.append(f"(package(={suite['package-name']}) & kind(lib) & test(/^{re.escape(prefix)}/))")
    if not exclusions:
        return None
    return "not " + exclusions[0] if len(exclusions) == 1 else "not (" + " | ".join(exclusions) + ")"


def record(name, duration, returncode, **details):
    REPORTS.mkdir(parents=True, exist_ok=True)
    entry = dict(name=name, seconds=round(duration, 3), returncode=returncode,
                 recorded_at=datetime.now(timezone.utc).isoformat(), **details)
    with REPORT_LOCK:
        with (REPORTS / "timings.jsonl").open("a", encoding="utf-8") as report:
            report.write(json.dumps(entry) + "\n")
        summary = os.environ.get("GITHUB_STEP_SUMMARY")
        if summary:
            with open(summary, "a", encoding="utf-8") as out:
                out.write(f"- `{name}`: {duration:.1f}s, exit {returncode}\n")


def stop_process_tree(process):
    if os.name == "nt":
        # Kill descendants before the parent disappears from the process tree.
        try:
            subprocess.run(["taskkill", "/PID", str(process.pid), "/T", "/F"],
                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=10, check=False)
        except (OSError, subprocess.TimeoutExpired) as error:
            print(f"::error::process-tree cleanup failed: {error}", file=sys.stderr, flush=True)
        finally:
            if process.poll() is None:
                process.kill()
    else:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            # The process group may have already exited; this race is safe to ignore.
            pass
    process.wait(timeout=10)


def reject_prerequisite_skips(name, text):
    if match := GIT_PREREQUISITE_SKIP.search(text):
        raise RuntimeError(f"{name}: required Git test did not run: {match.group()}")


def record_runtime_exclusions(name, text):
    notices = [line for line in text.splitlines() if RUNTIME_SKIP.search(line)]
    if not notices:
        return
    with REPORT_LOCK:
        REPORTS.mkdir(parents=True, exist_ok=True)
        with (REPORTS / "runtime-exclusions.log").open("a", encoding="utf-8") as excluded:
            for line in notices:
                excluded.write(f"{name}: {line}\n")
    with CONSOLE_LOCK:
        print(f"::warning title=Incomplete test coverage::{name}: {len(notices)} runtime skip notice(s). "
              f"See {REPORTS / 'runtime-exclusions.log'}", flush=True)


class TestsFailed(RuntimeError):
    """Every test ran and some failed: a result, unlike missing or malformed results."""


def annotate_failures(name, tests):
    # Error annotations surface failures on the run page, outside collapsed groups.
    with CONSOLE_LOCK:
        for test in tests:
            message = f"{name}: {test}".replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")
            print(f"::error title=Test failed::{message}", flush=True)


def failed_junit_cases(junit):
    return [f"{suite.attrib['name']} {case.attrib['name']}"
            for suite in ET.parse(junit).getroot().findall("testsuite") for case in suite.findall("testcase")
            if case.find("failure") is not None or case.find("error") is not None]


class DotConsole:
    """Echo test output as one mark per fast pass; print every other line in full."""

    def __init__(self):
        self.pending = ""
        self.column = 0
        self.done = 0
        self.total = None
        self.successes = False
        self.last_pass = None

    def write(self, text):
        *lines, self.pending = (self.pending + text).split("\n")
        for line in lines:
            self.line(line)

    def close(self):
        if self.pending:
            self.line(self.pending)
            self.pending = ""
        self.end_marks()

    def line(self, raw):
        plain = ANSI_ESCAPE.sub("", raw).rstrip()
        if self.successes:
            # libtest --show-output: passing tests' output, then every passing name.
            if plain != "failures:" and not plain.startswith("test result:"):
                return
            self.successes = False
        elif plain == "successes:":
            self.successes = True
            return
        if total := TEST_TOTAL.match(plain):
            self.total = int(total[1] or total[2])
        result = LIBTEST_RESULT.fullmatch(plain)
        passed = NEXTEST_PASS.match(plain)
        mark = ("." if (result and result[1] == "ok") or (passed and float(passed[1]) < SLOW_PASS_SECONDS)
                else "i" if result and result[1].startswith("ignored") else None)
        if mark is None:
            self.end_marks()
        if counter := NEXTEST_COUNTER.match(plain):
            self.done, self.total = int(counter[1]), int(counter[2])
        elif result:
            self.done += 1
        if mark:
            self.mark(mark)
            self.last_pass = raw if passed else None
            return
        # An immediate success-output block needs the PASS line it belongs to.
        if self.last_pass is not None and NEXTEST_OUTPUT.match(plain):
            print(self.last_pass, flush=True)
        self.last_pass = None
        print(raw, flush=True)

    def mark(self, char):
        self.column += 1
        print(char, end="", flush=True)
        if self.column == MARKS_PER_LINE:
            self.end_marks()

    def end_marks(self):
        if self.column:
            print(f" {self.done}" + (f"/{self.total}" if self.total else ""), flush=True)
            self.column = 0


def configure_output():
    # Redirected Windows streams can default to cp1252, while Cargo/nextest
    # produce UTF-8. Imported callers (runtime/probes) need the CLI policy too.
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure") and (stream.encoding != "utf-8" or stream.errors != "backslashreplace"):
            stream.reconfigure(encoding="utf-8", errors="backslashreplace")


def run(name, command, *, output=None, cwd=None, env=None, check=True, timeout=None, live=True, cancel=None, dots=False, resources=None, isolate_stderr=False):
    """Keep complete logs, surface runtime skips, and never mask subprocess failures.

    `dots` only filters the console; the log file always keeps every line.
    """
    configure_output()
    env = dict(os.environ if env is None else env)
    env.setdefault("GITCOMET_TEST_PYTHON", sys.executable)
    REPORTS.mkdir(parents=True, exist_ok=True)
    if cancel is not None and cancel.is_set():
        raise RuntimeError("test scheduling cancelled")
    command_text = "$ " + subprocess.list2cmdline([str(arg) for arg in command])
    console = DotConsole() if dots else None

    def echo(text, *, final=False):
        if console is None:
            print(text, end="", flush=True)
            return
        console.write(text)
        if final:
            console.close()

    if live:
        print(f"::group::{name}", flush=True)
        print(command_text, flush=True)
    start = time.monotonic()
    log_name = re.sub(r"[^a-zA-Z0-9_.-]", "-", name)
    log_path = REPORTS / f"{log_name}.log"
    timed_out = False
    with ExitStack() as stack:
        log = stack.enter_context(log_path.open("w", encoding="utf-8"))
        stdout = stack.enter_context(Path(output).open("w", encoding="utf-8")) if output else log
        stderr_path = log_path.with_suffix(".stderr.log") if isolate_stderr else None
        stderr = stack.enter_context(stderr_path.open("w", encoding="utf-8")) if stderr_path else log

        def retain_stderr():
            if stderr_path:
                log.seek(0, os.SEEK_END)
                log.write("\n--- subprocess stderr ---\n" + stderr_path.read_text(encoding="utf-8", errors="replace"))
                log.flush()
        # Tail a file instead of blocking on a pipe that a leaked descendant
        # could hold open after its parent exits. Deadlines cover silent hangs.
        reader = stack.enter_context(log_path.open(encoding="utf-8", errors="replace"))
        process = subprocess.Popen(command, cwd=ROOT if cwd is None else cwd, env=env, stdout=stdout,
                                   stderr=stderr, start_new_session=os.name != "nt")
        if resources:
            resources.add(process.pid)
            stack.callback(resources.remove, process.pid)
        try:
            while process.poll() is None:
                if live:
                    echo(reader.read())
                if cancel is not None and cancel.is_set():
                    raise RuntimeError("test scheduling cancelled")
                if timeout is not None and time.monotonic() - start >= timeout:
                    timed_out = True
                    stop_process_tree(process)
                    break
                time.sleep(0.05)
            code = 124 if timed_out else process.wait()
            retain_stderr()
            if live:
                echo(reader.read(), final=True)
        except BaseException:
            stop_process_tree(process)
            retain_stderr()
            record(name, time.monotonic() - start, 130, cancelled=True, timed_out=False,
                   command=[str(arg) for arg in command])
            with CONSOLE_LOCK:
                if not live:
                    print(f"::group::{name}", flush=True)
                    print(command_text, flush=True)
                    echo(log_path.read_text(encoding="utf-8", errors="replace"))
                echo("", final=True)
                print("::endgroup::", flush=True)
            raise
    if timed_out:
        print(f"::error::{name}: exceeded {timeout}s; terminated process tree", flush=True)
    record_runtime_exclusions(name, log_path.read_text(encoding="utf-8", errors="replace"))
    record(name, time.monotonic() - start, code, timed_out=timed_out,
           command=[str(arg) for arg in command])
    with CONSOLE_LOCK:
        if not live:
            print(f"::group::{name}", flush=True)
            print(command_text, flush=True)
            echo(log_path.read_text(encoding="utf-8", errors="replace"), final=True)
        print("::endgroup::", flush=True)
        if dots and code:
            print(f"{name}: full output is in {log_path}", flush=True)
    if check and code:
        raise subprocess.CalledProcessError(code, command)
    return code


def paths(context):
    directory = REPORTS / context
    directory.mkdir(parents=True, exist_ok=True)
    return directory


def reuse_args(context):
    directory = paths(context)
    return ["--binaries-metadata", str(directory / "binaries.json"),
            "--cargo-metadata", str(directory / "cargo.json")]


def inventory(context):
    return json.loads((paths(context) / "tests.json").read_text(encoding="utf-8"))


def package_names(context):
    metadata = json.loads((paths(context) / "cargo.json").read_text(encoding="utf-8"))
    return {package["id"]: package["name"] for package in metadata["packages"]}


def windows_linker_environment():
    """Discover the MSVC/SDK/Rust linker once, then share it with Cargo's links.

    This environment belongs only to the current Cargo invocation. Do not save
    it in a disk cache: another toolchain, SDK or target needs fresh discovery.
    """
    if os.name != "nt":
        return None
    started = time.monotonic()
    env = {name: value for name, value in os.environ.items()
           if not name.startswith("GITCOMET_LINKER_")}
    result = subprocess.run(["cmd.exe", "/d", "/u", "/c", "scripts\\windows\\windows-lld-linker.cmd",
                             "--gitcomet-print-env"], cwd=ROOT, env=dict(env),
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=30, check=True)
    values = dict(line.split("=", 1) for line in result.stdout.decode("utf-16-le").splitlines() if "=" in line)
    for source, target in (("LINK_EXE", "EXE"), ("LIB", "LIB"), ("LIBPATH", "LIBPATH"),
                           ("INCLUDE", "INCLUDE"), ("GITCOMET_TARGET_ARCH", "ARCH")):
        if not values.get(source):
            raise RuntimeError(f"Linker bootstrap did not return {source}")
        env["GITCOMET_LINKER_" + target] = values[source]
    record("windows-linker-discovery", time.monotonic() - started, 0)
    return env


def prepare_runtime_binaries(context):
    """Keep static link directories out of Windows' runtime DLL search PATH.

    Cargo metadata includes native static-library directories too. Large
    workspaces can exceed CMD's inherited PATH limit, breaking nested tools.
    Keep DLL/executable directories and any directory we cannot inspect.
    """
    if os.name != "nt":
        return
    directory = paths(context)
    path = directory / "binaries.json"
    original = path.read_bytes()
    metadata = json.loads(original)
    build = metadata["rust-build-meta"]
    linked = build.get("linked-paths", [])
    target = Path(build["target-directory"])
    removed = []
    for name in linked:
        try:
            runtime_files = any(item.suffix.lower() in (".dll", ".exe", ".com", ".cmd", ".bat")
                                for item in (target / name).iterdir())
        except OSError:
            continue
        if not runtime_files:
            removed.append(name)
    if not removed:
        return
    (directory / "binaries-original.json").write_bytes(original)
    build["linked-paths"] = [name for name in linked if name not in removed]
    path.write_text(json.dumps(metadata) + "\n", encoding="utf-8")
    (directory / "runtime-link-paths.json").write_text(json.dumps({
        "removed_static_directories": removed,
        "retained_directories": list(build["linked-paths"]),
    }, indent=2) + "\n", encoding="utf-8")


def feature_args(selection):
    """The selection without its package choice (`--workspace`, `-p`, `--exclude`)."""
    args, skip = [], False
    for arg in selection:
        if skip:
            skip = False
        elif arg in ("-p", "--exclude"):
            skip = True
        elif arg != "--workspace":
            args.append(arg)
    return args


def split_binary_list(messages):
    """nextest prints cargo's messages, which the cache prunes units by, beside its own binary list."""
    cargo, listing = [], []
    for line in messages.read_text(encoding="utf-8").splitlines():
        if line.strip():
            (cargo if "reason" in json.loads(line) else listing).append(line)
    if len(listing) != 1:
        raise RuntimeError(f"expected one nextest binary list in {messages}, found {len(listing)}")
    messages.write_text("".join(f"{line}\n" for line in cargo), encoding="utf-8")
    (messages.parent / "binaries.json").write_text(listing[0] + "\n", encoding="utf-8")


def compiler_options(profile):
    if profile != "ci-test" or os.environ.get("CI_BUILD_EXPERIMENT") != "reduced-optimization":
        return []
    return [arg for package in ("gitcomet-state", "gitcomet-git-gix", "gitcomet-ui-media")
            for arg in ("--config", f"profile.ci-test.package.{package}.opt-level=0")]


def compile_tests(context, profile):
    directory = paths(context)
    selection = CONTEXTS[context]
    # Metadata cannot select packages, but must use the same feature switches.
    features = feature_args(selection)
    run(f"{context}-metadata", ["cargo", "metadata", "--format-version", "1", "--locked", *features],
        output=directory / "cargo.json")
    run(f"{context}-features", ["cargo", "tree", "--locked", *selection,
        "--edges", "normal,build,dev", "--prefix", "none", "--format", "{p}|{f}"],
        output=directory / "features.txt")
    messages = directory / "cargo-messages.jsonl"
    experiment = os.environ.get("CI_BUILD_EXPERIMENT", "baseline")
    env = windows_linker_environment()
    if experiment == "fingerprints":
        env = dict(os.environ if env is None else env, CARGO_LOG="cargo::compiler::fingerprint=info")
    run(f"{context}-compile", ["cargo", "nextest", "list", *selection,
        "--locked", "--cargo-profile", profile, *compiler_options(profile), "--timings",
        "--list-type", "binaries-only", "--message-format", "json",
        "--cargo-message-format", "json-render-diagnostics"],
        output=messages, env=env)
    split_binary_list(messages)
    prepare_runtime_binaries(context)
    run(f"{context}-inventory", ["cargo", "nextest", "list", *reuse_args(context),
        "--message-format", "json", "--ignore-default-filter"], output=directory / "tests.json")
    packages = package_names(context)
    entries = []
    listing = inventory(context)
    suites = listing["rust-suites"]
    batched = batched_test_names(pure_batches(suites))
    for binary_id, suite in suites.items():
        package = packages[suite["package-id"]]
        for name, test in suite["testcases"].items():
            entries.append(dict(package=package, binary=binary_id, test=name,
                                ignored=test["ignored"], runner=runner_label(package, binary_id, name, batched)))
    if not entries:
        raise RuntimeError(f"No tests discovered for {context}")
    (directory / "coverage.json").write_text(json.dumps({
        **compiled_fingerprints(context, suites), "selection": selection, "profile": profile,
        "build_experiment": experiment, "rustc": subprocess.check_output(["rustc", "-vV"], text=True),
        "tests": entries,
    }, indent=2) + "\n", encoding="utf-8")
    print(f"Inventoried {len(entries)} tests ({sum(t['ignored'] for t in entries)} ignored)")


def suite_env(context, suite, *, cleanup):
    env = dict(os.environ)
    if suite.get("package-name") in GPUI_PACKAGES:
        # Keep copied/renamed UI harnesses away from the developer's session.
        # Explicit session files created by subprocess tests still take
        # precedence over DISABLE_SESSION_PERSIST in the session loader.
        env.pop("GITCOMET_SESSION_FILE", None)
        env["GITCOMET_DISABLE_SESSION_PERSIST"] = "1"
        if os.name == "nt":
            parent = REPORTS / "ui-appdata"
            parent.mkdir(parents=True, exist_ok=True)
            # A straggling child or antivirus may still hold a file; keep the suite's result.
            appdata = cleanup.enter_context(tempfile.TemporaryDirectory(dir=parent, ignore_cleanup_errors=True))
            env["LOCALAPPDATA"] = str(appdata)
            env["APPDATA"] = str(appdata)
    binary_dir = str(Path(suite["binary-path"]).parent)
    metadata = json.loads((paths(context) / "binaries.json").read_text(encoding="utf-8"))
    build = metadata["rust-build-meta"]
    target = Path(build["target-directory"])
    # Match Cargo's dynamic-library search environment for direct libtest calls.
    search = [binary_dir, str(Path(binary_dir).parent)]
    search.extend(str(target / item) for item in build.get("linked-paths", {}))
    platforms = build.get("platforms", {})
    for platform in [platforms.get("host", {}), *platforms.get("targets", [])]:
        libdir = platform.get("libdir", {})
        if libdir.get("status") == "available":
            search.append(libdir["path"])
    variable = "PATH" if os.name == "nt" else "DYLD_FALLBACK_LIBRARY_PATH" if sys.platform == "darwin" else "LD_LIBRARY_PATH"
    env[variable] = os.pathsep.join(search + [env.get(variable, "")])
    return env


def run_suite(context, binary_id, suite, *, test_filter=None, exact=False, env_overrides=None, threads=None, live=True, cancel=None, verify_names=False, skip_prefixes=(), resources=None):
    expected = [name for name, test in suite["testcases"].items()
                if not test["ignored"] and not any(prefix in name for prefix in skip_prefixes)
                and (test_filter is None or
                    (name == test_filter if exact else test_filter in name))]
    if test_filter and not expected:
        raise RuntimeError(f"Smoke selector {test_filter!r} matches no tests in {binary_id}")
    # Capture output so libtest prints it under the failing test. --show-output
    # keeps passing tests' skip notices in the log; smoke runs keep --nocapture.
    dots = verify_names or test_filter is None
    if not dots:
        command = [suite["binary-path"], "--nocapture"]
    else:
        command = [suite["binary-path"], "--format", "pretty", "--show-output"]
    if threads is not None:
        command += ["--test-threads", str(threads)]
    if test_filter:
        command += [test_filter]
    if exact:
        command += ["--exact"]
    for prefix in skip_prefixes:
        command += ["--skip", prefix]
    timeout = 180 if test_filter else 600
    # On Windows ARM64 and on a slow Intel macOS runner the single GPUI library process
    # can take over ten minutes to run 5,500+ tests even while reporting steady progress.
    if binary_id == UI and test_filter is None:
        timeout = 900
    with ExitStack() as cleanup:
        env = suite_env(context, suite, cleanup=cleanup)
        env.update(env_overrides or {})
        name = f"{context}-{binary_id}-{test_filter or 'all'}"
        if env_overrides:
            name += "-" + env_overrides["XDG_SESSION_TYPE"] + "-" + env_overrides["XDG_CURRENT_DESKTOP"]
        code = run(name, command, cwd=suite["cwd"], env=env, check=False,
                   timeout=timeout, live=live, cancel=cancel, dots=dots, resources=resources,
                   isolate_stderr=True)
    log_name = re.sub(r"[^a-zA-Z0-9_.-]", "-", name)
    log = (REPORTS / f"{log_name}.log").read_text(encoding="utf-8", errors="replace")
    harness_log = log.split("\n--- subprocess stderr ---\n", 1)[0]
    annotate_failures(name, LIBTEST_FAILED.findall(harness_log))
    reject_prerequisite_skips(name, log)
    summaries = re.findall(r"test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed;", harness_log)
    if not code and (not summaries or sum(map(int, summaries[-1])) != len(expected)):
        raise RuntimeError(f"{name}: libtest did not execute the inventoried test count ({len(expected)})")
    if (verify_names or test_filter is None) and not code:
        # --show-output ends with an authoritative list of successful names.
        # Captured test output can itself contain strings resembling results.
        if "\nsuccesses:\n" in harness_log:
            names = harness_log.rsplit("\nsuccesses:\n", 1)[1].split("\ntest result:", 1)[0]
            actual = [line.strip() for line in names.splitlines() if line.strip()]
        else:
            actual = re.findall(r"^test (\S+)(?: - should panic)? \.\.\. ok\s*$", harness_log, re.MULTILINE)
        if Counter(actual) != Counter(expected):
            raise RuntimeError(f"{name}: libtest test-name coverage mismatch")
    return code


def check_nextest_results(context, suites, packages, junit, *, excluded=frozenset()):
    expected = {(binary_id, name) for binary_id, suite in suites.items()
                if not uses_libtest(packages[suite["package-id"]])
                for name, test in suite["testcases"].items() if not test["ignored"]} - excluded
    try:
        xml = ET.parse(junit)
        if xml.getroot().tag != "testsuites":
            raise RuntimeError(f"{context}: invalid nextest JUnit root")
    except (OSError, ET.ParseError) as error:
        raise RuntimeError(f"{context}: missing or malformed nextest results: {error}") from error
    if not expected:
        raise RuntimeError(f"{context}: nextest selected no active tests")
    try:
        reported_failures = sum(int(element.get(field, "0")) for element in
                                [xml.getroot(), *xml.getroot().findall("testsuite")]
                                for field in ("failures", "errors"))
    except ValueError as error:
        raise RuntimeError(f"{context}: malformed nextest failure counts") from error
    if any(not suite.get("name") or any(not case.get("name") for case in suite.findall("testcase"))
           for suite in xml.getroot().findall("testsuite")):
        raise RuntimeError(f"{context}: malformed nextest case identity")
    failures = failed_junit_cases(junit)
    if reported_failures and not failures:
        # A count with no failed case cannot be attributed to a test.
        raise RuntimeError(f"{context}: nextest JUnit reports failures or errors")
    for case in xml.iter("testcase"):
        reject_prerequisite_skips(f"{context}:{case.attrib['name']}",
                                  case.findtext("system-out", "") + "\n" + case.findtext("system-err", ""))
    observed = [(suite.attrib["name"], case.attrib["name"])
              for suite in xml.getroot().findall("testsuite") for case in suite.findall("testcase")
              if case.find("skipped") is None]
    actual = set(observed)
    if len(observed) != len(actual) or expected != actual:
        raise RuntimeError(f"{context}: nextest coverage mismatch: {len(expected - actual)} missing, {len(actual - expected)} unexpected")
    for case in xml.iter("testcase"):
        record_runtime_exclusions(f"{context}:{case.attrib['name']}",
                                  case.findtext("system-out", "") + "\n" + case.findtext("system-err", ""))
    if failures:
        annotate_failures(context, failures)
        raise TestsFailed(f"{context}: nextest reported {len(failures)} failed tests")


def watcher_stress(context="workspace", iterations=10, nextest_threads=None):
    """Use independent invocations: a later pass cannot hide an earlier failure."""
    if iterations < 1 or nextest_threads is not None and nextest_threads < 1:
        raise ValueError("watcher stress iterations and threads must be positive")
    threads = nextest_threads if nextest_threads is not None else min(4, os.cpu_count() or 1)
    prepare_runtime_binaries(context)
    directory = paths(context) / "watcher-stress"
    directory.mkdir(parents=True, exist_ok=True)
    # Inventory and prerequisite failures happen before the iteration finally
    # block. Never leave a previous campaign's successful summary behind.
    (directory / "summary.json").write_text(json.dumps({
        "iterations": iterations, "threads": threads, "filter": WATCHER_FILTER,
        "success": False, "results": [],
    }, indent=2) + "\n", encoding="utf-8")
    selection = directory / "selected-tests.json"
    run(f"{context}-watcher-inventory", ["cargo", "nextest", "list", *reuse_args(context),
        "--ignore-default-filter", "-E", WATCHER_FILTER, "--message-format", "json"], output=selection)
    suites = json.loads(selection.read_text(encoding="utf-8"))["rust-suites"]
    suites = {binary: dict(suite, testcases={name: test for name, test in suite["testcases"].items()
              if test["filter-match"]["status"] == "matches"}) for binary, suite in suites.items()}
    if not any(not test["ignored"] for suite in suites.values() for test in suite["testcases"].values()):
        raise RuntimeError(f"{context}: watcher stress selected no active tests")
    packages = package_names(context)
    junit = nextest_junit_path("ci-watch-stress")
    results = []
    try:
        for index in range(1, iterations + 1):
            name = f"{context}-watcher-stress-{index}"
            report = directory / f"iteration-{index}"
            report.mkdir(exist_ok=True)
            destination = report / "junit.xml"
            destination.unlink(missing_ok=True)
            junit.unlink(missing_ok=True)
            result = dict(iteration=index, success=False)
            results.append(result)
            started = time.monotonic()
            try:
                result["returncode"] = run(name, ["cargo", "nextest", "run", *reuse_args(context),
                    "--profile", "ci-watch-stress", "--ignore-default-filter", "-E", WATCHER_FILTER,
                    "--test-threads", str(threads), "--no-fail-fast", "--no-tests=fail"], check=False, dots=True)
            finally:
                result["elapsed_seconds"] = time.monotonic() - started
                log = REPORTS / f"{name}.log"
                if log.exists():
                    shutil.copyfile(log, report / "output.log")
                if junit.exists():
                    shutil.copyfile(junit, destination)
            try:
                check_nextest_results(name, suites, packages, destination)
                result["success"] = result["returncode"] == 0
            except RuntimeError as error:
                result["error"] = str(error)
                print(f"::error::{error}", flush=True)
    finally:
        (directory / "summary.json").write_text(json.dumps({
            "iterations": iterations, "threads": threads, "filter": WATCHER_FILTER,
            "success": len(results) == iterations and all(result["success"] for result in results),
            "results": results,
        }, indent=2) + "\n", encoding="utf-8")
    if any(not result["success"] for result in results):
        raise RuntimeError(f"{context}: watcher stress failed; see {directory / 'summary.json'}")


def run_parallel(tasks):
    """Bound concurrency and join/clean every child on orchestration failure."""
    cancel = threading.Event()
    executor = ThreadPoolExecutor(max_workers=min(3, len(tasks)))
    futures = []
    try:
        futures = [executor.submit(task, cancel=cancel, live=False) for task in tasks]
        return [future.result() for future in as_completed(futures)]
    except BaseException:
        cancel.set()
        for future in futures:
            future.cancel()
        raise
    finally:
        executor.shutdown(wait=True, cancel_futures=True)


def nextest_junit_path(profile, config_file=None):
    """JUnit lives in nextest's configured store, independent of Cargo targets."""
    config = tomllib.loads((config_file or ROOT / ".config/nextest.toml").read_text(encoding="utf-8"))
    store = ROOT / config.get("store", {}).get("dir", "target/nextest")
    profiles = config.get("profile", {})
    visited = set()
    current = profile
    while current not in visited:
        visited.add(current)
        settings = profiles.get(current, {})
        if path := settings.get("junit", {}).get("path"):
            return store / profile / path
        current = settings.get("inherits", "default")
    raise ValueError(f"No JUnit path configured for nextest profile: {profile}")


def available_cpus():
    """Respect process affinity and Linux container CPU quotas."""
    counts = [os.cpu_count() or 1]
    if hasattr(os, "process_cpu_count"):
        counts.append(os.process_cpu_count() or 1)
    if hasattr(os, "sched_getaffinity"):
        try:
            counts.append(len(os.sched_getaffinity(0)))
        except OSError:
            # Best-effort probe: if affinity is unavailable, keep other CPU estimates.
            pass
    if sys.platform == "linux":
        # Read the unified hierarchy, including parent limits when visible.
        try:
            group = next(line.split(":", 2)[2] for line in Path("/proc/self/cgroup").read_text().splitlines()
                         if line.startswith("0::"))
            root = Path("/sys/fs/cgroup")
            directory = root / group.lstrip("/")
            while directory.is_relative_to(root):
                try:
                    quota, period = (directory / "cpu.max").read_text().split()
                    if quota != "max":
                        counts.append(max(1, int(quota) // int(period)))
                except (OSError, ValueError):
                    # Best-effort: some cgroup directories may be unreadable or malformed;
                    # ignore and continue walking parent cgroups for usable limits.
                    pass
                directory = directory.parent
        except (OSError, StopIteration):
            pass
    return max(1, min(counts))


def thread_budgets(cpus, families, overrides):
    """Reserve one slot per active family, then fill bounded defaults."""
    if any(value is not None and value < 1 for value in overrides.values()):
        raise ValueError("thread budgets must be positive")
    budgets = {family: overrides[family] for family in families if overrides[family] is not None}
    unset = [family for family in ("ui", "pure", "nextest") if family in families and family not in budgets]
    remaining = cpus - sum(budgets.values())
    if remaining < len(unset):
        raise ValueError("balanced thread budgets exceed available CPUs")
    desired = {"ui": min(16, max(1, cpus // 2)), "pure": max(1, cpus // 4), "nextest": cpus}
    for index, family in enumerate(unset):
        value = min(desired[family], remaining - (len(unset) - index - 1))
        budgets[family] = value
        remaining -= value
    for family in ("nextest", "pure", "ui"):
        if family in unset:
            extra = remaining if family != "ui" else min(remaining, 16 - budgets[family])
            budgets[family] += extra
            remaining -= extra
    return budgets


def validate_partition(suites, packages, batches):
    batched = Counter((binary, name) for binary, suite, prefix in batches
                      for name, test in suite["testcases"].items()
                      if name.startswith(prefix) and not test["ignored"])
    for binary, suite, prefix in batches:
        if any(prefix in name and not name.startswith(prefix) for name in suite["testcases"]):
            raise RuntimeError(f"{binary}: ambiguous pure-test prefix {prefix}")
    expected = Counter((binary, name) for binary, suite in suites.items()
                       for name, test in suite.get("testcases", {}).items() if not test["ignored"])
    rendered = Counter(key for key in expected if uses_libtest(packages[suites[key[0]]["package-id"]]) and key not in batched)
    isolated = Counter(key for key in expected if not uses_libtest(packages[suites[key[0]]["package-id"]]) and key not in batched)
    if batched + rendered + isolated != expected:
        raise RuntimeError("test partition has duplicates, missing, or unexpected tests")
    return set(batched), bool(isolated)


def isolated_nextest_config(context):
    """Copy configuration, changing only the store into a run-owned directory."""
    raw = (ROOT / ".config/nextest.toml").read_text(encoding="utf-8")
    run_id = uuid.uuid4().hex
    config_file = paths(context) / f"nextest-{run_id}.toml"
    store = paths(context).resolve() / f"nextest-{run_id}"
    try:
        store_path = os.path.relpath(store, ROOT)
    except ValueError:  # Windows output and checkout may be on different drives.
        store_path = str(store)
    assignment = "dir = " + json.dumps(store_path) + "\n"
    match = re.search(r"(?m)^\[store\][ \t]*(?:#.*)?$", raw)
    if match:
        tail = raw[match.end():]
        next_table = re.search(r"(?m)^\[", tail)
        stop = next_table.start() if next_table else len(tail)
        section = tail[:stop]
        if re.search(r"(?m)^[ \t]*dir[ \t]*=", section):
            section = re.sub(r"(?m)^[ \t]*dir[ \t]*=.*$", lambda _: assignment.rstrip(), section)
        else:
            section += "\n" + assignment
        raw = raw[:match.end()] + section + tail[stop:]
    elif re.search(r"(?m)^store\.dir[ \t]*=", raw):
        raw = re.sub(r"(?m)^store\.dir[ \t]*=.*$", lambda _: "store." + assignment.rstrip(), raw)
    else:
        raw += "\n[store]\n" + assignment
    tomllib.loads(raw)  # Fail before invoking nextest if the copy is invalid.
    config_file.write_text(raw, encoding="utf-8")
    return config_file


def execution_fingerprints(suites, build=None):
    names = {binary: {"kind": suite.get("kind"), "tests": {
        name: test["ignored"] for name, test in suite.get("testcases", {}).items()}}
        for binary, suite in suites.items()}
    inventory_hash = hashlib.sha256(json.dumps(names, sort_keys=True).encode()).hexdigest()
    binaries = {name: Path(suite["binary-path"]) for name, suite in suites.items() if suite.get("binary-path")}
    for outputs in (build or {}).get("non-test-binaries", {}).values():
        for output in outputs:
            path = Path(output["path"])
            binaries[f"auxiliary/{path.as_posix()}"] = Path(build["target-directory"]) / path
    hashes = {}
    for binary, path in binaries.items():
        with path.open("rb") as source:
            hashes[binary] = hashlib.file_digest(source, "sha256").hexdigest()
    return inventory_hash, hashlib.sha256(json.dumps(hashes, sort_keys=True).encode()).hexdigest()


def compiled_fingerprints(context, suites, *, expected=None):
    metadata = (paths(context) / "binaries.json").read_bytes()
    metadata_hash = hashlib.sha256(metadata).hexdigest()
    if expected is not None and expected.get("metadata_sha256") != metadata_hash:
        raise RuntimeError(f"Binary metadata changed, recompile {context}")
    inventory_hash, binaries_hash = execution_fingerprints(suites, json.loads(metadata)["rust-build-meta"])
    return {"context": context, "inventory_sha256": inventory_hash, "binaries_sha256": binaries_hash,
            "metadata_sha256": metadata_hash}


def verify_inventory(context, suites, batches):
    coverage = paths(context) / "coverage.json"
    try:
        document = json.loads(coverage.read_bytes())
        fingerprints = compiled_fingerprints(context, suites, expected=document)
    except FileNotFoundError as error:
        raise RuntimeError(f"Missing {error.filename}, recompile {context}") from error
    for key, value in fingerprints.items():
        if document.get(key) != value:
            raise RuntimeError(f"Compiled {key} changed, recompile {context}")
    all_batched = {(binary, name) for binary, suite, prefix in batches
                   for name in suite["testcases"] if name.startswith(prefix)}
    for test in document["tests"]:
        test["runner"] = runner_label(test["package"], test["binary"], test["test"], all_batched)
    coverage.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8")
    return fingerprints


def use_runner_temp():
    """The manual `runner-temp` trial: test fixtures go beside the checkout, off the system temp directory."""
    if os.environ.get("CI_BUILD_EXPERIMENT") != "runner-temp":
        return
    if not os.environ.get("RUNNER_TEMP"):
        raise RuntimeError("the runner-temp experiment needs RUNNER_TEMP, which GitHub Actions sets")
    directory = Path(os.environ["RUNNER_TEMP"]) / "gitcomet-ci-tmp"
    directory.mkdir(parents=True, exist_ok=True)
    # Windows reads TMP then TEMP; other hosts read TMPDIR.
    for name in ("TMP", "TEMP", "TMPDIR"):
        os.environ[name] = str(directory)


def execute(context, schedule="serial", nextest_threads=None, nextest_profile="ci", ui_threads=None,
            batch_pure_tests="auto", pure_threads=None, resource_stats=False):
    use_runner_temp()
    batch_pure_enabled(batch_pure_tests)
    if schedule not in ("serial", "balanced"):
        raise ValueError(f"Unsupported schedule: {schedule}")
    overrides = {"nextest": nextest_threads, "ui": ui_threads, "pure": pure_threads}
    if any(value is not None and value < 1 for value in overrides.values()):
        raise ValueError("thread budgets must be positive")
    if nextest_profile not in NEXTEST_PROFILES:
        raise ValueError(f"Unsupported nextest profile: {nextest_profile}")
    prepare_runtime_binaries(context)
    packages = package_names(context)
    suites = inventory(context)["rust-suites"]
    batches = pure_batches(suites, batch_pure_tests)
    batched, has_nextest = validate_partition(suites, packages, batches)
    fingerprints = verify_inventory(context, suites, batches)
    cpus = available_cpus()
    libtest = [(binary, suite) for binary, suite in suites.items() if uses_libtest(packages[suite["package-id"]])]
    families = (["ui"] if libtest else []) + (["nextest"] if has_nextest else []) + (["pure"] if batches else [])
    balanced = schedule == "balanced" and len(families) > 1 and cpus >= len(families)
    budgets = thread_budgets(cpus, families, overrides) if balanced else {}
    config_file = isolated_nextest_config(context) if has_nextest else None
    resources = None
    if resource_stats:
        from resources import ProcessSampler
        resources = ProcessSampler()
        resources.start()
    start = time.monotonic()
    codes = []

    def nextest(*, cancel=None, live=True):
        junit = nextest_junit_path(nextest_profile, config_file)
        junit.unlink(missing_ok=True)
        expression = nextest_filter(batches, gpui_packages(packages))
        command = ["cargo", "nextest", "run", *reuse_args(context), "--config-file", str(config_file),
                   "--profile", nextest_profile,
                   "--ignore-default-filter", *(["-E", expression] if expression else []), "--no-fail-fast"]
        threads = budgets.get("nextest", nextest_threads)
        if threads is not None:
            command += ["--test-threads", str(threads)]
        code = run(f"{context}-nextest", command, check=False, live=live, cancel=cancel, dots=True, resources=resources)
        if not junit.exists():
            raise RuntimeError(f"{context}: nextest produced no results")
        shutil.copyfile(junit, paths(context) / "junit.xml")
        try:
            check_nextest_results(context, suites, packages, junit, excluded=batched)
        except TestsFailed:
            # Failed tests are already annotated by name. Report them as this
            # family's result, so the families after it still run.
            return code or 1
        return code

    def ui(*, cancel=None, live=True):
        results = [run_suite(context, binary, suite, threads=budgets.get("ui", ui_threads), live=live, cancel=cancel,
                             skip_prefixes=tuple(prefix for owner, _, prefix in batches if owner == binary),
                             resources=resources) for binary, suite in libtest]
        return int(any(results))

    def pure(*, cancel=None, live=True):
        results = [run_suite(context, binary, suite, test_filter=prefix, verify_names=True,
                             threads=budgets.get("pure", pure_threads or nextest_threads or cpus),
                             live=live, cancel=cancel, resources=resources) for binary, suite, prefix in batches]
        return int(any(results))

    tasks = {"pure": pure, "nextest": nextest, "ui": ui}
    succeeded = False
    try:
        if balanced:
            codes.extend(run_parallel([tasks[family] for family in families]))
        else:
            for family in ("pure", "nextest", "ui"):
                if family in families:
                    codes.append(tasks[family]())
        if any(codes):
            raise RuntimeError(f"{context}: test execution failed")
        succeeded = True
    finally:
        if resources:
            resources.stop()
        default_ui = os.environ.get("RUST_TEST_THREADS", str(cpus))
        (paths(context) / "execution.json").write_text(json.dumps({
            "schedule": schedule, "effective_schedule": "balanced" if balanced else "serial",
            "nextest_profile": nextest_profile,
            "batch_pure_tests": batch_pure_tests, "batched_tests": sorted(batched),
            "ui_threads": ui_threads, "nextest_threads": nextest_threads, "pure_threads": pure_threads,
            "effective_ui_threads": budgets.get("ui", ui_threads if ui_threads is not None else int(default_ui) if default_ui.isdecimal() else None),
            "effective_nextest_threads": budgets.get("nextest", nextest_threads or cpus),
            "effective_pure_threads": budgets.get("pure", pure_threads or nextest_threads or cpus),
            **fingerprints,
            "resource_stats": resources.summary() if resources else None,
            "cpus": cpus, "seconds": round(time.monotonic() - start, 3), "success": succeeded,
        }, indent=2) + "\n", encoding="utf-8")


def smoke(context, target, selector, *, exact=False, env=None):
    matches = [(binary_id, suite) for binary_id, suite in inventory(context)["rust-suites"].items()
               if suite["binary-name"] == target]
    if len(matches) != 1:
        raise RuntimeError(f"Expected exactly one {target} binary, found {len(matches)}")
    binary_id, suite = matches[0]
    if run_suite(context, binary_id, suite, test_filter=selector, exact=exact, env_overrides=env):
        raise RuntimeError(f"Smoke test failed: {selector}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phase", choices=["compile", "test", "watcher-stress", "doc", "display", "command"])
    parser.add_argument("--context", choices=CONTEXTS, default="workspace")
    parser.add_argument("--display-target", choices=["all", "git", "ui"], default="all",
                        help="For display checks, all uses workspace and app, git uses core and app, "
                             "and ui uses workspace")
    parser.add_argument("--cargo-profile", default="ci-test")
    parser.add_argument("--name", default="command")
    parser.add_argument("--iterations", type=int, default=10, help="Independent watcher-stress repetitions")
    parser.add_argument("--schedule", choices=["serial", "balanced"], default="serial")
    parser.add_argument("--nextest-threads", type=int, help="Opt-in nextest concurrency experiment")
    parser.add_argument("--ui-threads", type=int, help="Opt-in rendered libtest concurrency experiment")
    parser.add_argument("--pure-threads", type=int, help="Concurrency for audited pure batches")
    parser.add_argument("--resource-stats", action="store_true", help="Collect instrumented process-tree diagnostics")
    parser.add_argument("--nextest-profile", choices=NEXTEST_PROFILES, default="ci")
    parser.add_argument("--batch-pure-tests", choices=("auto", "on", "off"), default="auto",
                        help="Batch audited pure tests in libtest (auto enables on Windows)")
    args, extra = parser.parse_known_args()
    if args.resource_stats and args.phase != "test":
        parser.error("--resource-stats requires test")
    for option in ("nextest", "ui", "pure"):
        threads = getattr(args, option + "_threads")
        allowed = args.phase == "test" or (option == "nextest" and args.phase == "watcher-stress"
                                           and args.schedule == "serial")
        if threads is not None and (not allowed or threads < 1):
            parser.error(f"--{option}-threads must be positive and requires test or watcher-stress --schedule serial")
    if args.phase == "watcher-stress" and args.iterations < 1:
        parser.error("--iterations must be positive")
    os.chdir(ROOT)
    if args.phase == "compile":
        compile_tests(args.context, args.cargo_profile)
    elif args.phase == "test":
        execute(args.context, args.schedule, args.nextest_threads, args.nextest_profile,
                args.ui_threads, args.batch_pure_tests, args.pure_threads, args.resource_stats)
    elif args.phase == "watcher-stress":
        watcher_stress(args.context, args.iterations, args.nextest_threads)
    elif args.phase == "doc":
        # The app contains only binaries, so it has no doctest targets.
        if args.context != "app":
            # Cargo adds native library paths to rustdoc's Windows PATH, which
            # can exceed CMD's limit. Resolve LLD before entering that environment.
            run(f"{args.context}-doctests", ["cargo", "test", *CONTEXTS[args.context],
                "--doc", "--locked", "--profile", args.cargo_profile, *compiler_options(args.cargo_profile),
                "--no-fail-fast"],
                env=windows_linker_environment())
    elif args.phase == "display":
        for name, values in DISPLAY_PROFILES.items():
            env = dict(zip(["DISPLAY", "WAYLAND_DISPLAY", "XDG_SESSION_TYPE", "XDG_CURRENT_DESKTOP"], values))
            print(f"Display profile: {name}: {env}", flush=True)
            if args.display_target in ("all", "git"):
                context = "workspace" if args.display_target == "all" else "core"
                smoke(context, "git_tool_contracts", "gui_default", env=env)
                smoke("app", "difftool_git_integration", "gui_default", env=env)
            if args.display_target in ("all", "ui"):
                smoke("workspace", "gitcomet_ui_gpui",
                      "smoke_tests::component_rendering::smoke_view_renders_without_panicking", exact=True, env=env)
    else:
        command = extra[1:] if extra[:1] == ["--"] else extra
        if not command:
            parser.error("command requires an executable after --")
        if command[:2] == ["cargo", "build"] and "--profile" in command[:-1]:
            command.extend(compiler_options(command[command.index("--profile") + 1]))
        run(args.name, command)


if __name__ == "__main__":
    configure_output()
    if sys.platform == "darwin" and sys.argv[1:2] == ["compile"]:
        import macos_crash
        macos_crash.main()
        sys.exit("temporary: only the crash was looked at")
    try:
        main()
    except (RuntimeError, subprocess.CalledProcessError) as error:
        print(f"::error::{error}", file=sys.stderr)
        sys.exit(1)
