import unittest

import release_thanks
from release_thanks import Issue

REPO = "Auto-Explore/GitComet"


def issue(number, login="reporter"):
    return Issue(number=number, title=f"Issue {number}",
                 url=f"https://github.com/{REPO}/issues/{number}", author=login)


def issue_node(number, login="reporter", typename="User", state_reason="COMPLETED", repo=REPO):
    return {
        "number": number,
        "title": f"Issue {number}",
        "url": f"https://github.com/{repo}/issues/{number}",
        "stateReason": state_reason,
        "repository": {"nameWithOwner": repo},
        "author": None if login is None else {"login": login, "__typename": typename},
    }


def pr_node(merge_oid, *issues):
    return {"mergeCommit": {"oid": merge_oid}, "closingIssuesReferences": {"nodes": list(issues)}}


class ParseIssueTests(unittest.TestCase):
    def test_a_user_issue_parses(self):
        self.assertEqual(release_thanks.parse_issue(issue_node(7, "alice"), REPO), issue(7, "alice"))

    def test_bot_deleted_author_and_other_repo_issues_are_not_credited(self):
        self.assertIsNone(release_thanks.parse_issue(issue_node(1, "dependabot", typename="Bot"), REPO))
        self.assertIsNone(release_thanks.parse_issue(issue_node(2, None), REPO))
        self.assertIsNone(release_thanks.parse_issue(issue_node(3, repo="someone/else"), REPO))


class LinkedIssueTests(unittest.TestCase):
    def test_only_prs_merged_in_the_release_range_credit_their_issues(self):
        prs = [pr_node("in-range", issue_node(1)), pr_node("older", issue_node(2)), {"mergeCommit": None}]
        linked = release_thanks.linked_issues(prs, {"in-range"}, REPO)
        self.assertEqual([found.number for found in linked], [1])

    def test_a_linked_issue_closed_as_not_planned_or_duplicate_is_not_credited(self):
        prs = [pr_node("c", issue_node(1, state_reason=None), issue_node(2, state_reason="NOT_PLANNED"),
                       issue_node(3, state_reason="DUPLICATE"))]
        self.assertEqual([found.number for found in release_thanks.linked_issues(prs, {"c"}, REPO)], [1])


class ThankedIssueNumberTests(unittest.TestCase):
    def test_reads_issue_numbers_only_from_the_thanks_section(self):
        body = (
            "## What's Changed\n"
            f"* Fix by @a in https://github.com/{REPO}/pull/10\n"
            f"* Mentions https://github.com/{REPO}/issues/99\n\n"
            f"{release_thanks.THANKS_HEADING}\n"
            f"* Crash by @b in https://github.com/{REPO}/issues/5\n"
            f"* Hang by @c in https://github.com/{REPO}/issues/6\n\n"
            "## Later section\n"
            f"* https://github.com/{REPO}/issues/7\n"
        )
        self.assertEqual(release_thanks.thanked_issue_numbers(body), {5, 6})

    def test_an_issue_url_in_a_title_is_not_read_as_thanked(self):
        body = (f"{release_thanks.THANKS_HEADING}\n"
                f"* Regression of https://github.com/{REPO}/issues/45 by @b "
                f"in https://github.com/{REPO}/issues/50\n")
        self.assertEqual(release_thanks.thanked_issue_numbers(body), {50})

    def test_a_body_without_a_thanks_section_thanked_nobody(self):
        self.assertEqual(release_thanks.thanked_issue_numbers("## What's Changed\n* x\n"), set())


class ReporterIssueTests(unittest.TestCase):
    def test_merges_both_sources_once_each_in_number_order_skipping_already_thanked(self):
        found = release_thanks.reporter_issues(
            linked=[issue(9), issue(4)], closed=[issue(4), issue(2), issue(3)], already_thanked={3})
        self.assertEqual([item.number for item in found], [2, 4, 9])


class ReleaseNotesTests(unittest.TestCase):
    def test_appends_one_line_per_issue_after_the_generated_notes(self):
        notes = release_thanks.release_notes("## What's Changed\n* pr\n", [issue(4, "bob")])
        self.assertEqual(notes, (
            "## What's Changed\n* pr\n\n"
            f"{release_thanks.THANKS_HEADING}\n"
            f"* Issue 4 by @bob in https://github.com/{REPO}/issues/4\n"
        ))

    def test_no_reporters_leaves_the_generated_notes_unchanged(self):
        self.assertEqual(release_thanks.release_notes("## What's Changed\n", []), "## What's Changed\n")

    def test_the_section_it_writes_is_the_section_the_next_release_reads(self):
        notes = release_thanks.release_notes("x", [issue(4), issue(8)])
        self.assertEqual(release_thanks.thanked_issue_numbers(notes), {4, 8})


class IssueArgumentTests(unittest.TestCase):
    def test_accepts_a_number_a_hash_number_or_this_repos_issue_url(self):
        for argument in ("12", "#12", f"https://github.com/{REPO}/issues/12",
                         f"https://github.com/{REPO}/issues/12#issuecomment-1"):
            self.assertEqual(release_thanks.issue_number(argument, REPO), 12, argument)

    def test_refuses_another_repos_url_a_pull_request_and_garbage(self):
        for argument in ("https://github.com/someone/else/issues/12",
                         f"https://github.com/{REPO}/pull/12", "twelve", "0"):
            with self.assertRaises(release_thanks.ReleaseThanksError, msg=argument):
                release_thanks.issue_number(argument, REPO)


class AddThanksTests(unittest.TestCase):
    def test_creates_the_section_when_the_notes_have_none(self):
        self.assertEqual(release_thanks.add_thanks("notes\n", [issue(4)]),
                         release_thanks.release_notes("notes\n", [issue(4)]))

    def test_appends_to_the_end_of_the_existing_section_and_keeps_what_follows(self):
        body = (f"intro\n\n{release_thanks.THANKS_HEADING}\n"
                f"* Issue 2 by @reporter in https://github.com/{REPO}/issues/2\n\n"
                "**Full Changelog**: x\n")
        self.assertEqual(release_thanks.add_thanks(body, [issue(2), issue(5)]), (
            f"intro\n\n{release_thanks.THANKS_HEADING}\n"
            f"* Issue 2 by @reporter in https://github.com/{REPO}/issues/2\n"
            f"* Issue 5 by @reporter in https://github.com/{REPO}/issues/5\n\n"
            "**Full Changelog**: x\n"))

    def test_issues_already_thanked_leave_the_notes_unchanged(self):
        notes = release_thanks.release_notes("x\n", [issue(4)])
        self.assertEqual(release_thanks.add_thanks(notes, [issue(4)]), notes)
        crlf = notes.replace("\n", "\r\n")
        self.assertEqual(release_thanks.add_thanks(crlf, [issue(4)]), crlf)


if __name__ == "__main__":
    unittest.main()
