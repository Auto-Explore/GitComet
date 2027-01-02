use super::*;
use crate::test_support::{git_success, init_test_repo, open_repo};
use gitcomet_core::domain::{DiffArea, DiffTarget};
use gitcomet_core::services::{CancellationToken, GitRepository};
use std::cell::RefCell;
use std::io::Write as _;

thread_local! {
    /// Where the previews of this thread go instead of the user's directory.
    pub(super) static DIRECTORY: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

struct PreviewDirectory(tempfile::TempDir);

impl PreviewDirectory {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        DIRECTORY.set(Some(directory.path().to_owned()));
        Self(directory)
    }

    fn write(&self, name: &str, saved_ago: Duration) {
        let file = File::create(self.0.path().join(name)).unwrap();
        file.set_modified(SystemTime::now() - saved_ago).unwrap();
    }

    /// The names of the files, without the hash and extension of a preview.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(self.0.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .map(|name| name.split('-').next().unwrap().to_owned())
            .collect();
        names.sort_unstable();
        names
    }

    fn prune(&self, limits: Limits, now: SystemTime) {
        prune(self.0.path(), limits, now);
    }
}

impl Drop for PreviewDirectory {
    fn drop(&mut self) {
        DIRECTORY.set(None);
    }
}

#[test]
fn pruning_removes_old_previews_and_keeps_those_a_diff_shows() {
    let previews = PreviewDirectory::new();
    let worktree = tempfile::tempdir().unwrap();
    let root = worktree.path();
    init_test_repo(root);
    std::fs::write(root.join(".gitattributes"), "*.txt encoding=windows-1252\n").unwrap();
    std::fs::write(root.join("menu.txt"), b"caf\xe9\n").unwrap();
    git_success(root, &["add", "."]);
    git_success(root, &["commit", "-m", "menu"]);
    std::fs::write(root.join("menu.txt"), b"cr\xe8me\n").unwrap();
    let repo = open_repo(root);
    let target = DiffTarget::working_tree("menu.txt".into(), DiffArea::Unstaged);
    let load = || {
        repo.diff_file_text(&target, None, &CancellationToken::new())
            .unwrap()
            .unwrap()
    };
    let next_month = SystemTime::now() + Duration::from_secs(30 * 24 * 60 * 60);

    // Each side is read as Git stores it and through a copy in UTF-8.
    let shown = load();
    let in_use = ["preview", "utf8", "utf8", "worktree"];
    assert_eq!(previews.names(), in_use);
    let content = [&shown.old_source, &shown.new_source].map(|source| {
        let source = source.as_ref().unwrap();
        let raw = std::fs::read(source.raw_path.as_ref().unwrap()).unwrap();
        (raw, std::fs::read_to_string(&source.path).unwrap())
    });
    assert_eq!(content[0], (b"caf\xe9\n".to_vec(), "café\n".to_owned()));
    assert_eq!(content[1], (b"cr\xe8me\n".to_vec(), "crème\n".to_owned()));

    previews.write("preview-0123456789abcdef.txt", Duration::ZERO);
    previews.write(".tmpLeft", Duration::ZERO);
    previews.write("notes", Duration::ZERO);
    previews.prune(LIMITS, SystemTime::now());
    assert_eq!(
        previews.names(),
        [
            ".tmpLeft", "notes", "preview", "preview", "utf8", "utf8", "worktree"
        ]
    );
    // The size limit leaves a file that may still be written.
    let nothing = Limits { bytes: 0, ..LIMITS };
    previews.prune(nothing, SystemTime::now());
    assert_eq!(
        previews.names(),
        [".tmpLeft", "notes", "preview", "utf8", "utf8", "worktree"]
    );
    previews.prune(LIMITS, next_month);
    assert_eq!(
        previews.names(),
        ["notes", "preview", "utf8", "utf8", "worktree"]
    );
    assert_eq!(load(), shown, "a refresh keeps the diff that is shown");

    drop(shown);
    previews.prune(LIMITS, next_month);
    assert_eq!(previews.names(), ["notes"]);

    // What was remembered about the removed files does not outlive them.
    let reopened = load();
    let reread = [&reopened.old_source, &reopened.new_source]
        .map(|source| std::fs::read_to_string(&source.as_ref().unwrap().path).unwrap());
    assert_eq!(reread, ["café\n", "crème\n"]);
}

#[test]
fn pruning_removes_the_oldest_previews_until_the_rest_meets_the_size_limit() {
    let previews = PreviewDirectory::new();
    for (name, minutes) in [("preview-1", 1), ("utf8-3", 3), ("worktree-2", 2)] {
        previews.write(name, Duration::from_secs(60 * minutes));
    }
    let shown = lease_saved_preview(&previews.0.path().join("utf8-3")).unwrap();
    let limits = Limits {
        bytes: 2 * MIN_FILE_BYTES,
        ..LIMITS
    };
    previews.prune(limits, SystemTime::now());
    assert_eq!(previews.names(), ["preview", "utf8"]);
    drop(shown);
    let limits = Limits {
        bytes: MIN_FILE_BYTES,
        ..LIMITS
    };
    previews.prune(limits, SystemTime::now());
    assert_eq!(previews.names(), ["preview"]);
}

#[test]
fn a_preview_reused_while_it_is_pruned_stays_readable() {
    let previews = PreviewDirectory::new();
    let directory = previews.0.path();
    let path = directory.join("preview-shared");
    let nothing = Limits { bytes: 0, ..LIMITS };
    std::thread::scope(|scope| {
        let readers = [(); 2].map(|()| {
            scope.spawn(|| {
                let mut written = 0;
                for _ in 0..200 {
                    let mut file = tempfile::NamedTempFile::new_in(directory).unwrap();
                    file.write_all(b"shared").unwrap();
                    let saved = persist_worktree_git_cache_file(file, &path).unwrap();
                    written += usize::from(saved.created);
                    for _ in 0..5 {
                        assert_eq!(std::fs::read(&path).unwrap(), b"shared");
                        std::thread::yield_now();
                    }
                }
                written
            })
        });
        while readers.iter().any(|reader| !reader.is_finished()) {
            prune(directory, nothing, SystemTime::now());
        }
        let written: usize = readers.map(|reader| reader.join().unwrap()).iter().sum();
        assert!(written > 1, "the prune never removed the preview");
    });
}

/// Windows refuses to open a file until whoever removes it is done.
#[cfg(windows)]
#[test]
fn saving_waits_for_the_same_preview_to_become_accessible() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let previews = PreviewDirectory::new();
    let path = previews.0.path().join("preview-shared");
    std::fs::write(&path, b"shared").unwrap();
    let mut file = tempfile::NamedTempFile::new_in(previews.0.path()).unwrap();
    file.write_all(b"shared").unwrap();
    let alone = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    std::thread::scope(|scope| {
        let save = scope.spawn(|| persist_worktree_git_cache_file(file, &path));
        std::thread::sleep(Duration::from_millis(20));
        drop(alone);
        let saved = save.join().unwrap().unwrap();
        assert!(!saved.created, "the preview that was there is kept");
        assert_eq!(std::fs::read(&path).unwrap(), b"shared");
    });
}
