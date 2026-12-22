use crate::git_cli::{git_output, git_stdout, git_stdout_raw, run_git};
use gitcomet_core::domain::{CommitId, RestorePathsLosses, RestorePathsTarget};
use gitcomet_core::services::{
    CancellationToken, CommandOutput, GitBackend, GitRepository, RESTORE_PATHS_UNCHANGED_SENTINEL,
    Result,
};
use gitcomet_core::test_support::git_fixture::append_config;
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::{Path, PathBuf};

struct Fixture {
    _dir: tempfile::TempDir,
    repo: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("create tempdir");
        let repo = dir.path().join("repo");
        fs::create_dir_all(&repo).expect("create repo directory");
        run_git(&repo, &["init", "-b", "main"]);
        append_config(
            &repo,
            &[
                ("user.email", "you@example.com"),
                ("user.name", "You"),
                ("commit.gpgsign", "false"),
            ],
        );
        Self { _dir: dir, repo }
    }

    fn write(&self, name: &str, content: &str) {
        let path = self.repo.join(name);
        fs::create_dir_all(path.parent().expect("parent")).expect("create parent");
        fs::write(path, content).expect("write file");
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.repo.join(name)).expect("read file")
    }

    fn exists(&self, name: &str) -> bool {
        fs::symlink_metadata(self.repo.join(name)).is_ok()
    }

    fn commit(&self) -> String {
        run_git(&self.repo, &["add", "-A"]);
        run_git(&self.repo, &["commit", "-m", "change"]);
        git_stdout(&self.repo, &["rev-parse", "HEAD"])
    }

    fn status(&self) -> String {
        git_stdout_raw(&self.repo, &["status", "--porcelain", "-uall"])
    }

    fn open(&self) -> std::sync::Arc<dyn GitRepository> {
        GixBackend.open(&self.repo).expect("open repository")
    }

    fn preview(&self, commit: &str, paths: &[&str]) -> Result<Option<RestorePathsTarget>> {
        self.open().preview_restore_paths(
            &CommitId(commit.into()),
            &paths.iter().map(PathBuf::from).collect::<Vec<_>>(),
            &CancellationToken::new(),
        )
    }

    /// `None` when there is nothing to restore.
    fn losses(&self, commit: &str, paths: &[&str]) -> Result<Option<RestorePathsLosses>> {
        Ok(self.preview(commit, paths)?.map(|target| target.agreed))
    }

    /// Restores the way the app does: whatever would be lost is agreed to.
    fn restore(&self, commit: &str, paths: &[&str]) -> Result<CommandOutput> {
        let agreed = self.losses(commit, paths)?.unwrap_or_default();
        self.restore_agreeing(commit, paths, agreed)
    }

    /// Also checks what every restore promises: the index and HEAD stay as
    /// they were.
    fn restore_agreeing(
        &self,
        commit: &str,
        paths: &[&str],
        agreed: RestorePathsLosses,
    ) -> Result<CommandOutput> {
        let before = self.index_and_head();
        let result = self
            .open()
            .restore_paths_from_commit_with_output(&RestorePathsTarget {
                commit_id: CommitId(commit.into()),
                paths: paths.iter().map(PathBuf::from).collect(),
                agreed,
            });
        assert_eq!(self.index_and_head(), before);
        result
    }

    fn index_and_head(&self) -> (String, String) {
        (
            git_stdout_raw(&self.repo, &["ls-files", "--stage"]),
            git_stdout(&self.repo, &["rev-parse", "HEAD"]),
        )
    }

    /// The refusal both the preview and an unconfirmed restore give.
    fn refusal(&self, commit: &str, paths: &[&str]) -> String {
        let status = self.status();
        self.restore_agreeing(commit, paths, RestorePathsLosses::default())
            .expect_err("restore should be refused");
        assert_eq!(self.status(), status, "a refused restore changes nothing");
        self.losses(commit, paths)
            .expect_err("nothing to agree to")
            .to_string()
    }

    /// `paths` cannot be restored without agreeing to lose `overwritten`.
    fn assert_overwrites(&self, commit: &str, paths: &[&str], overwritten: &[&str]) {
        assert_eq!(
            self.losses(commit, paths).expect("losses"),
            Some(losses(&[], overwritten))
        );
        let error = self
            .restore_agreeing(commit, paths, RestorePathsLosses::default())
            .expect_err("nothing was agreed to")
            .to_string();
        for path in overwritten {
            assert!(error.contains(path), "{error}");
        }
    }
}

fn losses(removed: &[&str], overwritten: &[&str]) -> RestorePathsLosses {
    RestorePathsLosses {
        removed: removed.iter().map(PathBuf::from).collect(),
        overwritten: overwritten.iter().map(PathBuf::from).collect(),
    }
}

#[test]
fn restores_only_the_named_file_and_leaves_it_unstaged() {
    let f = Fixture::new();
    f.write("a.txt", "old\n");
    f.write("b.txt", "old\n");
    let old = f.commit();
    f.write("a.txt", "new\n");
    f.write("b.txt", "new\n");
    f.commit();

    let output = f.restore(&old, &["a.txt"]).expect("restore");

    assert_eq!(f.read("a.txt"), "old\n");
    assert_eq!(f.read("b.txt"), "new\n");
    assert_eq!(f.status(), " M a.txt\n");
    assert!(!output.stdout.contains(RESTORE_PATHS_UNCHANGED_SENTINEL));
}

#[test]
fn a_folder_ends_up_with_exactly_the_commits_tracked_files() {
    let f = Fixture::new();
    f.write("dir/kept.txt", "old\n");
    f.write("dir/deleted-since.txt", "old\n");
    f.write("outside.txt", "old\n");
    let old = f.commit();
    f.write("dir/kept.txt", "new\n");
    fs::remove_file(f.repo.join("dir/deleted-since.txt")).unwrap();
    f.write("dir/added-since.txt", "new\n");
    f.write("outside.txt", "new\n");
    f.commit();
    f.write("dir/untracked.txt", "mine\n");

    assert_eq!(
        f.losses(&old, &["dir"]).unwrap(),
        Some(losses(&["dir/added-since.txt"], &[]))
    );
    f.restore_agreeing(&old, &["dir"], RestorePathsLosses::default())
        .expect_err("the removal was not agreed to");
    f.restore(&old, &["dir"]).expect("restore");

    assert_eq!(f.read("dir/kept.txt"), "old\n");
    assert_eq!(f.read("dir/deleted-since.txt"), "old\n");
    assert!(!f.exists("dir/added-since.txt"));
    assert_eq!(f.read("dir/untracked.txt"), "mine\n");
    assert_eq!(f.read("outside.txt"), "new\n");
}

#[test]
fn a_file_the_commit_deleted_is_removed() {
    let f = Fixture::new();
    f.write("a.txt", "one\n");
    f.write("b.txt", "one\n");
    f.commit();
    fs::remove_file(f.repo.join("a.txt")).unwrap();
    let deletion = f.commit();
    f.write("a.txt", "back\n");
    f.commit();

    f.restore(&deletion, &["a.txt"]).expect("restore");

    assert_eq!(f.status(), " D a.txt\n");
}

#[test]
fn a_path_missing_on_both_sides_does_not_stop_the_others() {
    let f = Fixture::new();
    f.write("a.txt", "one\n");
    f.write("gone.txt", "one\n");
    f.commit();
    f.write("a.txt", "two\n");
    fs::remove_file(f.repo.join("gone.txt")).unwrap();
    let old = f.commit();
    f.write("a.txt", "three\n");
    f.commit();

    let target = f.preview(&old, &["a.txt", "gone.txt"]).unwrap().unwrap();
    assert_eq!(target.paths, [PathBuf::from("a.txt")]);
    f.restore(&old, &["a.txt", "gone.txt"]).expect("restore");
    assert_eq!(f.read("a.txt"), "two\n");

    let only_gone = f.restore(&old, &["gone.txt"]).expect("nothing to do");
    assert!(only_gone.stdout.contains(RESTORE_PATHS_UNCHANGED_SENTINEL));
}

#[test]
fn glob_characters_name_one_file() {
    let f = Fixture::new();
    f.write("[a].txt", "old\n");
    f.write("a.txt", "old\n");
    let old = f.commit();
    f.write("[a].txt", "new\n");
    f.write("a.txt", "new\n");
    f.commit();

    f.restore(&old, &["[a].txt"]).expect("restore");

    assert_eq!(f.read("[a].txt"), "old\n");
    assert_eq!(f.read("a.txt"), "new\n");
}

#[test]
fn unstaged_changes_need_agreement() {
    let f = Fixture::new();
    f.write("a.txt", "old\n");
    f.write("b.txt", "old\n");
    let old = f.commit();
    f.write("a.txt", "new\n");
    f.write("b.txt", "new\n");
    f.commit();
    f.write("a.txt", "mine\n");

    f.assert_overwrites(&old, &["a.txt", "b.txt"], &["a.txt"]);
    assert_eq!(f.read("a.txt"), "mine\n");
    assert_eq!(f.read("b.txt"), "new\n");

    // `b.txt` was edited after the user agreed to lose `a.txt`.
    f.write("b.txt", "mine\n");
    let error = f
        .restore_agreeing(&old, &["a.txt", "b.txt"], losses(&[], &["a.txt"]))
        .expect_err("b.txt was not agreed to")
        .to_string();
    assert!(
        error.contains("b.txt") && !error.contains("a.txt"),
        "{error}"
    );
    assert_eq!(f.read("a.txt"), "mine\n");

    f.restore(&old, &["a.txt", "b.txt"]).expect("restore");
    assert_eq!(f.read("a.txt"), "old\n");
    assert_eq!(f.read("b.txt"), "old\n");
}

/// Git shows no edits in files with these flags but overwrites them, even when
/// the commit's version is the index's.
#[test]
fn edits_hidden_by_index_flags_need_agreement() {
    for flag in ["--assume-unchanged", "--skip-worktree"] {
        let f = Fixture::new();
        f.write("changed.txt", "old\n");
        f.write("same.txt", "same\n");
        let old = f.commit();
        f.write("changed.txt", "new\n");
        f.commit();
        run_git(&f.repo, &["update-index", flag, "changed.txt", "same.txt"]);
        f.write("changed.txt", "mine\n");
        f.write("same.txt", "mine\n");

        f.assert_overwrites(
            &old,
            &["changed.txt", "same.txt"],
            &["changed.txt", "same.txt"],
        );
        assert_eq!(f.read("changed.txt"), "mine\n", "{flag}");
        assert_eq!(f.read("same.txt"), "mine\n", "{flag}");
    }
}

#[test]
fn a_file_rewritten_with_the_same_content_has_nothing_to_lose() {
    let f = Fixture::new();
    f.write("a.txt", "old\n");
    let old = f.commit();
    f.write("a.txt", "new\n");
    f.commit();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    f.write("a.txt", "new\n");
    fs::File::options()
        .write(true)
        .open(f.repo.join("a.txt"))
        .unwrap()
        .set_modified(later)
        .unwrap();

    assert_eq!(
        f.losses(&old, &["a.txt"]).unwrap(),
        Some(RestorePathsLosses::default())
    );
}

#[test]
fn staged_changes_stay_staged() {
    let f = Fixture::new();
    f.write("a.txt", "old\n");
    let old = f.commit();
    f.write("a.txt", "new\n");
    f.commit();
    f.write("a.txt", "staged\n");
    run_git(&f.repo, &["add", "a.txt"]);

    f.restore(&old, &["a.txt"]).expect("restore");

    assert_eq!(f.read("a.txt"), "old\n");
    assert_eq!(f.status(), "MM a.txt\n");
}

#[test]
fn an_untracked_file_needs_agreement() {
    let f = Fixture::new();
    f.write("a.txt", "old\n");
    f.write("b.txt", "old\n");
    let old = f.commit();
    fs::remove_file(f.repo.join("a.txt")).unwrap();
    f.commit();
    f.write("a.txt", "mine\n");

    f.assert_overwrites(&old, &["a.txt"], &["a.txt"]);
    assert_eq!(f.read("a.txt"), "mine\n");

    f.restore(&old, &["a.txt"]).expect("restore");
    assert_eq!(f.read("a.txt"), "old\n");
}

/// Restoring it would only be able to say it matches.
#[test]
fn an_untracked_file_the_commit_lacks_is_refused() {
    let f = Fixture::new();
    f.write("a.txt", "old\n");
    let old = f.commit();
    f.write("mine.txt", "mine\n");

    let error = f.refusal(&old, &["mine.txt"]);

    assert!(error.contains("mine.txt is not tracked"), "{error}");
}

#[test]
fn an_untracked_directory_where_a_file_goes_is_kept() {
    let f = Fixture::new();
    f.write("a", "old\n");
    f.write("b.txt", "old\n");
    let old = f.commit();
    fs::remove_file(f.repo.join("a")).unwrap();
    f.commit();
    f.write("a/mine.txt", "mine\n");

    f.refusal(&old, &["a"]);

    assert_eq!(f.read("a/mine.txt"), "mine\n");
}

#[test]
fn a_tracked_file_gives_way_to_a_folder_and_back() {
    let f = Fixture::new();
    f.write("x", "file\n");
    let file = f.commit();
    fs::remove_file(f.repo.join("x")).unwrap();
    f.write("x/y.txt", "folder\n");
    let folder = f.commit();

    f.restore(&file, &["x"]).expect("folder to file");
    assert_eq!(f.read("x"), "file\n");

    run_git(&f.repo, &["reset", "--hard", &file]);
    f.restore(&folder, &["x"]).expect("file to folder");
    assert_eq!(f.read("x/y.txt"), "folder\n");
}

#[test]
fn a_conflicted_file_is_refused() {
    let f = Fixture::new();
    f.write("a.txt", "base\n");
    let base = f.commit();
    run_git(&f.repo, &["checkout", "-b", "side"]);
    f.write("a.txt", "side\n");
    f.commit();
    run_git(&f.repo, &["checkout", "main"]);
    f.write("a.txt", "main\n");
    f.commit();
    let merge = git_output(&f.repo, &["merge", "side"]);
    assert!(!merge.status.success(), "the merge should conflict");
    let conflicted = f.read("a.txt");

    let error = f.refusal(&base, &["a.txt"]);

    assert!(error.contains("conflicts in a.txt"), "{error}");
    assert_eq!(f.read("a.txt"), conflicted);
}

#[test]
fn line_ending_conversion_applies() {
    let f = Fixture::new();
    f.write(".gitattributes", "*.txt text eol=crlf\n");
    f.write("a.txt", "old\r\n");
    let old = f.commit();
    f.write("a.txt", "new\r\n");
    f.commit();

    f.restore(&old, &["a.txt"]).expect("restore");

    assert_eq!(f.read("a.txt"), "old\r\n");
}

#[cfg(unix)]
#[test]
fn the_executable_bit_comes_back() {
    use std::os::unix::fs::PermissionsExt as _;
    let f = Fixture::new();
    f.write("run.sh", "#!/bin/sh\n");
    let path = f.repo.join("run.sh");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    let old = f.commit();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    f.commit();

    f.restore(&old, &["run.sh"]).expect("restore");

    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o111, 0o111);
}

#[test]
fn a_matching_worktree_reports_nothing_to_do() {
    let f = Fixture::new();
    f.write("a.txt", "same\n");
    let old = f.commit();

    assert_eq!(f.losses(&old, &["a.txt"]).unwrap(), None);
    let output = f.restore(&old, &["a.txt"]).expect("restore");

    assert!(output.stdout.contains(RESTORE_PATHS_UNCHANGED_SENTINEL));
}

#[test]
fn a_folder_whose_submodule_moved_is_refused() {
    let f = Fixture::new();
    f.write("dir/a.txt", "old\n");
    let old = f.commit();
    f.write("dir/a.txt", "new\n");
    f.commit();
    let gitlink = format!("160000,{old},dir/lib");
    run_git(&f.repo, &["update-index", "--add", "--cacheinfo", &gitlink]);

    let error = f.refusal(&old, &["dir"]);

    assert!(error.contains("dir/lib is a submodule"), "{error}");
    assert_eq!(f.read("dir/a.txt"), "new\n");

    let error = f.refusal(&old, &["dir/lib"]);
    assert!(error.contains("only submodules"), "{error}");
}

#[test]
fn an_empty_path_is_refused_rather_than_restoring_everything() {
    let f = Fixture::new();
    f.write("a.txt", "old\n");
    let old = f.commit();
    f.write("a.txt", "new\n");
    f.commit();

    f.refusal(&old, &[""]);
    f.refusal(&old, &[]);
    assert!(Path::new(&f.repo).join("a.txt").exists());
    assert_eq!(f.read("a.txt"), "new\n");
}
