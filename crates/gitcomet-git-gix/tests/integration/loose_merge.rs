//! The merge tool on files that are in no repository.

use gitcomet_core::conflict_session::{ConflictResolverStrategy, ConflictSession};
use gitcomet_core::domain::{FileConflictKind, FileStatusKind};
use gitcomet_core::error::ErrorKind;
use gitcomet_core::services::{CancellationToken, GitBackend, GitRepository, WorktreePathKind};
use gitcomet_core::text_format::{LineEnding, TextEncoding, TextFormat, encode};
use gitcomet_git_gix::{LooseMergeBackend, LooseMergeFiles};
use std::fs;
use std::path::{Path, PathBuf};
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

    fn files(&self) -> LooseMergeFiles {
        let root = self.dir.path();
        LooseMergeFiles {
            base: self.has_base.then(|| root.join("base")),
            local: root.join("local"),
            remote: root.join("remote"),
            directory: root.to_path_buf(),
            output: OUTPUT.into(),
        }
    }

    fn open(&self) -> Arc<dyn GitRepository> {
        let backend = LooseMergeBackend::default();
        backend.add(self.files());
        backend.open(self.dir.path()).unwrap()
    }

    fn session(&self) -> ConflictSession {
        self.open()
            .conflict_session(Path::new(OUTPUT), None)
            .unwrap()
            .expect("the output is the conflict")
    }
}

fn conflicted(repo: &dyn GitRepository) -> Vec<PathBuf> {
    let status = repo.status(&CancellationToken::new()).unwrap();
    let files = status.unstaged.iter();
    files.map(|file| file.path.clone()).collect()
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

/// A tool creates the file empty, does not create it, or puts the local side
/// into it. Nobody merged any of these, so the merge starts anew.
#[test]
fn only_an_output_that_somebody_merged_is_a_result() {
    let merge = Merge::new(Some(b"base\n"), b"local\n", b"remote\n");
    let output = merge.dir.path().join(OUTPUT);
    for (content, is_new, starts_anew) in [
        (None, true, true),
        (Some(""), true, true),
        (Some("local\r\n"), false, true),
        (Some("base\n"), false, false),
        (Some("merged\n"), false, false),
    ] {
        if let Some(content) = content {
            fs::write(&output, content).unwrap();
        }
        let session = merge.session();
        assert_eq!(session.is_left_unmerged, starts_anew, "{content:?}");
        assert_eq!(session.output_format.is_some(), is_new, "{content:?}");
        let current = session.current.as_ref().expect("the file was looked at");
        assert_eq!(current.as_text(), content);
        let plan = session.merge_plan.expect("a plan");
        assert_eq!(plan.unresolved_count(), 1);
    }
}

/// Nothing is known about it, so it is neither empty nor given a format to
/// save in.
#[test]
fn an_output_that_cannot_be_read_is_not_an_empty_one() {
    let merge = Merge::new(Some(b"base\n"), b"local\n", b"remote\n");
    fs::create_dir(merge.dir.path().join(OUTPUT)).unwrap();
    let session = merge.session();
    assert!(session.current.is_none() && session.output_format.is_none());
    assert!(!session.is_left_unmerged);
}

#[test]
fn files_are_added_while_their_folder_is_open() {
    let backend = LooseMergeBackend::default();
    let first = Merge::new(Some(b"base\n"), b"local\n", b"remote\n");
    let folder = first.dir.path();
    backend.add(first.files());
    let repo = backend.open(folder).unwrap();
    assert_eq!(conflicted(&*repo), [Path::new(OUTPUT)]);

    let second = LooseMergeFiles {
        output: "second.txt".into(),
        local: folder.join("remote"),
        ..first.files()
    };
    backend.add(second);
    let elsewhere = Merge::new(None, b"other\n", b"side\n");
    backend.add(elsewhere.files());
    assert_eq!(
        conflicted(&*repo),
        [Path::new(OUTPUT), Path::new("second.txt")]
    );
    let ours = |repo: &dyn GitRepository, name: &str| {
        let session = repo.conflict_session(Path::new(name), None).unwrap();
        session.unwrap().ours.as_text().unwrap().to_string()
    };
    assert_eq!(ours(&*repo, OUTPUT), "local\n");
    assert_eq!(ours(&*repo, "second.txt"), "remote\n");

    // The same name in another folder is another file.
    let other = backend.open(elsewhere.dir.path()).unwrap();
    assert_eq!(conflicted(&*other), [Path::new(OUTPUT)]);
    assert_eq!(ours(&*other, OUTPUT), "other\n");

    // The last merge into a file is the one that is asked for.
    backend.add(LooseMergeFiles {
        local: folder.join("base"),
        ..first.files()
    });
    assert_eq!(conflicted(&*repo).len(), 2);
    assert_eq!(ours(&*repo, OUTPUT), "base\n");
}

/// The folder can be a home folder or the one for temporary files.
#[test]
fn nothing_below_the_folder_is_watched() {
    let merge = Merge::new(None, b"local\n", b"remote\n");
    let backend = LooseMergeBackend::default();
    let mut matcher = backend
        .worktree_ignore_matcher(merge.dir.path())
        .unwrap()
        .expect("a matcher");
    for (path, kind, ignored) in [
        (OUTPUT, WorktreePathKind::File, false),
        (OUTPUT, WorktreePathKind::Unknown, false),
        ("folder", WorktreePathKind::Directory, true),
        ("folder/output.txt", WorktreePathKind::File, true),
        ("folder/output.txt", WorktreePathKind::Unknown, true),
    ] {
        let found = matcher.is_ignored(Path::new(path), kind).unwrap();
        assert_eq!(found, ignored, "{path} {kind:?}");
    }
}

#[test]
fn an_output_with_text_keeps_its_format() {
    let merge = Merge::new(Some(b"base\n"), b"local\n", b"remote\n");
    fs::write(merge.dir.path().join(OUTPUT), utf16("merged\n")).unwrap();
    let session = merge.session();
    assert_eq!(session.current.unwrap().as_text(), Some("merged\n"));
    let format = session.current_format.expect("the format it was read in");
    assert_eq!(format.format.encoding, TextEncoding::UTF_16LE);
    assert!(session.output_format.is_none());
}

/// Subversion puts its markers around both sides as they are, whatever their
/// encodings.
#[test]
fn an_output_with_markers_is_read_in_the_encodings_of_its_sides() {
    let local = b"Caf\xe9 cr\xe8me br\xfbl\xe9e maison\n";
    let remote = "Caf\u{e9} cr\u{e8}me br\u{fb}l\u{e9}e \u{6771}\u{4eac}\n";
    let merge = Merge::new(
        Some(b"Caf\xe9 cr\xe8me br\xfbl\xe9e\n"),
        local,
        remote.as_bytes(),
    );
    let output = [
        &b"<<<<<<< .mine\n"[..],
        local,
        b"=======\n",
        remote.as_bytes(),
        b">>>>>>> .r2\n",
    ]
    .concat();
    fs::write(merge.dir.path().join(OUTPUT), &output).unwrap();
    let session = merge.session();
    let current = session.current.as_ref().expect("the file was looked at");
    assert_eq!(current.as_bytes(), Some(&output[..]));
    let local = session.ours.as_text().unwrap();
    let expected = format!("<<<<<<< .mine\n{local}=======\n{remote}>>>>>>> .r2\n");
    assert_eq!(current.as_text(), Some(&*expected));
    assert_eq!(session.output_format.unwrap().format, TextFormat::UTF_8);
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

/// Their files are chosen as a whole, although nobody merged the output yet.
#[test]
fn binary_sides_have_no_text_format() {
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\xff\xd8";
    let session = Merge::new(None, PNG, b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\xff\xd9").session();
    assert!(session.ours.is_binary() && session.theirs.is_binary());
    assert_eq!(session.strategy, ConflictResolverStrategy::BinarySidePick);
    assert!(session.output_format.is_none());
    assert_eq!(session.ours.as_bytes().unwrap(), PNG);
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
    let backend = LooseMergeBackend::default();
    let other = tempfile::tempdir().unwrap();
    for asked in [merge.dir.path(), other.path()] {
        let error = backend.open(asked).err().expect("no merge of that folder");
        assert!(matches!(error.kind(), ErrorKind::NotARepository));
        backend.add(merge.files());
    }
    assert!(!backend.remembers_repositories());
}
