use super::*;
use crate::test_support::{
    TestRng, git_stdout, git_success, init_test_repo, open_gix, open_repo, write_file,
};

fn both(root: &Path, file: &str) -> Vec<BlameLine> {
    let path = Path::new(file);
    let git = open_repo(root).blame_file_impl(path, None).unwrap();
    let repo = open_gix(root);
    let native = GixRepo::committed_blame_lines_by_gix(
        &repo,
        path,
        crate::refs::head_oid(&repo).unwrap().unwrap(),
        cache::WholeFileOptions {
            algorithm: repo.diff_algorithm().unwrap(),
            rewrites: configured_rewrites(&repo),
        },
    )
    .unwrap()
    .expect("complete native attribution");
    assert_eq!(native, git);
    git
}

fn assert_prior(line: &BlameLine, commit: &str, path: &str) {
    assert!(line.prior_exists);
    let previous = line.previous_revision.as_ref().unwrap();
    assert_eq!(previous.commit_id.as_ref(), commit);
    assert_eq!(previous.path.as_ref(), Path::new(path));
}

fn blame_verbatim_message(message: &str) -> BlameLine {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_test_repo(root);
    write_file(root, "file", "line\n");
    git_success(root, &["add", "file"]);
    git_success(root, &["commit", "--cleanup=verbatim", "-m", message]);
    open_repo(root)
        .blame_file_impl(Path::new("file"), None)
        .unwrap()
        .remove(0)
}

#[test]
fn committed_blame_keeps_leading_spaces_in_the_subject() {
    let line = blame_verbatim_message("  subject");
    assert_eq!(line.summary.as_ref(), "  subject");
}

#[test]
fn committed_blame_skips_all_blank_lines_between_subject_and_body() {
    let line = blame_verbatim_message("subject\n\n\nbody");
    assert_eq!(line.body.as_deref(), Some("body"));
}

#[test]
fn edit_during_rename_keeps_the_old_name_for_parent_navigation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_test_repo(root);
    let old = "old name.txt";
    let text = (0..20).map(|i| format!("line {i}\n")).collect::<String>();
    write_file(root, old, &text);
    git_success(root, &["add", "."]);
    git_success(root, &["commit", "-m", "original"]);
    let parent = git_stdout(root, &["rev-parse", "HEAD"]);
    git_success(root, &["mv", old, "new.txt"]);
    write_file(root, "new.txt", &text.replace("line 8", "changed"));
    git_success(root, &["commit", "-am", "move and edit"]);
    let lines = both(root, "new.txt");
    assert_eq!(lines[8].source_path, None);
    assert_prior(&lines[8], &parent, old);
    assert_eq!(lines[7].source_path.as_deref(), Some(Path::new(old)));
    assert!(lines[7].previous_revision.is_none());
}

#[test]
fn merge_resolution_uses_the_second_parent_when_only_it_has_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_test_repo(root);
    git_success(root, &["commit", "--allow-empty", "-m", "empty"]);
    let first = git_stdout(root, &["rev-parse", "HEAD"]);
    write_file(root, "file", "one\ntwo\nthree\n");
    git_success(root, &["add", "."]);
    git_success(root, &["commit", "-m", "added"]);
    let second = git_stdout(root, &["rev-parse", "HEAD"]);
    write_file(root, "file", "one\n2\nthree\n");
    git_success(root, &["add", "."]);
    let tree = git_stdout(root, &["write-tree"]);
    let merge = git_stdout(
        root,
        &[
            "commit-tree",
            &tree,
            "-p",
            &first,
            "-p",
            &second,
            "-m",
            "merge",
        ],
    );
    git_success(root, &["update-ref", "HEAD", &merge]);
    let lines = both(root, "file");
    assert_eq!(lines[1].commit_id.as_ref(), merge);
    assert_prior(&lines[1], &second, "file");
}

#[test]
fn generated_edits_across_rename_chains_agree_with_git_and_recorded_history() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_test_repo(root);
    let mut rng = TestRng(0xd05e_f11e);
    let mut file = "file.txt".to_owned();
    let mut text: Vec<_> = (0..32).map(|i| format!("original line {i}\n")).collect();
    let mut origins = vec![None; text.len()];
    for step in 0..15 {
        if step > 0 {
            let previous = git_stdout(root, &["rev-parse", "HEAD"]);
            let index = rng.below(text.len());
            text[index] = format!("changed on step {step}\n");
            origins[index] = Some((previous, file.clone()));
            if rng.below(3) != 0 {
                let next = format!("move {step}.txt");
                git_success(root, &["mv", &file, &next]);
                file = next;
            }
        }
        write_file(root, &file, &text.concat());
        git_success(root, &["add", "."]);
        git_success(root, &["commit", "-m", &format!("step {step}")]);
        let lines = both(root, &file);
        assert_eq!(lines.len(), text.len());
        for (line, origin) in lines.iter().zip(&origins) {
            match origin {
                Some((commit, path)) => assert_prior(line, commit, path),
                None => assert!(line.previous_revision.is_none()),
            }
        }
    }
}

fn replacement_history(root: &Path) -> (String, String) {
    write_file(root, "file", "first\nold\n");
    git_success(root, &["add", "file"]);
    git_success(root, &["commit", "-m", "original"]);
    write_file(root, "file", "first\nnew\n");
    git_success(root, &["commit", "-am", "second"]);
    let head = git_stdout(root, &["rev-parse", "HEAD"]);
    let alternate = git_stdout(root, &["commit-tree", "HEAD^{tree}", "-m", "replacement"]);
    (head, alternate)
}

#[test]
fn replacing_a_commit_invalidates_worktree_blame_without_moving_head() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_test_repo(root);
    let (head, replacement) = replacement_history(root);
    let repo = open_repo(root);
    let read = || {
        repo.blame_worktree_file_impl(Path::new("file"), DiffArea::Unstaged)
            .unwrap()
    };
    let original = read();
    git_success(root, &["replace", &head, &replacement]);
    let changed = read();
    assert_eq!(changed[0].commit_id.as_ref(), head);
    assert_eq!(changed[0].summary.as_ref(), "replacement");
    git_success(root, &["replace", "-d", &head]);
    assert_eq!(read(), original);
}

#[test]
fn replacing_a_commit_refreshes_cached_attribution_and_commit_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_test_repo(root);
    let (head, replacement) = replacement_history(root);
    let repo = open_repo(root);
    let read = || repo.blame_file_impl(Path::new("file"), None).unwrap();
    let original = read();
    git_success(root, &["replace", &head, &replacement]);
    let changed = read();
    assert_eq!(changed[0].commit_id.as_ref(), head);
    assert_eq!(changed[0].summary.as_ref(), "replacement");
    assert!(!changed[1].prior_exists);
    git_success(root, &["replace", "-d", &head]);
    assert_eq!(read(), original);
}

#[test]
fn reftable_replacement_reads_the_replacement_message_and_parentage() {
    if !crate::test_support::git_reftable_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    crate::test_support::init_reftable_test_repo(root);
    let (head, replacement) = replacement_history(root);
    git_success(root, &["replace", &head, &replacement]);
    let lines = open_repo(root)
        .blame_file_impl(Path::new("file"), None)
        .unwrap();
    assert_eq!(lines[0].commit_id.as_ref(), head);
    assert_eq!(lines[0].summary.as_ref(), "replacement");
    assert!(!lines[1].prior_exists);
}

#[test]
fn grafting_a_root_removes_the_prior_action_from_cached_blame() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_test_repo(root);
    let (head, _) = replacement_history(root);
    let repo = open_repo(root);
    let read = || repo.blame_file_impl(Path::new("file"), None).unwrap();
    assert!(read()[1].prior_exists);
    write_file(root, ".git/info/grafts", &format!("{head}\n"));
    let grafted = read();
    assert_eq!(grafted[0].commit_id.as_ref(), head);
    assert!(!grafted[1].prior_exists);
}
