use crate::git_cli::{git_cmd, git_output, git_stdout, run_git};
use gitcomet_core::domain::{
    CommitId, DiffArea, DiffTarget, SubmoduleDiffRangeKind, SubmoduleStatus,
};
use gitcomet_core::services::{GitBackend, GitRepository, SubmoduleTrustDecision};
use gitcomet_core::test_support::child_test;
use gitcomet_core::test_support::git_fixture::{
    FixtureTimer, LinearCommit, append_config, import_linear_history, init_repository,
};
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn local_submodule_config_entries(repo: &Path) -> Vec<String> {
    let output = git_output(repo, &["config", "--list", "--local"]);
    assert!(output.status.success(), "git config --list --local failed");
    String::from_utf8(output.stdout)
        .expect("git stdout is utf-8")
        .lines()
        .filter(|line| line.starts_with("submodule."))
        .map(ToOwned::to_owned)
        .collect()
}

pub(crate) fn add_submodule_raw(
    parent_repo: &Path,
    sub_repo: &Path,
    path: &Path,
    name: Option<&str>,
) {
    let mut cmd = git_cmd(parent_repo);
    cmd.arg("-c")
        .arg("protocol.file.allow=always")
        .arg("submodule")
        .arg("add");
    if let Some(name) = name {
        cmd.arg("--name").arg(name);
    }
    let output = cmd
        .arg(sub_repo)
        .arg(path)
        .output()
        .expect("git submodule add to run");
    assert!(
        output.status.success(),
        "git submodule add failed\nstderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn run_git_with_path(repo: &Path, args: &[&str], path: &Path) {
    let _timer = FixtureTimer::new("subprocess", args.first().copied().unwrap_or("git"));
    let output = git_cmd(repo)
        .args(args)
        .arg(path)
        .output()
        .expect("git command to run");
    assert!(
        output.status.success(),
        "git {:?} {:?} failed\nstderr: {}",
        args,
        path,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn create_stale_submodule_git_dir(
    parent_repo: &Path,
    sub_repo: &Path,
    path: &Path,
    name: Option<&str>,
) {
    add_submodule_raw(parent_repo, sub_repo, path, name);
    run_git(
        parent_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "add submodule",
        ],
    );
    run_git_with_path(parent_repo, &["submodule", "deinit", "-f", "--"], path);
    run_git_with_path(parent_repo, &["rm", "-f", "--"], path);
    run_git(
        parent_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "remove submodule",
        ],
    );
}

pub(crate) fn init_repo_with_seed(repo: &Path, file: &str, contents: &str, message: &str) {
    init_repository(repo, |repo| {
        run_git(repo, &["init", "-b", "master"]);
        append_config(
            repo,
            &[
                ("user.email", "you@example.com"),
                ("user.name", "You"),
                ("commit.gpgsign", "false"),
                ("core.autocrlf", "false"),
                ("core.eol", "lf"),
            ],
        );
        import_linear_history(
            &mut git_cmd(repo),
            "master",
            [LinearCommit {
                author: "You <you@example.com>",
                timestamp: 1_600_000_000,
                message,
                path: file,
                contents,
            }],
        );
        run_git(repo, &["reset", "--hard", "HEAD"]);
    });
}

/// Each test owns a real parent repository, its child checkout and the child's
/// non-bare origin. Only the tests that change global trust need a child process.
pub(super) struct Fixture {
    _dir: tempfile::TempDir,
    pub(super) root: PathBuf,
    pub(super) parent: PathBuf,
}

impl Fixture {
    pub(super) fn child(&self) -> PathBuf {
        self.parent.join("mods/child")
    }

    pub(super) fn open_parent(&self) -> Arc<dyn GitRepository> {
        GixBackend.open(&self.parent).expect("open repository")
    }
}

pub(super) fn fixture() -> Fixture {
    fixture_with_child(|_, _| {})
}

pub(super) fn fixture_with_child(prepare: impl FnOnce(&Path, &Path)) -> Fixture {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = gitcomet_core::path_utils::canonicalize_or_original(dir.path().to_path_buf());
    let child = root.join("child");
    let parent = root.join("parent");
    for repo in [&child, &parent] {
        fs::create_dir_all(repo).expect("create repository directory");
    }
    init_repo_with_seed(&child, "child.txt", "child\n", "seed child");
    init_repo_with_seed(&parent, "parent.txt", "parent\n", "seed parent");
    prepare(&root, &child);
    add_submodule_raw(&parent, &child, Path::new("mods/child"), None);
    // Git stages the gitlink and .gitmodules as part of submodule add.
    run_git(&parent, &["commit", "-q", "-m", "add child"]);
    crate::git_cli::configure_submodule_test_commits(&parent.join("mods/child"));
    Fixture {
        _dir: dir,
        root,
        parent,
    }
}

pub(super) fn commit_all(repo: &Path, message: &str) {
    run_git(repo, &["add", "-A"]);
    run_git(
        repo,
        &["-c", "commit.gpgsign=false", "commit", "-q", "-m", message],
    );
}

pub(super) fn commit_in(repo: &Path, file: &str, contents: &str) -> String {
    fs::write(repo.join(file), contents).expect("write file");
    commit_all(repo, file);
    git_stdout(repo, &["rev-parse", "HEAD"])
}

// Trust approvals update the global Git config. Give each writing test its
// own config so Git commands elsewhere in the suite can keep reading theirs.
fn in_isolated_submodule_config(test_name: &str) -> bool {
    in_isolated_submodule_config_of(module_path!(), test_name)
}

pub(crate) fn in_isolated_submodule_config_of(module: &str, test_name: &str) -> bool {
    child_test::in_child("GITCOMET_SUBMODULE_CONFIG_TEST", module, test_name, |_| {})
}

#[test]
fn superprojects_follow_the_index_of_the_exact_worktree() {
    let dir = tempfile::tempdir().unwrap();
    let root = gitcomet_core::path_utils::canonicalize_or_original(dir.path().to_owned());
    let parent = root.join("parent");
    let linked = root.join("linked");
    let source = root.join("source");
    fs::create_dir(&parent).unwrap();
    fs::create_dir(&source).unwrap();
    init_repo_with_seed(&parent, "p", "parent", "parent");
    init_repo_with_seed(&source, "a", "source", "source");
    run_git_with_path(&parent, &["worktree", "add", "--detach"], &linked);
    let relative = Path::new("vendor/ui kit");
    for checkout in [&parent, &linked] {
        add_submodule_raw(checkout, &source, relative, Some("distinct-name"));
        let child = checkout.join(relative);
        assert_eq!(
            GixBackend.repository_superprojects(&child).unwrap(),
            std::slice::from_ref(checkout)
        );
        if checkout == &linked {
            run_git(&parent, &["config", "core.bare", "true"]);
            assert_eq!(
                GixBackend.repository_superprojects(&child).unwrap(),
                std::slice::from_ref(&linked)
            );
        }
        run_git_with_path(
            checkout,
            &["update-index", "--force-remove", "--"],
            relative,
        );
        assert!(
            GixBackend
                .repository_superprojects(&child)
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn superprojects_stop_at_an_unrelated_nested_repository() {
    use gitcomet_core::services::ConfiguredBackend;
    let dir = tempfile::tempdir().unwrap();
    let root = gitcomet_core::path_utils::canonicalize_or_original(dir.path().to_owned());
    let outer = root.join("outer");
    let parent = outer.join("other");
    let child = parent.join("deps/child");
    let grandchild = child.join("nested");
    fs::create_dir_all(&grandchild).unwrap();
    for path in [&outer, &parent, &child, &grandchild] {
        init_repo_with_seed(path, "p", "contents", "seed");
    }
    run_git(&parent, &["add", "--", "deps/child"]);
    run_git(&child, &["add", "--", "nested"]);
    let backend = ConfiguredBackend::new(std::sync::Arc::new(GixBackend), Default::default());
    let expected = [child, parent.clone()];
    assert_eq!(
        backend.repository_superprojects(&grandchild).unwrap(),
        expected
    );
    assert!(
        backend
            .repository_superprojects(&parent)
            .unwrap()
            .is_empty()
    );
    fs::write(outer.join(".git/index"), b"broken index").unwrap();
    assert_eq!(
        backend.repository_superprojects(&grandchild).unwrap(),
        expected
    );
}

#[test]
fn list_submodules_reports_missing_gitmodules_mapping() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let sub_repo = root.join("sub");
    let parent_repo = root.join("parent");
    fs::create_dir_all(&sub_repo).unwrap();
    fs::create_dir_all(&parent_repo).unwrap();

    init_repo_with_seed(&sub_repo, "file.txt", "hi\n", "init");
    init_repo_with_seed(&parent_repo, "seed.txt", "seed\n", "seed");
    let submodule_head = git_stdout(&sub_repo, &["rev-parse", "HEAD"]);

    let output = git_cmd(&parent_repo)
        .arg("-c")
        .arg("protocol.file.allow=always")
        .arg("submodule")
        .arg("add")
        .arg(&sub_repo)
        .arg("submod")
        .output()
        .expect("git submodule add to run");
    assert!(
        output.status.success(),
        "git submodule add failed\nstderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    run_git(
        &parent_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "add submodule",
        ],
    );

    let backend = GixBackend;
    let opened = backend.open(&parent_repo).unwrap();

    fs::write(parent_repo.join(".gitmodules"), "").unwrap();
    run_git(&parent_repo, &["add", ".gitmodules"]);

    let output = git_output(&parent_repo, &["submodule", "status", "--recursive"]);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("no submodule mapping found in .gitmodules for path"),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let submodules = opened
        .list_submodules(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert_eq!(submodules.len(), 1);
    assert_eq!(submodules[0].path, PathBuf::from("submod"));
    assert_eq!(submodules[0].status, SubmoduleStatus::MissingMapping);
    assert_eq!(submodules[0].recorded_head.as_ref(), submodule_head);
    let summary = opened
        .submodule_diff_summary(
            &DiffTarget::working_tree(PathBuf::from("submod"), DiffArea::Unstaged),
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap();
    assert_eq!(summary.status, Some(SubmoduleStatus::MissingMapping));
    assert!(summary.checkout_available);
}

/// A loaded submodule names the branch it has checked out, and loses it when
/// detached; its `.gitmodules` URL is listed either way.
#[test]
fn list_submodules_names_the_checked_out_branch_and_url() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    let sub_repo = root.join("sub");
    let parent_repo = root.join("parent");
    fs::create_dir_all(&sub_repo).expect("create sub repository directory");
    fs::create_dir_all(&parent_repo).expect("create parent repository directory");
    init_repo_with_seed(&sub_repo, "file.txt", "hello\n", "seed submodule");
    init_repo_with_seed(&parent_repo, "seed.txt", "seed\n", "seed parent");
    add_submodule_raw(&parent_repo, &sub_repo, Path::new("sm"), None);

    let opened = GixBackend.open(&parent_repo).expect("open parent");
    let list = || {
        opened
            .list_submodules(&gitcomet_core::services::CancellationToken::new())
            .expect("list submodules")
    };
    let submodules = list();
    assert_eq!(submodules.len(), 1);
    assert_eq!(submodules[0].branch.as_deref(), Some("master"));
    assert_eq!(submodules[0].url.as_deref(), sub_repo.to_str());

    run_git(&parent_repo.join("sm"), &["checkout", "--detach"]);
    let submodules = list();
    assert_eq!(submodules[0].branch, None);
    assert_eq!(submodules[0].url.as_deref(), sub_repo.to_str());
}

#[test]
fn list_submodules_reports_not_initialized_and_head_mismatch() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let sub_repo = root.join("sub");
    let parent_repo = root.join("parent");
    fs::create_dir_all(&sub_repo).expect("create sub repository directory");
    fs::create_dir_all(&parent_repo).expect("create parent repository directory");

    init_repo_with_seed(&sub_repo, "file.txt", "hello\n", "seed submodule");
    init_repo_with_seed(&parent_repo, "seed.txt", "seed\n", "seed parent");

    let original_head = git_stdout(&sub_repo, &["rev-parse", "HEAD"]);

    let add_output = git_cmd(&parent_repo)
        .arg("-c")
        .arg("protocol.file.allow=always")
        .arg("submodule")
        .arg("add")
        .arg(&sub_repo)
        .arg("sm")
        .output()
        .expect("git submodule add to run");
    assert!(
        add_output.status.success(),
        "git submodule add failed\nstderr: {}",
        String::from_utf8_lossy(&add_output.stderr)
    );
    run_git(
        &parent_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "add submodule",
        ],
    );

    let backend = GixBackend;
    let opened = backend.open(&parent_repo).expect("open parent repository");

    fs::remove_dir_all(parent_repo.join("sm")).expect("remove submodule worktree");
    fs::remove_dir_all(parent_repo.join(".git/modules/sm")).expect("remove submodule git dir");

    let not_initialized = opened
        .list_submodules(&gitcomet_core::services::CancellationToken::new())
        .expect("list uninitialized submodule");
    assert_eq!(not_initialized.len(), 1);
    assert_eq!(not_initialized[0].path, PathBuf::from("sm"));
    assert_eq!(not_initialized[0].status, SubmoduleStatus::NotInitialized);
    assert_eq!(not_initialized[0].recorded_head.as_ref(), original_head);
    assert_eq!(not_initialized[0].checked_out_head, None);
    let summary = opened
        .submodule_diff_summary(
            &DiffTarget::working_tree(PathBuf::from("sm"), DiffArea::Unstaged),
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap();
    assert_eq!(summary.status, Some(SubmoduleStatus::NotInitialized));
    assert!(!summary.checkout_available);
    assert!(summary.live_staged.is_empty() && summary.live_unstaged.is_empty());

    run_git(
        &parent_repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "update",
            "--init",
            "--recursive",
        ],
    );

    fs::write(sub_repo.join("next.txt"), "next\n").expect("write next submodule commit");
    run_git(&sub_repo, &["add", "next.txt"]);
    run_git(
        &sub_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "next"],
    );
    let mismatched_head = git_stdout(&sub_repo, &["rev-parse", "HEAD"]);

    let fetch_output = git_cmd(&parent_repo.join("sm"))
        .arg("-c")
        .arg("protocol.file.allow=always")
        .args(["fetch", "--quiet"])
        .output()
        .expect("git fetch in submodule to run");
    assert!(
        fetch_output.status.success(),
        "git fetch failed\nstderr: {}",
        String::from_utf8_lossy(&fetch_output.stderr)
    );

    let checkout_output = git_cmd(&parent_repo.join("sm"))
        .args(["checkout", "--quiet", &mismatched_head])
        .output()
        .expect("git checkout in submodule to run");
    assert!(
        checkout_output.status.success(),
        "git checkout failed\nstderr: {}",
        String::from_utf8_lossy(&checkout_output.stderr)
    );

    let head_mismatch = opened
        .list_submodules(&gitcomet_core::services::CancellationToken::new())
        .expect("list mismatched submodule");
    assert_eq!(head_mismatch.len(), 1);
    assert_eq!(head_mismatch[0].path, PathBuf::from("sm"));
    assert_eq!(head_mismatch[0].status, SubmoduleStatus::HeadMismatch);
    assert_eq!(head_mismatch[0].recorded_head.as_ref(), original_head);
    assert_eq!(
        head_mismatch[0]
            .checked_out_head
            .as_ref()
            .map(AsRef::as_ref),
        Some(mismatched_head.as_str())
    );
}

#[test]
fn list_submodules_recurses_into_nested_submodules() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let grand_repo = root.join("grand");
    let child_repo = root.join("child");
    let parent_repo = root.join("parent");
    fs::create_dir_all(&grand_repo).expect("create grand repository directory");
    fs::create_dir_all(&child_repo).expect("create child repository directory");
    fs::create_dir_all(&parent_repo).expect("create parent repository directory");

    init_repo_with_seed(&grand_repo, "grand.txt", "grand\n", "seed grand");
    init_repo_with_seed(&child_repo, "child.txt", "child\n", "seed child");
    init_repo_with_seed(&parent_repo, "parent.txt", "parent\n", "seed parent");

    let child_add_output = git_cmd(&child_repo)
        .arg("-c")
        .arg("protocol.file.allow=always")
        .arg("submodule")
        .arg("add")
        .arg(&grand_repo)
        .arg("nested/grand")
        .output()
        .expect("git nested submodule add to run");
    assert!(
        child_add_output.status.success(),
        "git nested submodule add failed\nstderr: {}",
        String::from_utf8_lossy(&child_add_output.stderr)
    );
    run_git(
        &child_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "add nested submodule",
        ],
    );

    let parent_add_output = git_cmd(&parent_repo)
        .arg("-c")
        .arg("protocol.file.allow=always")
        .arg("submodule")
        .arg("add")
        .arg(&child_repo)
        .arg("mods/child")
        .output()
        .expect("git parent submodule add to run");
    assert!(
        parent_add_output.status.success(),
        "git parent submodule add failed\nstderr: {}",
        String::from_utf8_lossy(&parent_add_output.stderr)
    );
    run_git(
        &parent_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "add child submodule",
        ],
    );

    run_git(
        &parent_repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "update",
            "--init",
            "--recursive",
        ],
    );

    let backend = GixBackend;
    let opened = backend.open(&parent_repo).expect("open parent repository");
    let listed = opened
        .list_submodules(&gitcomet_core::services::CancellationToken::new())
        .expect("list nested submodules");

    assert_eq!(listed.len(), 2);
    assert_eq!(
        listed
            .iter()
            .map(|submodule| submodule.path.clone())
            .collect::<Vec<_>>(),
        vec![
            PathBuf::from("mods/child"),
            PathBuf::from("mods/child/nested/grand"),
        ]
    );
    assert!(
        listed
            .iter()
            .all(|submodule| submodule.status == SubmoduleStatus::UpToDate)
    );

    let nested = opened
        .submodule_diff_summary(
            &DiffTarget::working_tree(PathBuf::from("mods/child/nested/grand"), DiffArea::Unstaged),
            &gitcomet_core::services::CancellationToken::new(),
        )
        .expect("summarize the nested gitlink against its owning repository");
    assert_eq!(nested.path, PathBuf::from("mods/child/nested/grand"));
    assert!(nested.checkout_available);
    assert_eq!(
        nested.ranges[0].from.as_ref(),
        Some(&listed[1].recorded_head)
    );
    assert_eq!(nested.ranges[0].to, nested.ranges[0].from);
}

#[test]
fn submodule_summary_ignores_broken_sibling_indexes_and_honors_cancellation() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    let parent = dir.path().join("parent");
    fs::create_dir_all(&source).unwrap();
    fs::create_dir_all(&parent).unwrap();
    init_repo_with_seed(&source, "file.txt", "hello\n", "seed");
    init_repo_with_seed(&parent, "root.txt", "root\n", "root");
    add_submodule_raw(&parent, &source, Path::new("wanted"), None);
    add_submodule_raw(&parent, &source, Path::new("unrelated"), None);
    run_git(
        &parent,
        &["-c", "commit.gpgsign=false", "commit", "-am", "submodules"],
    );
    let unrelated = parent.join("unrelated");
    let index = git_stdout(&unrelated, &["rev-parse", "--git-path", "index"]);
    fs::write(unrelated.join(index.trim()), b"broken sibling index").unwrap();
    fs::write(parent.join("wanted/file.txt"), "changed\n").unwrap();

    let repo = GixBackend.open(&parent).unwrap();
    let listed = repo
        .list_submodules(&gitcomet_core::services::CancellationToken::new())
        .expect("one submodule with an unreadable index must not fail the whole enumeration");
    let paths: Vec<_> = listed.iter().map(|s| s.path.clone()).collect();
    assert!(paths.contains(&PathBuf::from("wanted")), "{paths:?}");
    assert!(paths.contains(&PathBuf::from("unrelated")), "{paths:?}");
    let target = DiffTarget::working_tree(PathBuf::from("wanted"), DiffArea::Unstaged);
    let token = gitcomet_core::services::CancellationToken::new();
    let summary = repo.submodule_diff_summary(&target, &token).unwrap();
    assert!(summary.checkout_available);
    assert_eq!(summary.live_unstaged.len(), 1);
    assert_eq!(summary.live_unstaged[0].path, PathBuf::from("file.txt"));
    assert_eq!(summary.live_unstaged[0].additions, Some(1));
    token.cancel();
    let error = repo.submodule_diff_summary(&target, &token).unwrap_err();
    assert!(matches!(
        error.kind(),
        gitcomet_core::error::ErrorKind::Cancelled
    ));
}

#[test]
fn list_submodules_reports_merge_conflicted_gitlinks() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let sub_repo = root.join("sub");
    let parent_repo = root.join("parent");
    fs::create_dir_all(&sub_repo).expect("create sub repository directory");
    fs::create_dir_all(&parent_repo).expect("create parent repository directory");

    run_git(&sub_repo, &["init"]);
    crate::git_cli::configure_test_commits(&sub_repo);
    fs::write(sub_repo.join("file.txt"), "base\n").expect("write base submodule file");
    run_git(&sub_repo, &["add", "file.txt"]);
    run_git(
        &sub_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "base"],
    );
    let base_head = git_stdout(&sub_repo, &["rev-parse", "HEAD"]);

    run_git(&sub_repo, &["checkout", "-b", "left"]);
    fs::write(sub_repo.join("file.txt"), "left\n").expect("write left submodule file");
    run_git(
        &sub_repo,
        &["-c", "commit.gpgsign=false", "commit", "-am", "left"],
    );
    let left_head = git_stdout(&sub_repo, &["rev-parse", "HEAD"]);

    run_git(&sub_repo, &["checkout", "master"]);
    fs::write(sub_repo.join("file.txt"), "right\n").expect("write right submodule file");
    run_git(
        &sub_repo,
        &["-c", "commit.gpgsign=false", "commit", "-am", "right"],
    );
    let right_head = git_stdout(&sub_repo, &["rev-parse", "HEAD"]);
    assert_ne!(left_head, right_head, "submodule branches must diverge");

    init_repo_with_seed(&parent_repo, "seed.txt", "seed\n", "seed parent");

    let add_output = git_cmd(&parent_repo)
        .arg("-c")
        .arg("protocol.file.allow=always")
        .arg("submodule")
        .arg("add")
        .arg(&sub_repo)
        .arg("sm")
        .output()
        .expect("git submodule add to run");
    assert!(
        add_output.status.success(),
        "git submodule add failed\nstderr: {}",
        String::from_utf8_lossy(&add_output.stderr)
    );

    let checkout_base_output = git_cmd(&parent_repo.join("sm"))
        .args(["checkout", "--quiet", &base_head])
        .output()
        .expect("git checkout base in submodule to run");
    assert!(
        checkout_base_output.status.success(),
        "git checkout base failed\nstderr: {}",
        String::from_utf8_lossy(&checkout_base_output.stderr)
    );
    run_git(&parent_repo, &["add", "sm"]);
    run_git(
        &parent_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "add submodule base",
        ],
    );

    run_git(&parent_repo, &["checkout", "-b", "branch-left"]);
    let checkout_left_output = git_cmd(&parent_repo.join("sm"))
        .args(["checkout", "--quiet", &left_head])
        .output()
        .expect("git checkout left in submodule to run");
    assert!(
        checkout_left_output.status.success(),
        "git checkout left failed\nstderr: {}",
        String::from_utf8_lossy(&checkout_left_output.stderr)
    );
    run_git(&parent_repo, &["add", "sm"]);
    run_git(
        &parent_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "use left submodule",
        ],
    );

    run_git(&parent_repo, &["checkout", "master"]);
    let checkout_right_output = git_cmd(&parent_repo.join("sm"))
        .args(["checkout", "--quiet", &right_head])
        .output()
        .expect("git checkout right in submodule to run");
    assert!(
        checkout_right_output.status.success(),
        "git checkout right failed\nstderr: {}",
        String::from_utf8_lossy(&checkout_right_output.stderr)
    );
    run_git(&parent_repo, &["add", "sm"]);
    run_git(
        &parent_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "use right submodule",
        ],
    );

    let merge_output = git_output(&parent_repo, &["merge", "branch-left"]);
    assert!(!merge_output.status.success(), "merge should conflict");

    let backend = GixBackend;
    let opened = backend
        .open(&parent_repo)
        .expect("open conflicted parent repository");
    let listed = opened
        .list_submodules(&gitcomet_core::services::CancellationToken::new())
        .expect("list conflicted submodules");

    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].path, PathBuf::from("sm"));
    assert_eq!(listed[0].status, SubmoduleStatus::MergeConflict);
    assert_eq!(
        listed[0].recorded_head.as_ref(),
        "0".repeat(git_stdout(&parent_repo, &["rev-parse", "HEAD"]).len())
    );
    let summary = opened
        .submodule_diff_summary(
            &DiffTarget::working_tree(PathBuf::from("sm"), DiffArea::Unstaged),
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap();
    assert_eq!(summary.status, Some(SubmoduleStatus::MergeConflict));
    assert_eq!(
        summary.ranges[0].to.as_ref(),
        Some(&listed[0].recorded_head)
    );
    assert!(summary.ranges[0].unavailable_reason.is_some());
    // A conflicted gitlink still has a usable checkout on disk, so the pointer
    // ranges are unavailable while the working tree itself stays readable.
    assert!(summary.checkout_available);
    assert!(summary.checked_out_head.is_none());
}

#[test]
fn submodule_summary_keeps_head_pointer_after_gitlink_is_removed_from_index() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    let parent = dir.path().join("parent");
    fs::create_dir_all(&source).unwrap();
    fs::create_dir_all(&parent).unwrap();
    init_repo_with_seed(&source, "file.txt", "hello\n", "seed");
    init_repo_with_seed(&parent, "root.txt", "root\n", "root");
    add_submodule_raw(&parent, &source, Path::new("sm"), None);
    run_git(
        &parent,
        &["-c", "commit.gpgsign=false", "commit", "-am", "submodule"],
    );
    let head = git_stdout(&source, &["rev-parse", "HEAD"]);
    run_git(&parent, &["rm", "--cached", "sm"]);
    let repo = GixBackend.open(&parent).unwrap();
    let summary = repo
        .submodule_diff_summary(
            &DiffTarget::working_tree(PathBuf::from("sm"), DiffArea::Staged),
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap();
    assert!(summary.checkout_available);
    assert_eq!(
        summary.ranges[0].from.as_ref().map(AsRef::as_ref),
        Some(head.as_str())
    );
    assert_eq!(summary.ranges[0].to, None);
}

#[test]
fn submodule_worktree_summary_treats_new_submodule_head_gitlink_as_missing() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let sub_repo = root.join("sub");
    let parent_repo = root.join("parent");
    fs::create_dir_all(&sub_repo).expect("create sub repository directory");
    fs::create_dir_all(&parent_repo).expect("create parent repository directory");

    init_repo_with_seed(&sub_repo, "file.txt", "hello\n", "seed submodule");
    init_repo_with_seed(&parent_repo, "seed.txt", "seed\n", "seed parent");
    let submodule_head = git_stdout(&sub_repo, &["rev-parse", "HEAD"]);
    let submodule_path = Path::new("mods/new-submodule");
    add_submodule_raw(&parent_repo, &sub_repo, submodule_path, None);

    let backend = GixBackend;
    let opened = backend
        .open(&parent_repo)
        .expect("open parent repository with staged submodule");
    let summary = opened
        .submodule_diff_summary(
            &DiffTarget::working_tree(submodule_path.to_path_buf(), DiffArea::Staged),
            &gitcomet_core::services::CancellationToken::new(),
        )
        .expect("load staged added submodule summary");
    let staged_range = summary
        .ranges
        .iter()
        .find(|range| range.kind == SubmoduleDiffRangeKind::StagedPointer)
        .expect("summary should include staged pointer range");

    assert_eq!(staged_range.from, None);
    assert_eq!(
        staged_range.to.as_ref().map(|commit| commit.as_ref()),
        Some(submodule_head.as_str())
    );
    assert_eq!(
        staged_range.unavailable_reason.as_deref(),
        Some("Only one side of the submodule pointer is available.")
    );
}

#[test]
fn submodule_commit_summary_treats_missing_submodule_history_as_unavailable() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let sub_repo = root.join("sub");
    let parent_repo = root.join("parent");
    fs::create_dir_all(&sub_repo).expect("create sub repository directory");
    fs::create_dir_all(&parent_repo).expect("create parent repository directory");

    init_repo_with_seed(&sub_repo, "file.txt", "hello\n", "seed submodule");
    init_repo_with_seed(&parent_repo, "seed.txt", "seed\n", "seed parent");
    let submodule_head = git_stdout(&sub_repo, &["rev-parse", "HEAD"]);
    let submodule_path = Path::new("mods/submodule");
    add_submodule_raw(&parent_repo, &sub_repo, submodule_path, None);
    run_git(
        &parent_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "add submodule",
        ],
    );

    let missing_submodule_head = "2".repeat(git_stdout(&parent_repo, &["rev-parse", "HEAD"]).len());
    let cacheinfo = format!(
        "160000,{missing_submodule_head},{}",
        submodule_path.display()
    );
    run_git(&parent_repo, &["update-index", "--cacheinfo", &cacheinfo]);
    run_git(
        &parent_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "advance submodule pointer",
        ],
    );
    let parent_commit = git_stdout(&parent_repo, &["rev-parse", "HEAD"]);

    let backend = GixBackend;
    let opened = backend
        .open(&parent_repo)
        .expect("open parent repository with missing submodule commit");
    let summary = opened
        .submodule_diff_summary(
            &DiffTarget::commit(CommitId(parent_commit.into()), submodule_path.to_path_buf()),
            &gitcomet_core::services::CancellationToken::new(),
        )
        .expect("load committed submodule summary");
    let range = summary
        .ranges
        .iter()
        .find(|range| range.kind == SubmoduleDiffRangeKind::CommitHistory)
        .expect("summary should include commit history range");

    assert_eq!(
        range.from.as_ref().map(|commit| commit.as_ref()),
        Some(submodule_head.as_str())
    );
    assert_eq!(
        range.to.as_ref().map(|commit| commit.as_ref()),
        Some(missing_submodule_head.as_str())
    );
    assert!(range.changes.is_empty());
    assert_eq!(
        range.unavailable_reason.as_deref(),
        Some("Submodule history is not available locally.")
    );
}

#[test]
fn submodule_add_update_remove_round_trip() {
    if !in_isolated_submodule_config("submodule_add_update_remove_round_trip") {
        return;
    }
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let sub_repo = root.join("sub source");
    let parent_repo = root.join("parent repo");
    fs::create_dir_all(&sub_repo).expect("create sub repository directory");
    fs::create_dir_all(&parent_repo).expect("create parent repository directory");

    init_repo_with_seed(&sub_repo, "file.txt", "hello\n", "seed submodule");
    init_repo_with_seed(&parent_repo, "seed.txt", "seed\n", "seed parent");

    let backend = GixBackend;
    let opened = backend.open(&parent_repo).expect("open parent repository");

    let submodule_path = Path::new("mods/sub-one");
    let approved_sources = match opened
        .check_submodule_add_trust(
            sub_repo.to_string_lossy().as_ref(),
            submodule_path,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("check local submodule trust")
    {
        SubmoduleTrustDecision::Prompt { sources } => sources,
        other => panic!("expected trust prompt for local submodule, got {other:?}"),
    };
    let add_output = opened
        .add_submodule_with_output(
            sub_repo.to_string_lossy().as_ref(),
            submodule_path,
            None,
            None,
            false,
            &approved_sources,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("add submodule");
    assert_eq!(add_output.exit_code, Some(0));

    run_git(
        &parent_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "add submodule",
        ],
    );

    let listed = opened
        .list_submodules(&gitcomet_core::services::CancellationToken::new())
        .expect("list submodules after add");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].path, PathBuf::from("mods/sub-one"));
    assert_eq!(
        listed[0].status,
        gitcomet_core::domain::SubmoduleStatus::UpToDate
    );
    assert_eq!(
        listed[0].recorded_head.as_ref().len(),
        git_stdout(&parent_repo, &["rev-parse", "HEAD"]).len()
    );
    assert_eq!(
        listed[0]
            .checked_out_head
            .as_ref()
            .map(|head| head.as_ref().len()),
        Some(git_stdout(&parent_repo, &["rev-parse", "HEAD"]).len())
    );

    assert_eq!(
        opened
            .check_submodule_update_trust(gitcomet_core::remote_url::RemoteUrlPolicy::default())
            .expect("check update trust after approval"),
        SubmoduleTrustDecision::Proceed
    );

    let update_output = opened
        .update_submodules_with_output(&[], gitcomet_core::remote_url::RemoteUrlPolicy::default())
        .expect("update submodules");
    assert_eq!(update_output.exit_code, Some(0));

    let remove_output = opened
        .remove_submodule_with_output(submodule_path)
        .expect("remove submodule");
    assert_eq!(remove_output.exit_code, Some(0));
    assert!(remove_output.command.contains("Remove submodule"));

    let listed_after_remove = opened
        .list_submodules(&gitcomet_core::services::CancellationToken::new())
        .expect("list submodules after remove");
    assert!(listed_after_remove.is_empty());
    assert!(!parent_repo.join("mods/sub-one").exists());
    assert!(local_submodule_config_entries(&parent_repo).is_empty());
    assert!(!parent_repo.join(".git/modules/mods/sub-one").exists());
    assert!(!parent_repo.join(".git/modules/mods").exists());
}

#[test]
fn add_submodule_does_not_restrict_https_or_ssh_transports() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = dir.path().join("parent");
    fs::create_dir_all(&repo).expect("create parent repository directory");
    init_repo_with_seed(&repo, "seed.txt", "seed\n", "seed parent");

    let backend = GixBackend;
    let opened = backend.open(&repo).expect("open parent repository");

    for (url, blocked_transport) in [
        ("https://127.0.0.1:1/repo.git", "https"),
        ("ssh://git@127.0.0.1:1/repo.git", "ssh"),
    ] {
        let err = opened
            .add_submodule_with_output(
                url,
                Path::new("mods/sub-one"),
                None,
                None,
                false,
                &[],
                gitcomet_core::remote_url::RemoteUrlPolicy::default(),
            )
            .expect_err("dummy remote should fail without a reachable server");
        let rendered = err.to_string();
        assert!(
            !rendered.contains(&format!("transport '{blocked_transport}' not allowed")),
            "unexpected protocol allowlist failure for {url}: {rendered}"
        );
    }
}

#[test]
fn add_local_submodule_requires_explicit_trust() {
    if !in_isolated_submodule_config("add_local_submodule_requires_explicit_trust") {
        return;
    }
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let sub_repo = root.join("sub");
    let parent_repo = root.join("parent");
    fs::create_dir_all(&sub_repo).expect("create sub repository directory");
    fs::create_dir_all(&parent_repo).expect("create parent repository directory");

    init_repo_with_seed(&sub_repo, "file.txt", "hello\n", "seed submodule");
    init_repo_with_seed(&parent_repo, "seed.txt", "seed\n", "seed parent");

    let backend = GixBackend;
    let opened = backend.open(&parent_repo).expect("open parent repository");

    let submodule_path = Path::new("mods/sub");
    let trust = opened
        .check_submodule_add_trust(
            sub_repo.to_string_lossy().as_ref(),
            submodule_path,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("check local submodule trust");
    let approved_sources = match trust {
        SubmoduleTrustDecision::Prompt { sources } => sources,
        other => panic!("expected trust prompt for local submodule, got {other:?}"),
    };

    let err = opened
        .add_submodule_with_output(
            sub_repo.to_string_lossy().as_ref(),
            submodule_path,
            None,
            None,
            false,
            &[],
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect_err("local submodule should fail without trust");
    assert!(
        err.to_string().contains("Explicit trust is required"),
        "unexpected error: {err}"
    );

    let add_output = opened
        .add_submodule_with_output(
            sub_repo.to_string_lossy().as_ref(),
            submodule_path,
            None,
            None,
            false,
            &approved_sources,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("add trusted local submodule");
    assert_eq!(add_output.exit_code, Some(0));
}

#[test]
fn relative_submodule_add_consent_uses_the_parent_upstream() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("checkout");
    let upstream = dir.path().join("upstream");
    let source = upstream.join("child");
    fs::create_dir_all(&parent).unwrap();
    fs::create_dir_all(&source).unwrap();
    init_repo_with_seed(&parent, "parent.txt", "hello\n", "parent seed");
    init_repo_with_seed(&source, "child.txt", "hello\n", "child seed");
    run_git(
        &parent,
        &[
            "remote",
            "add",
            "origin",
            upstream.join("parent").to_str().unwrap(),
        ],
    );
    let opened = GixBackend.open(&parent).unwrap();
    let trust = opened
        .check_submodule_add_trust("../child", Path::new("mods/child"), Default::default())
        .unwrap();
    let SubmoduleTrustDecision::Prompt { sources } = trust else {
        panic!("local source must require consent");
    };
    assert_eq!(
        sources[0].local_source_path,
        gitcomet_core::path_utils::canonicalize_or_original(source)
    );
    let output = opened
        .add_submodule_with_output(
            "../child",
            Path::new("mods/child"),
            None,
            None,
            false,
            &sources,
            Default::default(),
        )
        .unwrap();
    assert_eq!(output.exit_code, Some(0));
    assert_eq!(
        fs::read(parent.join("mods/child/child.txt")).unwrap(),
        b"hello\n"
    );
}

#[test]
fn relative_submodule_add_checks_local_and_network_upstream_rewrites() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("checkout");
    let original = dir.path().join("upstream/child");
    let replacement = dir.path().join("replacement");
    for path in [&parent, &original, &replacement] {
        fs::create_dir_all(path).unwrap();
        init_repo_with_seed(path, "note.txt", "hello\n", "seed");
    }
    let repo = GixBackend.open(&parent).unwrap();
    let rewrite_key = format!("url.{}.insteadOf", replacement.display());
    let expected = gitcomet_core::path_utils::canonicalize_or_original(replacement);
    for (upstream, native_source) in [
        ("../upstream/parent", "../upstream/child"),
        (
            "https://example.test/team/parent",
            "https://example.test/team/child",
        ),
    ] {
        run_git(&parent, &["config", "remote.origin.url", upstream]);
        run_git(&parent, &["config", &rewrite_key, native_source]);
        let trust = repo
            .check_submodule_add_trust("../child", Path::new("mods/child"), Default::default())
            .unwrap();
        let SubmoduleTrustDecision::Prompt { sources } = trust else {
            panic!("rewritten local source must require consent");
        };
        assert!(
            sources
                .iter()
                .any(|source| source.local_source_path == expected),
            "{upstream}: {sources:?}"
        );
    }
}

#[test]
fn submodule_add_consent_checks_the_rewritten_local_source() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("checkout");
    let original = dir.path().join("original");
    let replacement = dir.path().join("replacement");
    for path in [&parent, &original, &replacement] {
        fs::create_dir_all(path).unwrap();
        init_repo_with_seed(path, "note.txt", "hello\n", "seed");
    }
    run_git(
        &parent,
        &[
            "config",
            &format!("url.{}.insteadOf", replacement.display()),
            original.to_str().unwrap(),
        ],
    );
    let repo = GixBackend.open(&parent).unwrap();
    let trust = repo
        .check_submodule_add_trust(
            original.to_str().unwrap(),
            Path::new("mods/child"),
            Default::default(),
        )
        .unwrap();
    let SubmoduleTrustDecision::Prompt { sources } = trust else {
        panic!("rewritten local source must require consent");
    };
    let replacement = gitcomet_core::path_utils::canonicalize_or_original(replacement);
    assert!(
        sources
            .iter()
            .any(|source| source.local_source_path == replacement)
    );
}

#[test]
fn submodule_update_consent_includes_the_initialized_childs_fetch_source() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("checkout");
    let original = dir.path().join("original");
    let replacement = dir.path().join("replacement");
    for path in [&parent, &original, &replacement] {
        fs::create_dir_all(path).unwrap();
        init_repo_with_seed(path, "note.txt", "hello\n", "seed");
    }
    let submodule = Path::new("mods/child");
    add_submodule_raw(&parent, &original, submodule, None);
    run_git(
        &parent.join(submodule),
        &["remote", "set-url", "origin", replacement.to_str().unwrap()],
    );
    let opened = GixBackend.open(&parent).unwrap();
    let trust = opened
        .check_submodule_update_trust(Default::default())
        .unwrap();
    let SubmoduleTrustDecision::Prompt { sources } = trust else {
        panic!("local source must require consent");
    };
    let replacement = gitcomet_core::path_utils::canonicalize_or_original(replacement);
    assert!(
        sources
            .iter()
            .any(|source| source.local_source_path == replacement)
    );
}

#[test]
fn submodule_update_consent_reads_legacy_child_fetch_sources() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("checkout");
    let original = dir.path().join("original");
    let replacement = dir.path().join("replacement");
    for path in [&parent, &original, &replacement] {
        fs::create_dir_all(path).unwrap();
        init_repo_with_seed(path, "note.txt", "hello\n", "seed");
    }
    let submodule = Path::new("mods/child");
    add_submodule_raw(&parent, &original, submodule, None);
    let child = parent.join(submodule);
    run_git(&child, &["remote", "remove", "origin"]);
    let git_dir = PathBuf::from(git_stdout(&child, &["rev-parse", "--absolute-git-dir"]));
    let remotes = git_dir.join("remotes");
    fs::create_dir_all(&remotes).unwrap();
    fs::write(
        remotes.join("origin"),
        format!("URL: {}\n", replacement.display()),
    )
    .unwrap();

    let repo = GixBackend.open(&parent).unwrap();
    let trust = repo
        .check_submodule_update_trust(Default::default())
        .unwrap();
    let SubmoduleTrustDecision::Prompt { sources } = trust else {
        panic!("legacy local source must require consent");
    };
    let replacement = gitcomet_core::path_utils::canonicalize_or_original(replacement);
    assert!(
        sources
            .iter()
            .any(|source| source.local_source_path == replacement)
    );
}

#[test]
fn add_submodule_supports_branch_selection() {
    if !in_isolated_submodule_config("add_submodule_supports_branch_selection") {
        return;
    }
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let sub_repo = root.join("sub");
    let parent_repo = root.join("parent");
    fs::create_dir_all(&sub_repo).expect("create sub repository directory");
    fs::create_dir_all(&parent_repo).expect("create parent repository directory");

    init_repo_with_seed(&sub_repo, "file.txt", "hello\n", "seed submodule");
    run_git(&sub_repo, &["branch", "feature"]);
    init_repo_with_seed(&parent_repo, "seed.txt", "seed\n", "seed parent");

    let backend = GixBackend;
    let opened = backend.open(&parent_repo).expect("open parent repository");
    let submodule_path = Path::new("mods/sub");
    let approved_sources = match opened
        .check_submodule_add_trust(
            sub_repo.to_string_lossy().as_ref(),
            submodule_path,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("check local submodule trust")
    {
        SubmoduleTrustDecision::Prompt { sources } => sources,
        other => panic!("expected trust prompt for local submodule, got {other:?}"),
    };

    let add_output = opened
        .add_submodule_with_output(
            sub_repo.to_string_lossy().as_ref(),
            submodule_path,
            Some("feature"),
            None,
            false,
            &approved_sources,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("add submodule with branch");
    assert_eq!(add_output.exit_code, Some(0));
    assert!(add_output.command.contains("--branch feature"));

    let gitmodules = fs::read_to_string(parent_repo.join(".gitmodules")).expect("read .gitmodules");
    assert!(gitmodules.contains("branch = feature"));
    assert_eq!(
        git_stdout(&parent_repo.join("mods/sub"), &["branch", "--show-current"]),
        "feature"
    );
}

#[test]
fn add_submodule_supports_multiple_branches_from_same_source() {
    if !in_isolated_submodule_config("add_submodule_supports_multiple_branches_from_same_source") {
        return;
    }
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let sub_repo = root.join("sub");
    let parent_repo = root.join("parent");
    fs::create_dir_all(&sub_repo).expect("create sub repository directory");
    fs::create_dir_all(&parent_repo).expect("create parent repository directory");

    init_repo_with_seed(&sub_repo, "file.txt", "hello\n", "seed submodule");
    let default_branch = git_stdout(&sub_repo, &["symbolic-ref", "--short", "HEAD"]);
    run_git(&sub_repo, &["checkout", "-b", "feature"]);
    fs::write(sub_repo.join("file.txt"), "feature\n").expect("write feature contents");
    run_git(
        &sub_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-am",
            "feature commit",
        ],
    );
    run_git(&sub_repo, &["checkout", &default_branch]);
    init_repo_with_seed(&parent_repo, "seed.txt", "seed\n", "seed parent");

    let backend = GixBackend;
    let opened = backend.open(&parent_repo).expect("open parent repository");

    let main_path = Path::new("mods/main");
    let approved_main = match opened
        .check_submodule_add_trust(
            sub_repo.to_string_lossy().as_ref(),
            main_path,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("check local submodule trust for main")
    {
        SubmoduleTrustDecision::Prompt { sources } => sources,
        other => panic!("expected trust prompt for local submodule, got {other:?}"),
    };
    let main_output = opened
        .add_submodule_with_output(
            sub_repo.to_string_lossy().as_ref(),
            main_path,
            Some(default_branch.as_str()),
            None,
            false,
            &approved_main,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("add default-branch submodule");
    assert_eq!(main_output.exit_code, Some(0));

    let feature_path = Path::new("mods/feature");
    let approved_feature = match opened
        .check_submodule_add_trust(
            sub_repo.to_string_lossy().as_ref(),
            feature_path,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("check local submodule trust for feature")
    {
        SubmoduleTrustDecision::Prompt { sources } => sources,
        SubmoduleTrustDecision::Proceed => Vec::new(),
    };
    let feature_output = opened
        .add_submodule_with_output(
            sub_repo.to_string_lossy().as_ref(),
            feature_path,
            Some("feature"),
            None,
            false,
            &approved_feature,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("add feature-branch submodule");
    assert_eq!(feature_output.exit_code, Some(0));

    let listed = opened
        .list_submodules(&gitcomet_core::services::CancellationToken::new())
        .expect("list added submodules");
    assert_eq!(listed.len(), 2);
    assert_eq!(
        git_stdout(
            &parent_repo.join("mods/main"),
            &["branch", "--show-current"]
        ),
        default_branch
    );
    assert_eq!(
        git_stdout(
            &parent_repo.join("mods/feature"),
            &["branch", "--show-current"]
        ),
        "feature"
    );

    let gitmodules = fs::read_to_string(parent_repo.join(".gitmodules")).expect("read .gitmodules");
    assert!(gitmodules.contains(&format!("branch = {default_branch}")));
    assert!(gitmodules.contains("branch = feature"));
}

#[test]
fn add_submodule_failed_branch_checkout_cleans_partial_clone_and_metadata() {
    if !in_isolated_submodule_config(
        "add_submodule_failed_branch_checkout_cleans_partial_clone_and_metadata",
    ) {
        return;
    }
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let sub_repo = root.join("sub");
    let parent_repo = root.join("parent");
    fs::create_dir_all(&sub_repo).expect("create sub repository directory");
    fs::create_dir_all(&parent_repo).expect("create parent repository directory");

    init_repo_with_seed(&sub_repo, "file.txt", "hello\n", "seed submodule");
    init_repo_with_seed(&parent_repo, "seed.txt", "seed\n", "seed parent");

    let backend = GixBackend;
    let opened = backend.open(&parent_repo).expect("open parent repository");
    let submodule_path = Path::new("mods/sub");
    let approved_sources = match opened
        .check_submodule_add_trust(
            sub_repo.to_string_lossy().as_ref(),
            submodule_path,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("check local submodule trust")
    {
        SubmoduleTrustDecision::Prompt { sources } => sources,
        other => panic!("expected trust prompt for local submodule, got {other:?}"),
    };

    let err = opened
        .add_submodule_with_output(
            sub_repo.to_string_lossy().as_ref(),
            submodule_path,
            Some("does-not-exist"),
            None,
            false,
            &approved_sources,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect_err("add with missing branch should fail");
    let rendered = err.to_string();
    assert!(
        rendered.contains("does-not-exist"),
        "unexpected branch failure error: {rendered}"
    );

    assert!(
        !parent_repo.join("mods/sub").exists(),
        "expected failed submodule checkout to be removed"
    );
    assert!(
        !parent_repo.join(".git/modules/mods/sub").exists(),
        "expected failed submodule metadata to be removed"
    );
    assert!(
        !parent_repo.join(".gitmodules").exists(),
        "expected no .gitmodules entry after failed add"
    );
    assert!(local_submodule_config_entries(&parent_repo).is_empty());
    assert!(
        git_stdout(&parent_repo, &["submodule"]).is_empty(),
        "expected git submodule to report no registered submodules"
    );
    assert!(
        opened
            .list_submodules(&gitcomet_core::services::CancellationToken::new())
            .expect("list submodules")
            .is_empty(),
        "expected failed submodule add not to be listed"
    );
}

#[test]
fn add_submodule_failed_branch_checkout_cleans_partial_clone_with_custom_name() {
    if !in_isolated_submodule_config(
        "add_submodule_failed_branch_checkout_cleans_partial_clone_with_custom_name",
    ) {
        return;
    }
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let sub_repo = root.join("sub");
    let parent_repo = root.join("parent");
    fs::create_dir_all(&sub_repo).expect("create sub repository directory");
    fs::create_dir_all(&parent_repo).expect("create parent repository directory");

    init_repo_with_seed(&sub_repo, "file.txt", "hello\n", "seed submodule");
    init_repo_with_seed(&parent_repo, "seed.txt", "seed\n", "seed parent");

    let backend = GixBackend;
    let opened = backend.open(&parent_repo).expect("open parent repository");
    let submodule_path = Path::new("mods/sub");
    let approved_sources = match opened
        .check_submodule_add_trust(
            sub_repo.to_string_lossy().as_ref(),
            submodule_path,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("check local submodule trust")
    {
        SubmoduleTrustDecision::Prompt { sources } => sources,
        other => panic!("expected trust prompt for local submodule, got {other:?}"),
    };

    let err = opened
        .add_submodule_with_output(
            sub_repo.to_string_lossy().as_ref(),
            submodule_path,
            Some("does-not-exist"),
            Some("custom-name"),
            false,
            &approved_sources,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect_err("add with missing branch and custom name should fail");
    let rendered = err.to_string();
    assert!(
        rendered.contains("does-not-exist"),
        "unexpected branch failure error: {rendered}"
    );

    assert!(
        !parent_repo.join("mods/sub").exists(),
        "expected failed submodule checkout to be removed"
    );
    assert!(
        !parent_repo.join(".git/modules/custom-name").exists(),
        "expected failed custom-name metadata to be removed"
    );
    assert!(
        !parent_repo.join(".gitmodules").exists(),
        "expected no .gitmodules entry after failed add"
    );
    assert!(local_submodule_config_entries(&parent_repo).is_empty());
}

#[test]
fn add_submodule_supports_custom_logical_name_for_local_git_dir_collision() {
    if !in_isolated_submodule_config(
        "add_submodule_supports_custom_logical_name_for_local_git_dir_collision",
    ) {
        return;
    }
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let sub_repo = root.join("sub");
    let parent_repo = root.join("parent");
    fs::create_dir_all(&sub_repo).expect("create sub repository directory");
    fs::create_dir_all(&parent_repo).expect("create parent repository directory");

    init_repo_with_seed(&sub_repo, "file.txt", "hello\n", "seed submodule");
    init_repo_with_seed(&parent_repo, "seed.txt", "seed\n", "seed parent");

    let submodule_path = Path::new("sm");
    create_stale_submodule_git_dir(&parent_repo, &sub_repo, submodule_path, None);
    assert!(
        parent_repo.join(".git/modules/sm").exists(),
        "expected stale local submodule git dir"
    );

    let backend = GixBackend;
    let opened = backend.open(&parent_repo).expect("open parent repository");
    let approved_sources = match opened
        .check_submodule_add_trust(
            sub_repo.to_string_lossy().as_ref(),
            submodule_path,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("check local submodule trust")
    {
        SubmoduleTrustDecision::Prompt { sources } => sources,
        other => panic!("expected trust prompt for local submodule, got {other:?}"),
    };

    let err = opened
        .add_submodule_with_output(
            sub_repo.to_string_lossy().as_ref(),
            submodule_path,
            None,
            None,
            false,
            &approved_sources,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect_err("add without custom name or force should fail");
    let rendered = err.to_string();
    assert!(
        rendered.contains("If you want to reuse this local git directory")
            || rendered.contains("use the '--force' option")
            || rendered.contains("choose another name with the '--name' option"),
        "unexpected collision error: {rendered}"
    );

    let add_output = opened
        .add_submodule_with_output(
            sub_repo.to_string_lossy().as_ref(),
            submodule_path,
            None,
            Some("sm-renamed"),
            false,
            &approved_sources,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("add submodule with custom logical name");
    assert_eq!(add_output.exit_code, Some(0));
}

#[test]
fn add_submodule_supports_force_for_local_git_dir_collision() {
    if !in_isolated_submodule_config("add_submodule_supports_force_for_local_git_dir_collision") {
        return;
    }
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let sub_repo = root.join("sub");
    let parent_repo = root.join("parent");
    fs::create_dir_all(&sub_repo).expect("create sub repository directory");
    fs::create_dir_all(&parent_repo).expect("create parent repository directory");

    init_repo_with_seed(&sub_repo, "file.txt", "hello\n", "seed submodule");
    init_repo_with_seed(&parent_repo, "seed.txt", "seed\n", "seed parent");

    let submodule_path = Path::new("sm");
    create_stale_submodule_git_dir(&parent_repo, &sub_repo, submodule_path, None);
    assert!(
        parent_repo.join(".git/modules/sm").exists(),
        "expected stale local submodule git dir"
    );

    let backend = GixBackend;
    let opened = backend.open(&parent_repo).expect("open parent repository");
    let approved_sources = match opened
        .check_submodule_add_trust(
            sub_repo.to_string_lossy().as_ref(),
            submodule_path,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("check local submodule trust")
    {
        SubmoduleTrustDecision::Prompt { sources } => sources,
        other => panic!("expected trust prompt for local submodule, got {other:?}"),
    };

    let add_output = opened
        .add_submodule_with_output(
            sub_repo.to_string_lossy().as_ref(),
            submodule_path,
            None,
            None,
            true,
            &approved_sources,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("add submodule with force");
    assert_eq!(add_output.exit_code, Some(0));
}

#[test]
fn remove_submodule_cleans_custom_logical_name_metadata() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let sub_repo = root.join("sub");
    let parent_repo = root.join("parent");
    fs::create_dir_all(&sub_repo).expect("create sub repository directory");
    fs::create_dir_all(&parent_repo).expect("create parent repository directory");

    init_repo_with_seed(&sub_repo, "file.txt", "hello\n", "seed submodule");
    init_repo_with_seed(&parent_repo, "seed.txt", "seed\n", "seed parent");
    add_submodule_raw(
        &parent_repo,
        &sub_repo,
        Path::new("mods/sub"),
        Some("custom"),
    );
    run_git(
        &parent_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "add submodule",
        ],
    );

    let backend = GixBackend;
    let opened = backend.open(&parent_repo).expect("open parent repository");
    let remove_output = opened
        .remove_submodule_with_output(Path::new("mods/sub"))
        .expect("remove submodule");
    assert_eq!(remove_output.exit_code, Some(0));
    assert!(local_submodule_config_entries(&parent_repo).is_empty());
    assert!(!parent_repo.join(".git/modules/custom").exists());
}

/// `[z]` was a glob to the submodule commands: adding a submodule there
/// failed because the tracked `z` "already exists in the index", and removing
/// it ran `git rm -f -- [z]`, which also deleted `z`.
#[test]
fn remove_submodule_reads_glob_characters_in_its_path_literally() {
    if !in_isolated_submodule_config("remove_submodule_reads_glob_characters_in_its_path_literally")
    {
        return;
    }
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let sub_repo = root.join("sub");
    let parent_repo = root.join("parent");
    fs::create_dir_all(&sub_repo).expect("create sub repository directory");
    fs::create_dir_all(&parent_repo).expect("create parent repository directory");

    init_repo_with_seed(&sub_repo, "file.txt", "hello\n", "seed submodule");
    init_repo_with_seed(&parent_repo, "z", "keep me\n", "seed parent");

    let backend = GixBackend;
    let opened = backend.open(&parent_repo).expect("open parent repository");
    let url = sub_repo.to_string_lossy().into_owned();
    let SubmoduleTrustDecision::Prompt { sources } = opened
        .check_submodule_add_trust(
            &url,
            Path::new("[z]"),
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("check local submodule trust")
    else {
        panic!("expected a trust prompt for a local submodule");
    };
    opened
        .add_submodule_with_output(
            &url,
            Path::new("[z]"),
            None,
            None,
            false,
            &sources,
            gitcomet_core::remote_url::RemoteUrlPolicy::default(),
        )
        .expect("add the submodule at [z] next to the tracked z");
    run_git(
        &parent_repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "add submodule",
        ],
    );
    opened
        .remove_submodule_with_output(Path::new("[z]"))
        .expect("remove submodule");

    assert_eq!(
        fs::read_to_string(parent_repo.join("z")).expect("z is still on disk"),
        "keep me\n"
    );
    assert_eq!(git_stdout(&parent_repo, &["ls-files", "--", "z"]), "z");
    assert!(
        local_submodule_config_entries(&parent_repo).is_empty(),
        "`git config --remove-section` cannot name [z]; its section must still go"
    );
}

#[test]
fn submodule_update_refuses_remote_helper_urls_from_gitmodules() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    let sub_repo = root.join("sub");
    let parent_repo = root.join("parent");
    fs::create_dir_all(&sub_repo).expect("create sub repository directory");
    fs::create_dir_all(&parent_repo).expect("create parent repository directory");
    init_repo_with_seed(&sub_repo, "file.txt", "hello\n", "seed submodule");
    init_repo_with_seed(&parent_repo, "seed.txt", "seed\n", "seed parent");
    add_submodule_raw(&parent_repo, &sub_repo, Path::new("mods/sub"), None);

    // A URL the Add dialog refuses, reaching Git through .gitmodules instead.
    fs::write(
        parent_repo.join(".gitmodules"),
        "[submodule \"mods/sub\"]\n\tpath = mods/sub\n\turl = hg::/tmp/gitcomet-pwned\n",
    )
    .expect("rewrite .gitmodules");
    run_git(&parent_repo, &["add", ".gitmodules"]);
    run_git(
        &parent_repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "hostile url"],
    );
    // A fresh clone has no local `submodule.<name>.url` and no module dir, so
    // an update takes the URL straight from .gitmodules.
    run_git(
        &parent_repo,
        &["submodule", "deinit", "-f", "--", "mods/sub"],
    );
    fs::remove_dir_all(parent_repo.join(".git/modules/mods")).expect("drop module dir");

    let backend = GixBackend;
    let opened = backend.open(&parent_repo).expect("open parent repository");
    let path = Path::new("mods/sub");
    for (label, result) in [
        (
            "update",
            opened
                .update_submodules_with_output(
                    &[],
                    gitcomet_core::remote_url::RemoteUrlPolicy::default(),
                )
                .map(|_| ()),
        ),
        (
            "load",
            opened
                .load_submodule_with_output(
                    path,
                    &[],
                    gitcomet_core::remote_url::RemoteUrlPolicy::default(),
                )
                .map(|_| ()),
        ),
        (
            "check update trust",
            opened
                .check_submodule_update_trust(gitcomet_core::remote_url::RemoteUrlPolicy::default())
                .map(|_| ()),
        ),
        (
            "check load trust",
            opened
                .check_submodule_load_trust(
                    path,
                    gitcomet_core::remote_url::RemoteUrlPolicy::default(),
                )
                .map(|_| ()),
        ),
    ] {
        let err = result.expect_err(label);
        assert!(err.to_string().contains("remote-helper"), "{label}: {err}");
    }
}

#[test]
fn list_submodules_keeps_a_broken_submodules_own_row_and_prunes_only_its_children() {
    let dir = tempfile::tempdir().unwrap();
    let grand = dir.path().join("grand");
    let child = dir.path().join("child");
    let parent = dir.path().join("parent");
    fs::create_dir_all(&grand).unwrap();
    fs::create_dir_all(&child).unwrap();
    fs::create_dir_all(&parent).unwrap();
    init_repo_with_seed(&grand, "grand.txt", "grand\n", "seed grand");
    init_repo_with_seed(&child, "child.txt", "child\n", "seed child");
    init_repo_with_seed(&parent, "parent.txt", "parent\n", "seed parent");

    add_submodule_raw(&child, &grand, Path::new("nested/grand"), None);
    run_git(
        &child,
        &["-c", "commit.gpgsign=false", "commit", "-m", "add grand"],
    );
    add_submodule_raw(&parent, &child, Path::new("mods/child"), None);
    run_git(
        &parent,
        &["-c", "commit.gpgsign=false", "commit", "-m", "add child"],
    );
    run_git(
        &parent,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "update",
            "--init",
            "--recursive",
        ],
    );

    let repo = GixBackend.open(&parent).unwrap();
    let healthy = repo
        .list_submodules(&gitcomet_core::services::CancellationToken::new())
        .expect("list nested submodules");
    assert_eq!(
        healthy.iter().map(|s| s.path.clone()).collect::<Vec<_>>(),
        vec![
            PathBuf::from("mods/child"),
            PathBuf::from("mods/child/nested/grand"),
        ]
    );

    let checked_out_child = parent.join("mods/child");
    let index = git_stdout(&checked_out_child, &["rev-parse", "--git-path", "index"]);
    fs::write(
        checked_out_child.join(index.trim()),
        b"broken sibling index",
    )
    .unwrap();

    let repo = GixBackend.open(&parent).unwrap();
    let listed = repo
        .list_submodules(&gitcomet_core::services::CancellationToken::new())
        .expect("a broken nested index must not fail the whole enumeration");
    assert_eq!(
        listed.iter().map(|s| s.path.clone()).collect::<Vec<_>>(),
        vec![PathBuf::from("mods/child")],
        "the broken submodule keeps its own row; only its children are pruned"
    );
}

#[test]
fn checked_out_submodules_always_report_checkout_available() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    let parent = dir.path().join("parent");
    fs::create_dir_all(&source).unwrap();
    fs::create_dir_all(&parent).unwrap();
    init_repo_with_seed(&source, "file.txt", "hello\n", "seed");
    init_repo_with_seed(&parent, "root.txt", "root\n", "root");
    add_submodule_raw(&parent, &source, Path::new("plain"), None);
    add_submodule_raw(&parent, &source, Path::new("moved"), Some("renamed"));
    run_git(
        &parent,
        &["-c", "commit.gpgsign=false", "commit", "-am", "submodules"],
    );
    fs::write(parent.join("moved/file.txt"), "changed\n").unwrap();

    let repo = GixBackend.open(&parent).unwrap();
    let listed = repo
        .list_submodules(&gitcomet_core::services::CancellationToken::new())
        .expect("list submodules");
    assert_eq!(listed.len(), 2);
    for submodule in &listed {
        let summary = repo
            .submodule_diff_summary(
                &DiffTarget::working_tree(submodule.path.clone(), DiffArea::Unstaged),
                &gitcomet_core::services::CancellationToken::new(),
            )
            .expect("summarize a configured submodule");
        assert_eq!(summary.status, Some(submodule.status));
        assert!(
            !matches!(
                submodule.status,
                SubmoduleStatus::UpToDate | SubmoduleStatus::HeadMismatch
            ) || summary.checkout_available,
            "{:?} reports {:?} but checkout_available is false",
            submodule.path,
            submodule.status
        );
    }
}

#[cfg(unix)]
#[test]
fn submodule_trust_retries_config_contention_under_a_localized_git() {
    gitcomet_core::test_support::localized_git::run(
        module_path!(),
        "submodule_trust_retries_config_contention_under_a_localized_git",
        r#"#!/bin/sh
marker="$(dirname "$0")/contended"
for argument in "$@"; do
    if [ "$argument" = --global ] && [ ! -e "$marker" ]; then
        : > "$marker"
        if [ "${LC_ALL-}" = C ]; then
            printf '%s\n' 'error: could not lock config file .gitconfig: File exists' >&2
        else
            printf '%s\n' 'Fehler: Konnte Konfigurationsdatei .gitconfig nicht sperren: Die Datei existiert bereits' >&2
        fi
        exit 255
    fi
done
exec git "$@"
"#,
        || {
            let dir = tempfile::tempdir().expect("create tempdir");
            let sub_repo = dir.path().join("sub");
            let parent_repo = dir.path().join("parent");
            fs::create_dir_all(&sub_repo).expect("create sub repository directory");
            fs::create_dir_all(&parent_repo).expect("create parent repository directory");
            init_repo_with_seed(&sub_repo, "file.txt", "hello\n", "seed submodule");
            init_repo_with_seed(&parent_repo, "seed.txt", "seed\n", "seed parent");

            let opened = GixBackend
                .open(&parent_repo)
                .expect("open parent repository");
            let trust = opened
                .check_submodule_add_trust(
                    sub_repo.to_string_lossy().as_ref(),
                    Path::new("mods/sub"),
                    gitcomet_core::remote_url::RemoteUrlPolicy::default(),
                )
                .expect("a contended global config read is retried");
            assert!(matches!(trust, SubmoduleTrustDecision::Prompt { .. }));
        },
    );
}
