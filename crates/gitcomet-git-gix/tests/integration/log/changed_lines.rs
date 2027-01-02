use super::*;
use gitcomet_core::history_find::{HistoryFindQuery, HistoryFindTarget};
use gitcomet_core::services::{
    CancellationToken, ChangedLineMatch, GitRepository, ParentComparison,
};
use gitcomet_core::text_format::{DecodedText, SideKind, TextAttributes, decode_bytes};
use gitcomet_core::text_search::TextSearchOptions;
use std::fs;

const PLAIN: TextSearchOptions = TextSearchOptions {
    match_case: false,
    whole_word: false,
    regex: false,
};
const REGEX: TextSearchOptions = TextSearchOptions {
    regex: true,
    ..PLAIN
};

struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let repo = Self { dir };
        repo.git(&["init", "-q", "-b", "main"]);
        repo.git(&["config", "user.email", "you@example.com"]);
        repo.git(&["config", "user.name", "You"]);
        repo.git(&["config", "commit.gpgsign", "false"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo
    }

    fn git(&self, args: &[&str]) {
        run_git(self.dir.path(), args);
    }

    fn write(&self, path: &str, content: impl AsRef<[u8]>) {
        let path = self.dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
    }

    /// One commit that writes one file.
    fn change(&self, path: &str, content: impl AsRef<[u8]>, message: &str) {
        self.write(path, content);
        self.commit(message);
    }

    fn open(&self) -> Arc<dyn GitRepository> {
        GixBackend.open(self.dir.path()).unwrap()
    }

    fn id(&self, revision: &str) -> CommitId {
        CommitId(
            git_stdout(self.dir.path(), &["rev-parse", revision])
                .trim()
                .into(),
        )
    }

    fn lose_blob(&self, revision: &str) {
        let blob = git_stdout(self.dir.path(), &["rev-parse", revision]);
        let (folder, file) = blob.trim().split_at(2);
        fs::remove_file(self.dir.path().join(".git/objects").join(folder).join(file)).unwrap();
    }

    /// The subjects of the matching commits, oldest first, over every branch.
    fn found_with(&self, text: &str, options: TextSearchOptions) -> Vec<String> {
        let repo = self.open();
        let token = CancellationToken::new();
        let mut search = repo
            .changed_line_search(&query(text, options), &token)
            .unwrap();
        git_stdout(
            self.dir.path(),
            &[
                "log",
                "--branches",
                "--reverse",
                "--topo-order",
                "--format=%H %s",
            ],
        )
        .lines()
        .filter_map(|line| {
            let (id, subject) = line.split_once(' ').unwrap();
            search
                .matches(&CommitId(id.into()), ParentComparison::EveryParent)
                .unwrap()
                .eq(&ChangedLineMatch::Match)
                .then(|| subject.to_owned())
        })
        .collect()
    }

    fn found(&self, text: &str) -> Vec<String> {
        self.found_with(text, PLAIN)
    }
}

fn query(text: &str, options: TextSearchOptions) -> HistoryFindQuery {
    HistoryFindQuery::new(text, options)
        .unwrap()
        .with_target(HistoryFindTarget::ChangedLines)
}

#[test]
fn a_commit_matches_by_the_lines_it_adds_and_removes() {
    let repo = Fixture::new();
    repo.change("a", "one\nneedle\ntwo\n", "root adds it");
    repo.change("a", "one\nneedle\ntwo\nthree\n", "edits beside it");
    repo.change("a", "one\nneedle more\ntwo\nthree\n", "edits around it");
    repo.change("a", "needle more\none\ntwo\nthree\n", "moves the line");
    repo.change("b", "needle more\n", "adds a copy in b");
    repo.change("a", "one\ntwo\nthree\n", "removes it from a");
    repo.git(&["rm", "-q", "b"]);
    repo.commit("deletes b");
    repo.commit("needle only in the message");

    assert_eq!(
        repo.found("needle"),
        [
            "root adds it",
            "edits around it",
            "adds a copy in b",
            "removes it from a",
            "deletes b",
        ]
    );
    assert_eq!(repo.found("absent"), [""; 0]);
}

/// A rename changes no line. With an edit it is a file less and a file more.
#[test]
fn renames_match_only_with_an_edit() {
    let repo = Fixture::new();
    repo.change("dir/a", "needle\nx\n", "add");
    repo.write("dir/b", "needle\ny\n");
    repo.commit("add b");
    repo.git(&["mv", "dir", "moved"]);
    repo.commit("move the folder");
    repo.git(&["mv", "moved/a", "moved/c"]);
    repo.write("moved/c", "needle\nx\nz\n");
    repo.commit("rename and edit");
    assert_eq!(repo.found("needle"), ["add", "add b", "rename and edit"]);
}

/// `ours` and `theirs` on two branches from `base`, merged with `merged`. The
/// matching commits, by name.
fn merge(base: &str, ours: &str, theirs: &str, merged: Option<&str>) -> Vec<String> {
    let repo = Fixture::new();
    repo.change("f", base, "base");
    repo.git(&["checkout", "-qb", "side"]);
    repo.change("f", theirs, "theirs");
    repo.git(&["checkout", "-q", "main"]);
    repo.change("f", ours, "ours");
    // It stops at conflicts, which writing the result resolves.
    git_cmd(repo.dir.path())
        .args(["merge", "--no-commit", "--no-ff", "side"])
        .output()
        .unwrap();
    match merged {
        Some(merged) => repo.write("f", merged),
        None => repo.git(&["rm", "-qf", "f"]),
    }
    repo.commit("merge");
    let mut found = repo.found("needle");
    found.sort_unstable();
    found
}

#[test]
fn a_merge_matches_only_by_lines_no_parent_accounts_for() {
    let base = "1\n2\n3\n4\n5\n6\n7\n8\n";
    let top = "needle a\n1\n2\n3\n4\n5\n6\n7\n8\n";
    let end = "1\n2\n3\n4\n5\n6\n7\n8\nneedle b\n";
    let both = "needle a\n1\n2\n3\n4\n5\n6\n7\n8\nneedle b\n";
    assert_eq!(merge(base, top, end, Some(both)), ["ours", "theirs"]);

    // Each side adds the same line, so the merge has one more than either.
    let same_end = "1\n2\n3\n4\n5\n6\n7\n8\nneedle a\n";
    let twice = "needle a\n1\n2\n3\n4\n5\n6\n7\n8\nneedle a\n";
    assert_eq!(merge(base, top, same_end, Some(twice)), ["ours", "theirs"]);

    assert_eq!(
        merge("x\n", "y\n", "z\n", Some("needle\n")),
        ["merge"],
        "the resolution adds it"
    );
    assert_eq!(
        merge("needle\nx\n", "needle\ny\n", "needle\nz\n", None),
        ["base", "merge"],
        "the merge drops what both sides had"
    );
    assert_eq!(
        merge("needle\nx\n", "x\n", "needle\nx\ny\n", Some("x\ny\n")),
        ["base", "ours"],
        "one side dropped it"
    );
}

/// One side renames the file, the other one edits it under its old name.
#[test]
fn a_merge_is_not_credited_with_a_line_from_before_a_rename() {
    let body = "1\n2\n3\n4\n5\n6\n7\n8\n";
    for (renames, adds, also_edited) in [
        ("main", "side", ""),
        ("main", "side", "0\n"),
        ("side", "main", ""),
        ("side", "main", "0\n"),
    ] {
        let repo = Fixture::new();
        repo.change("old", body, "base");
        repo.git(&["branch", "side"]);
        repo.git(&["checkout", "-q", renames]);
        repo.git(&["mv", "old", "new"]);
        repo.change("new", format!("{also_edited}{body}"), "rename");
        repo.git(&["checkout", "-q", adds]);
        repo.change("old", format!("{body}needle\n"), "add the line");
        repo.git(&["checkout", "-q", "main"]);
        let merge = ["merge", "-q", "--no-ff", "--no-commit", "side"];
        repo.git(&merge);
        let merged = format!("{also_edited}{body}needle\n");
        let new = repo.dir.path().join("new");
        assert_eq!(fs::read_to_string(&new).unwrap(), merged);
        repo.commit("merge");
        assert_eq!(repo.found("needle"), ["add the line"], "{renames} renames");

        // What the resolution adds by itself still counts.
        repo.git(&["reset", "-q", "--hard", "HEAD^"]);
        repo.git(&merge);
        repo.change("new", format!("{merged}needle again\n"), "merge");
        assert_eq!(repo.found("needle"), ["add the line", "merge"]);
    }
}

#[test]
fn a_stash_matches_by_its_first_parent_and_its_untracked_files() {
    let repo = Fixture::new();
    repo.change("a", "x\n", "base");
    repo.write("a", "x\nstaged\n");
    // The stash's second parent has it too.
    repo.git(&["add", "a"]);
    repo.write("a", "x\nstaged\ntracked\n");
    repo.write("new", "untracked\n");
    repo.git(&["stash", "push", "-q", "-u"]);
    let (stash, opened, token) = (repo.id("stash@{0}"), repo.open(), CancellationToken::new());
    for (text, matched) in [
        ("^staged", ChangedLineMatch::Match),
        ("^tracked", ChangedLineMatch::Match),
        ("untracked", ChangedLineMatch::Match),
        ("x", ChangedLineMatch::NoMatch),
    ] {
        let mut search = opened
            .changed_line_search(&query(text, REGEX), &token)
            .unwrap();
        assert_eq!(
            search
                .matches(&stash, ParentComparison::FirstParent)
                .unwrap(),
            matched,
            "{text}"
        );
    }
}

#[test]
fn content_without_line_counts_is_left_out() {
    let repo = Fixture::new();
    repo.change("bin", b"needle\n\0\x01\x02", "binary");
    let mut large = "x\n".repeat(2 * 1024 * 1024 + 1);
    large.push_str("needle\n");
    repo.change("large", large, "over 4 MiB");
    let pointer = "version https://git-lfs.github.com/spec/v1\n\
                   oid sha256:0000000000000000000000000000000000000000000000000000000000000000\n\
                   size 6\n";
    repo.change("media", pointer, "lfs pointer");
    let head = repo.id("HEAD");
    repo.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("160000,{},sub", head.as_ref()),
    ]);
    repo.git(&["commit", "-qm", "submodule"]);
    repo.change("text", "needle\n", "text");
    assert_eq!(repo.found("needle"), ["text"]);
    assert_eq!(repo.found("size 6"), ["lfs pointer"]);
    assert_eq!(repo.found(head.as_ref()), [""; 0]);
}

#[test]
fn options_match_as_they_do_elsewhere_and_never_across_lines() {
    let repo = Fixture::new();
    repo.change("a", "Needle\r\n", "capital");
    repo.change("a", "Needle\r\nneedles\r\n", "plural");
    repo.change("a", "Needle\r\nneedles\r\nnext\r\n", "next");

    assert_eq!(repo.found("needle"), ["capital", "plural"]);
    let cased = TextSearchOptions {
        match_case: true,
        ..PLAIN
    };
    assert_eq!(repo.found_with("needle", cased), ["plural"]);
    let word = TextSearchOptions {
        whole_word: true,
        ..PLAIN
    };
    assert_eq!(repo.found_with("needle", word), ["capital"]);
    assert_eq!(repo.found_with("^needles?$", REGEX), ["capital", "plural"]);
    assert_eq!(repo.found_with(r"^next\s*$", REGEX), ["next"]);
    // Both would run on into the next line over the whole file.
    assert_eq!(repo.found_with("needles[^x]*next", REGEX), [""; 0]);
    assert_eq!(repo.found_with(r"needles\s*next", REGEX), [""; 0]);
    assert_eq!(repo.found_with(r"needles\n", REGEX), [""; 0]);
}

#[test]
fn text_is_decoded_as_a_diff_decodes_it() {
    let repo = Fixture::new();
    let utf16 = |text: &str| {
        let mut bytes = vec![0xff, 0xfe];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        bytes
    };
    repo.change("wide", utf16("plain\n"), "utf-16 without");
    repo.change("wide", utf16("plain\nneedle\n"), "utf-16");
    let latin = b"Un caf\xe9 cr\xe8me, s'il vous pla\xeet, needle\n";
    repo.change("latin", latin, "windows-1252");
    assert_eq!(repo.found("needle"), ["utf-16", "windows-1252"]);
    assert_eq!(repo.found("caf\u{e9}"), ["windows-1252"]);
    // The same letters in other bytes are a change to the line.
    let utf8 = "Un caf\u{e9} cr\u{e8}me, s'il vous pla\u{ee}t, needle\n";
    repo.change("latin", utf8, "to utf-8");
    assert_eq!(repo.found("needle"), ["utf-16", "windows-1252", "to utf-8"]);

    // A byte order mark is not part of the first line, and the NUL bytes of
    // UTF-16 without a mark do not make it binary.
    repo.change("marked", "\u{feff}using System;\n", "utf-8 with a mark");
    let unmarked = utf16("using Unmarked;\nmore\nlines\n").split_off(2);
    repo.change("unmarked", unmarked, "utf-16 without a mark");
    assert_eq!(
        repo.found_with("^using", REGEX),
        ["utf-8 with a mark", "utf-16 without a mark"]
    );
}

/// Lines are the same when their bytes are, however they are shown.
#[test]
fn lines_are_compared_by_their_bytes() {
    let repo = Fixture::new();
    fn shown(bytes: &[u8]) -> DecodedText<'_> {
        decode_bytes(
            bytes,
            SideKind::GitInternal,
            &TextAttributes::default(),
            None,
        )
    }
    let broken = |byte| [b"\xef\xbb\xbfneedle ".as_slice(), &[byte], b"\n"].concat();
    assert_eq!(shown(&broken(0xff)).text, shown(&broken(0xfe)).text);
    repo.change("bom", broken(0xff), "undecodable byte");
    repo.change("bom", broken(0xfe), "another one");

    let western = b"needle caf\xe9 cr\xe8me\n".to_vec();
    let cyrillic = b"\xcf\xf0\xe8\xe2\xe5\xf2, \xea\xe0\xea \xe4\xe5\xeb\xe0?\n".repeat(20);
    let mixed = [western.as_slice(), &cyrillic].concat();
    assert_ne!(
        shown(&western).format.format.encoding,
        shown(&mixed).format.format.encoding
    );
    repo.change("guess", western, "western");
    repo.change("guess", mixed, "now taken for Cyrillic");
    assert_eq!(
        repo.found("needle"),
        ["undecodable byte", "another one", "western"]
    );
}

#[test]
fn the_commit_at_a_shallow_boundary_does_not_match() {
    let origin = Fixture::new();
    for step in ["one", "two", "three"] {
        origin.change("a", format!("needle {step}\n"), step);
    }
    let dir = tempfile::tempdir().unwrap();
    let url = git_force_file_transport_url(origin.dir.path());
    run_git(
        dir.path(),
        &["clone", "-q", "--no-local", "--depth=2", &url, "."],
    );
    let clone = Fixture { dir };
    assert_eq!(clone.found("needle"), ["three"]);
    let boundary = clone
        .open()
        .changed_line_search(&query("needle", PLAIN), &CancellationToken::new())
        .unwrap()
        .matches(&clone.id("HEAD~1"), ParentComparison::EveryParent)
        .unwrap();
    assert_eq!(boundary, ChangedLineMatch::NothingToCompare);
}

#[test]
fn content_that_a_partial_clone_left_out_is_its_own_error() {
    let repo = Fixture::new();
    repo.change("a", "needle\n", "first");
    repo.change("a", "other\n", "second");
    repo.lose_blob("HEAD~1:a");
    let (opened, token) = (repo.open(), CancellationToken::new());
    let mut search = opened
        .changed_line_search(&query("needle", PLAIN), &token)
        .unwrap();
    let error = search
        .matches(&repo.id("HEAD"), ParentComparison::EveryParent)
        .unwrap_err();
    assert!(
        matches!(error.kind(), ErrorKind::MissingObject),
        "{error:?}"
    );
}

#[test]
fn a_cancelled_search_stops() {
    let repo = Fixture::new();
    repo.change("a", "needle\n", "first");
    let (opened, token) = (repo.open(), CancellationToken::new());
    let mut search = opened
        .changed_line_search(&query("needle", PLAIN), &token)
        .unwrap();
    token.cancel();
    let error = search
        .matches(&repo.id("HEAD"), ParentComparison::EveryParent)
        .unwrap_err();
    assert!(matches!(error.kind(), ErrorKind::Cancelled), "{error:?}");
}

#[test]
fn a_file_version_is_read_once_for_both_commits_it_is_in() {
    let repo = Fixture::new();
    repo.change("a", "one\n", "first");
    repo.write("a", "two\n");
    // More than the store's own cache holds, read after `a`.
    for name in ["b", "c", "d"] {
        repo.write(name, name.repeat(3 * 1024 * 1024));
    }
    repo.commit("second");
    repo.change("a", "needle\n", "third");
    let (opened, token) = (repo.open(), CancellationToken::new());
    let mut search = opened
        .changed_line_search(&query("needle", PLAIN), &token)
        .unwrap();
    let mut matches = |revision| {
        search
            .matches(&repo.id(revision), ParentComparison::EveryParent)
            .unwrap()
    };
    assert_eq!(matches("HEAD~1"), ChangedLineMatch::NoMatch);
    repo.lose_blob("HEAD~1:a");
    assert_eq!(matches("HEAD"), ChangedLineMatch::Match);
}
