use crate::test_support::{git_success, init_test_repo, open_repo, write_file};
use gitcomet_core::domain::{FileStatus, FileStatusKind};
use gitcomet_core::services::CancellationToken;
use std::path::Path;

const CHILD: &str = "modules/child [literal] é";

fn empty_gitlink_fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_test_repo(root);
    write_file(root, "file.txt", "base\n");
    git_success(root, &["add", "."]);
    git_success(root, &["commit", "-qm", "seed"]);
    let oid = crate::refs::head_oid(&gix::open(root).unwrap())
        .unwrap()
        .unwrap()
        .to_string();
    write_file(
        root,
        ".gitmodules",
        &format!("[submodule \"child\"]\n path = {CHILD}\n url = ../child\n"),
    );
    git_success(root, &["add", ".gitmodules"]);
    git_success(
        root,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            "160000",
            &oid,
            CHILD,
        ],
    );
    git_success(root, &["commit", "-qm", "gitlink"]);
    std::fs::create_dir_all(root.join(CHILD)).unwrap();
    dir
}

fn selected_gitlinks(root: &Path, staged: &[FileStatus]) -> Option<Vec<std::path::PathBuf>> {
    super::gitlink_selection(&gix::open(root).unwrap(), staged).map(super::GitlinkSelection::asked)
}

// Keep this independent Git oracle outside the per-file production-command audit.
#[cfg(test)]
fn gitlink_status_from_git(root: &Path, paths: &[&str]) -> (Vec<FileStatus>, Vec<FileStatus>) {
    let output = crate::util::git_workdir_cmd_for(root)
        .args([
            "--literal-pathspecs",
            "--no-optional-locks",
            "status",
            "--porcelain=v2",
            "-z",
            "--ignore-submodules=none",
            "--",
        ])
        .args(paths)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let (mut staged, mut unstaged) = (Vec::new(), Vec::new());
    for record in output.stdout.split(|byte| *byte == 0) {
        if record.starts_with(b"1 ") {
            super::apply_porcelain_v2_gitlink_status_record(record, &mut staged, &mut unstaged)
                .unwrap();
        }
    }
    (staged, unstaged)
}

fn assert_gitlink_lanes_match_git(
    root: &Path,
    repo: &super::super::GixRepo,
    needs_commands: (bool, bool),
) -> (Vec<FileStatus>, Vec<FileStatus>) {
    let expected = gitlink_status_from_git(root, &[CHILD]);
    let token = CancellationToken::new();
    let (combined, commands) = crate::command_trace::capture(|| repo.status_impl().unwrap());
    assert_eq!(*combined.staged, expected.0);
    assert_eq!(*combined.unstaged, expected.1);
    assert_eq!(
        commands.len(),
        usize::from(needs_commands.0),
        "{commands:?}"
    );
    let (worktree, commands) =
        crate::command_trace::capture(|| repo.worktree_status_cancellable_impl(&token).unwrap());
    assert_eq!(worktree, expected.1);
    assert_eq!(
        commands.len(),
        usize::from(needs_commands.1),
        "{commands:?}"
    );
    assert_eq!(
        repo.staged_status_cancellable_impl(&token).unwrap(),
        expected.0
    );
    expected
}

fn assert_ignored_native_submodule_provider_is_equivalent(root: &Path) {
    use gix::status::plumbing::index_as_worktree::traits::SubmoduleStatus as _;
    let repo = gix::open(root).unwrap();
    let index = repo.index_or_empty().unwrap();
    let mut builtin = gix::status::index_worktree::BuiltinSubmoduleStatus::new(
        repo.clone().into_sync(),
        gix::status::Submodule::Given {
            ignore: gix::submodule::config::Ignore::All,
            check_dirty: false,
        },
    )
    .unwrap();
    for entry in index
        .entries()
        .iter()
        .filter(|entry| entry.mode.is_submodule())
    {
        assert!(builtin.status(entry, entry.path(&index)).unwrap().is_none());
        assert!(
            super::NoopSubmoduleStatus
                .status(entry, entry.path(&index))
                .unwrap()
                .is_none()
        );
    }
}

#[test]
fn empty_gitlinks_skip_git_but_child_initialization_and_dirt_restore_it() {
    let dir = empty_gitlink_fixture();
    let root = dir.path();
    let child = root.join(CHILD);
    let index_before = std::fs::read(root.join(".git/index")).unwrap();
    // Check cold staged requests too, before the combined-status cache exists.
    let repo = open_repo(root);
    let (staged, commands) = crate::command_trace::capture(|| {
        repo.staged_status_cancellable_impl(&CancellationToken::new())
            .unwrap()
    });
    assert!(staged.is_empty());
    assert!(commands.is_empty());
    for _ in 0..2 {
        let (staged, unstaged) = assert_gitlink_lanes_match_git(root, &repo, (false, false));
        assert!(staged.is_empty() && unstaged.is_empty());
    }
    assert_ignored_native_submodule_provider_is_equivalent(root);

    init_test_repo(&child);
    write_file(&child, "child.txt", "base\n");
    git_success(&child, &["add", "."]);
    git_success(&child, &["commit", "-qm", "child"]);
    assert_eq!(
        std::fs::read(root.join(".git/index")).unwrap(),
        index_before
    );
    let (staged, unstaged) = assert_gitlink_lanes_match_git(root, &repo, (true, true));
    assert!(staged.is_empty());
    assert_eq!(unstaged[0].kind, FileStatusKind::Modified);
    assert_ignored_native_submodule_provider_is_equivalent(root);

    git_success(root, &["add", "--", CHILD]);
    let (staged, unstaged) = assert_gitlink_lanes_match_git(root, &repo, (true, true));
    assert_eq!(staged[0].kind, FileStatusKind::Modified);
    assert!(unstaged.is_empty());
    git_success(root, &["commit", "-qm", "child pointer"]);
    let (staged, unstaged) = assert_gitlink_lanes_match_git(root, &repo, (true, true));
    assert!(staged.is_empty() && unstaged.is_empty());
    for name in ["child.txt", "untracked.txt"] {
        write_file(&child, name, "changed\n");
        let (staged, unstaged) = assert_gitlink_lanes_match_git(root, &repo, (true, true));
        assert!(staged.is_empty());
        assert_eq!(unstaged[0].kind, FileStatusKind::Modified);
        assert_ignored_native_submodule_provider_is_equivalent(root);
        if name == "child.txt" {
            git_success(&child, &["checkout", "--", name]);
        }
    }

    std::fs::remove_dir_all(&child).unwrap();
    assert_eq!(selected_gitlinks(root, &[]), Some(vec![CHILD.into()]));
    assert_gitlink_lanes_match_git(root, &repo, (true, true));
    std::fs::create_dir(&child).unwrap();
    let (staged, unstaged) = assert_gitlink_lanes_match_git(root, &repo, (false, false));
    assert!(staged.is_empty() && unstaged.is_empty());
}

#[test]
fn failed_submodule_filters_do_not_make_the_parent_look_clean() {
    let dir = empty_gitlink_fixture();
    let root = dir.path();
    let child = root.join(CHILD);
    commit_child(root, CHILD, true);
    write_file(&child, ".gitattributes", "tracked.txt filter=asset\n");
    git_success(&child, &["add", ".gitattributes"]);
    git_success(&child, &["commit", "-qm", "add filter"]);
    git_success(root, &["add", "--", CHILD]);
    git_success(root, &["commit", "-qm", "record child"]);
    let repo = open_repo(root);
    let token = CancellationToken::new();
    git_success(&child, &["config", "filter.asset.required", "true"]);
    write_file(&child, "tracked.txt", "edit\n");
    crate::test_support::set_file_mtime(
        child.join("tracked.txt"),
        filetime::FileTime::from_unix_time(1_600_000_000, 0),
    )
    .unwrap();
    // A staged pointer uses the parent query for combined status. A plain
    // checkout and the worktree-only lane ask the child directly.
    for staged in [false, true] {
        if staged {
            git_success(&child, &["commit", "--allow-empty", "-qm", "advance"]);
            git_success(root, &["add", "--", CHILD]);
        }
        git_success(&child, &["config", "filter.asset.clean", "exit 42"]);
        crate::test_support::git_expect_failure(
            root,
            &[
                "--no-optional-locks",
                "status",
                "--porcelain=v2",
                "--ignore-submodules=none",
            ],
        );
        let combined = repo.status_impl().unwrap_err();
        let worktree = repo.worktree_status_cancellable_impl(&token).unwrap_err();
        assert_eq!(worktree.context().unwrap().path(), Some(Path::new(CHILD)));
        for error in [combined, worktree] {
            assert!(
                matches!(error.kind(), gitcomet_core::error::ErrorKind::Git(_)),
                "{error:?}"
            );
        }
        // The index remains readable, and a repaired checkout is queried
        // again on the same handle.
        assert_eq!(
            repo.staged_status_cancellable_impl(&token).unwrap().len(),
            usize::from(staged)
        );
        git_success(&child, &["config", "filter.asset.clean", "cat"]);
        let (_, worktree) = assert_gitlink_lanes_match_git(root, &repo, (true, true));
        assert_eq!(worktree[0].path, Path::new(CHILD));
        assert!(worktree[0].submodule.as_ref().unwrap().tracked_changes);
    }
}

#[test]
fn gitlink_status_disables_fsmonitor_in_parent_and_child() {
    let dir = empty_gitlink_fixture();
    let root = dir.path();
    let child = root.join(CHILD);
    init_test_repo(&child);
    write_file(&child, "file.txt", "base\n");
    git_success(&child, &["add", "."]);
    git_success(&child, &["commit", "-qm", "child"]);
    git_success(root, &["add", "--", CHILD]);
    git_success(root, &["commit", "-qm", "initialize gitlink"]);
    write_file(&child, "file.txt", "changed\n");

    let trace = root.join(".git/config-trace.json");
    let output = super::gitlink_status_command(root, super::GitlinkAsk::Repository(None))
        .env("GIT_TRACE2_EVENT", &trace)
        .env("GIT_TRACE2_CONFIG_PARAMS", "core.fsmonitor")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stdout.ends_with(format!("{CHILD}\0").as_bytes()));
    let trace = std::fs::read_to_string(trace).unwrap();
    let sessions: std::collections::HashSet<String> = trace
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|event| {
            event["event"] == "def_param"
                && event["param"] == "core.fsmonitor"
                && event["scope"] == "command"
                && event["value"] == "false"
        })
        .map(|event| event["sid"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(sessions.len(), 2, "{trace}");
}

#[test]
fn gitlink_selection_keeps_uncertain_layouts_and_staged_changes() {
    let dir = empty_gitlink_fixture();
    let root = dir.path();
    let child = root.join(CHILD);
    let selected = Some(vec![CHILD.into()]);
    assert_eq!(selected_gitlinks(root, &[]), Some(Vec::new()));
    for name in [".git", "ordinary.txt"] {
        write_file(&child, name, "not an initialized repository\n");
        assert_eq!(selected_gitlinks(root, &[]), selected);
        std::fs::remove_file(child.join(name)).unwrap();
    }
    write_file(root, "modules/.git", "gitdir: missing\n");
    assert_eq!(selected_gitlinks(root, &[]), selected);
    std::fs::remove_file(root.join("modules/.git")).unwrap();
    std::fs::remove_dir(&child).unwrap();
    assert_eq!(selected_gitlinks(root, &[]), selected);
    write_file(root, CHILD, "replacement\n");
    assert_eq!(selected_gitlinks(root, &[]), selected);
    std::fs::remove_file(&child).unwrap();
    std::fs::create_dir(&child).unwrap();
    for path in [CHILD, "modules"] {
        let changed = FileStatus {
            path: path.into(),
            kind: FileStatusKind::Modified,
            conflict: None,
            submodule: None,
        };
        assert_eq!(selected_gitlinks(root, &[changed]), selected);
    }

    let repo = open_repo(root);
    git_success(root, &["rm", "--cached", "--", CHILD]);
    let (staged, _) = assert_gitlink_lanes_match_git(root, &repo, (true, false));
    assert_eq!(staged[0].kind, FileStatusKind::Deleted);
    std::fs::remove_dir(&child).unwrap();
    write_file(root, CHILD, "replacement\n");
    git_success(root, &["add", "--", CHILD]);
    let (staged, _) = assert_gitlink_lanes_match_git(root, &repo, (true, false));
    assert_eq!(staged[0].kind, FileStatusKind::Modified);
}

#[test]
fn gitlink_selection_keeps_sparse_intent_to_add_and_conflicted_entries() {
    use gix::index::entry::{Flags, Stage};
    let dir = empty_gitlink_fixture();
    let root = dir.path();
    let repo = gix::open(root).unwrap();
    let original = repo.index_or_empty().unwrap();
    let position = original
        .entries()
        .iter()
        .position(|entry| entry.mode.is_submodule())
        .unwrap();
    for flags in [
        Flags::SKIP_WORKTREE | Flags::EXTENDED,
        Flags::INTENT_TO_ADD | Flags::EXTENDED,
        Flags::from_stage(Stage::Ours),
    ] {
        let mut index = (*original).clone();
        index.entries_mut()[position].flags = flags;
        index.write(Default::default(), Default::default()).unwrap();
        assert_eq!(selected_gitlinks(root, &[]), Some(vec![CHILD.into()]));
    }
}

#[cfg(unix)]
#[test]
fn gitlink_selection_keeps_symlinked_checkout_and_ancestors() {
    use std::os::unix::fs::symlink;
    let dir = empty_gitlink_fixture();
    let root = dir.path();
    let child = root.join(CHILD);
    let target = root.join("elsewhere");
    std::fs::create_dir(&target).unwrap();
    std::fs::remove_dir(&child).unwrap();
    symlink(&target, &child).unwrap();
    assert_eq!(selected_gitlinks(root, &[]), Some(vec![CHILD.into()]));
    std::fs::remove_file(&child).unwrap();
    std::fs::remove_dir(root.join("modules")).unwrap();
    std::fs::create_dir(target.join(child.file_name().unwrap())).unwrap();
    symlink(&target, root.join("modules")).unwrap();
    assert_eq!(selected_gitlinks(root, &[]), Some(vec![CHILD.into()]));
}

fn shell_path(path: &Path) -> String {
    format!(
        "'{}'",
        path.to_str()
            .unwrap()
            .replace('\\', "/")
            .replace('\'', "'\\''")
    )
}

#[test]
fn size_changes_respect_the_effective_clean_filter_and_nested_overrides() {
    use crate::test_support::git_stdout;
    use gitcomet_core::process::GitVersion;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_test_repo(root);
    git_success(root, &["config", "filter.trim.clean", "tr -d ' '"]);
    write_file(
        root,
        ".gitattributes",
        "[attr]trim filter=trim\n*.txt trim\n",
    );
    write_file(root, "sub/.gitattributes", "plain.txt -filter\n");
    let paths = ["sub/filtered.txt", "sub/plain.txt", "top.txt"];
    for path in paths {
        write_file(root, path, "ab\n");
    }
    // Neither version trusts a cached size of zero, even for an empty blob.
    write_file(root, "empty.txt", "");
    git_success(root, &["add", "."]);
    git_success(root, &["commit", "-qm", "seed"]);
    let repo = open_repo(root);
    write_file(root, "empty.txt", " ");
    for path in paths {
        write_file(root, path, "a b\n");
        // Make the new size eligible for the in-memory stat refresh.
        crate::test_support::set_file_mtime(
            root.join(path),
            filetime::FileTime::from_unix_time(1_700_000_000, 0),
        )
        .unwrap();
    }

    // Exercise both rules on one handle, including switching back to Git
    // 2.56 after 2.98 has cached the new sizes of the two clean files.
    let git = repo.status_repo();
    let snapshot = super::StatusIndex::read(&git).unwrap();
    let modified = |version| {
        let mut rows = Vec::new();
        super::collect_index_worktree_status_direct(
            &git,
            &snapshot,
            version,
            &repo.stat_refreshed_index,
            &mut rows,
            &CancellationToken::new(),
        )
        .unwrap();
        super::sort_and_dedup_status_entries(&mut rows);
        assert!(rows.iter().all(|row| row.kind == FileStatusKind::Modified));
        rows.into_iter().map(|row| row.path).collect::<Vec<_>>()
    };
    let old = GitVersion::parse("2.56.1");
    let new = GitVersion::parse("2.98.0");
    let paths = paths.map(Path::new);
    assert_eq!(modified(None), paths);
    assert_eq!(modified(new), [Path::new("sub/plain.txt")]);
    assert_eq!(modified(old), paths);

    let installed = GitVersion::parse(&git_stdout(root, &["--version"]));
    let porcelain = git_stdout(root, &["--no-optional-locks", "status", "--porcelain"]);
    let expected = porcelain
        .lines()
        .map(|line| Path::new(line.trim_start().strip_prefix("M ").unwrap()))
        .collect::<Vec<_>>();
    assert_eq!(modified(installed), expected);

    write_file(root, "sub/filtered.txt", "a bc\n");
    assert_eq!(modified(new), paths[..2]);
    assert_eq!(modified(old), paths);
}

#[test]
fn small_clean_filtered_files_keep_refreshed_stats_without_restarting_filters() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path();
    init_test_repo(workdir);
    write_file(workdir, ".gitattributes", "*.txt filter=count\n");
    let counter = workdir.join(".git/filter-count");
    git_success(
        workdir,
        &[
            "config",
            "filter.count.clean",
            &format!("printf x >> {}; cat", shell_path(&counter)),
        ],
    );
    let timestamp = filetime::FileTime::now().unix_seconds() - 30;
    for number in 0..10 {
        let name = format!("{number}.txt");
        write_file(workdir, &name, &"unchanged text\n".repeat(80));
        crate::test_support::set_file_mtime(
            workdir.join(name),
            filetime::FileTime::from_unix_time(timestamp, 0),
        )
        .unwrap();
    }
    git_success(workdir, &["add", "."]);
    git_success(workdir, &["commit", "-qm", "seed"]);
    let index_path = workdir.join(".git/index");
    let index_before = std::fs::read(&index_path).unwrap();
    let index_mtime = std::fs::metadata(&index_path).unwrap().modified().unwrap();
    std::fs::write(&counter, []).unwrap();
    for number in 0..10 {
        crate::test_support::set_file_mtime(
            workdir.join(format!("{number}.txt")),
            filetime::FileTime::from_unix_time(timestamp + 1, 0),
        )
        .unwrap();
    }

    let repo = open_repo(workdir);
    let cancellation = CancellationToken::new();
    assert!(repo.status_impl().unwrap().unstaged.is_empty());
    let count = std::fs::read(&counter).unwrap();
    assert_eq!(count.len(), 10, "cold scan verifies each touched file");
    for _ in 0..2 {
        assert!(repo.status_impl().unwrap().unstaged.is_empty());
        assert!(
            repo.worktree_status_cancellable_impl(&cancellation)
                .unwrap()
                .is_empty()
        );
    }
    assert_eq!(std::fs::read(&counter).unwrap(), count);
    assert_eq!(std::fs::read(&index_path).unwrap(), index_before);
    assert_eq!(
        std::fs::metadata(&index_path).unwrap().modified().unwrap(),
        index_mtime,
        "retained status stats must not write the index"
    );

    write_file(workdir, "0.txt", &"different text\n".repeat(80));
    let status = repo.status_impl().unwrap();
    assert_eq!(status.unstaged.len(), 1);
    assert_eq!(status.unstaged[0].path, Path::new("0.txt"));
    assert!(std::fs::read(&counter).unwrap().len() > count.len());
    git_success(workdir, &["add", "0.txt"]);
    let status = repo.status_impl().unwrap();
    assert!(status.unstaged.is_empty());
    assert_eq!(status.staged.len(), 1);
    assert_eq!(status.staged[0].path, Path::new("0.txt"));
}

#[test]
fn one_small_plain_touch_does_not_clone_a_large_index() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path();
    init_test_repo(workdir);
    git_success(workdir, &["config", "core.trustctime", "false"]);
    let timestamp = filetime::FileTime::now().unix_seconds() - 30;
    for number in 0..=super::STAT_REFRESH_SMALL_INDEX_ENTRIES {
        let name = format!("{number:03}.txt");
        write_file(workdir, &name, "unchanged\n");
        crate::test_support::set_file_mtime(
            workdir.join(name),
            filetime::FileTime::from_unix_time(timestamp, 0),
        )
        .unwrap();
    }
    git_success(workdir, &["add", "."]);
    git_success(workdir, &["commit", "-qm", "seed"]);
    crate::test_support::set_file_mtime(
        workdir.join("000.txt"),
        filetime::FileTime::from_unix_time(timestamp + 1, 0),
    )
    .unwrap();
    let repo = open_repo(workdir);
    assert!(repo.status_impl().unwrap().unstaged.is_empty());
    assert!(repo.stat_refreshed_index.lock().unwrap().is_none());
}

#[test]
fn filesystem_cache_configuration_preserves_status_and_is_fresh_per_scan() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path();
    init_test_repo(workdir);
    write_file(workdir, "file.txt", "base\n");
    write_file(workdir, "nested/deleted.txt", "base\n");
    git_success(workdir, &["add", "."]);
    git_success(workdir, &["commit", "-qm", "seed"]);
    let repo = open_repo(workdir);
    for enabled in [false, true] {
        git_success(
            workdir,
            &[
                "config",
                "core.fscache",
                if enabled { "true" } else { "false" },
            ],
        );
        assert_eq!(
            super::filesystem_cache_enabled(&repo.status_repo()),
            enabled
        );
        assert!(repo.status_impl().unwrap().unstaged.is_empty());
    }
    write_file(workdir, "file.txt", "edit\n");
    std::fs::remove_file(workdir.join("nested/deleted.txt")).unwrap();
    write_file(workdir, "new/file.txt", "new\n");
    let expected = [
        ("file.txt", FileStatusKind::Modified),
        ("nested/deleted.txt", FileStatusKind::Deleted),
        ("new/file.txt", FileStatusKind::Untracked),
    ]
    .map(|(path, kind)| FileStatus {
        path: path.into(),
        kind,
        conflict: None,
        submodule: None,
    });
    for enabled in [false, true] {
        git_success(
            workdir,
            &[
                "config",
                "core.fscache",
                if enabled { "true" } else { "false" },
            ],
        );
        assert_eq!(repo.status_impl().unwrap().unstaged.as_ref(), &expected);
    }
    write_file(workdir, "file.txt", "base\n");
    write_file(workdir, "nested/deleted.txt", "base\n");
    std::fs::remove_file(workdir.join("new/file.txt")).unwrap();
    assert!(repo.status_impl().unwrap().unstaged.is_empty());
    // The application uses gix's lenient opens: invalid values fall back just
    // like absent ones, to the upstream Windows default.
    git_success(workdir, &["config", "core.fscache", "invalid"]);
    assert_eq!(
        super::filesystem_cache_enabled(&repo.status_repo()),
        cfg!(windows)
    );
}

#[cfg(unix)]
#[test]
fn cancellation_interrupts_the_gitlink_subprocess_in_every_status_lane() {
    use gitcomet_core::error::ErrorKind;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    let dir = empty_gitlink_fixture();
    let workdir = dir.path();
    write_file(workdir, &format!("{CHILD}/note.txt"), "content\n");
    let marker = workdir.join(".git/status-started");
    let wrapper = format!(
        "#!/bin/sh\nfor arg in \"$@\"; do\n    if [ \"$arg\" = status ]; then\n        printf started > {}\n        exec sleep 15\n    fi\ndone\nexec git \"$@\"\n",
        shell_path(&marker),
    );
    gitcomet_core::test_support::localized_git::run(
        module_path!(),
        "cancellation_interrupts_the_gitlink_subprocess_in_every_status_lane",
        &wrapper,
        || {
            for lane in ["combined", "worktree", "staged"] {
                let repo = open_repo(workdir);
                let cancellation = CancellationToken::new();
                std::thread::scope(|scope| {
                    let (tx, rx) = mpsc::channel();
                    let token = cancellation.clone();
                    let worker = scope.spawn(move || {
                        tx.send(read_status_lane(&repo, lane, &token)).unwrap();
                    });
                    let deadline = Instant::now() + Duration::from_secs(30);
                    while !marker.exists() && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    let started = marker.exists();
                    cancellation.cancel();
                    let result = rx.recv_timeout(Duration::from_secs(30));
                    worker.join().unwrap();
                    assert!(started, "{lane} subprocess did not start");
                    let error = result
                        .expect("cancelled Git must stop promptly")
                        .unwrap_err();
                    assert!(
                        matches!(error.kind(), ErrorKind::Cancelled),
                        "{lane}: {error:?}"
                    );
                });
                std::fs::remove_file(&marker).unwrap();
            }
        },
    );
}

#[test]
fn pre_cancelled_gitlink_status_never_starts_the_subprocess() {
    let dir = empty_gitlink_fixture();
    let workdir = dir.path();
    write_file(workdir, &format!("{CHILD}/note.txt"), "content\n");
    let repo = open_repo(workdir);
    let cancellation = CancellationToken::new();
    cancellation.cancel();
    for lane in ["combined", "worktree", "staged"] {
        let (result, commands) =
            crate::command_trace::capture(|| read_status_lane(&repo, lane, &cancellation));
        assert!(matches!(
            result.unwrap_err().kind(),
            gitcomet_core::error::ErrorKind::Cancelled
        ));
        assert!(commands.is_empty(), "{lane}: {commands:?}");
    }
}

fn read_status_lane(
    repo: &super::super::GixRepo,
    lane: &str,
    token: &CancellationToken,
) -> gitcomet_core::services::Result<()> {
    match lane {
        "combined" => repo.status_cancellable_impl(token).map(|_| ()),
        "worktree" => repo.worktree_status_cancellable_impl(token).map(|_| ()),
        "staged" => repo.staged_status_cancellable_impl(token).map(|_| ()),
        _ => unreachable!("unknown status lane"),
    }
}

#[test]
fn gitlink_paths_are_dealt_into_queries_worth_a_process_each() {
    let paths = |count: usize| -> Vec<std::path::PathBuf> {
        (0..count).map(|path| format!("{path:03}").into()).collect()
    };
    // Too few to share out.
    assert_eq!(super::gitlink_queries(paths(15), 8), [paths(15)]);
    assert_eq!(super::gitlink_queries(paths(40), 1), [paths(40)]);
    // Dealt in turn, so that neighbours (one vendor directory, often the
    // large checkouts) land in different queries.
    let queries = super::gitlink_queries(paths(20), 8);
    assert_eq!(queries.len(), 2);
    assert_eq!(
        queries[0],
        paths(20).into_iter().step_by(2).collect::<Vec<_>>()
    );
    assert_eq!(super::gitlink_queries(paths(152), 8).len(), 8);
    assert_eq!(super::gitlink_queries(paths(152), 32).len(), 8);
    let mut all: Vec<_> = super::gitlink_queries(paths(152), 8).concat();
    all.sort();
    assert_eq!(all, paths(152));
}

/// What the index's cached root tree says, and whether the comparison it
/// spares agrees: a root equal to HEAD's tree must mean nothing is staged.
fn cached_tree_says_nothing_is_staged(root: &Path) -> bool {
    let repo = crate::test_support::open_gix(root);
    let tree = crate::refs::head_tree_id_or_empty(&repo).unwrap();
    let index = repo.index_or_empty().unwrap();
    let mut compared = Vec::new();
    super::compare_tree_with_index(&repo, &tree, &index, "test", |change| {
        super::collect_tree_index_change(change, &mut compared, &mut Default::default()).unwrap();
        Ok(std::ops::ControlFlow::Continue(()))
    })
    .unwrap();
    let says = super::index_is_tree(&index, &tree);
    assert!(!says || compared.is_empty(), "{compared:?}");
    let mut staged =
        super::collect_staged_status_from_tree_index(&repo, &index, &tree, &mut Default::default())
            .unwrap();
    staged.sort_by(|a, b| a.path.cmp(&b.path));
    compared.sort_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(staged, compared);
    says
}

#[test]
fn the_cached_root_tree_spares_the_staged_comparison_only_when_nothing_is_staged() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_test_repo(root);
    // Unborn, with an empty index and then a filled one.
    cached_tree_says_nothing_is_staged(root);
    write_file(root, "a/b/one.txt", "one\n");
    write_file(root, "a/two.txt", "two\n");
    write_file(root, "three.txt", "three\n");
    git_success(root, &["add", "."]);
    assert!(!cached_tree_says_nothing_is_staged(root));
    git_success(root, &["commit", "-qm", "seed"]);
    assert!(cached_tree_says_nothing_is_staged(root));

    // A change in the working tree alone leaves the index as HEAD has it.
    write_file(root, "a/b/one.txt", "changed\n");
    assert!(cached_tree_says_nothing_is_staged(root));
    git_success(root, &["add", "a/b/one.txt"]);
    assert!(!cached_tree_says_nothing_is_staged(root));
    git_success(root, &["commit", "-qm", "change"]);
    assert!(cached_tree_says_nothing_is_staged(root));

    write_file(root, "a/new.txt", "new\n");
    git_success(root, &["add", "-N", "a/new.txt"]);
    assert!(!cached_tree_says_nothing_is_staged(root));
    git_success(root, &["reset", "-q"]);
    cached_tree_says_nothing_is_staged(root);
    git_success(root, &["rm", "-q", "--cached", "three.txt"]);
    assert!(!cached_tree_says_nothing_is_staged(root));
    git_success(root, &["reset", "-q", "--hard"]);
    assert!(cached_tree_says_nothing_is_staged(root));

    // Stages of a conflict are not what HEAD has either.
    git_success(root, &["checkout", "-q", "-b", "side"]);
    write_file(root, "a/two.txt", "theirs\n");
    git_success(root, &["commit", "-qam", "theirs"]);
    git_success(root, &["checkout", "-q", "-"]);
    write_file(root, "a/two.txt", "ours\n");
    git_success(root, &["commit", "-qam", "ours"]);
    crate::test_support::git_expect_failure(root, &["merge", "-q", "side"]);
    assert!(!cached_tree_says_nothing_is_staged(root));
    git_success(root, &["merge", "--abort"]);
    cached_tree_says_nothing_is_staged(root);

    // An older HEAD is not what the index was written as.
    git_success(root, &["reset", "-q", "--soft", "HEAD~1"]);
    assert!(!cached_tree_says_nothing_is_staged(root));
}

/// Git does not check the index's trailing checksum when it reads it, only
/// `git fsck` does. Hashing a large index costs more than decoding it.
#[test]
fn an_index_is_read_without_checking_its_checksum_as_git_reads_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_test_repo(root);
    write_file(root, "file.txt", "base\n");
    git_success(root, &["add", "."]);
    git_success(root, &["commit", "-qm", "seed"]);
    write_file(root, "file.txt", "changed\n");
    let before = open_repo(root).status_impl().unwrap();
    assert_eq!(before.unstaged.len(), 1);

    let index = root.join(".git/index");
    let mut bytes = std::fs::read(&index).unwrap();
    *bytes.last_mut().unwrap() ^= 0xff;
    let bytes_end = bytes.last().copied();
    std::fs::write(&index, bytes).unwrap();
    // Without optional locks, or Git writes the index anew.
    let status = ["--no-optional-locks", "status", "--porcelain"];
    let porcelain = crate::test_support::git_stdout(root, &status);
    assert_eq!(porcelain.trim(), "M file.txt");
    assert_eq!(std::fs::read(&index).unwrap().last(), bytes_end.as_ref());
    let after = open_repo(root).status_impl().unwrap();
    assert_eq!(
        (&after.staged, &after.unstaged),
        (&before.staged, &before.unstaged)
    );
}

/// Each side waits for a word from the other, which only arrives when both
/// run at once.
#[test]
fn the_gitlink_query_and_the_walk_run_at_once() {
    use std::sync::mpsc::channel;
    use std::time::Duration;
    let wait = Duration::from_secs(30);
    let (to_walk, from_ask) = channel();
    let (to_ask, from_walk) = channel();
    let (walked, asked) = super::beside(
        move || {
            to_walk.send("asking").unwrap();
            from_walk.recv_timeout(wait)
        },
        move || {
            to_ask.send("walking").unwrap();
            from_ask.recv_timeout(wait)
        },
    );
    assert_eq!((walked, asked), (Ok("asking"), Ok("walking")));
}

#[test]
fn a_submodules_own_status_says_what_changed_in_it() {
    use gitcomet_core::domain::SubmoduleChanges;
    let recorded = gix::ObjectId::from_hex(b"1111111111111111111111111111111111111111").unwrap();
    let changes =
        |status: &str| super::read_checkout_changes(status.as_bytes(), &recorded).unwrap();
    let changed = |commit_changed, tracked_changes, untracked| {
        Some(SubmoduleChanges {
            commit_changed,
            tracked_changes,
            untracked,
        })
    };
    let same = "# branch.oid 1111111111111111111111111111111111111111\n# branch.head main\n";
    assert_eq!(changes(same), None);
    assert_eq!(changes(""), None);
    // Nothing is checked out yet, which Git takes to match any commit.
    assert_eq!(
        changes("# branch.oid (initial)\n# branch.head main\n"),
        None
    );
    assert_eq!(
        changes(
            "# branch.oid 2222222222222222222222222222222222222222\n# branch.head (detached)\n"
        ),
        changed(true, false, false)
    );
    assert_eq!(
        changes(&format!("{same}? new.txt\n")),
        changed(false, false, true)
    );
    for record in [
        "1 .M N... 100644 100644 100644 1111 1111 changed.txt",
        "2 R. N... 100644 100644 100644 1111 1111 R100 to.txt\tfrom.txt",
        "u UU N... 100644 100644 100644 100644 1111 1111 1111 both.txt",
    ] {
        assert_eq!(
            changes(&format!("{same}{record}\n? new.txt\n")),
            changed(false, true, true),
            "{record}"
        );
    }
    // A nested submodule counts as Git counts it: untracked files alone in
    // it are untracked content.
    let nested = |sub: &str| format!("{same}1 .M {sub} 160000 160000 160000 1111 1111 nested\n");
    assert_eq!(changes(&nested("S..U")), changed(false, false, true));
    assert_eq!(changes(&nested("S.MU")), changed(false, true, true));
    assert_eq!(changes(&nested("SC..")), changed(false, true, false));
    // Ignored files are not shown, and would not make it dirty.
    assert_eq!(changes(&format!("{same}! ignored.txt\n")), None);

    // Read to the end past the answer, so that Git can finish writing; no
    // line outlives the next.
    let many: String = (0..10_000).map(|n| format!("? new-{n}.txt\n")).collect();
    let mut status = std::io::Cursor::new(format!("{same}{many}").into_bytes());
    assert!(
        super::read_checkout_changes(&mut status, &recorded)
            .unwrap()
            .is_some()
    );
    assert_eq!(status.position() as usize, status.get_ref().len());
}

/// A child repository in `path` with one commit, its Git directory inside
/// the checkout or, as `git submodule` leaves it, among the parent's modules.
fn commit_child(root: &Path, path: &str, absorbed: bool) -> String {
    let child = root.join(path);
    std::fs::create_dir_all(&child).unwrap();
    if absorbed {
        let modules = root.join(".git/modules").join(path);
        std::fs::create_dir_all(modules.parent().unwrap()).unwrap();
        let separate = format!("--separate-git-dir={}", modules.display());
        git_success(&child, &["init", "-q", &separate]);
        for (key, value) in [("user.name", "t"), ("user.email", "t@example.invalid")] {
            git_success(&child, &["config", key, value]);
        }
        git_success(&child, &["config", "commit.gpgsign", "false"]);
    } else {
        init_test_repo(&child);
    }
    write_file(&child, "tracked.txt", "base\n");
    git_success(&child, &["add", "."]);
    git_success(&child, &["commit", "-qm", "child"]);
    crate::refs::head_oid(&gix::open(&child).unwrap())
        .unwrap()
        .unwrap()
        .to_string()
}

fn add_gitlink(root: &Path, path: &str, oid: &str) {
    git_success(
        root,
        &["update-index", "--add", "--cacheinfo", "160000", oid, path],
    );
}

#[test]
fn checked_out_submodules_are_asked_directly_and_the_rest_through_the_repository() {
    use gix::index::entry::Flags;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_test_repo(root);
    write_file(root, "file.txt", "base\n");
    git_success(root, &["add", "."]);
    git_success(root, &["commit", "-qm", "seed"]);
    let plain = commit_child(root, "plain", false);
    let absorbed = commit_child(root, "absorbed", true);
    add_gitlink(root, "plain", &plain);
    add_gitlink(root, "absorbed", &absorbed);
    // Not checked out, and checked out as something Git may not take for a
    // repository: an empty `.git`, and files with no `.git` at all.
    for path in ["empty", "hollow", "files"] {
        add_gitlink(root, path, &plain);
        std::fs::create_dir(root.join(path)).unwrap();
    }
    std::fs::create_dir(root.join("hollow/.git")).unwrap();
    write_file(root, "files/note.txt", "not a repository\n");
    git_success(root, &["commit", "-qm", "gitlinks"]);

    let select = |staged: &[FileStatus]| {
        let selection = super::gitlink_selection(&gix::open(root).unwrap(), staged).unwrap();
        let checkouts: Vec<_> = selection
            .checkouts
            .iter()
            .map(|(path, oid)| (path.to_str().unwrap().to_owned(), oid.to_string()))
            .collect();
        (checkouts, selection.paths)
    };
    let both = vec![
        ("absorbed".to_owned(), absorbed.clone()),
        ("plain".to_owned(), plain.clone()),
    ];
    let uncertain: Vec<std::path::PathBuf> = vec!["files".into(), "hollow".into()];
    assert_eq!(select(&[]), (both.clone(), uncertain.clone()));

    // A staged change at the gitlink is Git's to report on both sides.
    let staged = FileStatus {
        path: "plain".into(),
        kind: FileStatusKind::Modified,
        conflict: None,
        submodule: None,
    };
    let (checkouts, paths) = select(&[staged]);
    assert_eq!(checkouts, both[..1]);
    assert_eq!(
        paths,
        ["files", "hollow", "plain"].map(std::path::PathBuf::from)
    );

    // So is a gitlink Git is told to assume unchanged.
    let repo = gix::open(root).unwrap();
    let mut index = (*repo.index_or_empty().unwrap()).clone();
    let position = index
        .entries()
        .iter()
        .position(|entry| entry.path(&index) == "absorbed")
        .unwrap();
    index.entries_mut()[position].flags |= Flags::ASSUME_VALID;
    index.write(Default::default(), Default::default()).unwrap();
    let (checkouts, paths) = select(&[]);
    assert_eq!(checkouts, both[1..]);
    assert_eq!(
        paths,
        ["absorbed", "files", "hollow"].map(std::path::PathBuf::from)
    );
}

/// Started from a hook, GitComet carries the `GIT_DIR` and `GIT_INDEX_FILE`
/// of the repository above. Git clears them before it looks into a
/// submodule, and so must the direct question.
#[test]
fn a_checkout_is_asked_without_the_variables_of_the_repository_above() {
    const NAME: &str = "a_checkout_is_asked_without_the_variables_of_the_repository_above";
    const ROOT: &str = "GITCOMET_GITLINK_ENV_TEST_ROOT";
    let Some(root) = std::env::var_os(ROOT).map(std::path::PathBuf::from) else {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_test_repo(root);
        write_file(root, "file.txt", "base\n");
        git_success(root, &["add", "."]);
        git_success(root, &["commit", "-qm", "seed"]);
        let oid = commit_child(root, "child", false);
        add_gitlink(root, "child", &oid);
        write_file(&root.join("child"), "tracked.txt", "changed\n");
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .env(ROOT, root)
            .env("GIT_DIR", root.join(".git"))
            .env("GIT_INDEX_FILE", root.join(".git/index"));
        gitcomet_core::test_support::child_test::run(&mut command, module_path!(), NAME);
        return;
    };
    let oid = crate::refs::head_oid(&gix::open(root.join("child")).unwrap())
        .unwrap()
        .unwrap();
    let token = CancellationToken::new();
    let status = super::gitlink_status_output(
        &root,
        super::GitlinkAsk::Checkout(Path::new("child")),
        &token,
    )
    .expect("Git answers for the checkout");
    let status = String::from_utf8(status).unwrap();
    assert!(
        status.starts_with(&format!("# branch.oid {oid}\n")),
        "{status}"
    );
    assert!(
        status
            .lines()
            .any(|line| line.starts_with("1 .M") && line.ends_with(" tracked.txt")),
        "{status}"
    );
}

/// Asked in a checkout whose `.git` it does not take for a repository, Git
/// looks for one above and would answer for the parent.
#[test]
fn a_checkout_is_never_answered_for_by_the_repository_above_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_test_repo(root);
    write_file(root, "file.txt", "base\n");
    write_file(
        root,
        "untracked/inside.txt",
        "the parent would report this\n",
    );
    git_success(root, &["add", "file.txt"]);
    git_success(root, &["commit", "-qm", "seed"]);
    let token = CancellationToken::new();
    let ask = |path: &str| {
        super::gitlink_status_output(root, super::GitlinkAsk::Checkout(Path::new(path)), &token)
    };
    assert!(matches!(
        ask("untracked").unwrap_err().kind(),
        gitcomet_core::error::ErrorKind::Git(_)
    ));
    let oid = commit_child(root, "child", false);
    let status = String::from_utf8(ask("child").unwrap()).unwrap();
    assert!(
        status.starts_with(&format!("# branch.oid {oid}\n")),
        "{status}"
    );
    assert!(!status.contains("inside.txt"), "{status}");
}

/// Git looks into each checked-out submodule in turn. Asked directly, or
/// through the repository in several queries at once, each must come out as
/// in Git's one query.
#[test]
fn checked_out_gitlinks_read_as_git_reads_them_in_one_query() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_test_repo(root);
    write_file(root, "file.txt", "base\n");
    git_success(root, &["add", "."]);
    git_success(root, &["commit", "-qm", "seed"]);
    let child_path = |child: usize| std::path::PathBuf::from(format!("modules/c{child:02}"));
    let children: Vec<String> = (0..20)
        .map(|child| child_path(child).to_str().unwrap().to_owned())
        .collect();
    for (number, child) in children.iter().enumerate() {
        let oid = commit_child(root, child, number % 2 == 1);
        add_gitlink(root, child, &oid);
    }
    // A submodule of a submodule, recorded before the parent's commit.
    let nesting = root.join(&children[12]);
    let nested = commit_child(&nesting, "nested", false);
    add_gitlink(&nesting, "nested", &nested);
    git_success(&nesting, &["commit", "-qm", "nested"]);
    let oid = crate::refs::head_oid(&gix::open(&nesting).unwrap())
        .unwrap()
        .unwrap()
        .to_string();
    add_gitlink(root, &children[12], &oid);
    git_success(root, &["commit", "-qm", "gitlinks"]);

    // One of each kind of change, in checkouts that different queries get.
    let child = |number: usize| root.join(&children[number]);
    write_file(&child(3), "untracked.txt", "new\n");
    write_file(&child(10), "tracked.txt", "changed\n");
    write_file(&child(17), "tracked.txt", "committed\n");
    git_success(&child(17), &["commit", "-qam", "ahead"]);
    write_file(&child(6), "tracked.txt", "staged\n");
    git_success(&child(6), &["add", "."]);
    write_file(&nesting.join("nested"), "untracked.txt", "new\n");
    // And of what leaves a gitlink as it is: nothing checked out yet, an
    // ignored file, and untracked files the submodule is set not to show.
    std::fs::remove_dir_all(child(4).join(".git")).unwrap();
    std::fs::remove_file(child(4).join("tracked.txt")).unwrap();
    init_test_repo(&child(4));
    write_file(&child(14), ".git/info/exclude", "ignored.txt\n");
    write_file(&child(14), "ignored.txt", "ignored\n");
    git_success(&child(8), &["config", "status.showUntrackedFiles", "no"]);
    write_file(&child(8), "untracked.txt", "new\n");

    let paths: Vec<&str> = children.iter().map(String::as_str).collect();
    let (staged, expected) = gitlink_status_from_git(root, &paths);
    let modified: Vec<_> = expected.iter().map(|entry| entry.path.clone()).collect();
    assert_eq!(modified, [3, 6, 10, 12, 17].map(child_path), "{expected:?}");

    let repo = open_repo(root);
    assert_eq!(
        selected_gitlinks(root, &[]).map(|paths| paths.len()),
        Some(20)
    );
    // Asked before anything is cached: what is staged needs no checkout.
    let token = CancellationToken::new();
    let (staged_alone, commands) =
        crate::command_trace::capture(|| repo.staged_status_cancellable_impl(&token).unwrap());
    assert_eq!(staged_alone, staged);
    assert_eq!(commands.len(), 0, "{commands:?}");
    let (status, commands) = crate::command_trace::capture(|| repo.status_impl().unwrap());
    assert_eq!(*status.unstaged, expected);
    assert_eq!(*status.staged, staged);
    assert_eq!(commands.len(), 20, "one question to each checkout");
    assert_eq!(
        repo.worktree_status_cancellable_impl(&token).unwrap(),
        expected
    );

    let queries = super::gitlink_queries(paths.iter().map(Into::into).collect(), 8);
    assert_eq!(queries.len(), 2);
    let records = super::run_repository_query(root, super::RepositoryQuery::Paths(queries), &token);
    let outputs = super::GitlinkOutputs {
        records,
        modified: Ok(Vec::new()),
    };
    let (mut staged, mut unstaged) = (Vec::new(), Vec::new());
    super::apply_gitlink_outputs(outputs, &mut staged, &mut unstaged).unwrap();
    unstaged.sort_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(unstaged, expected);
    assert!(staged.is_empty());

    // The repository's own untracked files are not Git's to look for here,
    // while untracked files inside a submodule still make it modified.
    write_file(root, "untracked.txt", "new\n");
    let everything = super::RepositoryQuery::Everything;
    let records = super::run_repository_query(root, everything, &token);
    let record = records[0].as_ref().unwrap();
    let records: Vec<_> = record.split(|byte| *byte == 0).collect();
    assert!(!records.iter().any(|record| record.starts_with(b"? ")));
    let gitlinks = |number: usize| {
        let path = children[number].as_bytes();
        records
            .iter()
            .filter(|record| record.ends_with(path))
            .count()
    };
    assert_eq!([3, 12].map(gitlinks), [1, 1]);
}
