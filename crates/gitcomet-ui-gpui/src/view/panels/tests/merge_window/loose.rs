//! Files that are in no Git repository, as other version control systems hand
//! them to a merge tool.

use super::*;
use crate::LooseSides;
use crate::view::conflict_resolver::document::MergeSide;
use gitcomet_core::services::ConflictSide;
use gitcomet_core::text_format::{TextEncoding, TextFormat, encode};
use gitcomet_git_gix::{LooseMergeBackend, LooseMergeFiles};

const OUTPUT: &str = "output.txt";
const SIDES: [&[u8]; 3] = [b"one\nbase\n", b"one\nlocal\n", b"one\nremote\n"];

/// A program writes the base, local and remote version of `output` next to it
/// and asks for them to be merged.
fn versions(
    backend: &LooseMergeBackend,
    folder: &Path,
    output: &str,
    sides: [&[u8]; 3],
) -> FocusedMergetoolConfig {
    let [base, local, remote] =
        ["base", "left", "right"].map(|side| folder.join(format!("{side}_{output}")));
    for (path, bytes) in [&base, &local, &remote].into_iter().zip(sides) {
        std::fs::write(path, bytes).unwrap();
    }
    backend.add(LooseMergeFiles {
        base: Some(base.clone()),
        local: local.clone(),
        remote: remote.clone(),
        directory: folder.to_path_buf(),
        output: output.into(),
    });
    FocusedMergetoolConfig {
        repo_path: folder.to_path_buf(),
        loose_sides: Some(LooseSides {
            base: Some(base),
            local,
            remote,
        }),
        ..test_support::config(output)
    }
}

/// A window for one file. Without `output` the merged file does not exist.
fn open<'a>(
    cx: &'a mut gpui::TestAppContext,
    sides: [&[u8]; 3],
    output: Option<&[u8]>,
) -> (MergeRun<'a>, CallerPresence) {
    let directory = crate::test_support::canonical_tempdir();
    let backend = LooseMergeBackend::default();
    let first = versions(&backend, directory.path(), OUTPUT, sides);
    if let Some(output) = output {
        std::fs::write(directory.path().join(OUTPUT), output).unwrap();
    }
    MergeRun::open(cx, directory, Arc::new(backend), first)
}

fn bytes_on_disk(run: &MergeRun) -> Option<Vec<u8>> {
    std::fs::read(run.directory.path().join(OUTPUT)).ok()
}

fn take_remote(run: &mut MergeRun) {
    let merge = merge_view(run.cx, &run.view);
    run.cx
        .update(|_, app| merge.update(app, |merge, cx| merge.pick_all(MergeSide::Remote, cx)));
    draw_and_drain_test_window(run.cx);
}

fn type_in_result(run: &mut MergeRun, text: &str) {
    let renderer = crate::view::test_support::diff_renderer(run.cx, &run.view);
    run.cx
        .update(|_, app| renderer.update(app, |pane, cx| type_at_end(pane, text, cx)));
    draw_and_drain_test_window(run.cx);
}

/// Wait until the save that a click asked for is refused.
fn refusal(run: &mut MergeRun) -> String {
    run.click("conflict_save_close");
    wait_for_conflict_save(run.cx, &run.view);
    let mut messages = run.messages();
    assert_eq!(messages.len(), 1, "{messages:?}");
    messages.remove(0)
}

fn utf16(text: &str) -> Vec<u8> {
    let format = TextFormat {
        encoding: TextEncoding::UTF_16LE,
        bom: true,
    };
    encode(text, format).unwrap().into_owned()
}

/// Jujutsu makes an empty file for the result, and other programs make none.
#[gpui::test]
fn a_result_without_text_opens_as_a_conflict(cx: &mut gpui::TestAppContext) {
    for output in [Some(&b""[..]), None] {
        let (mut run, _presence) = open(cx, SIDES, output);
        run.shows(OUTPUT);
        let merge = merge_progress(run.cx, &run.view).expect("a merge");
        assert_eq!(merge.result, "one\nbase\n", "nobody decided the conflict");
        assert_eq!(merge.open, [0]);
        run.click("conflict_save_close");
        assert_eq!(bytes_on_disk(&run).as_deref(), output, "it is not merged");

        run.save();
        run.wait_for_answers(&[(OUTPUT, 0)]);
        assert_eq!(run.on_disk(OUTPUT), "one\nlocal\n");
    }
}

/// The program finds an empty result, and knows that the conflict is there
/// still.
#[gpui::test]
fn closing_without_a_save_leaves_the_result_as_it_was(cx: &mut gpui::TestAppContext) {
    let (mut run, _presence) = open(cx, SIDES, Some(b""));
    run.shows(OUTPUT);
    shortcuts::bind_app_keys_and_global_diff_fallback_for_test(run.cx);
    run.cx.simulate_keystrokes("escape");
    run.cx.cx.update(|app| app.shutdown());
    let answers = run.answers.lock().unwrap().clone();
    assert_eq!(answers, [(OUTPUT.to_string(), 1)]);
    assert_eq!(bytes_on_disk(&run).as_deref(), Some(&b""[..]));
}

#[gpui::test]
fn a_new_result_is_written_as_the_local_side_is(cx: &mut gpui::TestAppContext) {
    let latin = |text: &str| {
        let format = TextFormat {
            encoding: TextEncoding::WINDOWS_1252,
            bom: false,
        };
        encode(text, format).unwrap().into_owned()
    };
    let cafe = "Caf\u{e9} cr\u{e8}me\r\n";
    let kanji = "\u{6771}\u{4eac}\r\n";
    let cases: [(&str, [Vec<u8>; 3], Vec<u8>); 4] = [
        (
            "CRLF",
            [
                b"one\r\nbase\r\n".to_vec(),
                b"one\r\nlocal\r\n".to_vec(),
                b"one\nremote\n".to_vec(),
            ],
            b"one\r\nremote\r\n".to_vec(),
        ),
        (
            "LF beside CRLF",
            [
                b"one\r\nbase\r\n".to_vec(),
                b"one\nlocal\n".to_vec(),
                b"one\r\nremote\r\n".to_vec(),
            ],
            b"one\nremote\n".to_vec(),
        ),
        (
            "UTF-16 with a byte-order mark",
            [utf16("base\n"), utf16("local\n"), utf16("remote\n")],
            utf16("remote\n"),
        ),
        (
            "a remote side that the local encoding cannot hold",
            [
                latin(cafe),
                latin(&cafe.replace("cr", "CR")),
                kanji.as_bytes().to_vec(),
            ],
            kanji.as_bytes().to_vec(),
        ),
    ];
    for (name, [base, local, remote], expected) in cases {
        let (mut run, _presence) = open(cx, [&base, &local, &remote], Some(b""));
        run.shows(OUTPUT);
        take_remote(&mut run);
        run.click("conflict_save_close");
        run.wait_for_answers(&[(OUTPUT, 0)]);
        assert_eq!(bytes_on_disk(&run), Some(expected), "{name}");
    }
}

/// The merge itself has CRLF already. Pasted text need not.
#[gpui::test]
fn text_put_in_a_new_result_gets_the_local_sides_line_endings(cx: &mut gpui::TestAppContext) {
    let sides: [&[u8]; 3] = [b"base\r\n", b"local\r\n", b"remote\n"];
    let (mut run, _presence) = open(cx, sides, Some(b""));
    run.shows(OUTPUT);
    take_remote(&mut run);
    type_in_result(&mut run, "pasted\n");
    run.click("conflict_save_close");
    run.wait_for_answers(&[(OUTPUT, 0)]);
    assert_eq!(run.on_disk(OUTPUT), "remote\r\npasted\r\n");
}

/// What is on screen has replacement characters that the side does not have.
#[gpui::test]
fn a_side_that_does_not_decode_is_never_saved(cx: &mut gpui::TestAppContext) {
    let mut malformed = utf16("remote\n");
    malformed.extend_from_slice(&[0x00, 0xd8]);
    let (mut run, _presence) = open(
        cx,
        [&utf16("base\n"), &utf16("local\n"), &malformed],
        Some(b""),
    );
    run.shows(OUTPUT);
    take_remote(&mut run);
    let message = refusal(&mut run);
    assert!(
        message.contains("The Remote side isn't valid UTF-16LE, so saving would lose bytes."),
        "{message}"
    );
    assert_eq!(bytes_on_disk(&run).as_deref(), Some(&b""[..]));
    assert!(run.answers.lock().unwrap().is_empty());
}

/// The other side can't be written back either, but for another reason.
#[gpui::test]
fn a_refused_save_names_the_side_that_does_not_decode(cx: &mut gpui::TestAppContext) {
    // The euro sign in a form that is read but never written.
    let lossy: &[u8] = b"\x80\n";
    let malformed: &[u8] = b"\xff\n";
    for (local, remote, named) in [(lossy, malformed, "Remote"), (malformed, lossy, "Local")] {
        let (mut run, _presence) = open(cx, [b"base\n", local, remote], Some(b""));
        run.shows(OUTPUT);
        let gb18030 = TextEncoding::from_label("gb18030").unwrap();
        let renderer = crate::view::test_support::diff_renderer(run.cx, &run.view);
        run.cx.update(|_, app| {
            renderer.update(app, |pane, cx| {
                pane.set_text_encoding_override(Some(gb18030), cx)
            })
        });
        run.wait("the sides in the other encoding", |_, app| {
            let format = renderer.read(app).conflict_output_text_format();
            format.is_some_and(|format| format.malformed)
        });
        take_remote(&mut run);
        let message = refusal(&mut run);
        assert!(
            message.contains(&format!("The {named} side isn't valid GB18030")),
            "{message}"
        );
        assert_eq!(bytes_on_disk(&run).as_deref(), Some(&b""[..]));
    }
}

#[gpui::test]
fn a_whole_version_is_written_as_it_is(cx: &mut gpui::TestAppContext) {
    let sides: [&[u8]; 3] = [
        b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\xff\xd7",
        b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\xff\xd8",
        b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\xff\xd9\n",
    ];
    let (mut run, _presence) = open(cx, sides, Some(b""));
    let renderer = crate::view::test_support::diff_renderer(run.cx, &run.view);
    run.wait("the choice of a version", |_, app| {
        let resolver = &renderer.read(app).conflict_resolver;
        resolver.path.as_deref() == Some(Path::new(OUTPUT)) && resolver.uses_side_picker()
    });
    run.click("binary_use_theirs");
    run.wait_for_answers(&[(OUTPUT, 0)]);
    assert_eq!(bytes_on_disk(&run).as_deref(), Some(sides[2]));
}

#[gpui::test]
fn files_asked_for_together_share_a_window_wherever_they_are(cx: &mut gpui::TestAppContext) {
    let elsewhere = crate::test_support::canonical_tempdir();
    let directory = crate::test_support::canonical_tempdir();
    let folder = directory.path().to_path_buf();
    let backend = LooseMergeBackend::default();
    let first = versions(&backend, &folder, OUTPUT, SIDES);
    let (mut run, _first) = MergeRun::open(cx, directory, Arc::new(backend.clone()), first);
    run.shows(OUTPUT);
    assert_eq!(run.list(), ["output.txt (1 conflict left) *"]);
    assert!(!run.goes_on(), "nobody knows whether another file comes");

    // One more in the folder that is open already, and one of the same name.
    let second = versions(&backend, &folder, "second.txt", SIDES);
    let _second = run.ask_for(second);
    let twin = versions(&backend, elsewhere.path(), OUTPUT, SIDES);
    let _twin = run.ask_for(twin);
    let here = folder.join(OUTPUT).display().to_string();
    let there = elsewhere.path().join(OUTPUT).display().to_string();
    assert_eq!(
        run.list(),
        [
            format!("{here} (1 conflict left) *"),
            "second.txt (opens next) *".to_string(),
            format!("{there} (waiting) *"),
        ]
    );
    assert!(run.goes_on());

    // Unsaved work stays while a file of the other folder is on screen.
    take_local(run.cx, &run.view);
    let show = |run: &mut MergeRun, index: usize| {
        let files = run.files();
        run.cx
            .update(|_, app| assert!(files.update(app, |files, cx| files.show(index, cx))));
    };
    // It came after the store had read which files of the folder conflict.
    show(&mut run, 1);
    run.shows("second.txt");
    show(&mut run, 2);
    let renderer = crate::view::test_support::diff_renderer(run.cx, &run.view);
    run.wait("the file of the other folder", |view, app| {
        let there = view.active_repo().map(|repo| repo.spec.workdir.as_path());
        let merge = renderer.read(app).merge_view();
        there == Some(elsewhere.path())
            && merge.is_some_and(|merge| merge.read(app).document().is_some())
    });
    assert_eq!(merge_result(run.cx, &run.view), "one\nbase\n");
    take_remote(&mut run);
    run.click("conflict_save_close");
    run.wait_for_answers(&[(OUTPUT, 0)]);
    let saved = std::fs::read(elsewhere.path().join(OUTPUT)).unwrap();
    assert_eq!(saved, b"one\nremote\n");
    assert!(!folder.join(OUTPUT).exists());

    run.shows(OUTPUT);
    assert_eq!(merge_result(run.cx, &run.view), "one\nlocal\n");
    run.click("conflict_save_close");
    run.wait_for_answers(&[(OUTPUT, 0), (OUTPUT, 0)]);
    assert_eq!(run.on_disk(OUTPUT), "one\nlocal\n");

    run.shows("second.txt");
    assert!(!run.goes_on());
    run.save();
    run.wait_for_answers(&[(OUTPUT, 0), (OUTPUT, 0), ("second.txt", 0)]);
    assert_eq!(run.on_disk("second.txt"), "one\nlocal\n");
}

/// Somebody goes back before the window has the file of the other folder.
#[gpui::test]
fn a_file_of_another_folder_can_be_left_at_once(cx: &mut gpui::TestAppContext) {
    let elsewhere = crate::test_support::canonical_tempdir();
    let directory = crate::test_support::canonical_tempdir();
    let backend = LooseMergeBackend::default();
    let first = versions(&backend, directory.path(), OUTPUT, SIDES);
    let (mut run, _first) = MergeRun::open(cx, directory, Arc::new(backend.clone()), first);
    run.shows(OUTPUT);
    let other = versions(&backend, elsewhere.path(), "other.txt", SIDES);
    let _other = run.ask_for(other);
    take_local(run.cx, &run.view);
    let before = run.store.snapshot();
    let files = run.files();
    for index in [1, 0] {
        run.cx
            .update(|_, app| assert!(files.update(app, |files, cx| files.show(index, cx))));
    }
    run.is_behind(before);

    run.shows(OUTPUT);
    assert_eq!(merge_result(run.cx, &run.view), "one\nlocal\n");
    run.click("conflict_save_close");
    run.wait_for_answers(&[(OUTPUT, 0)]);
    assert_eq!(run.on_disk(OUTPUT), "one\nlocal\n");
    run.shows("other.txt");
    run.save();
    run.wait_for_answers(&[(OUTPUT, 0), ("other.txt", 0)]);
}

/// Blame is on from the diff view, and has nothing to say here.
#[gpui::test]
fn nobody_is_asked_who_wrote_the_lines(cx: &mut gpui::TestAppContext) {
    let (mut run, first) = open(cx, SIDES, None);
    let renderer = crate::view::test_support::diff_renderer(run.cx, &run.view);
    run.cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.set_annotate_enabled(true, cx);
            assert!(!pane.toggle_blame(cx));
        })
    });
    run.shows(OUTPUT);
    let state = run.store.snapshot();
    let blame = &state.repos[0].conflict_state.blame;
    for side in [ConflictSide::Ours, ConflictSide::Theirs] {
        assert!(matches!(blame.lines(side), Loadable::NotLoaded));
    }
    let host = run
        .cx
        .update(|_, app| run.view.read(app).popover_host.clone());
    let menu = PopoverKind::MergetoolSettingsMenu;
    let model = run
        .cx
        .update(|_, app| host.update(app, |host, cx| host.context_menu_model(&menu, cx)));
    let is_offered = model.expect("the settings").items.iter().any(|item| {
        matches!(item, ContextMenuItem::Entry { label, disabled_reason: None, .. }
            if label.as_ref() == "Blame")
    });
    assert!(!is_offered);

    // The message about a program that is gone does not blame Git.
    take_local(run.cx, &run.view);
    drop(first);
    run.cx.run_until_parked();
    let messages = run.messages();
    assert_eq!(
        messages,
        ["The other program stopped waiting for output.txt. Saving still writes the file."]
    );
}
