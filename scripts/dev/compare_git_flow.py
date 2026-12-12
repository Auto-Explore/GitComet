#!/usr/bin/env python3
"""Run the same Git Flow scenarios with git-flow AVH, git-flow-next and
GitComet's engine, and compare the branches, tags, HEAD and commit shapes
they leave.

    compare_git_flow.py --avh ~/src/gitflow-avh --next ~/bin/git-flow-next \\
        [--engine target/debug/examples/git-flow-engine] [--keep DIR]
    compare_git_flow.py --self-test

`--avh` is a git-flow AVH 1.12.3 checkout (the folder holding `git-flow`),
`--next` a git-flow-next binary. Without `--engine` the script builds the
`git-flow-engine` example. Every tool runs with pinned dates and identities
and without the user's or the system's Git configuration, so the tools differ
only in what they do.

A scenario is a list of tool-neutral steps: `("commit", file, contents)` on
the checked-out branch, `("checkout", branch)`, `("start", type, name)` and
`("finish", type, name, options)` with the options `message`, `squash`,
`rebase` and `keep`.

A commit's shape is its tree and its parents' shapes, so two tools that made
the same history give the same shapes whatever their commit times. Subjects
are compared per shape. Each difference is checked against `EXPECTED`, the
differences the plan chose, each stated as exactly what the other tool does
instead; the run exits 1 on any other difference. `--self-test` checks that
those rules reject a GitComet history that is wrong.
"""

import argparse
from dataclasses import dataclass
import hashlib
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
TOOLS = ("avh", "next", "gitcomet")
PINNED_ENV = {
    "GIT_AUTHOR_NAME": "Flow", "GIT_AUTHOR_EMAIL": "flow@example.com",
    "GIT_COMMITTER_NAME": "Flow", "GIT_COMMITTER_EMAIL": "flow@example.com",
    "GIT_AUTHOR_DATE": "2026-01-01T00:00:00Z", "GIT_COMMITTER_DATE": "2026-01-01T00:00:00Z",
    "GIT_EDITOR": "true", "GIT_MERGE_AUTOEDIT": "no", "GIT_CONFIG_NOSYSTEM": "1",
    "GIT_CONFIG_GLOBAL": os.devnull, "GIT_TERMINAL_PROMPT": "0",
}
SCENARIOS = {
    "feature-one-commit": [
        ("start", "feature", "x"), ("commit", "f1.txt", "1\n"),
        ("finish", "feature", "x", {}),
    ],
    "feature-two-commits": [
        ("start", "feature", "x"), ("commit", "f1.txt", "1\n"), ("commit", "f2.txt", "2\n"),
        ("finish", "feature", "x", {}),
    ],
    "feature-rebase": [
        ("start", "feature", "x"), ("commit", "f1.txt", "1\n"), ("commit", "f2.txt", "2\n"),
        ("checkout", "develop"), ("commit", "d.txt", "d\n"),
        ("finish", "feature", "x", {"rebase": True}),
    ],
    "feature-squash": [
        ("start", "feature", "x"), ("commit", "f1.txt", "1\n"), ("commit", "f2.txt", "2\n"),
        ("finish", "feature", "x", {"squash": True}),
    ],
    "feature-keep": [
        ("start", "feature", "x"), ("commit", "f1.txt", "1\n"), ("commit", "f2.txt", "2\n"),
        ("finish", "feature", "x", {"keep": True}),
    ],
    "bugfix": [
        ("start", "bugfix", "y"), ("commit", "b.txt", "1\n"), ("commit", "b2.txt", "2\n"),
        ("finish", "bugfix", "y", {}),
    ],
    "release": [
        ("checkout", "develop"), ("commit", "d.txt", "d\n"),
        ("start", "release", "1.0"), ("commit", "r.txt", "1.0\n"),
        ("finish", "release", "1.0", {"message": "Release 1.0"}),
    ],
    "hotfix": [
        ("start", "hotfix", "1.0.1"), ("commit", "h.txt", "fix\n"),
        ("finish", "hotfix", "1.0.1", {"message": "Hotfix 1.0.1"}),
    ],
    "hotfix-with-open-release": [
        ("checkout", "develop"), ("commit", "d.txt", "d\n"),
        ("start", "release", "1.1"), ("commit", "r.txt", "1.1\n"),
        ("start", "hotfix", "1.0.1"), ("commit", "h.txt", "fix\n"),
        ("finish", "hotfix", "1.0.1", {"message": "Hotfix 1.0.1"}),
    ],
}
TOPIC_MERGE = re.compile(r"^Merge branch '(feature|bugfix|release|hotfix)/[^']+' into ")
TAG_INTO_DEVELOP = re.compile(r"^Merge tag '[^']+' into develop$")
NEXT_MAIN_INTO_DEVELOP = "Merge branch 'main' into develop"


def git(repo, *args, check=True, env=None):
    result = subprocess.run(["git", *args], cwd=repo, env=env or pinned_env(repo), capture_output=True,
                            text=True)
    if check and result.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)} failed in {repo}:\n{result.stderr}")
    return result.stdout


def pinned_env(repo, extra_path=None):
    env = {**os.environ, **PINNED_ENV, "HOME": str(Path(repo).parent)}
    if extra_path:
        env["PATH"] = f"{extra_path}{os.pathsep}{env['PATH']}"
    return env


@dataclass(frozen=True)
class Tool:
    """How one tool spells each step: its command prefix, whether it takes
    the repository as its first argument, and its finish flags."""
    name: str
    prefix: tuple
    init: tuple
    repo_argument: bool = False
    path: str | None = None
    message_flag: str = "-m"
    flags: tuple = ()
    branch_in_finish: bool = False
    flags_before_name: bool = False
    start_type_first: bool = True

    def call(self, repo, *args):
        argv = [*self.prefix, *([str(repo)] if self.repo_argument else []), *args]
        result = subprocess.run(argv, cwd=repo, env=pinned_env(repo, self.path), capture_output=True,
                                text=True)
        if result.returncode != 0:
            raise RuntimeError(f"{self.name} {' '.join(args)} failed:\n{result.stdout}{result.stderr}")

    def start(self, repo, kind, name):
        if self.start_type_first:
            self.call(repo, kind, "start", name)
        else:
            self.call(repo, "start", kind, name)

    def finish(self, repo, kind, name, options):
        flags = [self.message_flag, options["message"]] if "message" in options else []
        flags += [flag for option, flag in self.flags if options.get(option)]
        if self.branch_in_finish:
            self.call(repo, "finish", f"{kind}/{name}", *flags)
        elif self.flags_before_name:
            self.call(repo, kind, "finish", *flags, name)
        else:
            self.call(repo, kind, "finish", name, *flags)


def tools(avh, next_binary, engine):
    return {
        "avh": Tool("avh", ("git", "flow"), ("init", "-d"), path=str(avh), flags_before_name=True,
                    flags=(("squash", "-S"), ("rebase", "-r"), ("keep", "-k"))),
        "next": Tool("next", (next_binary,), ("init", "--preset=classic", "--defaults"),
                     flags=(("squash", "--squash"), ("rebase", "--rebase"), ("keep", "--keep"))),
        "gitcomet": Tool("gitcomet", (engine,), ("init", "main"), repo_argument=True,
                         message_flag="--message", branch_in_finish=True, start_type_first=False,
                         flags=(("squash", "--squash"), ("rebase", "--rebase"), ("keep", "--keep"))),
    }


def new_repo(path):
    path.mkdir(parents=True)
    git(path, "init", "-q", "-b", "main")
    for key, value in (("commit.gpgsign", "false"), ("tag.gpgsign", "false")):
        git(path, "config", key, value)
    (path / "a.txt").write_text("base\n")
    git(path, "add", ".")
    git(path, "commit", "-qm", "init")


def play(tool, repo, steps):
    tool.call(repo, *tool.init)
    for number, step in enumerate(steps, start=1):
        kind = step[0]
        if kind == "commit":
            (repo / step[1]).write_text(step[2])
            git(repo, "add", ".")
            git(repo, "commit", "-qm", f"commit {number}")
        elif kind == "checkout":
            git(repo, "checkout", "-q", step[1])
        elif kind == "start":
            tool.start(repo, step[1], step[2])
        elif kind == "finish":
            tool.finish(repo, step[1], step[2], step[3])
        else:
            raise ValueError(f"unknown step {kind}")


@dataclass(frozen=True)
class Commit:
    tree: str
    parents: tuple
    subject: str


def shape_of(tree, parent_shapes):
    return hashlib.sha1((tree + "".join(parent_shapes)).encode()).hexdigest()[:10]


@dataclass
class Outcome:
    """What a scenario left: each row compared across tools, and every
    commit by shape for the rules."""
    rows: dict
    commits: dict


def outcome(repo):
    shapes, commits = {}, {}
    log = git(repo, "log", "--all", "--topo-order", "--reverse", "--format=%H%x00%P%x00%T%x00%s")
    for line in log.splitlines():
        commit, parents, tree, subject = line.split("\0")
        parent_shapes = tuple(shapes[parent] for parent in parents.split())
        shapes[commit] = shape_of(tree, parent_shapes)
        commits.setdefault(shapes[commit], Commit(tree, parent_shapes, subject))
    rows = {"HEAD": git(repo, "symbolic-ref", "--short", "-q", "HEAD", check=False).strip() or "detached"}
    refs = git(repo, "for-each-ref", "--format=%(refname)%00%(objecttype)%00%(*objectname)%00%(objectname)"
               "%00%(contents:subject)", "refs/heads", "refs/tags")
    for line in refs.splitlines():
        name, kind, peeled, target, message = line.split("\0")
        shape = shapes[peeled or target]
        rows[name] = f"annotated {shape} {message!r}" if kind == "tag" else shape
    bases = git(repo, "config", "--get-regexp", r"^gitflow\.branch\..*\.base$", check=False)
    for line in bases.splitlines():
        key, _, value = line.partition(" ")
        rows[key] = value
    for shape, commit in commits.items():
        rows[f"subject {shape}"] = commit.subject
    return Outcome(rows, commits)


def next_equivalent(shape, commits, memo=None):
    """The shape git-flow-next gives where GitComet made `shape`: it
    fast-forwards a topic merge, and merges main, not the tag, into develop."""
    memo = {} if memo is None else memo
    if shape in memo:
        return memo[shape]
    commit = commits[shape]
    if TOPIC_MERGE.match(commit.subject) and len(commit.parents) == 2:
        result = next_equivalent(commit.parents[1], commits, memo)
    else:
        result = shape_of(commit.tree, tuple(next_equivalent(parent, commits, memo) for parent in commit.parents))
    memo[shape] = result
    return result


def next_subject(commit):
    return NEXT_MAIN_INTO_DEVELOP if TAG_INTO_DEVELOP.match(commit.subject) else commit.subject


def tag_parts(value):
    _, shape, message = value.split(" ", 2)
    return shape, message


@dataclass(frozen=True)
class Rule:
    """A difference the plan chose: the tool that differs, the rows it
    covers, and why."""
    tool: str
    applies: object
    why: str


def _next_shape(scenario, key, values, outcomes):
    commits = outcomes["gitcomet"].commits
    if "-" in (values["gitcomet"], values["next"]):
        return False
    if key.startswith("refs/heads/"):
        return values["next"] == next_equivalent(values["gitcomet"], commits)
    if key.startswith("refs/tags/"):
        (ours, message), (theirs, next_message) = tag_parts(values["gitcomet"]), tag_parts(values["next"])
        return message == next_message and theirs == next_equivalent(ours, commits)
    return False


def _next_commit_set(scenario, key, values, outcomes):
    if not key.startswith("subject "):
        return False
    ours, theirs = outcomes["gitcomet"].commits, outcomes["next"].commits
    shape = key.removeprefix("subject ")
    if values["next"] == "-":
        return shape in ours and next_equivalent(shape, ours) != shape
    return any(
        next_equivalent(source, ours) == shape and theirs[shape].subject == next_subject(commit)
        for source, commit in ours.items()
    )


def _next_squash_message(scenario, key, values, outcomes):
    return (key.startswith("subject ") and values["next"].startswith("Squashed commit of branch ")
            and values["gitcomet"].startswith("Squash branch "))


def _destination_named(scenario, key, values, outcomes):
    return key.startswith("subject ") and values["gitcomet"] == f"{values['avh']} into main"


def _avh_filter_echo(scenario, key, values, outcomes):
    if not key.startswith("refs/tags/") or "-" in (values["avh"], values["gitcomet"]):
        return False
    (ours, message), (theirs, avh_message) = tag_parts(values["gitcomet"]), tag_parts(values["avh"])
    tag = key.removeprefix("refs/tags/")
    return ours == theirs and avh_message == f"{message[:-1]} {tag}'"


def _squash_message(scenario, key, values, outcomes):
    return (key.startswith("subject ") and values["avh"].startswith("Squashed commit of the following")
            and values["gitcomet"].startswith("Squash branch "))


def _hotfix_reaches_release(tool):
    def applies(scenario, key, values, outcomes):
        ours = outcomes["gitcomet"].commits
        if key.startswith("refs/heads/release/"):
            tip = ours.get(values["gitcomet"])
            release = key.removeprefix("refs/heads/")
            return (tip is not None and re.fullmatch(f"Merge tag '[^']+' into {re.escape(release)}", tip.subject)
                    is not None and tip.parents[0] == values[tool])
        shape = key.removeprefix("subject ")
        return (key.startswith("subject ") and values[tool] == "-" and shape in ours
                and ours[shape].subject.startswith("Merge tag ") and " into release/" in ours[shape].subject
                and outcomes[tool].rows.get("refs/heads/" + ours[shape].subject.split(" into ")[1])
                == ours[shape].parents[0])
    return applies


NEXT_MERGES = ("plan §5.4: GitComet keeps AVH's merge rules (a merge commit unless a feature has one commit, "
               "merge commits for releases and hotfixes, the tag merged back into develop); git-flow-next "
               "fast-forwards the topic merge and merges main into develop.")
STEP_SIX = "plan §5.4 step 6: a hotfix also merges into the open release branch, which the other tool skips."
EXPECTED = [
    Rule("next", _next_shape, NEXT_MERGES),
    Rule("next", _next_commit_set, NEXT_MERGES),
    Rule("next", _next_squash_message,
         "stage D's recorded choice: the squash commit is 'Squash branch <branch> into <target>'."),
    Rule("next", _hotfix_reaches_release("next"), STEP_SIX),
    Rule("avh", _destination_named,
         "plan §5.4: the merge message always names the destination; Git leaves out 'into main'."),
    Rule("avh", _avh_filter_echo,
         "AVH appends the tag name to -m when no filter-flow-*-finish-tag-message hook exists "
         "(run_filter_hook echoes all its arguments); plan §5.8 keeps the message unchanged."),
    Rule("avh", _squash_message,
         "stage D's recorded choice: the squash commit is 'Squash branch <branch> into <target>', "
         "not Git's SQUASH_MSG listing."),
    Rule("avh", _hotfix_reaches_release("avh"), STEP_SIX),
]


def expected_reason(scenario, key, values, outcomes, tool):
    for rule in EXPECTED:
        if rule.tool == tool and rule.applies(scenario, key, values, outcomes):
            return rule.why
    return None


def differences(scenario, outcomes):
    """Each differing row with whether every tool that differs from GitComet
    does so as a rule expects, and the reasons."""
    keys = sorted(set().union(*(result.rows.keys() for result in outcomes.values())))
    for key in keys:
        values = {tool: outcomes[tool].rows.get(key, "-") for tool in TOOLS}
        if len(set(values.values())) == 1:
            continue
        odd = [tool for tool in TOOLS if values[tool] != values["gitcomet"]]
        reasons = [expected_reason(scenario, key, values, outcomes, tool) for tool in odd]
        yield key, values, bool(odd) and all(reasons), sorted(set(filter(None, reasons)))


def self_test(work):
    """Wrong GitComet results must come out unexpected against both tools.
    AVH merges a two-commit feature and git-flow-next fast-forwards it; one
    wrong GitComet merges only its first commit, and another run failed."""
    repos = {}
    for tool in TOOLS:
        repos[tool] = work / tool
        new_repo(repos[tool])
        git(repos[tool], "branch", "develop")
        git(repos[tool], "checkout", "-q", "-b", "feature/x")
        for number in (1, 2):
            (repos[tool] / f"f{number}.txt").write_text(f"{number}\n")
            git(repos[tool], "add", ".")
            git(repos[tool], "commit", "-qm", f"commit {number}")
        git(repos[tool], "checkout", "-q", "develop")
        message = ["-m", "Merge branch 'feature/x' into develop"]
        merge = {
            "avh": ["merge", "-q", "--no-ff", *message, "feature/x"],
            "next": ["merge", "-q", "--ff-only", "feature/x"],
            "gitcomet": ["merge", "-q", "--no-ff", *message, "feature/x~1"],
        }[tool]
        git(repos[tool], *merge)
    outcomes = {tool: outcome(repo) for tool, repo in repos.items()}
    rows = {key: (expected, reasons) for key, _, expected, reasons in differences("self-test", outcomes)}
    if rows.get("refs/heads/develop") != (False, []):
        raise SystemExit(f"self-test failed: a wrong GitComet develop passed as {rows}")
    outcomes["gitcomet"] = Outcome({"error": "the engine failed"}, {})
    if any(expected for _, _, expected, _ in differences("self-test", outcomes)):
        raise SystemExit("self-test failed: a failed GitComet run passed a row")
    print("self-test: wrong and failed GitComet results are reported as unexpected")


def build_engine():
    subprocess.run(["cargo", "build", "--locked", "-q", "-p", "gitcomet-git-gix", "--example", "git-flow-engine"],
                   cwd=ROOT, check=True)
    return ROOT / "target" / "debug" / "examples" / "git-flow-engine"


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--avh", type=Path, help="git-flow AVH checkout holding git-flow")
    parser.add_argument("--next", type=Path, help="git-flow-next binary")
    parser.add_argument("--engine", type=Path, help="git-flow-engine example binary")
    parser.add_argument("--keep", type=Path, help="leave the scenario repositories in this folder")
    parser.add_argument("--only", action="append", choices=sorted(SCENARIOS), help="run only these scenarios")
    parser.add_argument("--self-test", action="store_true", help="check the rules reject a wrong history")
    args = parser.parse_args()
    if not args.self_test and (not args.avh or not (args.avh / "git-flow").is_file()):
        parser.error("--avh must name a folder holding git-flow")
    if not args.self_test and not args.next:
        parser.error("--next must name a git-flow-next binary")
    work = args.keep or Path(tempfile.mkdtemp(prefix="git-flow-compare-"))
    try:
        if args.self_test:
            self_test(work / "self-test")
            return 0
        return compare_all(args, work)
    finally:
        if not args.keep:
            shutil.rmtree(work, ignore_errors=True)


def compare_all(args, work):
    """Runs every scenario with each tool and prints the differences;
    returns the exit status."""
    engine = args.engine or build_engine()
    by_name = tools(args.avh.resolve(), str(args.next.resolve()), str(engine.resolve()))
    unexpected = 0
    for scenario in args.only or SCENARIOS:
        outcomes = {}
        for name, tool in by_name.items():
            repo = work / scenario / name
            if repo.exists():
                shutil.rmtree(repo)
            new_repo(repo)
            try:
                play(tool, repo, SCENARIOS[scenario])
                outcomes[name] = outcome(repo)
            except RuntimeError as error:
                outcomes[name] = Outcome({"error": str(error).strip()}, {})
        rows = list(differences(scenario, outcomes))
        print(f"## {scenario}: {'same' if not rows else f'{len(rows)} difference(s)'}")
        for key, values, expected, reasons in rows:
            unexpected += not expected
            print(f"  {key} [{'expected' if expected else 'UNEXPECTED'}]")
            for tool in TOOLS:
                print(f"    {tool:9} {values[tool]}")
            for reason in reasons:
                print(f"    why: {reason}")
    print(f"{unexpected} unexpected difference(s)")
    return 1 if unexpected else 0


if __name__ == "__main__":
    sys.exit(main())
