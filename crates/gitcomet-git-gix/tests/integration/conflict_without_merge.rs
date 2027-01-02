//! Conflicts in files that Git does not merge by their lines. It leaves ours in
//! them, so their text looks like a decision.

use crate::git_cli::{git_cmd, run_git};
use crate::test_git_env;
use gitcomet_core::conflict_session::{ConflictPayload, ConflictSession};
use gitcomet_core::services::{GitBackend, GitRepository};
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::Path;
use std::sync::Arc;

const ATTRIBUTES: &str = "\
*.lock -merge
*.crlf -merge text eol=crlf
*.dat binary
*.binary merge=binary
*.own merge=own
*.set merge
*.text merge=text
*.unknown merge=nobody
";

fn utf16(text: &str) -> Vec<u8> {
    let units = std::iter::once('\u{feff}').chain(text.chars());
    let units: Vec<u16> = units.collect::<String>().encode_utf16().collect();
    units.into_iter().flat_map(u16::to_le_bytes).collect()
}

/// The version of a file that says `who` changed its second line.
fn version(name: &str, who: &str) -> Vec<u8> {
    let text = format!("first\n{who}\nlast\n");
    match name {
        "zero.txt" => text.replace("last", "\0last").into(),
        "late-zero.txt" => format!("{text}{}\n\0\n", "x".repeat(8_000)).into(),
        "wide.txt" => utf16(&text),
        _ => text.into(),
    }
}

/// A repository in the middle of a merge that has a conflict in each of these
/// files.
fn conflicted(files: &[&str], config: &[[&str; 2]]) -> (tempfile::TempDir, Arc<dyn GitRepository>) {
    conflicted_by(files, config, ATTRIBUTES)
}

/// The same for a merge that brings these attributes.
fn conflicted_by(
    files: &[&str],
    config: &[[&str; 2]],
    merged_attributes: &str,
) -> (tempfile::TempDir, Arc<dyn GitRepository>) {
    test_git_env::ensure_initialized();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    run_git(repo, &["init", "-q"]);
    let user = [
        ["user.email", "you@example.com"],
        ["user.name", "You"],
        ["commit.gpgsign", "false"],
        ["core.autocrlf", "false"],
    ];
    for [key, value] in user.iter().chain(config) {
        run_git(repo, &["config", key, value]);
    }
    fs::write(repo.join(".gitattributes"), ATTRIBUTES).unwrap();
    let commit = |who: &str| {
        for name in files {
            fs::write(repo.join(name), version(name, who)).unwrap();
        }
        run_git(repo, &["add", "-A"]);
        run_git(repo, &["commit", "-q", "-m", who]);
    };
    commit("base");
    run_git(repo, &["checkout", "-q", "-b", "other"]);
    fs::write(repo.join(".gitattributes"), merged_attributes).unwrap();
    commit("theirs");
    run_git(repo, &["checkout", "-q", "-"]);
    commit("ours");
    let merge = git_cmd(repo).args(["merge", "-q", "other"]).output();
    assert!(!merge.unwrap().status.success(), "the merge must conflict");
    let opened = GixBackend.open(repo).unwrap();
    (dir, opened)
}

fn session(repo: &dyn GitRepository, name: &str) -> ConflictSession {
    let session = repo.conflict_session(Path::new(name), None).unwrap();
    session.unwrap_or_else(|| panic!("{name} is not in conflict"))
}

#[test]
fn ours_is_no_decision_where_git_left_it() {
    let files = [
        "zero.txt",
        "wide.txt",
        "yarn.lock",
        "windows.crlf",
        "table.dat",
        "api.binary",
        "report.own",
    ];
    // A driver that gives up leaves the file as it was.
    let (dir, repo) = conflicted(&files, &[["merge.own.driver", "exit 1"]]);
    for name in files {
        let path = dir.path().join(name);
        let ours = String::from_utf8(version("", "ours")).unwrap();
        let session = session(&*repo, name);
        assert!(session.is_left_unmerged, "{name}");
        assert!(session.merge_plan.is_some(), "{name}");
        let current = session.current_text().unwrap();
        assert_eq!(current.replace(['\r', '\0'], ""), ours, "{name}");

        // Whatever else is in it was written by somebody.
        let written = fs::read(&path).unwrap();
        fs::write(&path, version(name, "by hand")).unwrap();
        assert!(!self::session(&*repo, name).is_left_unmerged, "{name}");
        fs::write(&path, written).unwrap();
        assert!(self::session(&*repo, name).is_left_unmerged, "{name}");
    }
}

/// Git reads the attributes before it puts the merged ones in place.
#[test]
fn ours_is_no_decision_where_the_attributes_changed_after_git_left_it() {
    let files = ["yarn.lock", "table.dat"];
    let (dir, repo) = conflicted_by(&files, &[], "");
    for name in files {
        let written = fs::read(dir.path().join(name)).unwrap();
        assert_eq!(written, version(name, "ours"), "{name}");
        assert!(session(&*repo, name).is_left_unmerged, "{name}");
    }
}

#[test]
fn ours_is_a_decision_where_git_marked_the_conflict() {
    let files = ["plain.txt", "late-zero.txt", "a.set", "a.text", "a.unknown"];
    let (dir, repo) = conflicted(&files, &[]);
    for name in files {
        let path = dir.path().join(name);
        let marked = fs::read(&path).unwrap();
        assert!(marked.windows(8).any(|line| line == b"<<<<<<< "), "{name}");
        assert!(!session(&*repo, name).is_left_unmerged, "{name}");
        run_git(dir.path(), &["checkout", "--ours", "--", name]);
        let session = session(&*repo, name);
        assert_eq!(session.current_text(), session.ours.as_text(), "{name}");
        assert!(!session.is_left_unmerged, "{name}");
    }
}

#[test]
fn the_configuration_says_how_git_merges_other_files() {
    let files = ["plain.txt", "a.text"];
    let (_dir, repo) = conflicted(&files, &[["merge.default", "binary"]]);
    let session = |name| session(&*repo, name);
    assert!(session("plain.txt").is_left_unmerged);
    assert!(!session("a.text").is_left_unmerged);
    assert!(
        matches!(session("a.text").current, Some(ConflictPayload::Text(text)) if text.contains("<<<<<<< "))
    );
}
