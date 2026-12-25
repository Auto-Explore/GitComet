"""Temporary: show how a test ends the interface suite on macOS without a message."""

import json
import os
import pathlib
import subprocess
import time

REPORTS = pathlib.Path.home() / "Library/Logs/DiagnosticReports"
PLACE = "view::panels::tests::merge_window::"


def say(*parts):
    print(*parts, flush=True)


def build():
    messages = subprocess.run(
        ["cargo", "test", "--locked", "--profile", "ci-test", "-p", "gitcomet-ui-gpui", "--lib", "--no-run",
         "--message-format", "json-render-diagnostics"], stdout=subprocess.PIPE, text=True, check=True).stdout
    entries = [json.loads(line) for line in messages.splitlines() if line.startswith("{")]
    return next(entry["executable"] for entry in entries if entry.get("executable"))


def run(binary, *args, seconds=400, **env):
    try:
        done = subprocess.run([binary, *args], cwd="crates/gitcomet-ui-gpui", timeout=seconds,
                              env=dict(os.environ, GITCOMET_DISABLE_SESSION_PERSIST="1", **env),
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        return done.returncode, done.stdout.decode(errors="replace")
    except subprocess.TimeoutExpired as error:
        return "timeout", (error.stdout or b"").decode(errors="replace")


def crash_reports(since):
    for _ in range(30):
        found = [path for path in REPORTS.glob("*.ips") if path.stat().st_mtime >= since] if REPORTS.is_dir() else []
        if found:
            time.sleep(3)
            return found
        time.sleep(2)
    return []


def show_report(path):
    say("== crash report", path.name)
    _, body = path.read_text(errors="replace").split("\n", 1)
    report = json.loads(body)
    for key in ("exception", "termination", "asi", "vmSummary", "ktriageinfo"):
        if key in report:
            say(key, json.dumps(report[key])[:1500])
    images = report.get("usedImages", [])
    for index, thread in enumerate(report.get("threads", [])):
        if index != report.get("faultingThread") and not thread.get("triggered"):
            continue
        frames = thread.get("frames", [])
        say("thread", index, thread.get("name"), "frames", len(frames), json.dumps(thread.get("threadState", {}))[:1200])
        for number, frame in enumerate(frames[:120] + frames[-20:]):
            image = images[frame["imageIndex"]].get("name") if frame.get("imageIndex", -1) < len(images) else "?"
            say(number, image, frame.get("symbol"), frame.get("symbolLocation"), frame.get("imageOffset"))


def debugger(binary, name):
    command = ["sudo", "lldb", "--batch", "-o", "run", "-k", "thread info", "-k", "bt 60", "-k", "register read",
               "-k", "quit 1", "--", binary, "--exact", name, "--nocapture", "--test-threads=1"]
    try:
        done = subprocess.run(command, cwd="crates/gitcomet-ui-gpui", timeout=300,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        say("== debugger", name)
        say(done.stdout.decode(errors="replace")[-16000:])
    except (OSError, subprocess.TimeoutExpired) as error:
        say("no debugger:", error)


def main():
    binary = build()
    say("built", binary)
    _, listing = run(binary, "--list", PLACE)
    names = [line[:-len(": test")] for line in listing.splitlines() if line.endswith(": test")]
    dead = []
    for name in names:
        since = time.time()
        code, output = run(binary, "--exact", name, "--nocapture", seconds=120)
        say("##", name, "ends with", code)
        if code != 0:
            say(output[-3000:])
        if isinstance(code, int) and code < 0:
            dead.append(name)
            for path in crash_reports(since)[:1]:
                show_report(path)
    for name in dead[:2]:
        for size in (1, 4, 16):
            code, _ = run(binary, "--exact", name, RUST_MIN_STACK=str(size * 2**20))
            say("##", name, "with a stack of", size, "MiB ends with", code)
        debugger(binary, name)
    if not dead:
        since = time.time()
        code, output = run(binary, "--format", "pretty", seconds=900)
        finished = {line.split()[1] for line in output.splitlines() if line.startswith("test ") and " ... " in line}
        _, listing = run(binary, "--list")
        order = [line[:-len(": test")] for line in listing.splitlines() if line.endswith(": test")]
        started = max((order.index(name) for name in finished if name in order), default=0)
        say("## the whole suite ends with", code, "after", len(finished))
        say("not finished:", [name for name in order[:started + 4] if name not in finished])
        say(output[-3000:])
        for path in crash_reports(since)[:1]:
            show_report(path)
