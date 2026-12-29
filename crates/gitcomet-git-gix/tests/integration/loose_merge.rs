//! The merge tool on files that are in no repository.

use gitcomet_core::conflict_session::{ConflictPayload, ConflictSession};
use gitcomet_core::domain::{FileConflictKind, FileStatusKind};
use gitcomet_core::error::ErrorKind;
use gitcomet_core::services::{CancellationToken, GitBackend, GitRepository};
use gitcomet_core::text_format::{LineEnding, TextEncoding, TextFormat, encode};
use gitcomet_git_gix::{LooseMergeBackend, LooseMergeFiles};
use std::fs;
use std::path::Path;
use std::sync::Arc;

const OUTPUT: &str = "output.txt";

struct Merge {
    dir: tempfile::TempDir,
    has_base: bool,
}

impl Merge {
    fn new(base: Option<&[u8]>, local: &[u8], remote: &[u8]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        if let Some(base) = base {
            fs::write(dir.path().join("base"), base).unwrap();
        }
        fs::write(dir.path().join("local"), local).unwrap();
        fs::write(dir.path().join("remote"), remote).unwrap();
        Self {
            dir,
            has_base: base.is_some(),
        }
    }

    fn open(&self) -> Arc<dyn GitRepository> {
        let root = self.dir.path();
        LooseMergeBackend::new(LooseMergeFiles {
            base: self.has_base.then(|| root.join("base")),
            local: root.join("local"),
            remote: root.join("remote"),
            directory: root.to_path_buf(),
            output: OUTPUT.into(),
        })
        .open(root)
        .unwrap()
    }

    fn session(&self) -> ConflictSession {
        self.open()
            .conflict_session(Path::new(OUTPUT), None)
            .unwrap()
            .expect("the output is the conflict")
    }
}

fn utf16(text: &str) -> Vec<u8> {
    let format = TextFormat {
        encoding: TextEncoding::UTF_16LE,
        bom: true,
    };
    encode(text, format).unwrap().into_owned()
}

#[test]
fn the_output_is_the_one_conflict() {
    for (base, kind) in [
        (Some(&b"base\n"[..]), FileConflictKind::BothModified),
        (None, FileConflictKind::BothAdded),
    ] {
        let merge = Merge::new(base, b"local\n", b"remote\n");
        let status = merge.open().status(&CancellationToken::new()).unwrap();
        assert!(status.staged.is_empty());
        let [file] = status.unstaged.as_slice() else {
            panic!("{:?}", status.unstaged);
        };
        assert_eq!(file.path, Path::new(OUTPUT));
        assert_eq!(file.kind, FileStatusKind::Conflicted);
        assert_eq!(file.conflict, Some(kind));
        assert_eq!(merge.session().conflict_kind, kind);
    }
}

/// An output with no text yet is not a merge result, so nothing stands in for
/// it; one with text is what the user goes on from.
#[test]
fn only_an_output_with_text_is_read_as_one() {
    let merge = Merge::new(Some(b"base\n"), b"local\n", b"remote\n");
    let output = merge.dir.path().join(OUTPUT);
    for (content, unwritten) in [(None, true), (Some(""), true), (Some("started\n"), false)] {
        if let Some(content) = content {
            fs::write(&output, content).unwrap();
        }
        let repo = merge.open();
        assert_eq!(
            repo.conflict_output_is_unwritten(Path::new(OUTPUT)),
            unwritten,
            "{content:?}"
        );
        let session = merge.session();
        assert_eq!(
            session.current.as_ref().and_then(ConflictPayload::as_text),
            content.filter(|_| !unwritten),
        );
        assert_eq!(session.output_format.is_some(), unwritten, "{content:?}");
        assert_eq!(session.unsolved_count(), 1);
    }
    assert!(
        !merge
            .open()
            .conflict_output_is_unwritten(Path::new("local"))
    );
}

/// Nothing is known about it, so it is neither empty nor given a format to
/// save in.
#[test]
fn an_output_that_cannot_be_read_is_not_an_unwritten_one() {
    let merge = Merge::new(Some(b"base\n"), b"local\n", b"remote\n");
    fs::create_dir(merge.dir.path().join(OUTPUT)).unwrap();
    assert!(!merge.open().conflict_output_is_unwritten(Path::new(OUTPUT)));
    let session = merge.session();
    assert!(session.current.is_none() && session.output_format.is_none());
}

#[test]
fn a_new_output_keeps_the_local_sides_format_while_every_side_fits_it() {
    let latin = "Caf\u{e9} cr\u{e8}me br\u{fb}l\u{e9}e\n";
    let windows = |text: &str| {
        let format = TextFormat {
            encoding: TextEncoding::WINDOWS_1252,
            bom: false,
        };
        encode(text, format).unwrap().into_owned()
    };
    let cases = [
        (
            "UTF-8",
            [
                b"base\n".to_vec(),
                b"local\n".to_vec(),
                b"remote\n".to_vec(),
            ],
            TextFormat::UTF_8,
        ),
        (
            "UTF-16 with a byte-order mark",
            [utf16("base\n"), utf16("local\n"), b"remote\n".to_vec()],
            TextFormat {
                encoding: TextEncoding::UTF_16LE,
                bom: true,
            },
        ),
        (
            "a legacy local side the others fit",
            [
                windows(latin),
                windows(&latin.replace("br", "BR")),
                windows(latin),
            ],
            TextFormat {
                encoding: TextEncoding::WINDOWS_1252,
                bom: false,
            },
        ),
        (
            "a legacy local side the remote does not fit",
            [
                windows(latin),
                windows(&latin.replace("br", "BR")),
                "\u{6771}\u{4eac} and more\n".as_bytes().to_vec(),
            ],
            TextFormat::UTF_8,
        ),
    ];
    for (name, [base, local, remote], expected) in cases {
        let format = Merge::new(Some(&base), &local, &remote)
            .session()
            .output_format
            .expect(name);
        assert_eq!(format.format, expected, "{name}");
        assert!(format.is_writable(), "{name}");
    }
}

/// Such a side shows replacement characters, which must not be saved.
#[test]
fn a_side_that_does_not_decode_leaves_the_output_unwritable() {
    // An unpaired surrogate.
    let mut malformed = utf16("side\n");
    malformed.extend_from_slice(&[0x00, 0xd8]);
    let good = utf16("other\n");
    for bad in 0..3 {
        let side = |ix: usize| if ix == bad { &malformed } else { &good };
        let session = Merge::new(Some(side(0)), side(1), side(2)).session();
        let format = session.output_format.expect("a format");
        assert!(format.malformed, "side {bad}");
        assert!(!format.is_writable(), "side {bad}");
    }
}

/// Choosing another encoding makes the first kind writable and not the second,
/// so the second is the one to report.
#[test]
fn a_side_that_does_not_decode_counts_over_one_that_would_not_write_back() {
    let encoding = TextEncoding::from_label("gb18030").unwrap();
    // The euro sign in a form that is read but never written.
    let lossy = b"\x80\n";
    let malformed = b"\xff\n";
    for [local, remote] in [[lossy, malformed], [malformed, lossy]] {
        let session = Merge::new(Some(b"base\n"), local, remote)
            .open()
            .conflict_session(Path::new(OUTPUT), Some(encoding))
            .unwrap()
            .unwrap();
        assert!(session.output_format.unwrap().malformed);
    }
}

#[test]
fn an_output_moved_to_utf_8_keeps_the_local_sides_line_endings() {
    let local = b"Caf\xe9 cr\xe8me br\xfbl\xe9e\r\n";
    let remote = "\u{6771}\u{4eac}\n".as_bytes();
    let format = Merge::new(None, local, remote)
        .session()
        .output_format
        .unwrap();
    assert_eq!(format.format, TextFormat::UTF_8);
    assert_eq!(format.line_endings.dominant(), Some(LineEnding::CrLf));
}

#[test]
fn binary_sides_have_no_text_format() {
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\xff\xd8";
    let session = Merge::new(None, PNG, b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\xff\xd9").session();
    assert!(session.ours.is_binary() && session.theirs.is_binary());
    assert!(session.output_format.is_none());
    assert_eq!(session.ours_bytes().unwrap(), PNG);
}

#[test]
fn a_side_that_cannot_be_read_is_an_error() {
    let merge = Merge::new(Some(b"base\n"), b"local\n", b"remote\n");
    fs::remove_file(merge.dir.path().join("remote")).unwrap();
    let repo = merge.open();
    let path = Path::new(OUTPUT);
    for error in [
        repo.conflict_session(path, None).unwrap_err(),
        repo.conflict_file_stages(path).unwrap_err(),
    ] {
        assert!(
            matches!(error.kind(), ErrorKind::Io(std::io::ErrorKind::NotFound)),
            "{error}"
        );
        assert!(error.to_string().contains("remote"), "{error}");
    }
}

/// It was a file when the merge window started. A plain read would wait for
/// somebody to write to it.
#[cfg(unix)]
#[test]
fn a_side_that_became_a_pipe_is_refused_without_waiting() {
    let merge = Merge::new(None, b"local\n", b"remote\n");
    let local = merge.dir.path().join("local");
    fs::remove_file(&local).unwrap();
    let made = std::process::Command::new("mkfifo").arg(&local).status();
    assert!(made.expect("run mkfifo").success());
    let repo = merge.open();
    let (answer, answered) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let session = repo.conflict_session(Path::new(OUTPUT), None);
        answer.send(session.map(|_| ()))
    });
    let error = answered
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("an answer without a writer")
        .unwrap_err();
    assert!(error.to_string().contains("local"), "{error}");
}

#[test]
fn a_side_is_taken_as_it_is() {
    let merge = Merge::new(None, b"local\r\n", b"remote\n");
    assert_eq!(
        merge
            .open()
            .checked_out_conflict_side(Path::new(OUTPUT), b"local\r\n")
            .unwrap(),
        b"local\r\n"
    );
}

#[test]
fn only_the_outputs_folder_opens() {
    let merge = Merge::new(None, b"local\n", b"remote\n");
    let other = tempfile::tempdir().unwrap();
    let files = LooseMergeFiles {
        base: None,
        local: merge.dir.path().join("local"),
        remote: merge.dir.path().join("remote"),
        directory: merge.dir.path().to_path_buf(),
        output: OUTPUT.into(),
    };
    let backend = LooseMergeBackend::new(files);
    let error = backend.open(other.path()).err().expect("not this merge");
    assert!(matches!(error.kind(), ErrorKind::NotARepository));
    assert!(!backend.remembers_repositories());
}
