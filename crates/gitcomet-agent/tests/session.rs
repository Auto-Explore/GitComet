use gitcomet_core::agent::{
    Hello, Mode, Open, PROTOCOL, Reply, Request, Session, read_handshake, read_reply, write_frame,
    write_handshake,
};
use gitcomet_core::domain::BlameSource;
use std::{path::Path, process::Command};

fn fixture(root: &Path) {
    let git = |args: &[&str]| {
        assert!(
            gitcomet_core::wsl::git_command_in(root, args.iter().copied())
                .unwrap()
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "-q"]);
    std::fs::write(root.join("sample"), "hello\n").unwrap();
    git(&["add", "sample"]);
    git(&[
        "-c",
        "user.name=Tester",
        "-c",
        "user.email=test@example.com",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-qm",
        "initial",
    ]);
    std::fs::write(root.join("sample"), "hello\nworld\n").unwrap();
}

#[test]
fn persistent_reads_and_protocol_mismatch() {
    let dir = tempfile::tempdir().unwrap();
    fixture(dir.path());
    let home = tempfile::tempdir().unwrap();
    let command = |version: &str| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_gitcomet-agent"));
        cmd.env("HOME", home.path())
            .env("LOCALAPPDATA", home.path())
            .env("XDG_STATE_HOME", home.path());
        cmd.arg(version);
        cmd
    };
    assert!(!command("wrong").output().unwrap().status.success());
    let mut child = Session::spawn(command(PROTOCOL)).unwrap();
    let mut input = child.0.stdout.take().unwrap();
    assert!(
        read_handshake::<Hello>(&mut input)
            .unwrap()
            .supports(&Mode::Read)
    );
    write_handshake(
        child.0.stdin.as_mut().unwrap(),
        &Open {
            mode: Mode::Read,
            root: dir.path().to_owned(),
        },
    )
    .unwrap();
    assert!(read_handshake::<bool>(&mut input).unwrap());
    let mut call = |request: Request| -> Reply {
        write_frame(child.0.stdin.as_mut().unwrap(), &request).unwrap();
        read_reply(&mut input).unwrap()
    };
    assert!(matches!(
        call(Request::Blame(
            "../outside".into(),
            BlameSource::Revision(None)
        )),
        Reply::Unavailable
    ));
    let Reply::Stats(stats) = call(Request::Stats(None)) else {
        panic!("missing stats")
    };
    assert_eq!(stats.unstaged[Path::new("sample")].additions, Some(1));
    // A native temporary directory keeps the reference backend off the WSL
    // route. Compare every annotation field with the actual stdio reply.
    use gitcomet_core::{domain::DiffArea, services::GitBackend};
    let local = gitcomet_git_gix::GixBackend.open(dir.path()).unwrap();
    let path = Path::new("sample");
    let mut compare = |path: &Path, source: BlameSource| {
        let expected = match &source {
            BlameSource::Revision(rev) => local.blame_file(path, rev.as_deref()),
            BlameSource::WorkingTree(area) => local.blame_worktree_file(path, *area),
        }
        .unwrap();
        let Reply::Blame(lines) = call(Request::Blame(path.into(), source.clone())) else {
            panic!("missing blame for {source:?}")
        };
        assert_eq!(lines, expected, "{source:?}");
        lines
    };
    let lines = compare(path, BlameSource::Revision(Some("HEAD".into())));
    assert_eq!(lines[0].line, "hello");
    assert_eq!(&*lines[0].author, "Tester");
    let expected_commit = lines[0].commit_id.clone();
    local.stage(&[path]).unwrap();
    std::fs::write(dir.path().join(path), "hello\nworld\nextra\n").unwrap();
    assert_eq!(
        compare(path, BlameSource::WorkingTree(DiffArea::Staged)).len(),
        2
    );
    assert_eq!(
        compare(path, BlameSource::WorkingTree(DiffArea::Unstaged)).len(),
        3
    );
    std::fs::write(dir.path().join(path), "hello\n").unwrap();
    local.stage(&[path]).unwrap();
    let renamed = Path::new("renamed");
    std::fs::rename(dir.path().join(path), dir.path().join(renamed)).unwrap();
    local.stage(&[path, renamed]).unwrap();
    let lines = compare(renamed, BlameSource::WorkingTree(DiffArea::Staged));
    assert_eq!(lines[0].commit_id, expected_commit);
    drop(child.0.stdin.take());
    assert!(child.0.wait().unwrap().success());
    assert_eq!(
        std::fs::read_dir(home.path()).unwrap().count(),
        0,
        "read session left state behind"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn watch_reports_external_edits_and_stops_on_eof() {
    use gitcomet_state::{model::RepoWatchCoverage, store::agent_watch::Event};
    use std::{sync::mpsc, time::Duration};
    let dir = tempfile::tempdir().unwrap();
    fixture(dir.path());
    let mut command = Command::new(env!("CARGO_BIN_EXE_gitcomet-agent"));
    let home = tempfile::tempdir().unwrap();
    command
        .env("HOME", home.path())
        .env("XDG_STATE_HOME", home.path());
    command.arg(PROTOCOL);
    let mut child = Session::spawn(command).unwrap();
    let mut input = child.0.stdout.take().unwrap();
    assert!(
        read_handshake::<Hello>(&mut input)
            .unwrap()
            .supports(&Mode::Watch)
    );
    write_handshake(
        child.0.stdin.as_mut().unwrap(),
        &Open {
            mode: Mode::Watch,
            root: dir.path().to_owned(),
        },
    )
    .unwrap();
    assert!(read_handshake::<bool>(&mut input).unwrap());
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        while let Ok(event) = gitcomet_core::agent::read_frame::<Event>(&mut input) {
            tx.send(event).unwrap();
        }
    });
    let next = || rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(matches!(next(), Event::Coverage(RepoWatchCoverage::Full)));
    std::fs::write(dir.path().join("sample"), "changed\n").unwrap();
    assert!(matches!(next(),Event::Change(change) if change.worktree));
    drop(child.0.stdin.take());
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(10)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    ));
    reader.join().unwrap();
    assert!(child.0.wait().unwrap().success());
    assert_eq!(
        std::fs::read_dir(home.path()).unwrap().count(),
        0,
        "watch session left state behind"
    );
}

#[cfg(windows)]
#[test]
#[ignore = "requires GITCOMET_WSL_AGENT and a writable GITCOMET_WSL_TEST_ROOT share"]
fn live_wsl_literal_backslash_in_status() {
    use gitcomet_core::services::{CancellationToken, GitBackend};
    use gitcomet_git_gix::GixBackend;

    let dir = tempfile::tempdir_in(std::env::var_os("GITCOMET_WSL_TEST_ROOT").unwrap()).unwrap();
    let root = dir.path();
    fixture(root);
    // The WSL share exposes a literal backslash as U+F05C.
    std::fs::write(root.join("foo\u{f05c}bar"), "first\nsecond\n").unwrap();
    let repo = GixBackend.open(root).unwrap();
    let cancel = CancellationToken::new();
    let status = repo.status(&cancel).unwrap();
    let stats = repo
        .uncommitted_line_stats_for_status(&status, &cancel)
        .unwrap();
    let (path, lines) = stats.unstaged.get_key_value(Path::new(r"foo\bar")).unwrap();
    assert_eq!(path.as_os_str(), r"foo\bar");
    assert_eq!(lines.additions, Some(2));

    std::fs::create_dir(root.join("foo")).unwrap();
    std::fs::write(root.join("foo/bar"), "nested\n").unwrap();
    let err = repo.status(&cancel).unwrap_err();
    assert!(err.to_string().contains("cannot distinguish WSL paths"));
}

#[cfg(windows)]
#[test]
#[ignore = "requires GITCOMET_WSL_AGENT and a writable GITCOMET_WSL_TEST_ROOT share"]
fn live_wsl_store_refresh() {
    use gitcomet_core::services::{CancellationToken, GitBackend};
    use gitcomet_git_gix::GixBackend;
    use gitcomet_state::{model::RepoWatchCoverage, msg::Msg, store::AppStore};
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };
    let dir = tempfile::tempdir_in(std::env::var_os("GITCOMET_WSL_TEST_ROOT").unwrap()).unwrap();
    let root = dir.path();
    fixture(root);
    let location = gitcomet_core::wsl::routing_location(root).unwrap();
    let (mut child, connection) = gitcomet_core::agent::wsl_launcher(&location, Mode::Read)
        .expect("agent is configured")
        .spawn()
        .unwrap();
    let (mut input, mut output) = connection.connect().expect("agent handshake");
    write_frame(&mut output, &Request::Stats(None)).unwrap();
    let Reply::Stats(stats) = read_reply(&mut input).unwrap() else {
        panic!("missing agent stats")
    };
    assert_eq!(stats.unstaged[Path::new("sample")].additions, Some(1));
    drop(output);
    assert!(child.0.wait().unwrap().success());
    let repo = GixBackend.open(root).unwrap();
    let cancel = CancellationToken::new();
    let status = repo.status(&cancel).unwrap();
    let stopped = CancellationToken::new();
    stopped.cancel();
    let child_token = CancellationToken::new().with_parent(stopped.clone());
    for source in [
        BlameSource::Revision(None),
        BlameSource::WorkingTree(gitcomet_core::domain::DiffArea::Unstaged),
    ] {
        let err = repo
            .blame_cancellable(Path::new("sample"), &source, &child_token)
            .unwrap_err();
        assert!(matches!(
            err.kind(),
            gitcomet_core::error::ErrorKind::Cancelled
        ));
    }
    assert!(repo.uncommitted_line_stats(&stopped).is_err());
    assert!(
        repo.uncommitted_line_stats_for_status(&status, &stopped)
            .is_err()
    );
    let stats = repo
        .uncommitted_line_stats_for_status(&status, &cancel)
        .unwrap();
    assert_eq!(stats.unstaged[Path::new("sample")].additions, Some(1));
    assert_eq!(
        repo.blame_file(Path::new("sample"), Some("HEAD")).unwrap()[0].line,
        "hello"
    );
    assert!(gitcomet_core::process::install_git_executable_path(None).is_available());
    drop(repo);
    let (store, _events) = AppStore::new_test(Arc::new(GixBackend));
    store.set_auto_fetch_allowed(false);
    store.dispatch(Msg::OpenRepo(root.into()));
    let wait = |name: &str, staged: bool| {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let state = store.snapshot();
            if let Some(repo) = state.repos.first()
                && repo.watch_coverage == RepoWatchCoverage::Full
                && let Some(entries) = (if staged {
                    repo.staged_status_entries()
                } else {
                    repo.worktree_status_entries()
                })
                && entries.iter().any(|entry| entry.path == Path::new(name))
            {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "waiting for {name}, coverage {:?}",
                state.repos.first().map(|r| r.watch_coverage)
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    wait("sample", false);
    assert!(
        gitcomet_core::wsl::wsl_command(&location.distro, "touch")
            .arg(format!("{}/external", location.linux_path))
            .status()
            .unwrap()
            .success()
    );
    wait("external", false);
    assert!(
        gitcomet_core::wsl::git_command_in(root, ["add", "external"])
            .unwrap()
            .status()
            .unwrap()
            .success()
    );
    wait("external", true);
    // The WSL share can refuse removal while a refresh still holds a file.
    store
        .shutdown_for_test()
        .recv_timeout(Duration::from_secs(30))
        .unwrap();
    drop(store);
    dir.close().expect("remove WSL watcher fixture");
}

#[cfg(windows)]
#[test]
#[ignore = "large WSL fixture, requires a bundled agent and GITCOMET_WSL_TEST_ROOT"]
fn live_wsl_large_blame_keeps_reader_available() {
    use gitcomet_core::services::{CancellationToken, GitBackend};
    use gitcomet_git_gix::GixBackend;

    let dir = tempfile::tempdir_in(std::env::var_os("GITCOMET_WSL_TEST_ROOT").unwrap()).unwrap();
    let root = dir.path();
    fixture(root);
    // Repeated commit metadata should be stored only once.
    let count = 250_000;
    std::fs::write(root.join("large"), "annotate me\n".repeat(count)).unwrap();
    for args in [
        &["add", "large"][..],
        &[
            "-c",
            "user.name=Tester",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "large",
        ],
    ] {
        assert!(
            gitcomet_core::wsl::git_command_in(root, args.iter().copied())
                .unwrap()
                .status()
                .unwrap()
                .success()
        );
    }
    let location = gitcomet_core::wsl::routing_location(root).unwrap();
    let (mut child, connection) = gitcomet_core::agent::wsl_launcher(&location, Mode::Read)
        .unwrap()
        .spawn()
        .unwrap();
    let (mut input, mut output) = connection.connect().unwrap();
    for (path, expected, text) in [("large", count, "annotate me"), ("sample", 1, "hello")] {
        write_frame(
            &mut output,
            &Request::Blame(path.into(), BlameSource::Revision(None)),
        )
        .unwrap();
        let Reply::Blame(lines) = read_reply(&mut input).unwrap() else {
            panic!("missing blame for {path}")
        };
        assert_eq!(lines.len(), expected);
        assert!(
            lines
                .iter()
                .all(|l| l.line == text && &*l.author == "Tester")
        );
    }
    drop(output);
    assert!(child.0.wait().unwrap().success());

    // Exercise the Windows backend too. Simultaneous reads must deliver
    // each response to the right caller, then leave the handle reusable.
    let repo = GixBackend.open(root).unwrap();
    let cancel = CancellationToken::new();
    let status = repo.status(&cancel).unwrap();
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let blame = scope.spawn(|| {
            start.wait();
            repo.blame_file(Path::new("large"), None).unwrap()
        });
        start.wait();
        let stats = repo
            .uncommitted_line_stats_for_status(&status, &cancel)
            .unwrap();
        assert_eq!(stats.unstaged[Path::new("sample")].additions, Some(1));
        assert_eq!(blame.join().unwrap().len(), count);
    });
    assert_eq!(
        repo.blame_file(Path::new("sample"), None).unwrap()[0].line,
        "hello"
    );
}

#[cfg(windows)]
#[test]
#[ignore = "requires GITCOMET_WSL_AGENT and a writable GITCOMET_WSL_TEST_ROOT share"]
fn live_wsl_read_session_tracks_index_worktree_and_head() {
    use gitcomet_core::domain::DiffArea;
    let dir = tempfile::Builder::new()
        .prefix("read café ")
        .tempdir_in(std::env::var_os("GITCOMET_WSL_TEST_ROOT").unwrap())
        .unwrap();
    let root = dir.path();
    fixture(root);
    let location = gitcomet_core::wsl::routing_location(root).unwrap();
    let launch = || {
        gitcomet_core::agent::wsl_launcher(&location, Mode::Read)
            .expect("agent is configured")
            .spawn()
            .unwrap()
    };
    // Abandon an upload before the greeting. A new connection must be independent.
    drop(launch());
    let (mut child, connection) = launch();
    let (mut input, mut output) = connection.connect().unwrap();
    let mut call = |request: Request| -> Reply {
        write_frame(&mut output, &request).unwrap();
        read_reply(&mut input).unwrap()
    };
    let sample = Path::new("sample");
    let Reply::Stats(before) = call(Request::Stats(None)) else {
        panic!("missing initial stats")
    };
    assert_eq!(before.unstaged[sample].additions, Some(1));
    let git = |args: &[&str]| {
        assert!(
            gitcomet_core::wsl::git_command_in(root, args.iter().copied())
                .unwrap()
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["add", "sample"]);
    std::fs::write(root.join(sample), "hello\nworld\nextra\n").unwrap();
    let Reply::Stats(after) = call(Request::Stats(None)) else {
        panic!("missing updated stats")
    };
    assert_eq!(after.staged[sample].additions, Some(1));
    assert_eq!(after.unstaged[sample].additions, Some(1));
    let head = BlameSource::Revision(Some("HEAD".into()));
    let mut last_line = |source| {
        let Reply::Blame(lines) = call(Request::Blame(sample.into(), source)) else {
            panic!("missing blame")
        };
        lines.last().unwrap().line.to_string()
    };
    assert_eq!(last_line(head.clone()), "hello");
    assert_eq!(
        last_line(BlameSource::WorkingTree(DiffArea::Staged)),
        "world"
    );
    assert_eq!(
        last_line(BlameSource::WorkingTree(DiffArea::Unstaged)),
        "extra"
    );
    git(&[
        "-c",
        "user.name=Tester",
        "-c",
        "user.email=test@example.com",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-qm",
        "advance",
    ]);
    assert_eq!(last_line(head), "world");
    let Reply::Stats(committed) = call(Request::Stats(None)) else {
        panic!("missing post-commit stats")
    };
    assert!(committed.staged.is_empty());
    assert_eq!(committed.unstaged[sample].additions, Some(1));
    drop(output);
    assert!(child.0.wait().unwrap().success());
}
