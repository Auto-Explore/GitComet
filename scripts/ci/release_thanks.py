#!/usr/bin/env python3
"""Thank the people whose issues a release fixed, in its release notes.

    release_thanks.py generate --repo OWNER/REPO --tag v1.2.3 --target SHA --previous-tag v1.2.2
    release_thanks.py add --repo OWNER/REPO --tag v1.2.3 ISSUE [ISSUE...]

`generate` prints GitHub's generated notes for a new release followed by a
thanks section. It credits the reporters of issues that PRs merged since the
previous tag link with "Fixes #N", and of issues closed as completed since the
previous tag's commit, skipping issues that release already thanked.

`add` appends thanks lines for the given issues (numbers, #numbers or issue
URLs) to an existing release's notes, for issues found after it was published.

Both need `gh` signed in; `generate` also runs `git` in a clone holding both tags.
"""

import argparse
from dataclasses import dataclass
import json
import re
import subprocess
import sys
import tempfile

THANKS_HEADING = "## Thanks to everyone who reported issues"
THANKS_LINE_PREFIX = "* "
THANKED_ISSUE_NUMBER = re.compile(r" in https://github\.com/[^/\s]+/[^/\s]+/issues/(\d+)$")
ISSUE_ARGUMENT = re.compile(r"#?(\d+)")
UNCREDITED_STATE_REASONS = frozenset({"NOT_PLANNED", "DUPLICATE"})
SEARCH_PAGE_SIZE = 100
CLOSING_ISSUES_PER_PR = 50

ISSUE_FIELDS = "number title url stateReason repository { nameWithOwner } author { login __typename }"
MERGED_PRS_QUERY = """
query($q: String!, $after: String) {
  search(query: $q, type: ISSUE, first: %d, after: $after) {
    pageInfo { hasNextPage endCursor }
    nodes { ... on PullRequest { mergeCommit { oid } closingIssuesReferences(first: %d) { nodes { %s } } } }
  }
}""" % (SEARCH_PAGE_SIZE, CLOSING_ISSUES_PER_PR, ISSUE_FIELDS)
CLOSED_ISSUES_QUERY = """
query($q: String!, $after: String) {
  search(query: $q, type: ISSUE, first: %d, after: $after) {
    pageInfo { hasNextPage endCursor }
    nodes { ... on Issue { %s } }
  }
}""" % (SEARCH_PAGE_SIZE, ISSUE_FIELDS)
ISSUE_QUERY = """
query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) { issue(number: $number) { %s } }
}""" % ISSUE_FIELDS


class ReleaseThanksError(Exception):
    pass


@dataclass(frozen=True)
class Issue:
    number: int
    title: str
    url: str
    author: str


def parse_issue(node, repo):
    """The issue a GraphQL issue node names, or None when nobody is to be thanked for it."""
    author = node["author"]
    if author is None or author["__typename"] == "Bot" or node["repository"]["nameWithOwner"] != repo:
        return None
    return Issue(number=node["number"], title=node["title"], url=node["url"], author=author["login"])


def linked_issues(pr_nodes, release_commits, repo):
    """Issues that PRs whose merge commit is in the release close with "Fixes #N"."""
    found = []
    for pr in pr_nodes:
        merge_commit = pr.get("mergeCommit")
        if merge_commit is None or merge_commit["oid"] not in release_commits:
            continue
        for node in pr["closingIssuesReferences"]["nodes"]:
            if node["stateReason"] in UNCREDITED_STATE_REASONS:
                continue
            parsed = parse_issue(node, repo)
            if parsed is not None:
                found.append(parsed)
    return found


def _thanks_section(lines):
    """(start, end) line indexes of the thanks list, or None when the notes have none."""
    if THANKS_HEADING not in lines:
        return None
    start = lines.index(THANKS_HEADING) + 1
    end = start
    while end < len(lines) and lines[end].startswith(THANKS_LINE_PREFIX):
        end += 1
    return start, end


def thanked_issue_numbers(body):
    lines = body.splitlines()
    section = _thanks_section(lines)
    if section is None:
        return set()
    start, end = section
    matches = (THANKED_ISSUE_NUMBER.search(line.rstrip()) for line in lines[start:end])
    return {int(match.group(1)) for match in matches if match is not None}


def reporter_issues(linked, closed, already_thanked):
    unique = {item.number: item for item in [*linked, *closed] if item.number not in already_thanked}
    return [unique[number] for number in sorted(unique)]


def _thanks_line(item):
    return f"{THANKS_LINE_PREFIX}{item.title} by @{item.author} in {item.url}"


def release_notes(generated, issues):
    if not issues:
        return generated
    lines = "\n".join(_thanks_line(item) for item in issues)
    return f"{generated.rstrip()}\n\n{THANKS_HEADING}\n{lines}\n"


def add_thanks(body, issues):
    """`body` with a thanks line for each issue it does not thank yet."""
    thanked = thanked_issue_numbers(body)
    new = [item for item in issues if item.number not in thanked]
    if not new:
        return body
    lines = body.splitlines()
    section = _thanks_section(lines)
    if section is None:
        return release_notes(body, new)
    _, end = section
    lines[end:end] = [_thanks_line(item) for item in new]
    return "\n".join(lines) + "\n"


def issue_number(argument, repo):
    """The issue number an `add` argument names: N, #N or an issue URL of `repo`."""
    url_prefix = f"https://github.com/{repo}/issues/"
    text = argument.split("#issuecomment")[0] if argument.startswith(url_prefix) else argument
    text = text.removeprefix(url_prefix)
    match = ISSUE_ARGUMENT.fullmatch(text)
    if match is None or int(match.group(1)) == 0:
        raise ReleaseThanksError(f"not an issue of {repo}: {argument} (give N, #N or {url_prefix}N)")
    return int(match.group(1))


def _run(command):
    result = subprocess.run(command, capture_output=True, text=True)
    if result.returncode != 0:
        raise ReleaseThanksError(f"{command[0]} {command[1]} failed: {result.stderr.strip()}")
    return result.stdout


def _gh_json(*arguments):
    return json.loads(_run(["gh", *arguments]))


def _search(query, search):
    nodes, after = [], None
    while True:
        arguments = ["api", "graphql", "-f", f"query={query}", "-f", f"q={search}"]
        if after is not None:
            arguments += ["-f", f"after={after}"]
        page = _gh_json(*arguments)["data"]["search"]
        nodes += page["nodes"]
        if not page["pageInfo"]["hasNextPage"]:
            return nodes
        after = page["pageInfo"]["endCursor"]


def _release(repo, tag):
    return _gh_json("api", f"repos/{repo}/releases/tags/{tag}")


def generate(repo, tag, target, previous_tag):
    previous = _release(repo, previous_tag)
    since = _run(["git", "log", "-1", "--format=%cI", f"{previous_tag}^{{commit}}"]).strip()
    generated = _gh_json("api", f"repos/{repo}/releases/generate-notes", "-f", f"tag_name={tag}",
                         "-f", f"target_commitish={target}", "-f", f"previous_tag_name={previous_tag}")["body"]
    release_commits = set(_run(["git", "rev-list", f"{previous_tag}..{target}"]).split())
    pr_nodes = _search(MERGED_PRS_QUERY, f"repo:{repo} is:pr is:merged merged:>={since}")
    closed_nodes = _search(CLOSED_ISSUES_QUERY, f"repo:{repo} is:issue is:closed reason:completed closed:>={since}")
    closed = [parsed for parsed in (parse_issue(node, repo) for node in closed_nodes) if parsed is not None]
    issues = reporter_issues(linked_issues(pr_nodes, release_commits, repo), closed,
                             thanked_issue_numbers(previous["body"] or ""))
    return release_notes(generated, issues)


def _fetch_issue(repo, number):
    owner, name = repo.split("/")
    node = _gh_json("api", "graphql", "-f", f"query={ISSUE_QUERY}", "-f", f"owner={owner}",
                    "-f", f"name={name}", "-F", f"number={number}")["data"]["repository"]["issue"]
    if node is None:
        raise ReleaseThanksError(f"{repo} has no issue #{number}")
    parsed = parse_issue(node, repo)
    if parsed is None:
        raise ReleaseThanksError(f"#{number} was opened by a bot or a deleted account; nobody to thank")
    return parsed


def add(repo, tag, arguments):
    numbers = [issue_number(argument, repo) for argument in arguments]
    issues = [_fetch_issue(repo, number) for number in numbers]
    body = _release(repo, tag)["body"] or ""
    updated = add_thanks(body, issues)
    if updated == body:
        print(f"{tag} already thanks every given issue")
        return
    with tempfile.NamedTemporaryFile("w", suffix=".md") as notes:
        notes.write(updated)
        notes.flush()
        _run(["gh", "release", "edit", tag, "--repo", repo, "--notes-file", notes.name])
    print(f"updated the release notes of {tag}")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    generate_parser = commands.add_parser("generate", help="print a new release's notes with its thanks")
    add_parser = commands.add_parser("add", help="thank the reporters of issues in a published release")
    for command in (generate_parser, add_parser):
        command.add_argument("--repo", required=True, help="OWNER/REPO")
        command.add_argument("--tag", required=True, help="the release's tag")
    generate_parser.add_argument("--target", required=True, help="the commit the release tags")
    generate_parser.add_argument("--previous-tag", required=True, help="the release this one follows")
    add_parser.add_argument("issues", nargs="+", metavar="ISSUE", help="N, #N or an issue URL")
    args = parser.parse_args()
    try:
        if args.command == "generate":
            sys.stdout.write(generate(args.repo, args.tag, args.target, args.previous_tag))
        else:
            add(args.repo, args.tag, args.issues)
    except ReleaseThanksError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
