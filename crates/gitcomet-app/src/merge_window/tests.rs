use super::*;
use std::sync::mpsc;

/// A repository, and the place where its window listens.
struct Fixture {
    directory: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        std::fs::create_dir(directory.path().join("repo")).unwrap();
        Self { directory }
    }

    fn instance(&self) -> PathBuf {
        self.directory.path().join("windows").join("window.json")
    }

    fn file(&self, name: &str) -> FocusedMergetoolConfig {
        FocusedMergetoolConfig {
            repo_path: self.directory.path().join("repo"),
            conflicted_file_path: name.into(),
            label_local: "ours".into(),
            label_remote: "theirs".into(),
            label_base: "before".into(),
            loose_sides: None,
        }
        .validated()
        .unwrap()
    }

    /// The same file, from a program other than Git.
    fn loose_file(&self, name: &str) -> FocusedMergetoolConfig {
        let folder = self.directory.path();
        FocusedMergetoolConfig {
            loose_sides: Some(LooseSides {
                base: Some(folder.join("base")),
                local: folder.join("left"),
                remote: folder.join("right"),
            }),
            ..self.file(name)
        }
    }

    fn listen(&self) -> (BrokerServer, MergeRequestReceiver) {
        listen(&self.instance(), &LooseMerges::default())
            .unwrap()
            .expect("nobody else listens")
    }

    /// Hands `name` over as another process does, and tells what that process
    /// exits with.
    fn call(&self, name: &str) -> mpsc::Receiver<Option<i32>> {
        self.call_for(self.file(name))
    }

    fn call_for(&self, file: FocusedMergetoolConfig) -> mpsc::Receiver<Option<i32>> {
        let (sender, answer) = mpsc::channel();
        let instance = self.instance();
        thread::spawn(move || {
            let _ = sender.send(hand_over(&instance, &file));
        });
        answer
    }
}

fn next(requests: &MergeRequestReceiver) -> MergeRequest {
    requests
        .recv_timeout(Duration::from_secs(10))
        .expect("a file is handed over")
}

fn exit(answer: &mpsc::Receiver<Option<i32>>) -> Option<i32> {
    answer
        .recv_timeout(Duration::from_secs(10))
        .expect("the call ends")
}

fn args(words: &[&str]) -> Vec<OsString> {
    words.iter().map(Into::into).collect()
}

#[test]
fn the_hidden_option_leaves_every_other_way_to_write_a_merge() {
    let merge = args(&[
        "gitcomet", "--L1", "Base", "base", "ours", "theirs", "-o", "out",
    ]);
    for at in [1, 3, merge.len()] {
        let mut with_option = merge.clone();
        with_option.splice(at..at, args(&[WINDOW_OPTION, "/state/window.json"]));
        for foreground in [false, true] {
            assert_eq!(
                MergeWindow::from_args(with_option.clone(), foreground),
                (
                    merge.clone(),
                    MergeWindow::Listening("/state/window.json".into())
                )
            );
        }
    }
    assert_eq!(
        MergeWindow::from_args(merge.clone(), false),
        (merge.clone(), MergeWindow::Shared(merge.clone()))
    );
    assert_eq!(
        MergeWindow::from_args(merge.clone(), true),
        (merge.clone(), MergeWindow::Own)
    );
}

#[test]
fn each_call_exits_with_what_its_file_ended_with() {
    let fixture = Fixture::new();
    let (_server, requests) = fixture.listen();
    let calls = ["saved.txt", "cancelled.txt", "failed.txt"].map(|name| {
        let answer = fixture.call(name);
        let mut request = next(&requests);
        assert_eq!(request.file, fixture.file(name));
        request.caller.taken();
        (request, answer)
    });
    // The last one first: every call has a connection of its own.
    let outcomes = [
        MergeOutcome::Saved,
        MergeOutcome::Cancelled,
        MergeOutcome::Failed,
    ];
    for ((request, answer), outcome) in calls.into_iter().zip(outcomes).rev() {
        assert!(answer.try_recv().is_err(), "nothing is decided yet");
        request.caller.answer(outcome);
        assert_eq!(exit(&answer), Some(outcome.exit_code()));
    }
}

#[test]
fn a_call_opens_a_window_itself_when_none_takes_its_file() {
    let fixture = Fixture::new();
    assert_eq!(exit(&fixture.call("a.txt")), None, "nobody listens");

    let (server, requests) = fixture.listen();
    let refused = fixture.call("a.txt");
    drop(next(&requests));
    assert_eq!(exit(&refused), None, "a window that did not want it");

    drop(requests);
    assert_eq!(exit(&fixture.call("a.txt")), None, "a window that closed");

    let descriptor = std::fs::read(fixture.instance()).unwrap();
    drop(server);
    assert!(!fixture.instance().exists());
    std::fs::write(fixture.instance(), descriptor).unwrap();
    assert_eq!(
        exit(&fixture.call("a.txt")),
        None,
        "a window that ended without removing its file"
    );
}

#[test]
fn a_window_that_ends_without_an_answer_is_an_error() {
    let fixture = Fixture::new();
    let (_server, requests) = fixture.listen();
    let answer = fixture.call("a.txt");
    let mut request = next(&requests);
    request.caller.taken();
    drop(request);
    assert_eq!(exit(&answer), Some(exit_code::ERROR));
}

#[test]
fn the_window_hears_when_a_call_was_interrupted() {
    let fixture = Fixture::new();
    let (_server, requests) = fixture.listen();
    let descriptor = read_descriptor(&fixture.instance()).unwrap();
    let mut call = connect_to_descriptor(&descriptor, &PROTOCOL).unwrap();
    serde_json::to_writer(
        &mut call,
        &WireMerge::new(&descriptor, &fixture.file("a.txt")),
    )
    .unwrap();
    call.write_all(b"\n").unwrap();
    let mut request = next(&requests);
    request.caller.taken();
    let gone = request.caller.gone().expect("a process can end");
    let (sender, left) = mpsc::channel();
    thread::spawn(move || {
        smol::block_on(gone.wait());
        sender.send(()).unwrap();
    });
    assert!(left.recv_timeout(Duration::from_millis(100)).is_err());
    drop(call);
    left.recv_timeout(Duration::from_secs(10)).unwrap();
}

#[test]
fn a_window_only_takes_files_of_a_worktree_from_whoever_read_its_descriptor() {
    let fixture = Fixture::new();
    let (_server, requests) = fixture.listen();
    let descriptor = read_descriptor(&fixture.instance()).unwrap();
    let send = |change: &dyn Fn(&mut WireMerge)| {
        let mut wire = WireMerge::new(&descriptor, &fixture.file("a.txt"));
        change(&mut wire);
        let mut call = connect_to_descriptor(&descriptor, &PROTOCOL).unwrap();
        serde_json::to_writer(&mut call, &wire).unwrap();
        call.write_all(b"\n").unwrap();
        // The other end closes without an answer.
        call.set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut reply = Vec::new();
        call.read_to_end(&mut reply).unwrap();
        assert!(reply.is_empty());
    };
    send(&|wire| wire.token.push('x'));
    send(&|wire| wire.version += 1);
    send(&|wire| wire.product.push('x'));
    send(&|wire| wire.file = WirePath::from_path(Path::new("../outside.txt")));
    send(&|wire| wire.repository = WirePath::from_path(Path::new("/nowhere/at/all")));
    assert!(requests.recv_timeout(Duration::from_millis(1)).is_none());
}

#[test]
fn only_one_process_is_the_window_of_a_repository() {
    let fixture = Fixture::new();
    let (server, requests) = fixture.listen();
    let loose = LooseMerges::default();
    assert!(listen(&fixture.instance(), &loose).unwrap().is_none());
    let code = serve_window(&fixture.instance(), &loose, |_, _| {
        panic!("the other one opens it")
    });
    assert_eq!(code, exit_code::SUCCESS);
    drop(requests);
    drop(server);
    assert!(listen(&fixture.instance(), &loose).unwrap().is_some());
}

#[test]
fn every_repository_and_display_has_a_window_of_its_own() {
    let fixture = Fixture::new();
    let key = |repository: &str, displays: [&str; 2]| {
        let file = FocusedMergetoolConfig {
            repo_path: repository.into(),
            ..fixture.file("a.txt")
        };
        instance_key(&file, displays.map(OsString::from))
    };
    let loose = |folder: &str, displays: [&str; 2]| {
        let file = FocusedMergetoolConfig {
            repo_path: folder.into(),
            ..fixture.loose_file("a.txt")
        };
        instance_key(&file, displays.map(OsString::from))
    };
    let first = key("/repo", [":0", ""]);
    assert_eq!(first, key("/repo", [":0", ""]));
    for other in [
        key("/other", [":0", ""]),
        key("/repo", [":1", ""]),
        key("/repo", ["", ":0"]),
        loose("/repo", [":0", ""]),
    ] {
        assert_ne!(first, other);
    }
    // The files in no repository share one, wherever they are.
    let shared = loose("/tmp/one", [":0", ""]);
    assert_eq!(shared, loose("/tmp/two", [":0", ""]));
    assert_ne!(shared, loose("/tmp/one", [":1", ""]));
}

/// Another program made these files, and the window has to know where their
/// versions are before it opens them.
#[test]
#[cfg(feature = "gix")]
fn a_file_in_no_repository_comes_with_its_versions() {
    let fixture = Fixture::new();
    let folder = fixture.directory.path();
    for side in ["base", "left", "right"] {
        std::fs::write(folder.join(side), side).unwrap();
    }
    let loose = LooseMerges::default();
    let (_server, requests) = listen(&fixture.instance(), &loose).unwrap().unwrap();
    let opened = |file: &FocusedMergetoolConfig| {
        let repo = loose.backend_for(file)?.open(&file.repo_path).unwrap();
        let session = repo.conflict_session(&file.conflicted_file_path, None);
        let session = session.unwrap().expect("a conflict");
        let sides = [&session.base, &session.ours, &session.theirs];
        Some(sides.map(|side| side.as_text().map(str::to_string)))
    };

    let mut without_base = fixture.loose_file("second.txt");
    without_base.loose_sides.as_mut().unwrap().base = None;
    for (file, base) in [
        (fixture.loose_file("first.txt"), Some("base")),
        (without_base, None),
    ] {
        let answer = fixture.call_for(file.clone());
        let mut request = next(&requests);
        assert_eq!(request.file, file);
        request.caller.taken();
        assert_eq!(
            opened(&request.file),
            Some([base, Some("left"), Some("right")].map(|side| side.map(str::to_string)))
        );
        request.caller.answer(MergeOutcome::Saved);
        assert_eq!(exit(&answer), Some(exit_code::SUCCESS));
    }

    // Somebody merges other versions into a file that the window has.
    let mut other = fixture.loose_file("first.txt");
    other.loose_sides.as_mut().unwrap().local = folder.join("base");
    let refused = fixture.call_for(other.clone());
    drop(next(&requests));
    assert_eq!(exit(&refused), None);
    let local = |file| opened(file).and_then(|[_, local, _]| local);
    assert_eq!(local(&other).as_deref(), Some("left"));

    let in_a_repository = fixture.file("a.txt");
    loose.add(&in_a_repository);
    assert_eq!(opened(&in_a_repository), None);
}

/// The window opens the first file before it can say that it has it.
#[test]
#[cfg(feature = "gix")]
fn the_versions_of_the_first_file_are_known_when_the_window_opens() {
    let fixture = Fixture::new();
    let folder = fixture.directory.path();
    for side in ["base", "left", "right"] {
        std::fs::write(folder.join(side), side).unwrap();
    }
    let instance = fixture.instance();
    let file = fixture.loose_file("first.txt");
    let window = thread::spawn({
        let instance = instance.clone();
        move || {
            let loose = LooseMerges::default();
            serve_window(&instance, &loose, |mut first, _more| {
                let backend = loose.backend_for(&first.file).expect("it is in none");
                let repo = backend.open(&first.file.repo_path).unwrap();
                let session = repo.conflict_session(&first.file.conflicted_file_path, None);
                assert!(session.unwrap().is_some());
                first.caller.taken();
                first.caller.answer(MergeOutcome::Saved);
                0
            })
        }
    });
    let started = Instant::now();
    let code = loop {
        match hand_over(&instance, &file) {
            None if started.elapsed() < Duration::from_secs(10) => {
                thread::sleep(Duration::from_millis(10));
            }
            code => break code,
        }
    };
    assert_eq!(code, Some(exit_code::SUCCESS));
    assert_eq!(window.join().unwrap(), 0);
}

/// The window process of the test below: it saves every file, except for one
/// that is cancelled, and closes after `last.txt`.
fn be_a_window(instance: &Path) {
    serve_window(instance, &LooseMerges::default(), |first, more| {
        let mut request = Some(first);
        while let Some(MergeRequest { file, mut caller }) = request {
            caller.taken();
            let name = file.conflicted_file_path;
            caller.answer(if name == Path::new("cancelled.txt") {
                MergeOutcome::Cancelled
            } else {
                MergeOutcome::Saved
            });
            if name == Path::new("last.txt") {
                break;
            }
            request = more.recv_timeout(Duration::from_secs(20));
        }
        0
    });
}

#[test]
fn the_first_call_starts_the_window_that_the_next_ones_find() {
    const WINDOW: &str = "GITCOMET_TEST_MERGE_WINDOW";
    if let Some(instance) = std::env::var_os(WINDOW) {
        be_a_window(Path::new(&instance));
        return;
    }
    let fixture = Fixture::new();
    let instance = fixture.instance();
    let start = || {
        Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "merge_window::tests::the_first_call_starts_the_window_that_the_next_ones_find",
            ])
            .env(WINDOW, &instance)
            .stdout(Stdio::null())
            .spawn()
    };
    let none = || panic!("the window is open already");
    assert_eq!(
        merge_at(&instance, &fixture.file("a.txt"), start),
        Some(exit_code::SUCCESS)
    );
    assert_eq!(
        merge_at(&instance, &fixture.file("cancelled.txt"), none),
        Some(MergeOutcome::Cancelled.exit_code())
    );
    assert_eq!(
        merge_at(&instance, &fixture.file("last.txt"), none),
        Some(exit_code::SUCCESS)
    );
}

#[test]
fn a_call_merges_by_itself_when_the_window_cannot_start() {
    let fixture = Fixture::new();
    let file = fixture.file("a.txt");
    let started = Instant::now();
    assert_eq!(
        merge_at(&fixture.instance(), &file, || Err(io::Error::other(
            "no such program"
        ))),
        None
    );
    // A process that ends without listening, like one without a display.
    let ends = || {
        Command::new(std::env::current_exe().unwrap())
            .arg("--list")
            .stdout(Stdio::null())
            .spawn()
    };
    assert_eq!(merge_at(&fixture.instance(), &file, ends), None);
    assert!(
        started.elapsed() < LISTEN_TIMEOUT,
        "it does not wait for it"
    );
}
