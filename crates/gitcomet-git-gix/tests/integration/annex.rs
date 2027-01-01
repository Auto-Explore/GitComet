//! git-annex operations against real repositories. Skipped when git-annex is
//! not installed; a `directory` special remote stands in for a server.

use crate::git_cli::{git_command, git_output, git_stdout, git_stdout_raw, run_git};
use gitcomet_core::domain::{
    CommitId, DiffArea, DiffTarget, FileStatus, FileStatusKind, RepoStatus,
};
use gitcomet_core::large_files::{AnnexAdjustMode, LargeFileCommand, LargeFileContent};
use gitcomet_core::services::{CancellationToken, ComparisonOptions, GitBackend, GitRepository};
use gitcomet_git_gix::GixBackend;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

/// Confirms an enabled special remote through GitComet, as the user does
/// before git-annex 10.20261026+ uses a remote someone else configured.
/// Older git-annex lists none to confirm.
fn verify_special_remote(repo: &Path, name: &str) {
    let opened = open(repo);
    let support = opened
        .large_file_support(&CancellationToken::new())
        .unwrap();
    if let Some(check) = support
        .annex
        .unverified_remotes
        .iter()
        .find(|check| check.name == name)
    {
        opened
            .run_large_file_command(&LargeFileCommand::AnnexVerifyRemote {
                name: name.to_string(),
                id: check.id.clone(),
            })
            .unwrap();
    }
}

fn git_annex_available() -> bool {
    git_command()
        .args(["annex", "version", "--raw"])
        .output()
        .is_ok_and(|output| output.status.success())
}

/// An initialized annex with `big.bin` and a `backup` directory remote.
/// Filesystems without symlinks use unlocked files on an adjusted branch.
fn init_annex_repo(dir: &Path) -> PathBuf {
    let repo = dir.join("repo");
    fs::create_dir_all(&repo).unwrap();
    run_git(&repo, &["init", "-q"]);
    gitcomet_core::test_support::git_fixture::append_config(
        &repo,
        &[
            ("user.name", "Test"),
            ("user.email", "test@example.com"),
            ("commit.gpgsign", "false"),
        ],
    );
    run_git(&repo, &["annex", "init", "-q", "laptop"]);
    fs::write(repo.join("big.bin"), vec![7u8; 4096]).unwrap();
    run_git(&repo, &["annex", "add", "-q", "big.bin"]);
    run_git(&repo, &["commit", "-qm", "add big.bin"]);
    let store = dir.join("store");
    fs::create_dir_all(&store).unwrap();
    run_git(
        &repo,
        &[
            "annex",
            "initremote",
            "-q",
            "backup",
            "type=directory",
            &format!("directory={}", store.display()),
            "encryption=none",
        ],
    );
    repo
}

fn open(repo: &Path) -> Arc<dyn GitRepository> {
    GixBackend.open(repo).unwrap()
}

fn run(repo: &Path, command: LargeFileCommand) -> Result<String, String> {
    open(repo)
        .run_large_file_command(&command)
        .map(|output| output.stdout)
        .map_err(|error| match error.kind() {
            gitcomet_core::error::ErrorKind::Git(failure) => {
                failure.detail().unwrap_or_default().to_string()
            }
            other => format!("{other:?}"),
        })
}

fn paths(name: &str) -> Vec<PathBuf> {
    vec![PathBuf::from(name)]
}

fn staged_row(name: &str) -> RepoStatus {
    RepoStatus {
        staged: vec![FileStatus {
            path: PathBuf::from(name),
            kind: FileStatusKind::Modified,
            conflict: None,
            submodule: None,
        }]
        .into(),
        unstaged: Vec::new().into(),
    }
}

/// CI lanes that install git-annex set `GITCOMET_REQUIRE_GIT_ANNEX=1`, so a
/// broken install fails instead of skipping every test.
macro_rules! require_annex {
    () => {
        if !git_annex_available() {
            assert!(
                std::env::var_os("GITCOMET_REQUIRE_GIT_ANNEX").is_none(),
                "GITCOMET_REQUIRE_GIT_ANNEX is set but git-annex is not installed"
            );
            eprintln!("skipping: git-annex is not installed");
            return;
        }
    };
}

#[path = "annex_bare.rs"]
mod bare;

#[test]
fn support_lists_repositories_special_remotes_and_numcopies() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    run(&repo, LargeFileCommand::AnnexNumcopies { copies: 2 }).unwrap();

    let support = open(&repo)
        .large_file_support(&CancellationToken::new())
        .unwrap();
    assert!(support.annex.initialized() && support.annex.has_annex_branch);
    assert_eq!(support.annex.numcopies, Some(2));
    let names: Vec<_> = support
        .annex
        .repositories
        .iter()
        .filter(|repo| !repo.is_builtin())
        .map(|repo| {
            (
                repo.display_name().to_string(),
                repo.here,
                repo.special_type.clone(),
            )
        })
        .collect();
    assert!(names.contains(&("laptop".into(), true, None)), "{names:?}");
    assert!(
        names.contains(&("backup".into(), false, Some("directory".into()))),
        "{names:?}"
    );
}

/// Content moves between this clone and a special remote, and git-annex's
/// numcopies check refuses a drop that would lose the last copy.
#[test]
fn copy_drop_get_and_refused_drop() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());

    let refused = run(
        &repo,
        LargeFileCommand::AnnexDrop {
            paths: paths("big.bin"),
            from: None,
            force: false,
        },
    )
    .expect_err("the only copy cannot be dropped");
    assert!(refused.contains("big.bin: unsafe"), "{refused}");
    assert!(
        refused.contains("Hint: git-annex keeps content"),
        "{refused}"
    );
    assert!(repo.join("big.bin").is_file(), "content kept");

    run(
        &repo,
        LargeFileCommand::AnnexCopy {
            paths: paths("big.bin"),
            to: "backup".into(),
        },
    )
    .unwrap();
    let key = git_stdout_raw(&repo, &["annex", "lookupkey", "big.bin"]);
    let whereis = open(&repo)
        .annex_whereis(key.trim(), &CancellationToken::new())
        .unwrap();
    let places: Vec<_> = whereis
        .copies
        .iter()
        .map(|c| c.description.as_str())
        .collect();
    assert_eq!(places.len(), 2, "{places:?}");

    run(
        &repo,
        LargeFileCommand::AnnexDrop {
            paths: paths("big.bin"),
            from: None,
            force: false,
        },
    )
    .unwrap();
    assert!(
        git_stdout(&repo, &["annex", "find", "--format=${key}", "big.bin"]).is_empty(),
        "dropped content is absent from the local store"
    );
    let files = open(&repo)
        .uncommitted_large_files_for_status(&staged_row("big.bin"), &CancellationToken::new())
        .unwrap();
    // Staged rows describe the index; a committed file is not staged, so
    // check through the unstaged path instead.
    assert!(
        files
            .staged
            .get(Path::new("big.bin"))
            .is_none_or(|s| s.in_local_store == Some(false))
    );

    run(
        &repo,
        LargeFileCommand::AnnexGet {
            paths: paths("big.bin"),
            from: Some("backup".into()),
        },
    )
    .unwrap();
    assert_eq!(fs::read(repo.join("big.bin")).unwrap(), vec![7u8; 4096]);
}

#[test]
fn unlocked_presence_comes_from_git_annex_find() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let was_locked = fs::symlink_metadata(repo.join("big.bin"))
        .unwrap()
        .file_type()
        .is_symlink();
    run(
        &repo,
        LargeFileCommand::AnnexUnlock {
            paths: paths("big.bin"),
        },
    )
    .unwrap();
    if was_locked {
        run_git(&repo, &["commit", "-qam", "unlock"]);
    }
    // Touch the index entry so it is a staged row of an unlocked pointer.
    fs::write(repo.join("other.bin"), vec![9u8; 2048]).unwrap();
    run_git(&repo, &["annex", "add", "-q", "other.bin"]);
    run(
        &repo,
        LargeFileCommand::AnnexUnlock {
            paths: paths("other.bin"),
        },
    )
    .unwrap();
    run_git(&repo, &["add", "other.bin"]);

    let files = open(&repo)
        .uncommitted_large_files_for_status(&staged_row("other.bin"), &CancellationToken::new())
        .unwrap();
    let state = &files.staged[Path::new("other.bin")];
    assert_eq!(state.in_local_store, Some(true), "{state:?}");
}

/// A historical unlocked version resolves to real content through
/// `git annex contentlocation`, so the diff compares files, not keys.
#[test]
fn unlocked_commit_diff_reads_content_from_the_annex() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    fs::write(repo.join("notes.txt"), "first version\n").unwrap();
    run_git(
        &repo,
        &[
            "-c",
            "annex.largefiles=anything",
            "annex",
            "add",
            "-q",
            "notes.txt",
        ],
    );
    run(
        &repo,
        LargeFileCommand::AnnexUnlock {
            paths: paths("notes.txt"),
        },
    )
    .unwrap();
    run_git(&repo, &["commit", "-qm", "notes"]);
    fs::write(repo.join("notes.txt"), "second version\n").unwrap();
    run_git(
        &repo,
        &["-c", "annex.largefiles=anything", "add", "notes.txt"],
    );
    run_git(&repo, &["commit", "-qm", "edit notes"]);
    let head = git_stdout(&repo, &["rev-parse", "HEAD"]);

    let diff = open(&repo)
        .diff_file_text(
            &DiffTarget::commit(CommitId(head.into()), PathBuf::from("notes.txt")),
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    let old = diff.old_large.clone().expect("old side is annexed");
    let new = diff.new_large.clone().expect("new side is annexed");
    assert_eq!(
        (old.content, new.content),
        (LargeFileContent::Available, LargeFileContent::Available)
    );
    let text = |source: Option<&gitcomet_core::domain::FileDiffTextSource>| {
        fs::read_to_string(&source.unwrap().path).unwrap()
    };
    assert_eq!(text(diff.old_source.as_ref()), "first version\n");
    assert_eq!(text(diff.new_source.as_ref()), "second version\n");
}

/// "Add to git-annex" annexes an untracked file as a staged, locked link;
/// Unlock and Lock switch it between an editable file and that link; Move
/// leaves the content only on the remote.
#[cfg(unix)]
#[test]
fn add_unlock_lock_and_move_to_a_remote() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let name = "media/new clip.bin";
    let content = vec![3u8; 2048];
    fs::create_dir_all(repo.join("media")).unwrap();
    fs::write(repo.join(name), &content).unwrap();
    let is_link = || {
        fs::symlink_metadata(repo.join(name))
            .unwrap()
            .file_type()
            .is_symlink()
    };

    run(&repo, LargeFileCommand::AnnexAdd { paths: paths(name) }).unwrap();
    assert_eq!(
        git_stdout(&repo, &["diff", "--cached", "--name-only"]),
        name
    );
    assert!(is_link(), "added locked");
    assert!(git_stdout_raw(&repo, &["annex", "find", "--in=here"]).contains(name));
    run_git(&repo, &["commit", "-qm", "add clip"]);

    run(&repo, LargeFileCommand::AnnexUnlock { paths: paths(name) }).unwrap();
    assert!(!is_link(), "unlocked files are regular files");
    assert!(
        !fs::metadata(repo.join(name))
            .unwrap()
            .permissions()
            .readonly()
    );
    assert_eq!(fs::read(repo.join(name)).unwrap(), content);

    run(&repo, LargeFileCommand::AnnexLock { paths: paths(name) }).unwrap();
    assert!(is_link(), "locked again");
    assert_eq!(fs::read(repo.join(name)).unwrap(), content);
    assert_eq!(
        git_stdout_raw(&repo, &["status", "--porcelain"]),
        "",
        "back to HEAD"
    );

    run(
        &repo,
        LargeFileCommand::AnnexMove {
            paths: paths(name),
            to: "backup".into(),
        },
    )
    .unwrap();
    assert!(!git_stdout_raw(&repo, &["annex", "find", "--in=here"]).contains(name));
    assert!(git_stdout_raw(&repo, &["annex", "find", "--in=backup"]).contains(name));
    assert!(!repo.join(name).exists(), "the link now dangles");
}

/// A hide-missing adjusted branch leaves files without local content out of
/// the checkout; leaving it brings them back.
#[cfg(unix)]
#[test]
fn hide_missing_adjusted_branch_hides_files_without_content() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let base = git_stdout(&repo, &["branch", "--show-current"]);
    fs::write(repo.join("kept.bin"), vec![5u8; 1024]).unwrap();
    run_git(&repo, &["annex", "add", "-q", "kept.bin"]);
    run_git(&repo, &["commit", "-qm", "add kept.bin"]);
    run(
        &repo,
        LargeFileCommand::AnnexMove {
            paths: paths("big.bin"),
            to: "backup".into(),
        },
    )
    .unwrap();

    run(
        &repo,
        LargeFileCommand::AnnexAdjust {
            mode: AnnexAdjustMode::HideMissing,
        },
    )
    .unwrap();
    let head = git_stdout(&repo, &["branch", "--show-current"]);
    assert_eq!(
        gitcomet_core::annex::adjusted_branch(head.as_str()),
        Some((base.as_str(), "hidemissing"))
    );
    assert!(
        fs::symlink_metadata(repo.join("big.bin")).is_err(),
        "hidden"
    );
    assert_eq!(fs::read(repo.join("kept.bin")).unwrap(), vec![5u8; 1024]);

    run(
        &repo,
        LargeFileCommand::AnnexLeaveAdjusted { base: base.clone() },
    )
    .unwrap();
    assert_eq!(git_stdout(&repo, &["branch", "--show-current"]), base);
    assert!(
        fs::symlink_metadata(repo.join("big.bin")).is_ok(),
        "the link is back, still without content"
    );
}

#[test]
fn adjust_and_leave_adjusted_branch() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let branch = git_stdout_raw(&repo, &["branch", "--show-current"]);
    let base = gitcomet_core::annex::adjusted_branch(branch.trim())
        .map_or(branch.trim(), |(base, _)| base)
        .to_string();
    run(
        &repo,
        LargeFileCommand::AnnexAdjust {
            mode: AnnexAdjustMode::Unlock,
        },
    )
    .unwrap();
    let head = git_stdout(&repo, &["branch", "--show-current"]);
    assert_eq!(
        gitcomet_core::annex::adjusted_branch(head.as_str()),
        Some((base.as_str(), "unlocked"))
    );

    // A commit made on the adjusted branch reaches the base branch only when
    // git-annex propagates it; leaving must not strand it.
    fs::write(repo.join("notes.txt"), "made while adjusted\n").unwrap();
    run_git(&repo, &["add", "notes.txt"]);
    run_git(&repo, &["commit", "-qm", "adjusted commit"]);

    run(
        &repo,
        LargeFileCommand::AnnexLeaveAdjusted { base: base.clone() },
    )
    .unwrap();
    assert_eq!(git_stdout(&repo, &["branch", "--show-current"]), base);
    assert_eq!(
        git_stdout(&repo, &["log", "-1", "--format=%s"]),
        "adjusted commit"
    );
    assert_eq!(
        fs::read_to_string(repo.join("notes.txt")).unwrap(),
        "made while adjusted\n"
    );
}

/// After a sync, HEAD of an adjusted branch is git-annex's own adjustment
/// commit. Amending it folds the change into the adjustment, which git-annex
/// never propagates to the base branch, so the amend is refused.
#[test]
fn amending_the_adjustment_commit_is_refused() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    // Initialization may already have entered an adjusted branch. Propagate
    // the fixture's own commit so HEAD is an adjustment commit in either mode.
    run_git(&repo, &["annex", "sync", "--no-commit", "--no-content"]);
    run(
        &repo,
        LargeFileCommand::AnnexAdjust {
            mode: AnnexAdjustMode::Unlock,
        },
    )
    .unwrap();
    let head = git_stdout_raw(&repo, &["rev-parse", "HEAD"]);
    fs::write(repo.join("notes.txt"), "one\n").unwrap();
    run_git(&repo, &["add", "notes.txt"]);
    let error = open(&repo)
        .commit_amend_with_outcome("rewritten")
        .expect_err("amending the adjustment commit loses the change");
    assert!(error.to_string().contains("adjusted branch"), "{error}");
    assert_eq!(git_stdout_raw(&repo, &["rev-parse", "HEAD"]), head);

    // A commit of the user's own, not yet propagated, can still be amended.
    open(&repo).commit_with_outcome("one").unwrap();
    open(&repo)
        .commit_amend_with_outcome("one, reworded")
        .unwrap();
    assert_eq!(
        git_stdout(&repo, &["log", "-1", "--format=%s"]),
        "one, reworded"
    );
}

#[test]
fn sync_never_commits_and_describe_trust_apply() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    // Settle propagation of fixture commits made on an automatic adjusted
    // branch before checking that a new uncommitted file stays uncommitted.
    run_git(&repo, &["annex", "sync", "--no-commit", "--no-content"]);
    fs::write(repo.join("draft.txt"), "uncommitted\n").unwrap();
    let before = git_stdout_raw(&repo, &["rev-parse", "HEAD"]);
    run(&repo, LargeFileCommand::AnnexSync { content: false }).unwrap();
    assert_eq!(
        git_stdout_raw(&repo, &["rev-parse", "HEAD"]),
        before,
        "sync must not commit"
    );

    run(
        &repo,
        LargeFileCommand::AnnexDescribe {
            repository: "here".into(),
            description: "work laptop".into(),
        },
    )
    .unwrap();
    run(
        &repo,
        LargeFileCommand::AnnexTrust {
            repository: "backup".into(),
            trust: gitcomet_core::large_files::AnnexTrust::Untrusted,
        },
    )
    .unwrap();
    let support = open(&repo)
        .large_file_support(&CancellationToken::new())
        .unwrap();
    let find = |name: &str| {
        support
            .annex
            .repositories
            .iter()
            .find(|repo| repo.display_name() == name)
            .cloned()
            .unwrap_or_else(|| panic!("{name} in {:?}", support.annex.repositories))
    };
    assert!(find("work laptop").here);
    assert_eq!(
        find("backup").trust,
        gitcomet_core::large_files::AnnexTrust::Untrusted
    );
}

#[test]
fn invalid_arguments_are_rejected_before_running() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    for command in [
        LargeFileCommand::AnnexCopy {
            paths: paths("big.bin"),
            to: "--force".into(),
        },
        LargeFileCommand::AnnexInitRemote {
            name: "bad name".into(),
            special_type: "directory".into(),
            params: vec![],
        },
        LargeFileCommand::AnnexInitRemote {
            name: "store".into(),
            special_type: "directory".into(),
            params: vec!["noequals".into()],
        },
        LargeFileCommand::AnnexNumcopies { copies: 0 },
    ] {
        assert!(run(&repo, command.clone()).is_err(), "{command:?}");
    }
    let _ = DiffArea::Staged;
}

/// `--json-progress` lines reach the operation that started the transfer,
/// which is what keeps a long copy visible (and alive) in the activity panel.
#[test]
fn transfers_report_progress_to_the_operation() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let (sender, receiver) = std::sync::mpsc::channel();
    let context =
        gitcomet_core::git_operation::GitOperationContext::new("annex copy", move |_, event| {
            let _ = sender.send(event);
        });
    {
        let _scope = gitcomet_core::git_operation::attach(&context);
        run(
            &repo,
            LargeFileCommand::AnnexCopy {
                paths: paths("big.bin"),
                to: "backup".into(),
            },
        )
        .unwrap();
    }
    let progress: Vec<_> = receiver
        .try_iter()
        .filter_map(|event| match event {
            gitcomet_core::git_operation::GitOperationEvent::TransferProgress(progress) => {
                Some(progress)
            }
            _ => None,
        })
        .collect();
    let last = progress.last().expect("at least one progress line");
    assert_eq!(last.direction, "annex copy");
    assert_eq!((last.bytes_done, last.bytes_total), (4096, 4096));
    assert_eq!(last.name, "big.bin");
}

/// A historical version's content comes back by key, which the current path
/// no longer names.
#[test]
fn get_by_key_restores_a_dropped_historical_version() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let key = git_stdout_raw(&repo, &["annex", "find", "--format=${key}", "big.bin"]);
    run(
        &repo,
        LargeFileCommand::AnnexCopy {
            paths: paths("big.bin"),
            to: "backup".into(),
        },
    )
    .unwrap();
    run(
        &repo,
        LargeFileCommand::AnnexDrop {
            paths: paths("big.bin"),
            from: None,
            force: false,
        },
    )
    .unwrap();
    assert!(git_stdout(&repo, &["annex", "find", "--format=${key}", "big.bin"]).is_empty());
    run(
        &repo,
        LargeFileCommand::AnnexGetKeys {
            keys: vec![key.trim().to_string()],
        },
    )
    .unwrap();
    assert_eq!(
        git_stdout(&repo, &["annex", "find", "--format=${key}", "big.bin"]),
        key.trim(),
        "the requested key is present again, including with an unlocked pointer"
    );
    assert!(
        run(
            &repo,
            LargeFileCommand::AnnexGetKeys {
                keys: vec!["not a key".into()]
            }
        )
        .is_err()
    );
}

#[test]
fn get_multiple_keys_attempts_later_keys_after_failure() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let key = git_stdout(&repo, &["annex", "lookupkey", "big.bin"]);
    run_git(&repo, &["annex", "copy", "-q", "--to=backup", "big.bin"]);
    run_git(&repo, &["annex", "drop", "-q", "big.bin"]);
    let missing = format!("SHA256E-s1--{}.bin", "0".repeat(64));
    let result = open(&repo).run_large_file_command(&LargeFileCommand::AnnexGetKeys {
        keys: vec![missing, key],
    });
    assert!(result.is_err(), "partial failure must still be reported");
    assert!(
        repo.join("big.bin").is_file(),
        "the later available key must be fetched"
    );
}

#[cfg(unix)]
#[test]
fn moved_locked_annex_content_is_found_by_key() {
    use gitcomet_core::domain::DiffPreviewTextSide;
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    // Git preserves link text when moving a directory to another depth.
    fs::create_dir(repo.join("sub")).unwrap();
    fs::write(repo.join("sub/pic.png"), b"\x89PNG\r\n\x1a\ncontent").unwrap();
    run_git(&repo, &["annex", "add", "-q", "sub/pic.png"]);
    run_git(&repo, &["commit", "-qm", "nested annex file"]);
    // A plain Git move can be committed without git-annex repairing links.
    run_git(&repo, &["config", "core.hooksPath", "no-hooks"]);
    fs::create_dir(repo.join("moved")).unwrap();
    run_git(&repo, &["mv", "sub", "moved/sub"]);
    run_git(&repo, &["commit", "-qm", "move directory"]);
    assert!(!repo.join("moved/sub/pic.png").is_file());
    let opened = open(&repo);
    let head = CommitId(git_stdout(&repo, &["rev-parse", "HEAD"]).into());
    let target = DiffTarget::commit(head.clone(), "moved/sub/pic.png".into());
    let rows = opened.commit_details(&head).unwrap().files;
    let state = rows
        .iter()
        .find(|r| r.path == Path::new("moved/sub/pic.png"))
        .unwrap()
        .large_file
        .as_ref()
        .unwrap();
    assert_eq!(state.in_local_store, Some(true));
    let status = opened
        .uncommitted_large_files_for_status(
            &staged_row("moved/sub/pic.png"),
            &CancellationToken::new(),
        )
        .unwrap();
    assert_eq!(
        status.staged[Path::new("moved/sub/pic.png")].in_local_store,
        Some(true)
    );
    let text = opened
        .diff_file_text(
            &target,
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(text.new_large.unwrap().content, LargeFileContent::Available);
    let preview = opened
        .diff_preview_text_file(
            &target,
            DiffPreviewTextSide::New,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        preview.large_file.unwrap().content,
        LargeFileContent::Available
    );
    let image = opened
        .diff_file_image(&target, &gitcomet_core::services::CancellationToken::new())
        .unwrap()
        .unwrap();
    assert_eq!(
        image.new_large.unwrap().content,
        LargeFileContent::Available
    );
    assert_eq!(
        image.new.as_deref(),
        Some(b"\x89PNG\r\n\x1a\ncontent".as_slice())
    );
}

/// Bulky stores are never walked; the watcher classifies the rest of `annex/`.
#[test]
fn watch_info_only_excludes_annex_content_and_databases() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    run_git(&repo, &["init", "-q"]);
    // Watch dirs are canonical (macOS /private/var, Windows long names).
    let repo = gitcomet_core::path_utils::canonicalize_or_original(repo);
    let info = GixBackend
        .repository_watch_info(&repo)
        .unwrap()
        .expect("watch info");
    for file in [
        "annex/restage.log",
        "annex/journal/uuid.log",
        "annex/daemon.pid",
    ] {
        assert!(
            !info
                .cache_dirs
                .iter()
                .any(|dir| repo.join(".git").join(file).starts_with(dir)),
            "{file}"
        );
    }
    for file in [
        "annex/objects/key",
        "annex/keysdb/db-wal",
        "annex/transfer/upload",
    ] {
        assert!(
            info.cache_dirs
                .iter()
                .any(|dir| repo.join(".git").join(file).starts_with(dir)),
            "{file}"
        );
    }
}

/// Status refreshes run constantly, so they must never start git-annex: its
/// clean filter hashes whole files and writes the keys database. Stale
/// unlocked files (content present, index stat data old) are exactly what
/// an interrupted `get` leaves behind.
#[cfg(unix)]
#[test]
fn status_and_line_stats_never_start_the_annex_filter() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    run(
        &repo,
        LargeFileCommand::AnnexUnlock {
            paths: paths("big.bin"),
        },
    )
    .unwrap();
    fs::write(repo.join("notes.txt"), "before\n").unwrap();
    run_git(
        &repo,
        &["-c", "annex.largefiles=nothing", "add", "notes.txt"],
    );
    run_git(&repo, &["commit", "-qam", "unlock"]);
    fs::write(repo.join("notes.txt"), "after\nextra\n").unwrap();
    // Same size, new mtime: Git would have to hash the file to know.
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    fs::File::options()
        .write(true)
        .open(repo.join("big.bin"))
        .unwrap()
        .set_modified(later)
        .unwrap();
    let log = dir.path().join("filter-launches.log");
    let wrapper = format!(
        "sh -c 'echo launch >> {}; exec git-annex filter-process'",
        log.display()
    );
    run_git(&repo, &["config", "filter.annex.process", &wrapper]);

    let opened = open(&repo);
    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    assert!(!log.exists(), "status started git-annex");
    assert_eq!(
        status.unstaged.len(),
        2,
        "the stale file reads as modified until restaged"
    );
    let stats = opened
        .uncommitted_line_stats_for_status(&status, &CancellationToken::new())
        .unwrap();
    assert!(!log.exists(), "line stats started git-annex");
    let notes = stats.unstaged[Path::new("notes.txt")];
    assert_eq!((notes.additions, notes.deletions), (Some(2), Some(1)));
}

/// An unlock can write the content and the index within the same second.
/// Use fixed times so the test is independent of the speed of git-annex.
#[cfg(unix)]
#[test]
fn recently_unlocked_content_is_clean_but_same_size_edits_are_visible() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let file = repo.join("recent.dat");
    let index = repo.join(".git/index");
    let set_time = |path: &Path, nanos| {
        let time = filetime::FileTime::from_unix_time(1_700_000_000, nanos);
        fs::File::open(path)
            .unwrap()
            .set_modified(time.into())
            .unwrap();
    };
    fs::write(&file, [1u8; 8192]).unwrap();
    set_time(&file, 100_000_000);
    run_git(&repo, &["annex", "add", "-q", "recent.dat"]);
    run_git(&repo, &["annex", "unlock", "-q", "recent.dat"]);
    set_time(&index, 500_000_000);
    run_git(
        &repo,
        &[
            "config",
            "filter.annex.process",
            "echo ran > .git/filter-ran; exit 1",
        ],
    );
    let original = fs::read(&index).unwrap();
    let opened = open(&repo);
    let token = CancellationToken::new();
    let status = opened.status(&token).unwrap();
    assert_eq!(status.staged[0].path, Path::new("recent.dat"));
    assert!(status.unstaged.is_empty(), "{status:?}");
    assert!(opened.worktree_status(&token).unwrap().is_empty());

    fs::write(&file, [2u8; 8192]).unwrap();
    set_time(&file, 800_000_000);
    let changes = opened.worktree_status(&token).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path, Path::new("recent.dat"));
    assert_eq!(changes[0].kind, FileStatusKind::Modified);
    assert_eq!(opened.status(&token).unwrap().unstaged.as_ref(), &changes);
    assert_eq!(fs::read(&index).unwrap(), original);
    assert!(!repo.join(".git/filter-ran").exists());
}

#[cfg(unix)]
#[test]
fn truncation_after_a_racy_annex_edit_shows_an_empty_worktree_side() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let name = "recent.dat";
    let file = repo.join(name);
    let index = repo.join(".git/index");
    let set_time = |path: &Path, seconds| {
        let time = filetime::FileTime::from_unix_time(seconds, 0);
        fs::File::open(path)
            .unwrap()
            .set_modified(time.into())
            .unwrap();
    };
    let contents = "first\n".repeat(4096);
    fs::write(&file, &contents).unwrap();
    set_time(&file, 1_700_000_001);
    run_git(&repo, &["annex", "add", "-q", name]);
    run_git(&repo, &["annex", "unlock", "-q", name]);
    run_git(&repo, &["commit", "-qm", "unlocked"]);
    run_git(&repo, &["config", "core.trustctime", "false"]);
    run_git(&repo, &["config", "core.checkStat", "minimal"]);
    // Smudge the stat size by staging another file after a racy edit.
    set_time(&index, 1_700_000_000);
    fs::write(&file, "other\n".repeat(4096)).unwrap();
    set_time(&file, 1_700_000_001);
    fs::write(repo.join("another"), "new").unwrap();
    run_git(
        &repo,
        &[
            "-c",
            "filter.annex.process=",
            "-c",
            "filter.annex.clean=",
            "add",
            "another",
        ],
    );
    let disk = gix::open(&repo).unwrap().open_index().unwrap();
    assert_eq!(disk.entry_by_path(name.into()).unwrap().stat.size, 0);
    let original = fs::read(&index).unwrap();
    fs::write(&file, "").unwrap();
    set_time(&file, 1_700_000_001);
    let opened = open(&repo);
    let token = CancellationToken::new();
    let target = DiffTarget::working_tree(name.into(), DiffArea::Unstaged);
    let diff = opened
        .diff_file_text(&target, None, &token)
        .unwrap()
        .unwrap();
    assert_eq!(
        fs::read_to_string(diff.old_source.unwrap().path).unwrap(),
        contents
    );
    assert_eq!(
        fs::metadata(diff.new_source.unwrap().path).unwrap().len(),
        0
    );
    assert!(
        diff.new_large.is_none(),
        "a truncated file no longer has the indexed key"
    );
    let changes = opened.worktree_status(&token).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path, Path::new(name));
    assert_eq!(changes[0].kind, FileStatusKind::Modified);
    assert_eq!(fs::read(&index).unwrap(), original);
}

#[cfg(unix)]
#[test]
fn empty_annex_content_is_clean_only_for_an_empty_key() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let name = "empty.dat";
    let file = repo.join(name);
    fs::write(&file, "").unwrap();
    run_git(&repo, &["annex", "add", "--force", "-q", name]);
    run_git(&repo, &["annex", "unlock", "-q", name]);
    run_git(&repo, &["commit", "-qm", "empty"]);
    assert!(git_stdout_raw(&repo, &["show", ":empty.dat"]).contains("-s0--"));
    run_git(
        &repo,
        &[
            "config",
            "filter.annex.process",
            "echo ran > .git/filter-ran; exit 1",
        ],
    );
    let original = fs::read(repo.join(".git/index")).unwrap();
    let opened = open(&repo);
    let token = CancellationToken::new();
    let status = || opened.worktree_status(&token).unwrap();
    fs::write(&file, "edited").unwrap();
    assert_eq!(status()[0].path, Path::new(name));
    fs::write(&file, "").unwrap();
    fs::File::open(&file)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH)
        .unwrap();
    assert!(status().is_empty());
    assert!(opened.status(&token).unwrap().unstaged.is_empty());
    // Disabling the filter should expose the difference from the pointer.
    fs::write(repo.join(".git/info/attributes"), "empty.dat -filter\n").unwrap();
    assert_eq!(status()[0].path, Path::new(name));
    assert_eq!(fs::read(repo.join(".git/index")).unwrap(), original);
    assert!(!repo.join(".git/filter-ran").exists());
}

/// What an interrupted `get` leaves: content in place, Git's index stat data
/// stale, and the path queued in `restage.log`. A locked index makes git-annex
/// defer its restage exactly as a killed command does.
#[cfg(unix)]
fn make_stale_unlocked_file(repo: &Path) {
    run(
        repo,
        LargeFileCommand::AnnexUnlock {
            paths: paths("big.bin"),
        },
    )
    .unwrap();
    run_git(repo, &["commit", "-qam", "unlock"]);
    run_git(repo, &["annex", "copy", "-q", "--to", "backup", "big.bin"]);
    run_git(repo, &["annex", "drop", "-q", "big.bin"]);
    fs::write(repo.join(".git/index.lock"), "").unwrap();
    run_git(repo, &["annex", "get", "-q", "big.bin"]);
    fs::remove_file(repo.join(".git/index.lock")).unwrap();
    assert_eq!(fs::metadata(repo.join("big.bin")).unwrap().len(), 4096);
}

#[cfg(unix)]
fn modified_rows(repo: &Path) -> usize {
    open(repo)
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap()
        .unstaged
        .len()
}

#[cfg(unix)]
#[test]
fn unlocked_add_refreshes_only_the_selected_literal_paths() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    run_git(&repo, &["config", "annex.addunlocked", "true"]);
    let name = "[a].dat";
    fs::write(repo.join("a.dat"), [1u8; 4096]).unwrap();
    run_git(&repo, &["annex", "add", "-q", "--", "a.dat"]);
    let sibling = || git_stdout_raw(&repo, &["ls-files", "--debug", "--", "a.dat"]);
    let before = sibling();
    fs::write(repo.join(name), [2u8; 4096]).unwrap();
    fs::create_dir(repo.join("nested")).unwrap();
    let child = "nested/with spaces.dat";
    fs::write(repo.join(child), [3u8; 4096]).unwrap();
    let opened = open(&repo);
    let token = CancellationToken::new();
    opened
        .run_large_file_command(&LargeFileCommand::AnnexAdd {
            paths: vec![name.into(), "./nested".into()],
        })
        .unwrap();
    assert_eq!(sibling(), before);
    let status = opened.status(&token).unwrap();
    for path in [Path::new(name), Path::new(child)] {
        assert!(!repo.join(path).is_symlink());
        assert!(
            status.staged.iter().any(|entry| entry.path == path),
            "{status:?}"
        );
        assert!(
            !status.unstaged.iter().any(|entry| entry.path == path),
            "{status:?}"
        );
    }

    fs::write(repo.join(name), [4u8; 4096]).unwrap();
    assert!(
        opened
            .worktree_status(&token)
            .unwrap()
            .iter()
            .any(|entry| entry.path == Path::new(name))
    );
}

#[cfg(unix)]
#[test]
fn refresh_handles_external_unlocked_adds_without_staging_later_edits() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    run_git(&repo, &["config", "annex.addunlocked", "true"]);
    for name in ["unchanged.dat", "edited.dat"] {
        fs::write(repo.join(name), [1u8; 4096]).unwrap();
        run_git(&repo, &["annex", "add", "-q", "--", name]);
    }
    // Reproduce an index written with no stat data, even on an annex
    // version that refreshes it automatically.
    for name in ["unchanged.dat", "edited.dat"] {
        let id = git_stdout(&repo, &["rev-parse", &format!(":{name}")]);
        run_git(&repo, &["update-index", "--cacheinfo", "100644", &id, name]);
    }
    fs::write(repo.join("edited.dat"), [2u8; 4096]).unwrap();
    let before = git_stdout_raw(&repo, &["ls-files", "--stage"]);
    let opened = open(&repo);
    let token = CancellationToken::new();
    opened
        .run_large_file_command(&LargeFileCommand::AnnexRestage)
        .unwrap();
    let unstaged = opened.worktree_status(&token).unwrap();
    assert_eq!(unstaged.len(), 1, "{unstaged:?}");
    assert_eq!(unstaged[0].path, Path::new("edited.dat"));
    assert_eq!(git_stdout_raw(&repo, &["ls-files", "--stage"]), before);
    assert_eq!(fs::read(repo.join("edited.dat")).unwrap(), [2u8; 4096]);
}

#[cfg(unix)]
#[test]
fn refresh_restages_files_left_stale_by_an_interrupted_command() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    make_stale_unlocked_file(&repo);
    let support = open(&repo)
        .large_file_support(&CancellationToken::new())
        .unwrap();
    assert!(support.annex.restage_pending);
    assert_eq!(modified_rows(&repo), 1, "stale file reads as modified");

    run(&repo, LargeFileCommand::AnnexRestage).unwrap();
    assert_eq!(modified_rows(&repo), 0, "restage refreshes Git's index");
    assert!(
        !open(&repo)
            .large_file_support(&CancellationToken::new())
            .unwrap()
            .annex
            .restage_pending
    );
}

/// git-annex restages at the end of a command; a failed or cancelled one
/// can skip it, so GitComet restages after those unsuccessful commands.
#[cfg(unix)]
#[test]
fn failed_annex_commands_still_restage() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    make_stale_unlocked_file(&repo);
    let failed = run(
        &repo,
        LargeFileCommand::AnnexCopy {
            paths: paths("big.bin"),
            to: "no-such-remote".into(),
        },
    );
    let failed = failed.expect_err("a missing remote fails the command");
    assert!(failed.contains("no-such-remote"), "{failed}");
    assert_eq!(modified_rows(&repo), 0, "restage still ran");
}

/// A clone that has not enabled a special remote has no config for it; the
/// type still comes from the git-annex branch's remote.log.
#[test]
fn special_remote_types_come_from_the_annex_branch() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    fs::write(repo.join("extra.bin"), "extra version\n").unwrap();
    run_git(&repo, &["annex", "add", "extra.bin"]);
    run_git(&repo, &["commit", "-qm", "extra file"]);
    let clone = dir.path().join("clone");
    run_git(
        dir.path(),
        &[
            "clone",
            "-q",
            repo.to_str().unwrap(),
            clone.to_str().unwrap(),
        ],
    );
    for (key, value) in [("user.name", "Test"), ("user.email", "test@example.com")] {
        run_git(&clone, &["config", key, value]);
    }
    let opened = open(&clone);
    let fresh = opened
        .large_file_support(&CancellationToken::new())
        .unwrap();
    assert!(
        fresh.annex.in_use(),
        "remote-tracking git-annex identifies fresh clones"
    );
    assert!(fresh.annex.has_annex_branch);
    assert!(!fresh.annex.initialized());
    assert!(!fresh.annex.has_annex_dir);
    let head = CommitId(git_stdout(&clone, &["rev-parse", "HEAD"]).into());
    let parent = CommitId(git_stdout(&clone, &["rev-parse", "HEAD^"]).into());
    for rows in [
        opened.commit_details(&head).unwrap().files,
        opened
            .compare_files(
                &parent,
                Some(&head),
                &ComparisonOptions::direct(),
                &CancellationToken::new(),
            )
            .unwrap()
            .files,
    ] {
        let state = rows
            .iter()
            .find(|row| row.path == Path::new("extra.bin"))
            .unwrap()
            .large_file
            .as_ref()
            .expect("remote annex branch enables committed pointer scans");
        assert!(matches!(
            state.pointer,
            gitcomet_core::large_files::LargeFilePointer::Annex(_)
        ));
        assert_eq!(state.in_local_store, Some(false));
    }
    opened
        .run_large_file_command(&LargeFileCommand::AnnexInit)
        .unwrap();

    let support = opened
        .large_file_support(&CancellationToken::new())
        .unwrap();
    assert!(
        support.annex.uuid.is_some(),
        "initialization is visible on the existing handle"
    );
    let backup = support
        .annex
        .repositories
        .iter()
        .find(|repo| repo.special_name.as_deref() == Some("backup"))
        .expect("the special remote is listed");
    assert_eq!(backup.remote_name, None, "not enabled in this clone");
    assert_eq!(backup.special_type.as_deref(), Some("directory"));
    // A directory remote's path is local, so enabling asks for it again.
    let enable = |params: Vec<String>| {
        run(
            &clone,
            LargeFileCommand::AnnexEnableRemote {
                name: "backup".into(),
                params,
            },
        )
    };
    assert!(enable(Vec::new()).unwrap_err().contains("directory="));
    enable(vec![format!(
        "directory={}",
        dir.path().join("store").display()
    )])
    .unwrap();
    let enabled = opened
        .large_file_support(&CancellationToken::new())
        .unwrap();
    assert!(enabled.annex.repositories.iter().any(|repo| {
        repo.remote_name.as_deref() == Some("backup")
            && repo.special_type.as_deref() == Some("directory")
    }));
    let origin = support
        .annex
        .repositories
        .iter()
        .find(|repo| repo.description.contains("laptop"))
        .expect("the origin clone is listed");
    assert_eq!(origin.special_type, None, "a git repository has no type");
}

#[test]
fn unused_lists_old_versions_and_drop_unused_honours_numcopies() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let unused = || open(&repo).annex_unused(&CancellationToken::new()).unwrap();
    assert!(unused().entries.is_empty());

    run_git(&repo, &["annex", "unlock", "-q", "big.bin"]);
    fs::write(repo.join("big.bin"), vec![8u8; 100]).unwrap();
    run_git(&repo, &["annex", "add", "-q", "big.bin"]);
    run_git(&repo, &["commit", "-qm", "new big.bin"]);
    let listed = unused();
    assert_eq!(listed.entries.len(), 1, "{listed:?}");
    assert_eq!(
        listed.entries[0].kind,
        gitcomet_core::large_files::AnnexUnusedKind::Unused
    );
    assert_eq!(listed.known_bytes(), 4096);

    let refused = run(
        &repo,
        LargeFileCommand::AnnexDropUnused {
            unused: listed.clone().into(),
            force: false,
        },
    )
    .unwrap_err();
    assert!(refused.contains("Could not verify"), "{refused}");
    assert_eq!(
        unused().entries.len(),
        1,
        "a refused drop keeps the content"
    );

    run_git(
        &repo,
        &["annex", "copy", "-q", "--unused", "--to", "backup"],
    );
    run(
        &repo,
        LargeFileCommand::AnnexDropUnused {
            unused: listed.into(),
            force: false,
        },
    )
    .unwrap();
    assert!(unused().entries.is_empty());
}

#[test]
fn unused_drop_refuses_a_listing_that_changed_after_confirmation() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let replace = |byte| {
        run_git(&repo, &["annex", "unlock", "-q", "big.bin"]);
        fs::write(repo.join("big.bin"), vec![byte; 100]).unwrap();
        run_git(&repo, &["annex", "add", "-q", "big.bin"]);
        run_git(&repo, &["commit", "-qm", "replace big.bin"]);
    };
    replace(8);
    let listed = open(&repo).annex_unused(&CancellationToken::new()).unwrap();
    assert_eq!(listed.entries.len(), 1);
    replace(9);
    let result = run(
        &repo,
        LargeFileCommand::AnnexDropUnused {
            unused: listed.into(),
            force: true,
        },
    );
    assert!(
        result.is_err(),
        "a stale confirmation must not drop newly unused content"
    );
    let remaining = open(&repo).annex_unused(&CancellationToken::new()).unwrap();
    assert_eq!(
        remaining.entries.len(),
        2,
        "both unseen and confirmed content survive"
    );
}

#[test]
fn describe_accepts_a_leading_dash() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    run(
        &repo,
        LargeFileCommand::AnnexDescribe {
            repository: "here".into(),
            description: "-old laptop".into(),
        },
    )
    .unwrap();
    let support = open(&repo)
        .large_file_support(&CancellationToken::new())
        .unwrap();
    assert!(
        support
            .annex
            .repositories
            .iter()
            .any(|r| r.description == "-old laptop")
    );
}

#[test]
fn assistant_counts_as_running_only_while_its_process_lives() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let running = || {
        open(&repo)
            .large_file_support(&CancellationToken::new())
            .unwrap()
            .annex
            .assistant_running
    };
    assert!(!running());
    let pid_file = repo.join(".git/annex/daemon.pid");
    fs::write(&pid_file, format!("{}\n", std::process::id())).unwrap();
    #[cfg(windows)]
    let held_lock = {
        use std::os::windows::fs::OpenOptionsExt as _;

        // Windows git-annex tests the assistant's held lock, not its MSYS PID.
        fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .read(true)
            .write(true)
            .share_mode(0)
            .open(repo.join(format!(".git/annex/daemon.pid.{}.lck", std::process::id())))
            .unwrap()
    };
    assert!(running());
    #[cfg(windows)]
    {
        drop(held_lock);
        assert!(
            !running(),
            "a stale PID without the held lock is not running"
        );
    }
    if cfg!(unix) {
        // Left behind by a killed assistant.
        let mut child = Command::new("true").spawn().unwrap();
        let dead = child.id();
        child.wait().unwrap();
        fs::write(&pid_file, format!("{dead}\n")).unwrap();
        assert!(!running());
    }
}

/// git-annex merges fetched `git-annex` branches whenever it reads the branch,
/// rewriting refs, its index and `.git/config`. The support summary loads in
/// the background, so it must read without merging; a command the user starts
/// is where that merge belongs.
#[test]
fn support_load_never_merges_fetched_annex_branches() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let origin = dir.path().join("origin.git");
    run_git(
        dir.path(),
        &["init", "-q", "--bare", origin.to_str().unwrap()],
    );
    run_git(
        &repo,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    run_git(&repo, &["annex", "sync", "-q", "--no-content", "origin"]);

    let other = dir.path().join("other");
    run_git(
        dir.path(),
        &[
            "clone",
            "-q",
            origin.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    for (key, value) in [("user.name", "Other"), ("user.email", "other@example.com")] {
        run_git(&other, &["config", key, value]);
    }
    run_git(&other, &["annex", "init", "-q", "other"]);
    run_git(&other, &["annex", "sync", "-q", "--no-content", "origin"]);
    run_git(&repo, &["fetch", "-q", "origin"]);

    let head_before = git_stdout_raw(&repo, &["rev-parse", "refs/heads/git-annex"]);
    assert_ne!(
        head_before,
        git_stdout_raw(&repo, &["rev-parse", "refs/remotes/origin/git-annex"]),
        "fixture: origin's git-annex branch has news"
    );
    let config_before = fs::read(repo.join(".git/config")).unwrap();
    open(&repo)
        .large_file_support(&CancellationToken::new())
        .unwrap();
    assert_eq!(
        git_stdout_raw(&repo, &["rev-parse", "refs/heads/git-annex"]),
        head_before,
        "a background read merged the fetched git-annex branch"
    );
    assert_eq!(fs::read(repo.join(".git/config")).unwrap(), config_before);
}

/// The support summary is a background read, so it must not take credentials
/// staged for a command the user is retrying (git-annex reaches remotes
/// through Git's credentials).
#[test]
fn support_load_does_not_consume_credentials_staged_for_a_command() {
    use gitcomet_core::auth::{
        GitAuthKind, ScopedStagedGitAuth, StagedGitAuth, take_staged_git_auth,
    };
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let opened = open(&repo);
    let _auth = ScopedStagedGitAuth::stage(StagedGitAuth {
        challenge: None,
        kind: GitAuthKind::UsernamePassword,
        username: Some("alice".into()),
        secret: "test-token".into(),
    });
    opened
        .large_file_support(&CancellationToken::new())
        .unwrap();
    let pending = take_staged_git_auth()
        .expect("the support probe must leave the retried command's credentials staged");
    assert_eq!(pending.username.as_deref(), Some("alice"));
}

/// Every progress event becomes a store message and a repaint. git-annex
/// prints one per file at least, hundreds a second for small files, so the
/// reader forwards at most one per interval (and always the last).
#[test]
fn transfer_progress_is_coalesced_for_many_small_files() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let names: Vec<PathBuf> = (0..80)
        .map(|i| {
            let name = PathBuf::from(format!("small/f{i}.bin"));
            fs::create_dir_all(repo.join("small")).unwrap();
            fs::write(repo.join(&name), format!("small file {i}\n").repeat(100)).unwrap();
            name
        })
        .collect();
    run_git(&repo, &["annex", "add", "-q", "small"]);
    run_git(&repo, &["commit", "-qm", "small files"]);
    run(
        &repo,
        LargeFileCommand::AnnexCopy {
            paths: vec![PathBuf::from("small")],
            to: "backup".into(),
        },
    )
    .unwrap();
    run_git(&repo, &["annex", "drop", "-q", "small"]);

    let (sender, receiver) = std::sync::mpsc::channel();
    let context =
        gitcomet_core::git_operation::GitOperationContext::new("annex get", move |_, event| {
            let _ = sender.send(event);
        });
    let started = std::time::Instant::now();
    {
        let _scope = gitcomet_core::git_operation::attach(&context);
        run(
            &repo,
            LargeFileCommand::AnnexGet {
                paths: vec![PathBuf::from("small")],
                from: None,
            },
        )
        .unwrap();
    }
    let elapsed = started.elapsed();
    let progress: Vec<_> = receiver
        .try_iter()
        .filter_map(|event| match event {
            gitcomet_core::git_operation::GitOperationEvent::TransferProgress(progress) => {
                Some(progress)
            }
            _ => None,
        })
        .collect();
    // One per 100 ms, plus the final one.
    let budget = (elapsed.as_millis() / 100) as usize + 2;
    assert!(
        progress.len() <= budget,
        "{} progress events for {} files in {elapsed:?} (budget {budget})",
        progress.len(),
        names.len()
    );
    let last = progress.last().expect("the final progress still arrives");
    assert_eq!(last.bytes_done, last.bytes_total);
}

#[cfg(unix)]
/// Runs `name` again in a child process with `env` set, returning true in the
/// child. PATH and the silence deadline are process-wide, so tests that change
/// them must not share a process with the others.
fn in_child(name: &str, env: &[(&str, std::ffi::OsString)]) -> bool {
    gitcomet_core::test_support::child_test::in_child(
        "GITCOMET_ANNEX_TEST_CHILD",
        module_path!(),
        name,
        |command| {
            for (key, value) in env {
                command.env(key, value);
            }
        },
    )
}

#[cfg(unix)]
/// PATH with `dir` in front, so its programs shadow installed ones.
fn path_with(dir: &Path) -> std::ffi::OsString {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = vec![dir.to_path_buf()];
    dirs.extend(std::env::split_paths(&path));
    std::env::join_paths(dirs).unwrap()
}

#[cfg(unix)]
/// A `git-annex` that logs each call as `cwd<TAB>args` and, like git-annex
/// before 10.20230626, has no `pull` or `push`. Returns its directory.
fn old_git_annex_shim(root: &Path) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let real = std::env::split_paths(&path)
        .map(|dir| dir.join("git-annex"))
        .find(|candidate| candidate.is_file())?;
    let dir = root.join("shim");
    fs::create_dir_all(&dir).unwrap();
    let script = format!(
        "#!/bin/sh\n\
         printf '%s\\t%s\\n' \"$PWD\" \"$*\" >> '{log}'\n\
         for arg in \"$@\"; do case \"$arg\" in -*) ;; *) sub=\"$arg\"; break ;; esac; done\n\
         case \"$sub\" in pull|push)\n\
           printf \"Invalid argument \\`%s'\\n\\nUsage: git-annex COMMAND\\n\" \"$sub\" >&2; exit 1 ;;\n\
         esac\n\
         exec '{real}' \"$@\"\n",
        log = dir.join("calls.log").display(),
        real = real.display(),
    );
    gitcomet_core::test_support::script::write_executable(&dir.join("git-annex"), &script);
    Some(dir)
}

#[cfg(unix)]
/// Shim calls made with `repo` as the working directory.
fn shim_calls(shim: &Path, repo: &Path) -> Vec<String> {
    let repo = fs::canonicalize(repo).unwrap();
    fs::read_to_string(shim.join("calls.log"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .filter(|(cwd, _)| fs::canonicalize(cwd).is_ok_and(|cwd| cwd == repo))
        .map(|(_, args)| args.to_string())
        .collect()
}

/// A new scratch root, shared by the parent and its child. git-annex protects
/// its objects from removal, so a name an earlier run also used can still hold
/// part of that run's repository.
#[cfg(unix)]
fn child_root(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("gitcomet-{name}-"))
        .tempdir()
        .unwrap()
}

/// Ubuntu 22.04 and Debian 11 ship git-annex 8.x, which has `sync` but not
/// the one-way `pull` and `push` split out in 10.20230626.
#[cfg(unix)]
#[test]
fn annex_pull_and_push_fall_back_to_one_way_sync_on_older_git_annex() {
    require_annex!();
    const NAME: &str = "annex_pull_and_push_fall_back_to_one_way_sync_on_older_git_annex";
    let root = match std::env::var_os("GITCOMET_ANNEX_TEST_ROOT") {
        Some(root) => PathBuf::from(root),
        None => {
            let root = child_root("old-annex");
            let shim = old_git_annex_shim(root.path()).expect("git-annex on PATH");
            let passed = in_child(
                NAME,
                &[
                    ("PATH", path_with(&shim)),
                    ("GITCOMET_ANNEX_TEST_ROOT", root.path().into()),
                ],
            );
            if !passed {
                return;
            }
            unreachable!("the parent never runs the body")
        }
    };
    let repo = init_annex_repo(&root);
    let opened = open(&repo);
    for (command, direction) in [
        (LargeFileCommand::AnnexPull { content: false }, "--no-push"),
        (LargeFileCommand::AnnexPush { content: true }, "--no-pull"),
    ] {
        opened
            .run_large_file_command(&command)
            .unwrap_or_else(|e| panic!("{command:?}: {e}"));
        let calls = shim_calls(&root.join("shim"), &repo);
        assert!(
            calls
                .iter()
                .any(|call| call.contains("sync") && call.contains(direction)),
            "{command:?} must fall back to a one-way sync: {calls:?}"
        );
    }
}

/// Status and its per-row large-file state are background reads that run on
/// every refresh; they must never start git-annex, even for unlocked rows.
#[cfg(unix)]
#[test]
fn status_rows_never_run_git_annex() {
    require_annex!();
    const NAME: &str = "status_rows_never_run_git_annex";
    let root = match std::env::var_os("GITCOMET_ANNEX_TEST_ROOT") {
        Some(root) => PathBuf::from(root),
        None => {
            let root = child_root("status-no-annex");
            let shim = old_git_annex_shim(root.path()).expect("git-annex on PATH");
            let passed = in_child(
                NAME,
                &[
                    ("PATH", path_with(&shim)),
                    ("GITCOMET_ANNEX_TEST_ROOT", root.path().into()),
                ],
            );
            if !passed {
                return;
            }
            unreachable!("the parent never runs the body")
        }
    };
    let repo = init_annex_repo(&root);
    run_git(&repo, &["annex", "unlock", "big.bin"]);
    fs::write(repo.join("other.bin"), vec![9u8; 2048]).unwrap();
    run_git(&repo, &["annex", "add", "-q", "other.bin"]);
    run_git(&repo, &["annex", "unlock", "other.bin"]);
    let shim = root.join("shim");
    let before = shim_calls(&shim, &repo).len();

    let opened = open(&repo);
    let status = opened
        .status(&gitcomet_core::services::CancellationToken::new())
        .unwrap();
    let files = opened
        .uncommitted_large_files_for_status(&status, &CancellationToken::new())
        .unwrap();
    assert_eq!(
        files.staged[Path::new("other.bin")].in_local_store,
        Some(true)
    );
    opened
        .uncommitted_line_stats_for_status(&status, &CancellationToken::new())
        .unwrap();
    let calls = shim_calls(&shim, &repo);
    assert!(
        calls.len() == before,
        "status ran git-annex: {:?}",
        &calls[before..]
    );
}

#[cfg(unix)]
/// A minimal external special remote that stores keys in `directory=` and
/// takes `@SECS@` seconds per transfer, printing nothing meanwhile.
const SLOW_REMOTE: &str = r#"#!/bin/sh
dir=""
echo VERSION 1
while IFS= read -r line; do
  set -- $line
  case "$1" in
    INITREMOTE) echo INITREMOTE-SUCCESS ;;
    PREPARE)
      echo "GETCONFIG directory"
      IFS= read -r reply
      dir="${reply#VALUE }"
      echo PREPARE-SUCCESS ;;
    TRANSFER)
      op="$2"; key="$3"; file="${line#TRANSFER $op $key }"
      sleep @SECS@
      if [ "$op" = STORE ]; then cp "$file" "$dir/$key"; else cp "$dir/$key" "$file"; fi
      echo "TRANSFER-SUCCESS $op $key" ;;
    CHECKPRESENT)
      if [ -e "$dir/$2" ]; then echo "CHECKPRESENT-SUCCESS $2"; else echo "CHECKPRESENT-FAILURE $2"; fi ;;
    REMOVE) rm -f "$dir/$2"; echo "REMOVE-SUCCESS $2" ;;
    *) echo UNSUPPORTED-REQUEST ;;
  esac
done
"#;

/// git-annex prints nothing while one file moves (no terminal, and `sync`,
/// `pull` and `push` have no JSON progress), so a long transfer must not be
/// ended by the silence deadline; cancelling it is the user's call.
#[cfg(unix)]
#[test]
fn a_silent_content_transfer_outlives_the_silence_deadline() {
    require_annex!();
    const NAME: &str = "a_silent_content_transfer_outlives_the_silence_deadline";
    let root = match std::env::var_os("GITCOMET_ANNEX_TEST_ROOT") {
        Some(root) => PathBuf::from(root),
        None => {
            let root = child_root("silent-transfer");
            let bin = root.path().join("bin");
            fs::create_dir_all(&bin).unwrap();
            gitcomet_core::test_support::script::write_executable(
                &bin.join("git-annex-remote-slowtest"),
                &SLOW_REMOTE.replace("@SECS@", "2"),
            );
            let passed = in_child(
                NAME,
                &[
                    ("PATH", path_with(&bin)),
                    ("GITCOMET_GIT_COMMAND_TIMEOUT_SECS", "1".into()),
                    ("GITCOMET_ANNEX_TEST_ROOT", root.path().into()),
                ],
            );
            if !passed {
                return;
            }
            unreachable!("the parent never runs the body")
        }
    };
    let repo = init_annex_repo(&root);
    run_git(
        &repo,
        &[
            "annex",
            "initremote",
            "-q",
            "slow",
            "type=external",
            "externaltype=slowtest",
            "encryption=none",
            &format!("directory={}", root.join("slow-store").display()),
        ],
    );
    fs::create_dir_all(root.join("slow-store")).unwrap();
    open(&repo)
        .run_large_file_command(&LargeFileCommand::AnnexCopy {
            paths: paths("big.bin"),
            to: "slow".into(),
        })
        .map(|_| ())
        .unwrap_or_else(|e| panic!("copy with JSON progress was cut off: {e}"));
    run_git(&repo, &["annex", "drop", "-q", "--from", "slow", "big.bin"]);
    open(&repo)
        .run_large_file_command(&LargeFileCommand::AnnexPush { content: true })
        .unwrap_or_else(|e| panic!("push --content was cut off: {e}"));
    let whereis = git_stdout_raw(&repo, &["annex", "whereis", "big.bin"]);
    assert!(whereis.contains("slow"), "{whereis}");
}

/// The summary reads git-annex's logs instead of running `git annex info`, so
/// it must list what `info` lists: same repositories, descriptions and trust.
#[test]
fn repositories_read_from_logs_match_git_annex_info() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let origin = dir.path().join("origin.git");
    run_git(
        dir.path(),
        &["init", "-q", "--bare", origin.to_str().unwrap()],
    );
    run_git(&origin, &["annex", "init", "-q", "shared store"]);
    run_git(
        &repo,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    run_git(&repo, &["annex", "sync", "-q", "--no-content", "origin"]);
    run_git(&repo, &["annex", "untrust", "-q", "backup"]);
    run_git(&repo, &["annex", "trust", "-q", "--force", "origin"]);
    run_git(&repo, &["annex", "describe", "-q", "here", "my laptop"]);
    run_git(&repo, &["annex", "dead", "-q", "web"]);
    run(&repo, LargeFileCommand::AnnexNumcopies { copies: 3 }).unwrap();

    let support = open(&repo)
        .large_file_support(&CancellationToken::new())
        .unwrap();
    let ours: Vec<_> = support
        .annex
        .repositories
        .iter()
        .map(|repo| {
            (
                repo.uuid.clone(),
                repo.display_description(),
                repo.trust.label().to_string(),
                repo.here,
            )
        })
        .collect();
    let info: serde_json::Value = serde_json::from_str(&git_stdout_raw(
        &repo,
        &["annex", "info", "--fast", "--json"],
    ))
    .unwrap();
    let mut theirs = Vec::new();
    for trust in ["trusted", "semitrusted", "untrusted"] {
        for entry in info[format!("{trust} repositories")].as_array().unwrap() {
            theirs.push((
                entry["uuid"].as_str().unwrap().to_string(),
                entry["description"].as_str().unwrap().to_string(),
                trust.to_string(),
                entry["here"].as_bool().unwrap(),
            ));
        }
    }
    assert_eq!(ours, theirs);
    assert_eq!(support.annex.numcopies, Some(3));
}

#[test]
fn support_refresh_sees_new_special_remote_on_the_same_handle() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let opened = open(&repo);
    let storage = dir.path().join("My Backup");
    fs::create_dir(&storage).unwrap();
    opened
        .run_large_file_command(&LargeFileCommand::AnnexInitRemote {
            name: "other".into(),
            special_type: "directory".into(),
            params: vec![
                format!("directory={}", storage.display()),
                "encryption=none".into(),
            ],
        })
        .unwrap();
    let support = opened
        .large_file_support(&CancellationToken::new())
        .unwrap();
    assert!(support.annex.repositories.iter().any(|repository| {
        repository.remote_name.as_deref() == Some("other")
            && repository.special_type.as_deref() == Some("directory")
    }));
}

#[test]
fn all_annex_trust_levels_apply() {
    use gitcomet_core::large_files::AnnexTrust;
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let opened = open(&repo);
    for trust in [
        AnnexTrust::Trusted,
        AnnexTrust::Untrusted,
        AnnexTrust::Semitrusted,
    ] {
        opened
            .run_large_file_command(&LargeFileCommand::AnnexTrust {
                repository: "backup".into(),
                trust,
            })
            .unwrap();
        let support = opened
            .large_file_support(&CancellationToken::new())
            .unwrap();
        assert_eq!(
            support
                .annex
                .repositories
                .iter()
                .find(|r| r.remote_name.as_deref() == Some("backup"))
                .unwrap()
                .trust,
            trust
        );
    }
}

#[test]
fn whereis_preserves_untrusted_and_empty_locations() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let opened = open(&repo);
    let key = git_stdout(&repo, &["annex", "lookupkey", "big.bin"]);
    run_git(&repo, &["annex", "copy", "--to", "backup", "big.bin"]);
    run_git(&repo, &["annex", "drop", "big.bin"]);
    run_git(&repo, &["annex", "untrust", "backup"]);
    let locations = opened
        .annex_whereis(key.as_str(), &CancellationToken::new())
        .unwrap();
    assert_eq!(locations.key, key.as_str());
    assert!(locations.copies.is_empty());
    assert_eq!(locations.untrusted.len(), 1);
    assert!(locations.untrusted[0].description.contains("backup"));

    run_git(
        &repo,
        &["annex", "drop", "--force", "--from", "backup", "big.bin"],
    );
    let locations = opened
        .annex_whereis(key.as_str(), &CancellationToken::new())
        .unwrap();
    assert!(locations.copies.is_empty() && locations.untrusted.is_empty());
    assert!(
        opened
            .annex_whereis("--invalid", &CancellationToken::new())
            .is_err()
    );
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert!(opened.annex_whereis(key.as_str(), &cancelled).is_err());
}

#[test]
fn whereis_uses_historical_keys_after_the_path_is_deleted() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let old = git_stdout(&repo, &["annex", "lookupkey", "big.bin"]);
    run_git(&repo, &["annex", "copy", "--to", "backup", "big.bin"]);
    run_git(&repo, &["annex", "unlock", "big.bin"]);
    fs::write(repo.join("big.bin"), b"a new version").unwrap();
    run_git(&repo, &["annex", "add", "big.bin"]);
    run_git(&repo, &["commit", "-qm", "new version"]);
    let new = git_stdout_raw(&repo, &["annex", "lookupkey", "big.bin"]);
    run_git(&repo, &["rm", "big.bin"]);
    run_git(&repo, &["commit", "-qm", "remove path"]);
    let opened = open(&repo);
    for (key, in_backup) in [(old.as_str(), true), (new.trim(), false)] {
        let locations = opened
            .annex_whereis(key, &CancellationToken::new())
            .unwrap();
        assert_eq!(locations.key, key);
        assert_eq!(
            locations
                .copies
                .iter()
                .any(|c| c.description.contains("backup")),
            in_backup
        );
    }
}

#[cfg(unix)]
#[test]
fn sha3_annex_backends_resolve_staged_content_when_locked_and_unlocked() {
    use gitcomet_core::large_files::LargeFilePointer;
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let opened = open(&repo);
    for backend in ["SHA3_256", "SHA3_512E"] {
        let name = format!("{backend}.txt");
        let content = "SHA-3 annex content\n";
        fs::write(repo.join(&name), content).unwrap();
        run_git(
            &repo,
            &["annex", "add", &format!("--backend={backend}"), &name],
        );
        for unlocked in [false, true] {
            if unlocked {
                run_git(&repo, &["annex", "unlock", &name]);
            }
            let files = opened
                .uncommitted_large_files_for_status(
                    &opened
                        .status(&gitcomet_core::services::CancellationToken::new())
                        .unwrap(),
                    &CancellationToken::new(),
                )
                .unwrap();
            let state = files
                .staged
                .get(Path::new(&name))
                .expect("annex metadata for SHA-3 key");
            let LargeFilePointer::Annex(key) = &state.pointer else {
                panic!("expected annex key")
            };
            assert_eq!(&*key.backend, backend);
            assert_eq!(state.in_local_store, Some(true));
            let diff = opened
                .diff_file_text(
                    &DiffTarget::working_tree(name.clone().into(), DiffArea::Staged),
                    None,
                    &gitcomet_core::services::CancellationToken::new(),
                )
                .unwrap()
                .unwrap();
            assert_eq!(diff.new_large.unwrap().content, LargeFileContent::Available);
            assert_eq!(
                fs::read_to_string(diff.new_source.unwrap().path).unwrap(),
                content
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn escaped_annex_keys_resolve_unlocked_content_and_download_by_key() {
    use gitcomet_core::annex;
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    let opened = open(&repo);
    let cancellation = CancellationToken::new();
    for name in ["a:b.txt", "percent%.txt"] {
        fs::write(repo.join(name), "escaped content\n").unwrap();
        run_git(&repo, &["annex", "add", "--backend=WORM", name]);
        let raw = git_stdout(&repo, &["annex", "lookupkey", name]);
        let link = fs::read_link(repo.join(name)).unwrap();
        assert_eq!(
            annex::key_from_symlink_target(link.to_str().unwrap().as_bytes())
                .unwrap()
                .raw
                .as_ref(),
            raw
        );
        let objects = repo.join(".git/annex/objects");
        assert!(
            annex::object_paths(&raw, 2)
                .iter()
                .any(|path| objects.join(path).is_file())
        );
        run_git(&repo, &["annex", "unlock", name]);
        let pointer = git_stdout_raw(&repo, &["show", &format!(":{name}")]);
        assert_eq!(
            annex::key_from_pointer(pointer.as_bytes())
                .unwrap()
                .raw
                .as_ref(),
            raw
        );
        run_git(&repo, &["commit", "-qm", "escaped key"]);
        let target = DiffTarget::commit(
            CommitId(git_stdout(&repo, &["rev-parse", "HEAD"]).into()),
            name.into(),
        );
        let diff = opened
            .diff_file_text(
                &target,
                None,
                &gitcomet_core::services::CancellationToken::new(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(diff.new_large.unwrap().content, LargeFileContent::Available);
        assert_eq!(
            fs::read_to_string(diff.new_source.unwrap().path).unwrap(),
            "escaped content\n"
        );
        let rows = opened
            .uncommitted_large_files_for_status(&staged_row(name), &cancellation)
            .unwrap();
        assert_eq!(rows.staged[Path::new(name)].in_local_store, Some(true));
        run_git(&repo, &["annex", "copy", "--to=backup", name]);
        run_git(&repo, &["annex", "drop", name]);
        let diff = opened
            .diff_file_text(
                &target,
                None,
                &gitcomet_core::services::CancellationToken::new(),
            )
            .unwrap()
            .unwrap();
        let key = match diff.new_large.unwrap().pointer {
            gitcomet_core::large_files::LargeFilePointer::Annex(key) => key.raw.to_string(),
            _ => unreachable!(),
        };
        let locations = opened.annex_whereis(&key, &cancellation).unwrap();
        assert!(!locations.copies.is_empty());
        opened
            .run_large_file_command(&LargeFileCommand::AnnexGetKeys { keys: vec![key] })
            .unwrap();
        assert_eq!(
            opened
                .diff_file_text(
                    &target,
                    None,
                    &gitcomet_core::services::CancellationToken::new()
                )
                .unwrap()
                .unwrap()
                .new_large
                .unwrap()
                .content,
            LargeFileContent::Available
        );
    }
}

#[cfg(unix)]
fn with_annex_shim(name: &str, script: &str, test: impl FnOnce(&Path)) {
    with_annex_shim_env(name, script, &[], test);
}

/// [`with_annex_shim`] with extra environment for the child process.
#[cfg(unix)]
fn with_annex_shim_env(name: &str, script: &str, env: &[(&str, &str)], test: impl FnOnce(&Path)) {
    if let Some(root) = std::env::var_os("GITCOMET_ANNEX_TEST_ROOT") {
        test(Path::new(&root));
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    fs::create_dir(&bin).unwrap();
    gitcomet_core::test_support::script::write_executable(&bin.join("git-annex"), script);
    let mut child_env = vec![
        ("PATH", path_with(&bin)),
        ("GITCOMET_ANNEX_TEST_ROOT", dir.path().as_os_str().into()),
    ];
    child_env.extend(env.iter().map(|(key, value)| (*key, (*value).into())));
    in_child(name, &child_env);
}

/// `git annex unused` prints nothing until it has scanned every ref, so the
/// background listing must not be cut off by the silence deadline.
#[cfg(unix)]
#[test]
fn unused_listing_outlives_the_silence_deadline() {
    const SCRIPT: &str = r#"#!/bin/sh
sleep 2
printf '{"command":"unused","unused-list":{"1":"WORM-s1-m1--old"},"success":true}\n'
"#;
    with_annex_shim_env(
        "unused_listing_outlives_the_silence_deadline",
        SCRIPT,
        &[("GITCOMET_GIT_COMMAND_TIMEOUT_SECS", "1")],
        |repo| {
            run_git(repo, &["init", "-q"]);
            let listed = open(repo)
                .annex_unused(&CancellationToken::new())
                .unwrap_or_else(|e| panic!("silent scan was cut off: {e}"));
            assert_eq!(listed.entries.len(), 1);
        },
    );
}

/// The webapp serves until it is stopped, so starting it must return at once
/// and Stop must end it. A shim stands in: the real webapp opens a browser.
#[cfg(unix)]
#[test]
fn webapp_starts_in_the_background_until_the_assistant_stops() {
    const SCRIPT: &str = r#"#!/bin/sh
root="$GITCOMET_ANNEX_TEST_ROOT"
echo "$*" >> "$root/calls"
case "$*" in
  webapp) while [ ! -e "$root/stopped" ]; do sleep 0.05; done; touch "$root/webapp-exited" ;;
  "assistant --stop") touch "$root/stopped" ;;
esac
"#;
    with_annex_shim(
        "webapp_starts_in_the_background_until_the_assistant_stops",
        SCRIPT,
        |root| {
            use std::time::{Duration, Instant};
            let wait_for = |file: &str| {
                let deadline = Instant::now() + Duration::from_secs(30);
                while !root.join(file).exists() {
                    assert!(Instant::now() < deadline, "{file} never appeared");
                    std::thread::sleep(Duration::from_millis(20));
                }
            };
            let repo = root.join("repo");
            fs::create_dir_all(&repo).unwrap();
            run_git(&repo, &["init", "-q"]);
            let opened = open(&repo);
            let started = Instant::now();
            opened
                .run_large_file_command(&LargeFileCommand::AnnexWebapp)
                .unwrap();
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "the start must not wait for the webapp"
            );
            wait_for("calls");
            assert!(!root.join("webapp-exited").exists(), "still serving");

            opened
                .run_large_file_command(&LargeFileCommand::AnnexStopAssistant)
                .unwrap();
            wait_for("webapp-exited");
            let calls = fs::read_to_string(root.join("calls")).unwrap();
            assert!(calls.lines().any(|line| line == "webapp"), "{calls}");
            assert!(
                calls.lines().any(|line| line == "assistant --stop"),
                "{calls}"
            );
        },
    );
}

/// One argument per unused key overflows Windows' 32 KiB command line in a
/// repository with thousands of old versions, so numbers go as ranges. The
/// safety rescan is bookkeeping: its JSON must not flood the activity output.
#[cfg(unix)]
#[test]
fn drop_unused_passes_ranges_and_keeps_the_rescan_quiet() {
    const SCRIPT: &str = r#"#!/bin/sh
case "$*" in
*restage*) exit 0 ;;
*dropunused*) printf '%s\n' "$@" > "$GITCOMET_ANNEX_TEST_ROOT/argv"
  printf '{"command":"dropunused","success":true}\n' ;;
*unused*) awk 'BEGIN { printf "{\"command\":\"unused\",\"unused-list\":{"
  for (i = 1; i <= 10000; i++) printf "%s\"%d\":\"WORM-s1-m1--old%d\"", (i > 1 ? "," : ""), i, i
  printf "},\"tmp-list\":{\"10002\":\"WORM-s1-m1--tmp\"},\"success\":true}\n" }' ;;
esac
"#;
    with_annex_shim(
        "drop_unused_passes_ranges_and_keeps_the_rescan_quiet",
        SCRIPT,
        |repo| {
            run_git(repo, &["init", "-q"]);
            let opened = open(repo);
            let listed = opened.annex_unused(&CancellationToken::new()).unwrap();
            assert_eq!(listed.entries.len(), 10_001);
            let (sender, receiver) = std::sync::mpsc::channel();
            let context = gitcomet_core::git_operation::GitOperationContext::new(
                "drop unused",
                move |_, event| {
                    let _ = sender.send(event);
                },
            );
            {
                let _scope = gitcomet_core::git_operation::attach(&context);
                opened
                    .run_large_file_command(&LargeFileCommand::AnnexDropUnused {
                        unused: listed.into(),
                        force: false,
                    })
                    .unwrap();
            }
            let argv = fs::read_to_string(repo.join("argv")).unwrap();
            assert!(argv.len() < 200, "{} bytes of arguments", argv.len());
            let numbers: Vec<_> = argv
                .lines()
                .skip_while(|a| *a != "dropunused")
                .skip(1)
                .collect();
            assert_eq!(numbers, ["1-10000", "10002"]);
            let output: usize = receiver
                .try_iter()
                .filter_map(|event| match event {
                    gitcomet_core::git_operation::GitOperationEvent::Output { chunks } => {
                        Some(chunks.iter().map(|chunk| chunk.text.len()).sum::<usize>())
                    }
                    _ => None,
                })
                .sum();
            assert!(output < 1000, "{output} bytes of activity output");
        },
    );
}

#[cfg(unix)]
#[test]
fn successful_annex_commands_do_not_spawn_an_extra_restage() {
    const SCRIPT: &str = r#"#!/bin/sh
case "$*" in *restage*) echo restage >> "$GITCOMET_ANNEX_TEST_ROOT/restages"; exit 0 ;; esac
printf '{"command":"get","file":"big.bin","success":true}\n'
"#;
    with_annex_shim(
        "successful_annex_commands_do_not_spawn_an_extra_restage",
        SCRIPT,
        |repo| {
            run_git(repo, &["init", "-q"]);
            open(repo)
                .run_large_file_command(&LargeFileCommand::AnnexGet {
                    paths: paths("big.bin"),
                    from: None,
                })
                .unwrap();
            assert!(
                !repo.join("restages").exists(),
                "successful git-annex already restages"
            );
        },
    );
}

#[cfg(unix)]
#[test]
fn annex_transfer_ignores_non_utf8_lines_and_reads_later_results() {
    const SCRIPT: &str = r#"#!/bin/sh
case "$*" in *restage*) exit 0 ;; esac
printf '\377 remote diagnostic\n'
case "$*" in *bad.bin*) printf '{"command":"get","file":"bad\377.bin","success":false,"error-messages":["unavailable"]}\n'; exit 0 ;; esac
printf '{"command":"get","file":"big.bin","success":true}\n'
"#;
    with_annex_shim(
        "annex_transfer_ignores_non_utf8_lines_and_reads_later_results",
        SCRIPT,
        |repo| {
            run_git(repo, &["init", "-q"]);
            let output = open(repo)
                .run_large_file_command(&LargeFileCommand::AnnexGet {
                    paths: paths("big.bin"),
                    from: None,
                })
                .unwrap();
            assert_eq!(output.stdout, "big.bin");
            let error = open(repo)
                .run_large_file_command(&LargeFileCommand::AnnexGet {
                    paths: paths("bad.bin"),
                    from: None,
                })
                .unwrap_err();
            let gitcomet_core::error::ErrorKind::Git(failure) = error.kind() else {
                panic!("expected the failed item: {error}");
            };
            assert!(failure.detail().unwrap().contains("unavailable"));
        },
    );
}

#[test]
fn annex_descriptions_round_trip_without_local_remote_names() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let repo = init_annex_repo(dir.path());
    run_git(&repo, &["annex", "describe", "backup", "usb"]);
    let opened = open(&repo);
    let support = opened
        .large_file_support(&CancellationToken::new())
        .unwrap();
    let remote = support
        .annex
        .repositories
        .iter()
        .find(|r| r.remote_name.as_deref() == Some("backup"))
        .unwrap();
    assert_eq!(remote.description, "usb");
    assert_eq!(remote.display_description(), "usb [backup]");
    opened
        .run_large_file_command(&LargeFileCommand::AnnexDescribe {
            repository: remote.uuid.clone(),
            description: remote.description.clone(),
        })
        .unwrap();
    let support = opened
        .large_file_support(&CancellationToken::new())
        .unwrap();
    let refreshed = support
        .annex
        .repositories
        .iter()
        .find(|r| r.uuid == remote.uuid)
        .unwrap();
    assert_eq!(refreshed.description, "usb");
    assert_eq!(refreshed.display_description(), "usb [backup]");
}

#[cfg(unix)]
#[test]
fn annex_failed_items_preserve_auth_diagnostics_and_allow_retry() {
    use gitcomet_core::auth::{
        GitAuthKind, SSH_PASSPHRASE_PROMPT_MARKER, ScopedStagedGitAuth, StagedGitAuth,
    };
    use gitcomet_core::error::{ErrorKind, GitFailureId};
    const SCRIPT: &str = r#"#!/bin/sh
case "$*" in *restage*) exit 0 ;; esac
secret=$("$SSH_ASKPASS" "Enter passphrase for key '/tmp/annex-test-key':")
if [ "$secret" = "annex-test-secret" ]; then
  printf '{"command":"get","file":"big.bin","success":true}\n'
else
  printf '{"command":"get","file":"big.bin","success":false,"error-messages":["Transfer failed"]}\n'
  echo 'git@annex.invalid: Permission denied (publickey).' >&2
  exit 42
fi
"#;
    with_annex_shim(
        "annex_failed_items_preserve_auth_diagnostics_and_allow_retry",
        SCRIPT,
        |repo| {
            run_git(repo, &["init", "-q"]);
            let opened = open(repo);
            let command = LargeFileCommand::AnnexGet {
                paths: paths("big.bin"),
                from: None,
            };
            let error = opened.run_large_file_command(&command).unwrap_err();
            let ErrorKind::Git(failure) = error.kind() else {
                panic!("{error:?}")
            };
            assert_eq!(failure.command(), "git annex get");
            assert_eq!(failure.id(), GitFailureId::CommandFailed);
            assert_eq!(failure.exit_code(), Some(42));
            let stderr = String::from_utf8_lossy(failure.stderr());
            assert!(stderr.contains("Permission denied (publickey)"), "{stderr}");
            assert!(stderr.contains(SSH_PASSPHRASE_PROMPT_MARKER), "{stderr}");
            assert!(
                stderr.contains("Enter passphrase for key '/tmp/annex-test-key':"),
                "{stderr}"
            );
            let detail = failure.detail().unwrap();
            assert!(detail.contains("Permission denied (publickey)"), "{detail}");
            assert!(detail.contains("big.bin: Transfer failed"), "{detail}");

            let _auth = ScopedStagedGitAuth::stage(StagedGitAuth {
                challenge: None,
                kind: GitAuthKind::Passphrase,
                username: None,
                secret: "annex-test-secret".into(),
            });
            assert_eq!(
                opened.run_large_file_command(&command).unwrap().stdout,
                "big.bin"
            );
        },
    );
}

#[cfg(unix)]
#[test]
fn annex_failed_items_are_errors_even_with_a_successful_exit() {
    const SCRIPT: &str = r#"#!/bin/sh
case "$*" in *restage*) exit 0 ;; esac
printf '{"command":"get","file":"big.bin","success":false,"error-messages":["Transfer failed"]}\n'
"#;
    with_annex_shim(
        "annex_failed_items_are_errors_even_with_a_successful_exit",
        SCRIPT,
        |repo| {
            run_git(repo, &["init", "-q"]);
            let error = open(repo)
                .run_large_file_command(&LargeFileCommand::AnnexGet {
                    paths: paths("big.bin"),
                    from: None,
                })
                .unwrap_err();
            assert!(
                error.to_string().contains("big.bin: Transfer failed"),
                "{error}"
            );
        },
    );
}

#[cfg(unix)]
#[test]
fn annex_credentials_survive_fallback_and_multiple_keys_without_leaking() {
    use gitcomet_core::auth::{GitAuthKind, ScopedStagedGitAuth, StagedGitAuth};
    const SCRIPT: &str = r#"#!/bin/sh
for arg in "$@"; do case "$arg" in -*) ;; *) sub="$arg"; break ;; esac; done
case "$sub" in
  pull|push) printf "Invalid argument \`%s'\n\nUsage: git-annex COMMAND\n" "$sub" >&2; exit 1 ;;
  restage) [ -z "$GITCOMET_AUTH_SECRET" ] || echo leaked >> "$GITCOMET_ANNEX_TEST_ROOT/leaks"; exit 0 ;;
esac
secret=$("$GIT_ASKPASS" "Password:")
[ "$secret" = "annex-test-secret" ] || { echo 'Authentication failed' >&2; exit 1; }
printf '%s\n' "$sub" >> "$GITCOMET_ANNEX_TEST_ROOT/authenticated"
[ "$sub" != get ] || printf '{"command":"get","success":true}\n'
"#;
    with_annex_shim(
        "annex_credentials_survive_fallback_and_multiple_keys_without_leaking",
        SCRIPT,
        |repo| {
            run_git(repo, &["init", "-q"]);
            let opened = open(repo);
            let keys = vec!["WORM-s1-m1--first".into(), "WORM-s1-m1--second".into()];
            for command in [
                LargeFileCommand::AnnexPull { content: true },
                LargeFileCommand::AnnexPush { content: true },
                LargeFileCommand::AnnexGetKeys { keys },
            ] {
                {
                    let _auth = ScopedStagedGitAuth::stage(StagedGitAuth {
                        challenge: None,
                        kind: GitAuthKind::UsernamePassword,
                        username: Some("test".into()),
                        secret: "annex-test-secret".into(),
                    });
                    opened.run_large_file_command(&command).unwrap();
                }
                assert!(
                    opened
                        .run_large_file_command(&LargeFileCommand::AnnexSync { content: false })
                        .is_err(),
                    "credentials must not outlive the command"
                );
            }
            assert_eq!(
                fs::read_to_string(repo.join("authenticated")).unwrap(),
                "sync\nsync\nget\nget\n"
            );
            assert!(
                !repo.join("leaks").exists(),
                "quiet restage must not inherit credentials"
            );
        },
    );
}

#[cfg(unix)]
#[test]
fn silent_annex_commands_announce_activity_before_they_can_stall() {
    use gitcomet_core::git_operation::{self, GitOperationContext, GitOperationEvent};
    use std::sync::mpsc;
    use std::time::Duration;
    const SCRIPT: &str = r#"#!/bin/sh
case "$*" in
  *restage*) exit 0 ;;
  *get*) printf '{"command":"get","file":"big.bin","success":false}\n' ;;
esac
printf started > "$GITCOMET_ANNEX_TEST_ROOT/started"
exec sleep 30
"#;
    with_annex_shim(
        "silent_annex_commands_announce_activity_before_they_can_stall",
        SCRIPT,
        |repo| {
            run_git(repo, &["init", "-q"]);
            let opened = open(repo);
            for command in [
                LargeFileCommand::AnnexPull { content: true },
                LargeFileCommand::AnnexPush { content: true },
                LargeFileCommand::AnnexSync { content: true },
                LargeFileCommand::AnnexFsck,
                LargeFileCommand::AnnexGet {
                    paths: paths("big.bin"),
                    from: None,
                },
            ] {
                let (tx, rx) = mpsc::channel();
                let context = GitOperationContext::new("annex test", move |_, event| {
                    let _ = tx.send(event);
                });
                let operation = context.clone();
                let opened = opened.clone();
                let worker = std::thread::spawn(move || {
                    let _scope = git_operation::attach(&operation);
                    opened.run_large_file_command(&command)
                });
                let first = rx.recv_timeout(Duration::from_secs(30));
                if first != Ok(GitOperationEvent::CommandStarted) {
                    git_operation::cancel(context.id());
                    let _ = worker.join();
                    panic!("silent command must announce activity before output: {first:?}");
                }
                // Wait for a real running subprocess, so this also verifies Stop
                // kills a stalled command rather than merely preventing spawn.
                let deadline = std::time::Instant::now() + Duration::from_secs(30);
                while !repo.join("started").exists() && std::time::Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(5));
                }
                assert!(git_operation::cancel(context.id()));
                let result = worker.join().unwrap();
                assert!(matches!(
                    result.unwrap_err().kind(),
                    gitcomet_core::error::ErrorKind::Cancelled
                ));
                assert!(repo.join("started").exists());
                fs::remove_file(repo.join("started")).unwrap();
            }
        },
    );
}

#[test]
fn a_special_remote_someone_else_configured_waits_for_confirmation() {
    require_annex!();
    let dir = tempfile::tempdir().unwrap();
    let source = init_annex_repo(dir.path());
    run_git(
        &source,
        &["annex", "copy", "-q", "--to", "backup", "big.bin"],
    );
    let clone = dir.path().join("clone");
    run_git(
        dir.path(),
        &[
            "clone",
            "-q",
            source.to_str().unwrap(),
            clone.to_str().unwrap(),
        ],
    );
    run_git(&clone, &["config", "user.name", "Test"]);
    run_git(&clone, &["config", "user.email", "test@example.com"]);
    run_git(&clone, &["annex", "init", "-q", "desktop"]);
    let store = format!("directory={}", dir.path().join("store").display());
    run_git(&clone, &["annex", "enableremote", "backup", &store]);
    let pending = || {
        open(&clone)
            .large_file_support(&CancellationToken::new())
            .unwrap()
            .annex
            .unverified_remotes
    };
    let tracked = git_output(&clone, &["config", "remote.backup.annex-verified"]);
    if !tracked.status.success() {
        assert!(pending().is_empty(), "older git-annex verifies nothing");
        return;
    }
    let checks = pending();
    assert_eq!(checks.len(), 1, "{checks:?}");
    assert_eq!(checks[0].name, "backup");
    assert_eq!(checks[0].configuration, "type=directory encryption=none");
    let get = || {
        run(
            &clone,
            LargeFileCommand::AnnexGet {
                paths: paths("big.bin"),
                from: Some("backup".into()),
            },
        )
    };
    assert!(
        get().is_err(),
        "git-annex refuses the remote until it is confirmed"
    );
    run(
        &clone,
        LargeFileCommand::AnnexVerifyRemote {
            name: "backup".into(),
            id: checks[0].id.clone(),
        },
    )
    .unwrap();
    assert!(pending().is_empty());
    get().unwrap();
}
