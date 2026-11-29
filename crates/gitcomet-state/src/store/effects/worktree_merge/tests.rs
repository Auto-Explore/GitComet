use super::*;
use gitcomet_core::services::GitBackend as _;
use std::path::Path;

fn git(path: &Path, args: &[&str]) -> String {
    let output = gitcomet_core::test_support::git_fixture::git_command()
        .current_dir(path)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn repository() -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo");
    std::fs::create_dir(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["config", "user.name", "Merge Test"]);
    git(&root, &["config", "user.email", "merge@example.com"]);
    git(&root, &["config", "commit.gpgsign", "false"]);
    git(&root, &["commit", "-q", "--allow-empty", "-m", "first"]);
    git(&root, &["branch", "topic"]);
    git(&root, &["commit", "-q", "--allow-empty", "-m", "second"]);
    (temp, root)
}

fn worktree(root: &Path, path: &str, branch: &str) -> Worktree {
    Worktree {
        path: PathBuf::from(path),
        bare: false,
        head: Some(CommitId(git(root, &["rev-parse", branch]).into())),
        branch: Some(branch.to_owned()),
        detached: false,
        last_activity: None,
    }
}

fn read(
    repo: &dyn GitRepository,
    worktrees: &[Worktree],
    cache: &Mutex<WorktreeMergeCache>,
) -> FxHashMap<PathBuf, WorktreeMergeState> {
    worktree_merge_states(repo, worktrees, cache, &CancellationToken::new()).unwrap()
}

/// Stands in a state git would never give, to tell a cached answer apart.
fn poison(cache: &Mutex<WorktreeMergeCache>) {
    for state in cache.lock().unwrap().0.values_mut() {
        *state = WorktreeMergeState::Unknown(WorktreeMergeUnknown::NoCommit);
    }
}

#[test]
fn a_reload_asks_git_only_about_worktrees_whose_head_or_base_moved() {
    let (_temp, root) = repository();
    let repo = gitcomet_git_gix::GixBackend.open(&root).unwrap();
    let cache = Mutex::default();
    let topic = worktree(&root, "/w/topic", "topic");
    let mut listed = vec![worktree(&root, "/w/main", "main"), topic.clone()];
    listed.push(Worktree {
        path: PathBuf::from("/w/bare"),
        bare: true,
        ..topic
    });

    assert_eq!(
        read(&*repo, &listed, &cache),
        FxHashMap::from_iter([
            (PathBuf::from("/w/main"), WorktreeMergeState::Base),
            (
                PathBuf::from("/w/topic"),
                WorktreeMergeState::NothingToMerge
            ),
        ]),
        "a bare entry has no state"
    );
    poison(&cache);
    let cached = WorktreeMergeState::Unknown(WorktreeMergeUnknown::NoCommit);
    assert_eq!(read(&*repo, &listed, &cache)[Path::new("/w/topic")], cached);

    git(&root, &["checkout", "-q", "topic"]);
    git(
        &root,
        &["commit", "-q", "--allow-empty", "-m", "topic work"],
    );
    git(&root, &["checkout", "-q", "main"]);
    listed[1] = worktree(&root, "/w/topic", "topic");
    let moved = read(&*repo, &listed, &cache);
    assert_eq!(moved[Path::new("/w/topic")], WorktreeMergeState::NotMerged);
    assert_eq!(moved[Path::new("/w/main")], cached, "an unmoved one stays");
    assert_eq!(cache.lock().unwrap().0.len(), 2, "only listed keys stay");

    git(&root, &["merge", "-q", "--no-ff", "-m", "merge", "topic"]);
    let merged = read(&*repo, &listed, &cache);
    assert_eq!(
        merged[Path::new("/w/topic")],
        WorktreeMergeState::MergedViaMergeCommit {
            into: "main".to_owned()
        },
        "a moved base asks again"
    );
}

#[test]
fn without_a_default_branch_every_worktree_is_unknown() {
    let (_temp, root) = repository();
    git(&root, &["branch", "-m", "main", "elsewhere"]);
    let repo = gitcomet_git_gix::GixBackend.open(&root).unwrap();
    let listed = [worktree(&root, "/w/topic", "topic")];
    assert_eq!(
        read(&*repo, &listed, &Mutex::default())[Path::new("/w/topic")],
        WorktreeMergeState::Unknown(WorktreeMergeUnknown::NoDefaultBranch)
    );
}
