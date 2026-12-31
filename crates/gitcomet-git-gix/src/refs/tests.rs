//! Listing the files backend while Git changes it.
use super::*;
use crate::test_support::{git_success, init_test_repo, open_gix};

fn repo_with_branches(names: &[&str]) -> (tempfile::TempDir, gix::Repository) {
    let dir = tempfile::tempdir().expect("create repository directory");
    init_test_repo(dir.path());
    git_success(dir.path(), &["symbolic-ref", "HEAD", "refs/heads/main"]);
    git_success(dir.path(), &["commit", "-q", "--allow-empty", "-m", "root"]);
    for name in names {
        git_success(dir.path(), &["branch", name]);
    }
    let repo = open_gix(dir.path());
    (dir, repo)
}

fn local_branches(view: &RefsView<'_>) -> Vec<String> {
    view.local_branches()
        .expect("list references")
        .map(|reference| {
            let reference = reference.expect("read a reference");
            reference.name().shorten().to_string()
        })
        .collect()
}

#[test]
fn a_view_lists_branches_that_git_packed_since_its_last_listing() {
    let (dir, repo) = repo_with_branches(&["a", "hotfix/fix"]);
    let view = view(&repo).unwrap();
    let branches = ["a", "hotfix/fix", "main"];
    assert_eq!(local_branches(&view), branches);

    git_success(dir.path(), &["pack-refs", "--all"]);

    assert_eq!(local_branches(&view), branches);
}

/// The local branches that a caller sees which skips those it cannot read.
fn readable_branches(repo: &gix::Repository) -> Vec<String> {
    view(repo)
        .unwrap()
        .local_branches()
        .expect("list references")
        .flatten()
        .map(|reference| reference.name().shorten().to_string())
        .collect()
}

/// A power cut can leave a loose ref empty. Git then ignores the ref, and does
/// not fall back on what the packed-refs file says about it.
#[test]
fn a_broken_loose_ref_hides_the_packed_one() {
    let (dir, repo) = repo_with_branches(&["broken", "hotfix/broken", "z"]);
    git_success(dir.path(), &["pack-refs", "--all"]);
    let heads = repo.common_dir().join("refs/heads");
    std::fs::write(heads.join("broken"), "").unwrap();
    std::fs::create_dir_all(heads.join("hotfix")).unwrap();
    std::fs::write(heads.join("hotfix/broken"), "not an object id\n").unwrap();

    assert_eq!(readable_branches(&repo), ["main", "z"]);
}

#[cfg(unix)]
#[test]
fn a_loose_ref_that_cannot_be_read_hides_the_packed_one() {
    use std::os::unix::fs::PermissionsExt as _;
    let (dir, repo) = repo_with_branches(&["locked", "z"]);
    git_success(dir.path(), &["pack-refs", "--all"]);
    let locked = repo.common_dir().join("refs/heads/locked");
    std::fs::write(&locked, "").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();

    // Permissions do not bind a privileged user; nothing can be shown then.
    if std::fs::read(&locked).is_err() {
        assert_eq!(readable_branches(&repo), ["main", "z"]);
    }
}

#[test]
fn a_cancelled_view_reads_no_loose_refs() {
    let (_dir, repo) = repo_with_branches(&["a"]);
    let cancellation = CancellationToken::new();
    let view = view_cancellable(&repo, &cancellation).unwrap();
    assert_eq!(local_branches(&view), ["a", "main"]);

    cancellation.cancel();

    let error = view.local_branches().err().expect("the listing stops");
    assert!(matches!(error.kind(), ErrorKind::Cancelled), "{error:?}");
}

/// Lists the local branches, in each way there is, while `git` changes them. It
/// can wait until the listing at work is done.
#[cfg(unix)]
fn list_during(
    repo: &gix::Repository,
    git: impl FnOnce(&dyn Fn()) + Send,
    mut check: impl FnMut(&dyn Fn() -> Vec<String>),
) {
    let from_view = || local_branches(&view(repo).unwrap());
    let fast = || match files::try_collect_loose_local_branches_fast(repo).unwrap() {
        Some(branches) => branches.into_iter().map(|branch| branch.name).collect(),
        None => from_view(),
    };
    std::thread::scope(|scope| {
        let (done, listed) = std::sync::mpsc::channel();
        let git = scope.spawn(move || {
            git(&|| {
                listed.try_iter().for_each(drop);
                listed.recv().ok();
            })
        });
        while !git.is_finished() {
            for list in [&from_view as &dyn Fn() -> Vec<String>, &fast] {
                check(list);
                done.send(()).ok();
            }
        }
    });
}

#[cfg(unix)]
#[test]
fn a_branch_is_listed_while_git_packs_it() {
    use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
    use std::time::{Duration, SystemTime};

    let (_dir, repo) = repo_with_branches(&[]);
    let id = head_oid(&repo).unwrap().unwrap();
    let heads = repo.common_dir().join("refs/heads");
    let packed_refs = repo.common_dir().join("packed-refs");
    let new = repo.common_dir().join("packed-refs.new");
    // The number of the last branch that is made, and of the last to go.
    let (made, going) = (AtomicU64::new(0), AtomicU64::new(0));
    let git = |wait_for_listing: &dyn Fn()| {
        for n in 1..=300 {
            let loose = heads.join(format!("fix-{n}"));
            std::fs::hard_link(heads.join("main"), &loose).unwrap();
            made.store(n, SeqCst);
            std::fs::write(&new, format!("{id} refs/heads/fix-{n}\n")).unwrap();
            // gix reads the file again when its time is newer.
            std::fs::File::options()
                .write(true)
                .open(&new)
                .and_then(|file| file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(n)))
                .unwrap();
            std::fs::rename(&new, &packed_refs).unwrap();
            std::fs::remove_file(&loose).unwrap();
            wait_for_listing();
            going.store(n, SeqCst);
            std::fs::remove_file(&packed_refs).unwrap();
        }
    };
    let (mut listings, mut missed) = (0, 0);
    list_during(&repo, git, |list| {
        let last = made.load(SeqCst);
        let branches = list();
        if going.load(SeqCst) < last {
            listings += 1;
            missed += usize::from(!branches.contains(&format!("fix-{last}")));
        }
    });
    assert_eq!(missed, 0, "of {listings} listings");
}

#[cfg(unix)]
#[test]
fn folders_that_come_and_go_do_not_fail_a_listing() {
    let (_dir, repo) = repo_with_branches(&["a", "z"]);
    let heads = repo.common_dir().join("refs/heads");
    let folders: Vec<_> = (0..8).map(|n| heads.join(format!("fix-{n}"))).collect();
    let git = |_: &dyn Fn()| {
        for _ in 0..300 {
            for folder in &folders {
                std::fs::create_dir(folder).unwrap();
                std::fs::hard_link(heads.join("a"), folder.join("fix")).unwrap();
            }
            for folder in &folders {
                std::fs::remove_file(folder.join("fix")).unwrap();
                std::fs::remove_dir(folder).unwrap();
            }
        }
    };
    list_during(&repo, git, |list| {
        let mut branches = list();
        branches.retain(|name| !name.starts_with("fix-"));
        assert_eq!(branches, ["a", "main", "z"]);
    });
}

/// Git puts a folder where a ref was when `fix` is renamed to `fix/a`. A
/// listing that read the names before cannot read it as a ref, and lists again.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_ref_and_a_folder_that_take_each_others_name_do_not_fail_a_listing() {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    use rustix::io::Errno;

    let (_dir, repo) = repo_with_branches(&["a", "z"]);
    let heads = repo.common_dir().join("refs/heads");
    let spare = repo.common_dir().join("spare");
    let names: Vec<_> = (0..8).map(|n| format!("fix-{n}")).collect();
    // A ref under each name, and a folder with a ref in it to take its place.
    for name in &names {
        std::fs::hard_link(heads.join("a"), heads.join(name)).unwrap();
        std::fs::create_dir_all(spare.join(name)).unwrap();
        std::fs::hard_link(heads.join("a"), spare.join(name).join("fix")).unwrap();
    }
    // In one step, so that a listing which lists again finds nothing half done.
    let exchange = |name: &String| {
        let (listed, spare) = (heads.join(name), spare.join(name));
        renameat_with(CWD, listed, CWD, spare, RenameFlags::EXCHANGE)
    };
    match exchange(&names[0]) {
        // Not every file system can exchange two paths; nothing can be shown then.
        Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => return,
        exchanged => exchanged.unwrap(),
    }
    let git = |wait_for_listing: &dyn Fn()| {
        for _ in 0..40 {
            for name in &names {
                exchange(name).unwrap();
                // A listing meets one exchange at most, and none when it lists again.
                wait_for_listing();
            }
        }
    };
    list_during(&repo, git, |list| {
        let mut branches = list();
        branches.retain(|name| !name.starts_with("fix-"));
        assert_eq!(branches, ["a", "main", "z"]);
    });
}
