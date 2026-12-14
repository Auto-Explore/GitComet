use crate::git_cli::{git_output, run_git};
use gitcomet_core::domain::Upstream;
use gitcomet_core::error::{ErrorKind, GitFailureId, WorktreeRemovalBlocker};
use gitcomet_core::path_utils::canonicalize_or_original;
use gitcomet_core::services::{GitBackend, WorktreeCheckout};
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::Path;

fn same_path(lhs: &Path, rhs: &Path) -> bool {
    canonicalize_or_original(lhs.to_path_buf()) == canonicalize_or_original(rhs.to_path_buf())
}

#[test]
fn worktree_add_list_remove_round_trip() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    let repo = root.join("repo");
    fs::create_dir_all(&repo).expect("create repo directory");

    run_git(&repo, &["init"]);
    run_git(&repo, &["config", "user.email", "you@example.com"]);
    run_git(&repo, &["config", "user.name", "You"]);
    run_git(&repo, &["config", "commit.gpgsign", "false"]);
    run_git(&repo, &["config", "core.autocrlf", "false"]);
    run_git(&repo, &["config", "core.eol", "lf"]);

    fs::write(repo.join("seed.txt"), "seed\n").expect("write seed file");
    run_git(&repo, &["add", "seed.txt"]);
    run_git(
        &repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "seed"],
    );

    let backend = GixBackend;
    let opened = backend.open(&repo).expect("open repository");

    let before = opened
        .list_worktrees(&gitcomet_core::services::CancellationToken::new())
        .expect("list initial worktrees");
    let primary = before
        .iter()
        .find(|worktree| same_path(&worktree.path, &repo))
        .expect("primary worktree should be listed");
    assert!(primary.head.is_some());
    assert!(!primary.detached);
    if let Some(branch) = primary.branch.as_deref() {
        assert!(
            !branch.starts_with("refs/heads/"),
            "branch name should be normalized: {branch}"
        );
    }

    #[cfg(unix)]
    let linked_path = root.join("linked\ntree");
    #[cfg(not(unix))]
    let linked_path = root.join("linked tree");
    // `HEAD` is not a branch, so git checks the new worktree out detached.
    let add_output = opened
        .add_worktree_with_output(
            &linked_path,
            &WorktreeCheckout::Existing {
                reference: "HEAD".to_string(),
            },
        )
        .expect("add linked worktree");
    assert_eq!(add_output.exit_code, Some(0));

    let listed = opened
        .list_worktrees(&gitcomet_core::services::CancellationToken::new())
        .expect("list worktrees after add");
    let linked = listed
        .iter()
        .find(|worktree| same_path(&worktree.path, &linked_path))
        .expect("linked worktree should be listed");
    assert!(linked.detached);
    assert!(linked.branch.is_none());
    assert!(linked.head.is_some());

    let remove_output = opened
        .remove_worktree_with_output(&linked_path)
        .expect("remove linked worktree");
    assert_eq!(remove_output.exit_code, Some(0));

    let after = opened
        .list_worktrees(&gitcomet_core::services::CancellationToken::new())
        .expect("list worktrees after remove");
    assert!(
        after
            .iter()
            .all(|worktree| !same_path(&worktree.path, &linked_path)),
        "linked worktree should be removed"
    );
}

fn assert_remove_refused(
    opened: &dyn gitcomet_core::services::GitRepository,
    linked: &Path,
    expected: GitFailureId,
) {
    let error = opened
        .remove_worktree_with_output(linked)
        .expect_err("plain remove should be refused");
    let ErrorKind::Git(failure) = error.kind() else {
        panic!("expected a git failure: {error:?}");
    };
    assert_eq!(failure.id(), expected, "{error}");
    assert!(linked.exists(), "a refused remove must keep the worktree");
}

#[test]
fn worktree_remove_classifies_the_refusals_that_force_overrides() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    let sub = root.join("sub");
    fs::create_dir_all(&sub).expect("create submodule directory");
    run_git(&sub, &["init"]);
    run_git(
        &sub,
        &[
            "-c",
            "user.email=you@example.com",
            "-c",
            "user.name=You",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-m",
            "sub",
        ],
    );
    let repo = cloned_repo(root);
    run_git(&repo, &["config", "user.email", "you@example.com"]);
    run_git(&repo, &["config", "user.name", "You"]);
    run_git(
        &repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "../sub",
            "sub",
        ],
    );
    run_git(
        &repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "add submodule",
        ],
    );
    let opened = GixBackend.open(&repo).expect("open repository");
    let add_detached = |path: &Path| {
        opened
            .add_worktree_with_output(
                path,
                &WorktreeCheckout::Existing {
                    reference: "HEAD".to_string(),
                },
            )
            .expect("add linked worktree");
    };

    let dirty = root.join("dirty");
    add_detached(&dirty);
    fs::write(dirty.join("seed.txt"), "edited\n").expect("edit tracked file");
    assert_remove_refused(
        opened.as_ref(),
        &dirty,
        GitFailureId::WorktreeRemovalBlocked(WorktreeRemovalBlocker::Changes),
    );

    // Git refuses even a clean worktree once its submodule is checked out.
    let with_submodule = root.join("with-submodule");
    add_detached(&with_submodule);
    run_git(
        &with_submodule,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "update",
            "--init",
        ],
    );
    assert_remove_refused(
        opened.as_ref(),
        &with_submodule,
        GitFailureId::WorktreeRemovalBlocked(WorktreeRemovalBlocker::Submodules),
    );

    opened
        .force_remove_worktree_with_output(&with_submodule)
        .expect("force removes a worktree with submodules");
    assert!(!with_submodule.exists());
}

#[cfg(unix)]
#[test]
fn worktree_remove_classifies_refusals_under_a_localized_git() {
    // Git translates both refusals that `--force` overrides.
    gitcomet_core::test_support::localized_git::run(
        module_path!(),
        "worktree_remove_classifies_refusals_under_a_localized_git",
        r#"#!/bin/sh
for argument in "$@"; do
    if [ "$argument" = remove ]; then
        if [ "${LC_ALL-}" = C ]; then
            printf '%s\n' 'fatal: working trees containing submodules cannot be moved or removed' >&2
        else
            printf '%s\n' 'Schwerwiegend: Arbeitsverzeichnisse, die Submodule enthalten, können nicht verschoben oder entfernt werden.' >&2
        fi
        exit 128
    fi
done
exec git "$@"
"#,
        || {
            let dir = tempfile::tempdir().expect("create tempdir");
            let repo = cloned_repo(dir.path());
            let opened = GixBackend.open(&repo).expect("open repository");
            let linked = dir.path().join("linked");
            fs::create_dir_all(&linked).expect("create worktree directory");
            assert_remove_refused(
                opened.as_ref(),
                &linked,
                GitFailureId::WorktreeRemovalBlocked(WorktreeRemovalBlocker::Submodules),
            );
        },
    );
}

fn git_stdout(repo: &Path, args: &[&str]) -> Option<String> {
    let output = git_output(repo, args);
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// `origin` holds `main` (its HEAD) and `feature`; `repo` is a clone of it.
fn cloned_repo(root: &Path) -> std::path::PathBuf {
    let origin = root.join("origin");
    fs::create_dir_all(&origin).expect("create origin directory");
    run_git(&origin, &["init", "-b", "main"]);
    run_git(&origin, &["config", "user.email", "you@example.com"]);
    run_git(&origin, &["config", "user.name", "You"]);
    fs::write(origin.join("seed.txt"), "seed\n").expect("write seed file");
    run_git(&origin, &["add", "seed.txt"]);
    run_git(
        &origin,
        &["-c", "commit.gpgsign=false", "commit", "-m", "seed"],
    );
    run_git(&origin, &["tag", "v1"]);
    run_git(&origin, &["branch", "feature"]);
    run_git(root, &["clone", "origin", "repo"]);
    root.join("repo")
}

fn track(remote: &str, branch: &str) -> WorktreeCheckout {
    WorktreeCheckout::TrackRemote {
        name: branch.to_string(),
        upstream: Upstream {
            remote: remote.to_string(),
            branch: branch.to_string(),
        },
    }
}

#[test]
fn worktree_add_tracks_the_remote_branch_even_without_auto_setup_merge() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = cloned_repo(dir.path());
    run_git(&repo, &["config", "branch.autoSetupMerge", "false"]);
    let opened = GixBackend.open(&repo).expect("open repository");
    let linked = dir.path().join("feature");

    opened
        .add_worktree_with_output(&linked, &track("origin", "feature"))
        .expect("add tracking worktree");

    assert_eq!(
        git_stdout(&linked, &["rev-parse", "--abbrev-ref", "HEAD"]).as_deref(),
        Some("feature")
    );
    assert_eq!(
        git_stdout(&linked, &["rev-parse", "--abbrev-ref", "@{u}"]).as_deref(),
        Some("origin/feature")
    );
}

#[test]
fn worktree_add_new_branch_from_a_remote_branch_sets_no_upstream() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = cloned_repo(dir.path());
    let opened = GixBackend.open(&repo).expect("open repository");
    let linked = dir.path().join("topic");

    opened
        .add_worktree_with_output(
            &linked,
            &WorktreeCheckout::NewBranch {
                name: "topic".to_string(),
                start: Some("origin/main".to_string()),
            },
        )
        .expect("add new-branch worktree");

    assert_eq!(
        git_stdout(&linked, &["rev-parse", "--abbrev-ref", "HEAD"]).as_deref(),
        Some("topic")
    );
    assert_eq!(
        git_stdout(&linked, &["rev-parse", "--abbrev-ref", "@{u}"]),
        None,
        "git's default autoSetupMerge would make origin/main the upstream"
    );
}

#[test]
fn worktree_add_new_branch_starts_from_a_tag() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = cloned_repo(dir.path());
    let opened = GixBackend.open(&repo).expect("open repository");
    let linked = dir.path().join("from-tag");

    opened
        .add_worktree_with_output(
            &linked,
            &WorktreeCheckout::NewBranch {
                name: "from-tag".to_string(),
                start: Some("v1".to_string()),
            },
        )
        .expect("add worktree from a tag");

    assert_eq!(
        git_stdout(&linked, &["rev-parse", "HEAD"]),
        git_stdout(&repo, &["rev-parse", "v1^{commit}"])
    );
}

#[test]
fn worktree_add_refuses_an_option_like_branch_name() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = cloned_repo(dir.path());
    let opened = GixBackend.open(&repo).expect("open repository");
    let linked = dir.path().join("refused");

    let err = opened
        .add_worktree_with_output(
            &linked,
            &WorktreeCheckout::NewBranch {
                name: "--detach".to_string(),
                start: None,
            },
        )
        .expect_err("an option-looking branch name must be refused");

    assert!(err.to_string().contains("worktree branch"), "{err}");
    assert!(!linked.exists(), "git must not have run");
}

#[test]
fn worktree_add_reports_a_pruned_remote_branch() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = cloned_repo(dir.path());
    let opened = GixBackend.open(&repo).expect("open repository");
    let linked = dir.path().join("gone");

    let err = opened
        .add_worktree_with_output(&linked, &track("origin", "gone"))
        .expect_err("a missing remote branch must fail");

    assert!(
        err.to_string().contains("origin/gone no longer exists"),
        "{err}"
    );
    assert!(!linked.exists(), "git must not have run");
}

#[test]
fn list_remotes_reads_the_remote_default_branch() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = cloned_repo(dir.path());
    run_git(&repo, &["remote", "add", "bare", "../origin"]);
    let opened = GixBackend.open(&repo).expect("open repository");

    let remotes = opened
        .list_remotes(&gitcomet_core::services::CancellationToken::new())
        .expect("list remotes");
    let default_of = |name: &str| {
        remotes
            .iter()
            .find(|remote| remote.name == name)
            .map(|remote| remote.default_branch.clone())
    };

    assert_eq!(default_of("origin"), Some(Some("main".to_string())));
    assert_eq!(
        default_of("bare"),
        Some(None),
        "a remote never fetched has no HEAD"
    );
}

#[test]
fn list_remotes_survives_a_remote_whose_head_cannot_be_read() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let repo = cloned_repo(dir.path());
    // Git refuses this name, but a hand-edited config can still hold it, and
    // `refs/remotes/my remote/HEAD` is no valid ref name to look up.
    run_git(&repo, &["config", "remote.my remote.url", "../origin"]);
    let opened = GixBackend.open(&repo).expect("open repository");

    let remotes = opened
        .list_remotes(&gitcomet_core::services::CancellationToken::new())
        .expect("one remote's HEAD must not fail the whole list");

    assert_eq!(
        remotes
            .iter()
            .find(|remote| remote.name == "origin")
            .and_then(|remote| remote.default_branch.as_deref()),
        Some("main")
    );
}

/// A worktree whose directory was deleted outside Git is still listed, marked
/// missing so the UI can offer to remove it.
#[test]
fn a_worktree_whose_directory_was_deleted_is_listed_as_missing() {
    let dir = tempfile::tempdir().expect("create tempdir");
    // Git records the resolved path, and a deleted `gone` can no longer be
    // resolved, so build every path from the resolved root.
    let root = canonicalize_or_original(dir.path().to_path_buf());
    let repo = root.join("repo");
    fs::create_dir_all(&repo).expect("create repo directory");
    run_git(&repo, &["init"]);
    run_git(&repo, &["config", "user.email", "you@example.com"]);
    run_git(&repo, &["config", "user.name", "You"]);
    fs::write(repo.join("seed.txt"), "seed\n").expect("write seed file");
    run_git(&repo, &["add", "seed.txt"]);
    run_git(
        &repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "seed"],
    );
    let kept = root.join("kept");
    let gone = root.join("gone");
    for (path, branch) in [(&kept, "kept"), (&gone, "gone")] {
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                branch,
                path.to_str().expect("utf-8 path"),
            ],
        );
    }
    fs::remove_dir_all(&gone).expect("delete worktree directory");

    let listed = GixBackend
        .open(&repo)
        .expect("open repository")
        .list_worktrees(&gitcomet_core::services::CancellationToken::new())
        .expect("list worktrees");
    let missing = |path: &Path| {
        listed
            .iter()
            .find(|worktree| same_path(&worktree.path, path))
            .unwrap_or_else(|| panic!("{} is listed", path.display()))
            .missing
    };
    assert!(!missing(&repo));
    assert!(!missing(&kept));
    assert!(missing(&gone));
}

/// A repository with three linked worktrees: `kept` intact, `gone` deleted
/// outright, and `husk` whose directory outlived its `.git` link, as a temp
/// cleaner leaves it. Returns the resolved root.
fn repo_with_stale_worktrees(dir: &tempfile::TempDir) -> std::path::PathBuf {
    let root = canonicalize_or_original(dir.path().to_path_buf());
    let repo = root.join("repo");
    fs::create_dir_all(&repo).expect("create repo directory");
    run_git(&repo, &["init"]);
    run_git(&repo, &["config", "user.email", "you@example.com"]);
    run_git(&repo, &["config", "user.name", "You"]);
    fs::write(repo.join("seed.txt"), "seed\n").expect("write seed file");
    run_git(&repo, &["add", "seed.txt"]);
    run_git(
        &repo,
        &["-c", "commit.gpgsign=false", "commit", "-m", "seed"],
    );
    for branch in ["kept", "gone", "husk"] {
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                branch,
                root.join(branch).to_str().expect("utf-8 path"),
            ],
        );
    }
    fs::remove_dir_all(root.join("gone")).expect("delete worktree directory");
    fs::remove_file(root.join("husk/.git")).expect("delete worktree link");
    root
}

/// Git refuses to remove a worktree whose directory survives without its
/// `.git` link, even with `--force`; removing it still clears that one
/// registration and nothing else.
#[test]
fn worktree_remove_clears_a_registration_whose_directory_lost_its_link() {
    for force in [false, true] {
        let dir = tempfile::tempdir().expect("create tempdir");
        let root = repo_with_stale_worktrees(&dir);
        let (repo, husk) = (root.join("repo"), root.join("husk"));
        fs::write(husk.join("untracked.txt"), "work\n").expect("write untracked file");
        let git = git_output(&repo, &["worktree", "remove", "--force", "--", "../husk"]);
        assert!(!git.status.success(), "git itself refuses: {git:?}");

        let opened = GixBackend.open(&repo).expect("open repository");
        // A relative path names the worktree it would name for Git.
        let output = if force {
            opened.force_remove_worktree_with_output(Path::new("../husk"))
        } else {
            opened.remove_worktree_with_output(&husk)
        }
        .expect("remove the stale worktree");
        assert_eq!(output.exit_code, Some(0));
        assert!(output.stdout.contains("left in place"), "{}", output.stdout);

        let listed = opened
            .list_worktrees(&gitcomet_core::services::CancellationToken::new())
            .expect("list worktrees");
        let is_listed = |path: &Path| {
            listed
                .iter()
                .any(|worktree| same_path(&worktree.path, path))
        };
        assert!(!is_listed(&husk), "the registration is cleared");
        assert!(is_listed(&root.join("kept")));
        assert!(
            is_listed(&root.join("gone")),
            "another stale worktree is not pruned along with it"
        );
        assert!(!repo.join(".git/worktrees/husk").exists());
        assert!(
            husk.join("untracked.txt").exists(),
            "what is left of the directory is not deleted"
        );
        // The branch is free again, as after any removal.
        run_git(&repo, &["branch", "-D", "husk"]);
    }
}

/// When only empty folders are left of the directory, nothing can be lost by
/// deleting it along with the registration.
#[test]
fn worktree_remove_deletes_a_directory_left_with_only_empty_folders() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = repo_with_stale_worktrees(&dir);
    let (repo, husk) = (root.join("repo"), root.join("husk"));
    fs::remove_file(husk.join("seed.txt")).expect("delete checked-out file");
    fs::create_dir_all(husk.join("crates/core/src")).expect("create empty folders");
    fs::create_dir_all(husk.join("docs")).expect("create empty folder");

    let output = GixBackend
        .open(&repo)
        .expect("open repository")
        .remove_worktree_with_output(&husk)
        .expect("remove the stale worktree");
    assert_eq!(output.exit_code, Some(0));
    assert!(!repo.join(".git/worktrees/husk").exists());
    assert!(!husk.exists(), "{}", output.stdout);
    assert!(output.stdout.contains("deleted too"), "{}", output.stdout);
    assert!(root.join("kept/seed.txt").exists());
}

/// A symlink is not an empty folder, whatever it points at.
#[cfg(unix)]
#[test]
fn worktree_remove_keeps_a_directory_left_with_a_symlink() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = repo_with_stale_worktrees(&dir);
    let (repo, husk) = (root.join("repo"), root.join("husk"));
    fs::remove_file(husk.join("seed.txt")).expect("delete checked-out file");
    fs::create_dir_all(husk.join("nested")).expect("create empty folder");
    std::os::unix::fs::symlink(root.join("kept"), husk.join("nested/link")).expect("symlink");

    GixBackend
        .open(&repo)
        .expect("open repository")
        .remove_worktree_with_output(&husk)
        .expect("remove the stale worktree");
    assert!(!repo.join(".git/worktrees/husk").exists());
    assert!(husk.join("nested/link").exists());
    assert!(root.join("kept/seed.txt").exists());
}

/// A lock is the user's word that a worktree must stay registered.
#[test]
fn worktree_remove_keeps_a_locked_registration_whose_directory_lost_its_link() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = repo_with_stale_worktrees(&dir);
    let (repo, husk) = (root.join("repo"), root.join("husk"));
    fs::write(repo.join(".git/worktrees/husk/locked"), "portable\n").expect("lock worktree");

    let opened = GixBackend.open(&repo).expect("open repository");
    opened
        .remove_worktree_with_output(&husk)
        .expect_err("a locked worktree is not removed");
    opened
        .force_remove_worktree_with_output(&husk)
        .expect_err("a locked worktree is not force-removed");
    assert!(repo.join(".git/worktrees/husk").exists());
}
