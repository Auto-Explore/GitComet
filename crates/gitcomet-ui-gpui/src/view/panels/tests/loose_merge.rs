//! The merge window on files that are in no repository, loaded by the store
//! itself: what another version control system starts it with.

use super::shortcuts::wait_until;
use super::*;
use crate::view::conflict_resolver::ConflictChoice;
use crate::view::{FocusedMergetoolLabels, FocusedMergetoolViewConfig, GitCometViewConfig};
use gitcomet_core::text_format::{TextEncoding, TextFormat, encode};
use gitcomet_git_gix::{LooseMergeBackend, LooseMergeFiles};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};

const OUTPUT: &str = "output.txt";

struct Merge {
    dir: tempfile::TempDir,
    view: gpui::Entity<super::super::GitCometView>,
    exit_code: Arc<AtomicI32>,
}

impl Merge {
    /// Opens the window on the three sides and waits for the conflict. No
    /// `output` means the file does not exist.
    fn open<'a>(
        cx: &'a mut gpui::TestAppContext,
        [base, local, remote]: [&[u8]; 3],
        output: Option<&[u8]>,
    ) -> (Self, &'a mut gpui::VisualTestContext) {
        let dir = crate::test_support::canonical_tempdir();
        let root = dir.path().to_path_buf();
        for (name, bytes) in [("base", base), ("local", local), ("remote", remote)] {
            std::fs::write(root.join(name), bytes).unwrap();
        }
        if let Some(output) = output {
            std::fs::write(root.join(OUTPUT), output).unwrap();
        }
        let (store, events) =
            AppStore::new_test(Arc::new(LooseMergeBackend::new(LooseMergeFiles {
                base: Some(root.join("base")),
                local: root.join("local"),
                remote: root.join("remote"),
                directory: root.clone(),
                output: OUTPUT.into(),
            })));
        let exit_code = Arc::new(AtomicI32::new(1));
        let config = GitCometViewConfig {
            view_mode: GitCometViewMode::FocusedMergetool,
            focused_mergetool: Some(FocusedMergetoolViewConfig {
                repo_path: root,
                conflicted_file_path: OUTPUT.into(),
                labels: FocusedMergetoolLabels {
                    local: "LOCAL".into(),
                    remote: "REMOTE".into(),
                    base: "BASE".into(),
                },
            }),
            focused_mergetool_exit_code: Some(Arc::clone(&exit_code)),
            ..GitCometViewConfig::default()
        };
        let (view, cx) = cx.add_window_view(|window, cx| {
            super::super::GitCometView::new_with_config(store, events, config, window, cx)
        });
        let merge = Self {
            dir,
            view,
            exit_code,
        };
        merge.wait(cx, "the conflict to show", |pane| {
            pane.conflict_resolver.path.as_deref() == Some(Path::new(OUTPUT))
                && pane.conflict_resolver_conflict_count() > 0
        });
        (merge, cx)
    }

    fn wait(
        &self,
        cx: &mut gpui::VisualTestContext,
        what: &str,
        ready: impl Fn(&DiffRenderer) -> bool,
    ) {
        wait_until(cx, what, |cx| {
            crate::view::test_support::redraw_from_store(&self.view, cx);
            let renderer = self.renderer(cx);
            cx.update(|_, app| ready(renderer.read(app)))
        });
    }

    fn renderer(&self, cx: &mut gpui::VisualTestContext) -> gpui::Entity<DiffRenderer> {
        crate::view::test_support::diff_renderer(cx, &self.view)
    }

    fn save_is_blocked(&self, cx: &mut gpui::VisualTestContext) -> bool {
        self.renderer(cx)
            .update(cx, |pane, cx| pane.conflict_save_check(cx).blocks_save())
    }

    fn pick(&self, cx: &mut gpui::VisualTestContext, choice: ConflictChoice) {
        self.renderer(cx)
            .update(cx, |pane, cx| pane.conflict_resolver_pick_at(0, choice, cx));
        draw_and_drain_test_window(cx);
    }

    fn save_and_close(&self, cx: &mut gpui::VisualTestContext) {
        let button = cx
            .debug_bounds("conflict_save_close")
            .expect("Save & close");
        cx.simulate_click(button.center(), Modifiers::default());
        wait_for_conflict_save(cx, &self.view);
    }

    fn exit_code(&self) -> i32 {
        self.exit_code.load(Ordering::SeqCst)
    }

    fn output(&self) -> Option<Vec<u8>> {
        std::fs::read(self.output_path()).ok()
    }

    fn output_path(&self) -> PathBuf {
        self.dir.path().join(OUTPUT)
    }
}

fn utf16(text: &str) -> Vec<u8> {
    let format = TextFormat {
        encoding: TextEncoding::UTF_16LE,
        bom: true,
    };
    encode(text, format).unwrap().into_owned()
}

/// Jujutsu creates the output empty; another tool may not create it at all.
#[gpui::test]
fn an_unwritten_output_opens_as_a_conflict_to_resolve(cx: &mut gpui::TestAppContext) {
    for output in [Some(&b""[..]), None] {
        let (merge, cx) = Merge::open(
            cx,
            [b"one\nbase\n", b"one\nlocal\n", b"one\nremote\n"],
            output,
        );
        assert!(merge.save_is_blocked(cx), "nothing is picked yet");
        merge.save_and_close(cx);
        assert_eq!(
            merge.output().as_deref(),
            output,
            "a refused save writes nothing"
        );
        assert_eq!(merge.exit_code(), 1, "closing now leaves the conflict");

        merge.pick(cx, ConflictChoice::Theirs);
        assert!(!merge.save_is_blocked(cx));
        merge.save_and_close(cx);
        assert_eq!(merge.output().unwrap(), b"one\nremote\n");
        assert_eq!(merge.exit_code(), 0);
    }
}

#[gpui::test]
fn the_saved_file_is_written_as_the_local_side_is(cx: &mut gpui::TestAppContext) {
    let latin = |text: &str| {
        let format = TextFormat {
            encoding: TextEncoding::WINDOWS_1252,
            bom: false,
        };
        encode(text, format).unwrap().into_owned()
    };
    let cafe = "Caf\u{e9} cr\u{e8}me br\u{fb}l\u{e9}e\r\n";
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
            "a remote side the local encoding cannot hold",
            [
                latin(cafe),
                latin(&cafe.replace("br", "BR")),
                "\u{6771}\u{4eac} \u{3067}\u{3059}\r\n".as_bytes().to_vec(),
            ],
            "\u{6771}\u{4eac} \u{3067}\u{3059}\r\n".as_bytes().to_vec(),
        ),
    ];
    for (name, [base, local, remote], expected) in cases {
        let (merge, cx) = Merge::open(cx, [&base, &local, &remote], Some(b""));
        merge.pick(cx, ConflictChoice::Theirs);
        merge.save_and_close(cx);
        assert_eq!(merge.output().unwrap(), expected, "{name}");
        assert_eq!(merge.exit_code(), 0, "{name}");
    }
}

/// Such sides get no line-by-line plan, but there is still a side to pick.
#[gpui::test]
fn sides_too_large_to_compare_open_as_one_conflict(cx: &mut gpui::TestAppContext) {
    let side = |name: &str| {
        (0..10_000)
            .map(|line| format!("{name}-{line}\n"))
            .collect::<String>()
    };
    let [base, local, remote] = ["base", "local", "remote"].map(side);
    let sides = [base.as_bytes(), local.as_bytes(), remote.as_bytes()];
    let (merge, cx) = Merge::open(cx, sides, Some(b""));
    let conflicts = merge
        .renderer(cx)
        .update(cx, |pane, _| pane.conflict_resolver_conflict_count());
    assert_eq!(conflicts, 1);
    assert!(merge.save_is_blocked(cx));
    merge.pick(cx, ConflictChoice::Theirs);
    merge.save_and_close(cx);
    assert_eq!(merge.output().unwrap(), remote.as_bytes());
}

/// The merge itself has CRLF; pasted text need not.
#[gpui::test]
fn text_put_in_the_output_gets_the_local_sides_line_endings(cx: &mut gpui::TestAppContext) {
    let sides: [&[u8]; 3] = [b"base\r\n", b"local\r\n", b"remote\n"];
    let (merge, cx) = Merge::open(cx, sides, Some(b""));
    merge.pick(cx, ConflictChoice::Theirs);
    let renderer = merge.renderer(cx);
    renderer.update(cx, |pane, cx| {
        pane.conflict_resolver_input.update(cx, |input, cx| {
            let end = input.text().len();
            input.replace_utf8_range(end..end, "pasted\n", cx);
        });
    });
    draw_and_drain_test_window(cx);
    merge.save_and_close(cx);
    assert_eq!(merge.output().unwrap(), b"remote\r\npasted\r\n");
}

/// The text on screen has replacement characters the side does not have.
#[gpui::test]
fn a_side_that_does_not_decode_is_never_saved(cx: &mut gpui::TestAppContext) {
    let mut malformed = utf16("remote\n");
    malformed.extend_from_slice(&[0x00, 0xd8]);
    let (merge, cx) = Merge::open(
        cx,
        [&utf16("base\n"), &utf16("local\n"), &malformed],
        Some(b""),
    );
    merge.pick(cx, ConflictChoice::Theirs);
    merge.save_and_close(cx);
    assert_eq!(merge.output().unwrap(), b"");
    assert_ne!(merge.exit_code(), 0);
    draw_and_drain_test_window(cx);
    let errors = cx.update(|_, app| {
        let toasts = merge.view.read(app).toast_host.read(app);
        toasts.toasts_for_tests(app)
    });
    assert!(
        errors.iter().any(|(_, text)| text
            .contains("The Remote side isn't valid UTF-16LE, so saving would lose bytes.")),
        "{errors:?}"
    );
}

#[gpui::test]
fn a_whole_side_is_written_as_the_file_is(cx: &mut gpui::TestAppContext) {
    let (merge, cx) = Merge::open(cx, [b"base\n", b"local\r\n", b"remote\n"], Some(b""));
    let repo_id = cx.update(|_, app| merge.view.read(app).state.active_repo.unwrap());
    merge.renderer(cx).update(cx, |pane, cx| {
        pane.focused_mergetool_write_side_and_exit(
            repo_id,
            Path::new(OUTPUT),
            ThreeWayColumn::Ours,
            cx,
        );
    });
    wait_for_conflict_save(cx, &merge.view);
    assert_eq!(merge.output().unwrap(), b"local\r\n");
    assert_eq!(merge.exit_code(), 0);
}
