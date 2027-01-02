use super::*;
use crate::test_support::{git_success, init_test_repo, open_repo, write_file};
use gitcomet_core::domain::{DiffArea, is_uncommitted_commit_id};

fn initial(root: &Path, text: &str) {
    init_test_repo(root);
    write_file(root, "file", text);
    git_success(root, &["add", "file"]);
    git_success(root, &["commit", "-m", "original"]);
}

fn compare_edit_with_git(algorithm: &str, before: &str, after: &str) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    initial(root, before);
    git_success(root, &["config", "diff.algorithm", algorithm]);
    write_file(root, "file", after);
    git_success(root, &["add", "file"]);
    let path = Path::new("file");
    let cli = crate::test_support::git_output(
        root,
        &["blame", "--no-textconv", "--line-porcelain", "--", "file"],
    );
    assert!(cli.status.success(), "{:?}", cli.stderr);
    let expected = super::super::parse_blame_porcelain(&cli.stdout, path);
    let backend = open_repo(root);
    for area in [DiffArea::Unstaged, DiffArea::Staged] {
        let actual = backend.blame_worktree_file_impl(path, area).unwrap();
        assert_eq!(actual.len(), expected.len(), "{area:?}");
        for (i, (line, reference)) in actual.iter().zip(&expected).enumerate() {
            assert_eq!(line, reference, "{area:?} line {}", i + 1);
        }
    }
}

#[test]
fn patience_blame_matches_git_on_reordered_duplicates() {
    // Patience keeps the unique a. Git before 2.53 keeps the first b.
    compare_edit_with_git("patience", "a\nb\n", "b\nb\na\n");
}

#[test]
fn minimal_blame_matches_git_when_two_long_runs_exchange_places() {
    // The Myers heuristic retains the b block. With minimal, the longer
    // a block survives instead. Git blame honors the setting from 2.53.
    let a = "a\n".repeat(260);
    let b = "b\n".repeat(259);
    compare_edit_with_git("minimal", &format!("{a}{b}"), &format!("{b}{a}"));
}

#[test]
fn histogram_blame_follows_the_selected_git_when_a_repeat_shifts_the_hunk() {
    // Git 2.53 treats the middle a as local. Git 2.54 and later
    // recover it when refining the shifted histogram hunk.
    compare_edit_with_git("histogram", "a\nb\n", "b\na\nc\nb\n");
}

#[test]
fn blame_keeps_the_original_duplicate_in_the_common_tail() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // The final 1024 shared bytes start at the newline before the
    // original b. Git excludes that b from the search for matches.
    let tail = format!("b\n{}\n", "z".repeat(1020));
    initial(root, &format!("a\n{tail}"));
    write_file(root, "file", &format!("a\nb\n{tail}"));
    git_success(root, &["add", "file"]);
    for algorithm in ["myers", "minimal"] {
        git_success(root, &["config", "diff.algorithm", algorithm]);
        let backend = open_repo(root);
        for area in [DiffArea::Unstaged, DiffArea::Staged] {
            let lines = backend
                .blame_worktree_file_impl(Path::new("file"), area)
                .unwrap();
            let local: Vec<_> = lines
                .iter()
                .map(|line| is_uncommitted_commit_id(&line.commit_id))
                .collect();
            assert_eq!(local, [false, true, false, false], "{algorithm} {area:?}");
        }
    }
}

#[test]
fn disabling_indent_heuristics_keeps_the_first_matching_line_committed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    initial(root, "a\na\n");
    git_success(root, &["config", "diff.indentHeuristic", "false"]);
    write_file(root, "file", "a\n \na\na\n");
    let repo = open_repo(root);
    let lines = repo
        .blame_worktree_file_impl(Path::new("file"), DiffArea::Unstaged)
        .unwrap();
    let local: Vec<_> = lines
        .iter()
        .map(|line| is_uncommitted_commit_id(&line.commit_id))
        .collect();
    assert_eq!(local, [false, true, true, false]);
}

#[test]
fn staged_crlf_is_normalized_when_attributes_change_after_staging() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    initial(root, "a\r\nb\r\n");
    let repo = open_repo(root);
    let blame = || {
        repo.blame_worktree_file_impl(Path::new("file"), DiffArea::Staged)
            .unwrap()
    };
    assert!(
        blame()
            .iter()
            .all(|l| !is_uncommitted_commit_id(&l.commit_id))
    );
    write_file(root, ".gitattributes", "file text\n");
    let lines = blame();
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().all(|l| is_uncommitted_commit_id(&l.commit_id)));
}

#[test]
fn generated_buffer_edits_match_git_across_stages_and_line_endings() {
    use crate::test_support::{TestRng, git_output};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let tokens = ["a", "b", " ", "   {}", "héllö", "", "\t", "let v = 1;"];
    let mut rng = TestRng(0x5ca1_ab1e);
    let mut base: Vec<_> = (0..32).map(|_| tokens[rng.below(tokens.len())]).collect();
    base.insert(0, "fixed anchor");
    initial(root, &base.join("\n"));
    write_file(root, ".gitattributes", "file text eol=lf\n");
    base[8] = "second commit";
    write_file(root, "file", &base.join("\n"));
    git_success(root, &["commit", "-am", "second"]);
    let backend = open_repo(root);
    let path = Path::new("file");
    let repo = backend.repo_with_current_replacements().unwrap();
    let head = crate::refs::head_oid(&repo).unwrap().unwrap();
    let file = super::super::file_at_head(&repo, head, path).unwrap();
    let lists = IgnoreLists::read(&repo, root);
    for seed in 0..40 {
        let mut lines = base.clone();
        for _ in 0..1 + rng.below(6) {
            let at = 1 + rng.below(lines.len() - 1);
            let token = tokens[rng.below(tokens.len())];
            match rng.below(3) {
                0 => {
                    lines.remove(at);
                }
                1 => lines.insert(at, token),
                _ => lines[at] = token,
            }
        }
        let eol = if seed % 2 == 0 { "\r\n" } else { "\n" };
        if seed % 3 == 0 {
            lines.push("");
        }
        write_file(root, "file", &lines.join(eol));
        let staged = if seed % 4 == 0 {
            git_success(root, &["add", "file"]);
            Some(super::super::staged_blob_for_blame(&repo, path).unwrap())
        } else {
            None
        };
        let cli = git_output(
            root,
            &["blame", "--no-textconv", "--line-porcelain", "--", "file"],
        );
        assert!(cli.status.success(), "{:?}", cli.stderr);
        let expected = super::super::parse_blame_porcelain(&cli.stdout, path);
        let actual = backend
            .buffer_blame(&repo, &file, path, staged.as_deref(), &lists)
            .expect("eligible for the buffer path");
        assert_eq!(actual, expected, "edit {seed}");
    }
}

#[test]
fn cached_history_observes_mailmap_edits_and_never_reuses_local_lines() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    initial(root, "original\nsecond\n");
    let backend = open_repo(root);
    let path = Path::new("file");
    let read = || {
        backend
            .blame_worktree_file_impl(path, DiffArea::Unstaged)
            .unwrap()
    };
    for alias in ["Author One", "Author Two"] {
        write_file(
            root,
            ".mailmap",
            &format!("{alias} <alias@example.com> <test@example.com>\n"),
        );
        write_file(root, "file", &format!("original\n{alias}\n"));
        let lines = read();
        assert_eq!(lines[0].author.as_ref(), alias);
        assert_eq!(lines[1].line, alias);
        assert!(is_uncommitted_commit_id(&lines[1].commit_id));
    }
    assert_eq!(
        backend.blame_file_impl(path, None).unwrap()[0]
            .author
            .as_ref(),
        "Test User"
    );
}

#[test]
fn retaining_one_line_after_a_rewrite_does_not_blame_the_entire_previous_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    initial(root, "first\nsecond\nthird\nfourth\nfifth\n");
    let backend = open_repo(root);
    let path = Path::new("file");
    let repo = backend.repo_with_current_replacements().unwrap();
    let head = crate::refs::head_oid(&repo).unwrap().unwrap();
    let file = super::super::file_at_head(&repo, head, path).unwrap();
    let lists = IgnoreLists::read(&repo, root);
    for text in ["first\n", "first\nreplacement\nfor\nthe whole\nbody\n"] {
        write_file(root, "file", text);
        assert!(
            backend
                .buffer_blame(&repo, &file, path, None, &lists)
                .is_none()
        );
        let lines = backend
            .blame_worktree_file_impl(path, DiffArea::Unstaged)
            .unwrap();
        assert_eq!(lines[0].commit_id.as_ref(), head.to_string());
        assert_eq!(lines.len(), text.lines().count());
        assert!(
            lines[1..]
                .iter()
                .all(|l| is_uncommitted_commit_id(&l.commit_id))
        );
    }
}

#[test]
fn large_binary_and_filtered_inputs_stay_on_the_git_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    initial(root, "original\n");
    let backend = open_repo(root);
    let path = Path::new("file");
    let repo = backend.repo_with_current_replacements().unwrap();
    let head = crate::refs::head_oid(&repo).unwrap().unwrap();
    let file = super::super::file_at_head(&repo, head, path).unwrap();
    let lists = IgnoreLists::read(&repo, root);
    let read = || backend.buffer_blame(&repo, &file, path, None, &lists);
    assert!(read().is_some());
    write_file(
        root,
        "file",
        &format!("original\n{}", "x".repeat(MAX_BYTES)),
    );
    assert!(read().is_none());
    write_file(
        root,
        "file",
        &format!("original\n{}", "\n".repeat(MAX_LINES)),
    );
    assert!(read().is_none());
    write_file(root, "file", "original\n\0");
    assert!(read().is_none());
    write_file(root, "file", "original\n");
    write_file(root, ".gitattributes", "file filter=lfs\n");
    assert!(read().is_none());
}
