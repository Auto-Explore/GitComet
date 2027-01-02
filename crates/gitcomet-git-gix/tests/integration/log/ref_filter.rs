//! A product's history ref filter, and the remotes and branches a request
//! hides, reach every all-branches reader: pages, authors, the index, and snapshots.

use super::*;
use gitcomet_core::domain::{HistoryFocus, HistoryFocusSet};
use gitcomet_core::hidden_branches::HiddenBranch;
use gitcomet_core::history_index::HistoryIndexHandle;
use gitcomet_core::services::{
    CancellationToken, ConfiguredBackend, GitRepository, HistoryReadRequest, HistoryReadResult,
    HistoryRefFilter, HistoryWalk, RepositoryOptions,
};

fn commit_as(repo: &Path, author: &str, file: &str) -> String {
    std::fs::write(repo.join(file), file).unwrap();
    run_git(repo, &["add", file]);
    run_git(
        repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--author",
            &format!("{author} <{author}@example.com>"),
            "-m",
            file,
        ],
    );
    git_stdout(repo, &["rev-parse", "HEAD"])
}

fn messages(repo: &dyn GitRepository) -> Vec<String> {
    hiding(repo, &[])
}

fn hiding(repo: &dyn GitRepository, remotes: &[&str]) -> Vec<String> {
    let walk = HistoryWalk::new(HistoryMode::AllBranches, remotes.iter().copied());
    walked(repo, &walk, &Default::default())
}

fn walked(repo: &dyn GitRepository, walk: &HistoryWalk, focus: &HistoryFocusSet) -> Vec<String> {
    let result = repo
        .read_history(
            walk,
            None,
            focus,
            &HistoryReadRequest::Page {
                limit: 100,
                cursor: None,
                snapshot: None,
            },
            &CancellationToken::new(),
            &mut |_| {},
        )
        .unwrap();
    let HistoryReadResult::Page { page, .. } = result else {
        panic!("a first read is a page");
    };
    page.commits
        .iter()
        .map(|commit| commit.summary.to_string())
        .collect()
}

#[test]
fn excluded_refs_leave_every_all_branches_reader() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    run_git(repo, &["init", "-q", "-b", "main"]);
    run_git(repo, &["config", "user.name", "Committer"]);
    run_git(repo, &["config", "user.email", "committer@example.com"]);
    commit_as(repo, "base", "base.txt");
    // A review ref with a commit nothing else reaches.
    run_git(repo, &["checkout", "-q", "-b", "review"]);
    let review_tip = commit_as(repo, "reviewer", "review.txt");
    run_git(repo, &["checkout", "-q", "main"]);
    run_git(repo, &["update-ref", "refs/pull/1/head", &review_tip]);
    run_git(repo, &["branch", "-q", "-D", "review"]);
    commit_as(repo, "maintainer", "main.txt");

    let unfiltered = GixBackend.open(repo).unwrap();
    assert!(messages(unfiltered.as_ref()).contains(&"review.txt".to_string()));

    let options = RepositoryOptions::default()
        .with_history_ref_filter(HistoryRefFilter::excluding(["refs/pull"]));
    let backend = ConfiguredBackend::new(Arc::new(GixBackend), options);
    let filtered = backend.open(repo).unwrap();
    let cancel = CancellationToken::new();

    let shown = messages(filtered.as_ref());
    assert_eq!(shown, vec!["main.txt".to_string(), "base.txt".to_string()]);

    let authors = filtered
        .history_authors(
            &HistoryMode::AllBranches.into(),
            &Default::default(),
            &cancel,
        )
        .unwrap();
    assert!(
        !authors.iter().any(|author| author.as_ref() == "reviewer"),
        "{authors:?}"
    );

    let index = filtered
        .build_history_index(
            &HistoryMode::AllBranches.into(),
            None,
            &Default::default(),
            &cancel,
            &mut |_| {},
        )
        .unwrap()
        .expect("the gix backend indexes history");
    assert_eq!(index.len(), 2);
    let range = filtered
        .read_history_range(&index, 0..index.len(), &cancel)
        .unwrap();
    assert!(
        range
            .commits
            .iter()
            .all(|commit| commit.summary.as_ref() != "review.txt")
    );

    // HEAD's own history is unaffected by the filter.
    let head = filtered
        .log_history_mode_page(
            HistoryMode::FullReachable,
            10,
            None,
            &gitcomet_core::services::CancellationToken::new(),
        )
        .unwrap();
    assert_eq!(head.commits.len(), 2);
}

fn remote_only_commit(repo: &Path, remote_ref: &str, file: &str) {
    run_git(repo, &["checkout", "-q", "-b", "scratch"]);
    let tip = commit_as(repo, file, file);
    run_git(repo, &["checkout", "-q", "main"]);
    run_git(repo, &["update-ref", remote_ref, &tip]);
    run_git(repo, &["branch", "-q", "-D", "scratch"]);
}

fn index_of(repo: &dyn GitRepository, remotes: &[&str]) -> HistoryIndexHandle {
    repo.build_history_index(
        &HistoryWalk::new(HistoryMode::AllBranches, remotes.iter().copied()),
        None,
        &Default::default(),
        &CancellationToken::new(),
        &mut |_| {},
    )
    .unwrap()
    .expect("the gix backend indexes history")
}

fn index_messages(repo: &dyn GitRepository, remotes: &[&str]) -> Vec<String> {
    let index = index_of(repo, remotes);
    repo.read_history_range(&index, 0..index.len(), &CancellationToken::new())
        .unwrap()
        .commits
        .iter()
        .map(|commit| commit.summary.to_string())
        .collect()
}

fn sorted(mut messages: Vec<String>) -> Vec<String> {
    messages.sort();
    messages
}

#[test]
fn hidden_remotes_leave_every_all_branches_reader() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    run_git(repo, &["init", "-q", "-b", "main"]);
    run_git(repo, &["config", "user.name", "Committer"]);
    run_git(repo, &["config", "user.email", "committer@example.com"]);
    for remote in ["origin", "origin2", "upstream"] {
        run_git(
            repo,
            &["remote", "add", remote, "https://example.com/r.git"],
        );
    }
    let base = commit_as(repo, "base", "base.txt");
    run_git(repo, &["update-ref", "refs/remotes/origin/main", &base]);
    remote_only_commit(repo, "refs/remotes/origin/feature", "origin.txt");
    remote_only_commit(repo, "refs/remotes/origin2/feature", "origin2.txt");
    remote_only_commit(repo, "refs/remotes/upstream/feature", "upstream.txt");
    remote_only_commit(repo, "refs/pull/1/head", "pull.txt");
    let local = commit_as(repo, "local", "local.txt");
    run_git(repo, &["update-ref", "refs/remotes/upstream/main", &local]);

    let options = RepositoryOptions::default()
        .with_history_ref_filter(HistoryRefFilter::excluding(["refs/pull"]));
    let backend = ConfiguredBackend::new(Arc::new(GixBackend), options);
    let opened = backend.open(repo).unwrap();
    let repo = opened.as_ref();
    let cancel = CancellationToken::new();
    let everything = [
        "base.txt",
        "local.txt",
        "origin.txt",
        "origin2.txt",
        "upstream.txt",
    ];

    assert_eq!(sorted(hiding(repo, &[])), everything);
    let without_origin = ["base.txt", "local.txt", "origin2.txt", "upstream.txt"];
    assert_eq!(sorted(hiding(repo, &["origin"])), without_origin);
    assert_eq!(sorted(index_messages(repo, &["origin"])), without_origin);
    let authors = repo
        .history_authors(
            &HistoryWalk::new(HistoryMode::AllBranches, ["origin"]),
            &Default::default(),
            &cancel,
        )
        .unwrap();
    assert!(
        !authors.iter().any(|author| author.as_ref() == "origin.txt"),
        "{authors:?}"
    );
    assert!(
        authors
            .iter()
            .any(|author| author.as_ref() == "upstream.txt"),
        "{authors:?}"
    );

    let every_remote = ["origin", "origin2", "upstream"];
    assert_eq!(
        hiding(repo, &every_remote),
        ["local.txt", "base.txt"],
        "with every remote hidden only local history remains"
    );
    assert_eq!(
        index_messages(repo, &every_remote),
        ["local.txt", "base.txt"]
    );
    assert_eq!(
        sorted(hiding(repo, &[])),
        everything,
        "showing the remotes again does not reuse the hidden walk"
    );
    assert!(
        Arc::ptr_eq(&index_of(repo, &[]), &index_of(repo, &["nonexistent"])),
        "hiding a remote with no refs walks the same history"
    );

    let head = repo
        .read_history(
            &HistoryWalk::new(HistoryMode::FullReachable, every_remote),
            None,
            &Default::default(),
            &HistoryReadRequest::Page {
                limit: 100,
                cursor: None,
                snapshot: None,
            },
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    let HistoryReadResult::Page { page, .. } = head else {
        panic!("a first read is a page");
    };
    assert_eq!(page.commits.len(), 2, "HEAD's own history hides nothing");
}

#[test]
fn hidden_remotes_follow_their_fetch_refspecs() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    run_git(repo, &["init", "-q", "-b", "main"]);
    run_git(repo, &["config", "user.name", "Committer"]);
    run_git(repo, &["config", "user.email", "committer@example.com"]);
    for remote in ["team", "foo"] {
        run_git(
            repo,
            &["remote", "add", remote, "https://example.com/r.git"],
        );
    }
    // `git remote add` refuses a name nested in another; a config edit does not.
    run_git(
        repo,
        &["config", "remote.team/x.url", "https://example.com/r.git"],
    );
    run_git(
        repo,
        &[
            "config",
            "remote.team/x.fetch",
            "+refs/heads/*:refs/remotes/team/x/*",
        ],
    );
    // `foo` writes into another remote's usual namespace.
    run_git(
        repo,
        &[
            "config",
            "remote.foo.fetch",
            "+refs/heads/*:refs/remotes/bar/*",
        ],
    );
    let base = commit_as(repo, "base", "base.txt");
    run_git(repo, &["update-ref", "refs/remotes/team/main", &base]);
    remote_only_commit(repo, "refs/remotes/team/x/feature", "team-x.txt");
    remote_only_commit(repo, "refs/remotes/team/topic", "team.txt");
    remote_only_commit(repo, "refs/remotes/bar/feature", "foo.txt");
    remote_only_commit(repo, "refs/remotes/stale/feature", "stale.txt");
    let opened = GixBackend.open(repo).unwrap();
    let repo = opened.as_ref();

    assert_eq!(
        sorted(hiding(repo, &["team"])),
        ["base.txt", "foo.txt", "stale.txt", "team-x.txt"],
        "`team/x`'s refs also match `team`'s refspec, and `team/x` is shown"
    );
    assert_eq!(
        sorted(hiding(repo, &["team", "team/x"])),
        ["base.txt", "foo.txt", "stale.txt"]
    );
    assert_eq!(
        sorted(hiding(repo, &["foo"])),
        ["base.txt", "stale.txt", "team-x.txt", "team.txt"],
        "`foo`'s refspec writes refs/remotes/bar"
    );
    assert_eq!(
        sorted(hiding(repo, &["bar"])),
        ["base.txt", "foo.txt", "stale.txt", "team-x.txt", "team.txt"],
        "no remote is called bar"
    );
}

/// Hiding a remote thins out the all-branches seed; focusing names refs
/// outright. A focused ref is walked even when its remote is hidden, because
/// the user asked for exactly that ref.
#[test]
fn a_focused_ref_is_walked_even_when_its_remote_is_hidden() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    run_git(repo, &["init", "-q", "-b", "main"]);
    run_git(repo, &["config", "user.name", "Committer"]);
    run_git(repo, &["config", "user.email", "committer@example.com"]);
    run_git(
        repo,
        &["remote", "add", "upstream", "https://example.com/r.git"],
    );
    commit_as(repo, "base", "base.txt");
    remote_only_commit(repo, "refs/remotes/upstream/feature", "upstream.txt");

    let opened = GixBackend.open(repo).unwrap();
    let walk = HistoryWalk::new(HistoryMode::AllBranches, ["upstream"]);
    let read = |focus: &HistoryFocusSet| sorted(walked(opened.as_ref(), &walk, focus));

    assert_eq!(read(&HistoryFocusSet::default()), vec!["base.txt"]);
    assert_eq!(
        read(&HistoryFocusSet::from_iter([HistoryFocus::remote_branch(
            "upstream", "feature"
        )])),
        vec!["base.txt", "upstream.txt"]
    );
}

fn all_branches_without(entries: &[HiddenBranch]) -> HistoryWalk {
    let hidden = entries.iter().cloned().collect();
    HistoryWalk::from(HistoryMode::AllBranches).with_hidden_branches(hidden)
}

#[test]
fn hidden_branches_and_folders_leave_every_all_branches_reader() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    run_git(repo, &["init", "-q", "-b", "main"]);
    run_git(repo, &["config", "user.name", "Committer"]);
    run_git(repo, &["config", "user.email", "committer@example.com"]);
    let base = commit_as(repo, "base", "base.txt");
    remote_only_commit(repo, "refs/heads/wip", "wip.txt");
    remote_only_commit(repo, "refs/heads/bots/a", "bot-a.txt");
    remote_only_commit(repo, "refs/heads/bots/deep/b", "bot-b.txt");
    let shared = commit_as(repo, "shared", "shared.txt");
    run_git(repo, &["update-ref", "refs/heads/shared", &shared]);
    commit_as(repo, "tip", "tip.txt");
    run_git(repo, &["update-ref", "refs/heads/old", &base]);
    let opened = GixBackend.open(repo).unwrap();
    let read = |entries: &[HiddenBranch]| {
        let walk = all_branches_without(entries);
        // Commits of the same second have no fixed order.
        let paged = sorted(walked(opened.as_ref(), &walk, &Default::default()));
        let index = index_for(opened.as_ref(), &walk);
        let cancel = CancellationToken::new();
        let range = opened
            .read_history_range(&index, 0..index.len(), &cancel)
            .unwrap();
        let indexed: Vec<_> = range
            .commits
            .iter()
            .map(|c| c.summary.to_string())
            .collect();
        assert_eq!(sorted(indexed), paged);
        let authors = opened
            .history_authors(&walk, &Default::default(), &cancel)
            .unwrap();
        assert_eq!(authors.len(), paged.len(), "one author per commit");
        paged
    };

    let all = read(&[]);
    assert_eq!(all.len(), 6);
    let without = |gone: &[&str]| {
        let kept = all
            .iter()
            .filter(|message| !gone.contains(&message.as_str()));
        kept.cloned().collect::<Vec<_>>()
    };
    let wip = HiddenBranch::branch(None, "wip");
    let bots = HiddenBranch::folder(None, "bots");
    assert_eq!(read(std::slice::from_ref(&wip)), without(&["wip.txt"]));
    assert_eq!(
        read(&[wip.clone(), bots]),
        without(&["wip.txt", "bot-a.txt", "bot-b.txt"])
    );
    assert_eq!(
        read(&["main", "shared", "old"].map(|name| HiddenBranch::branch(None, name))),
        all,
        "HEAD is walked, and it reaches the others"
    );

    let focus = HistoryFocusSet::from_iter([HistoryFocus::local_branch("wip")]);
    let focused = walked(opened.as_ref(), &all_branches_without(&[wip]), &focus);
    assert_eq!(focused, ["wip.txt", "base.txt"]);

    // `git symbolic-ref` makes a branch of its own that nobody hid.
    run_git(
        repo,
        &["symbolic-ref", "refs/heads/alias", "refs/heads/wip"],
    );
    assert_eq!(read(&[HiddenBranch::branch(None, "wip")]), all);
}

#[test]
fn hidden_remote_branches_follow_their_fetch_refspecs() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    run_git(repo, &["init", "-q", "-b", "main"]);
    run_git(repo, &["config", "user.name", "Committer"]);
    run_git(repo, &["config", "user.email", "committer@example.com"]);
    run_git(
        repo,
        &["remote", "add", "team", "https://example.com/r.git"],
    );
    for (key, value) in [
        ("remote.team/x.url", "https://example.com/r.git"),
        ("remote.team/x.fetch", "+refs/heads/*:refs/remotes/team/x/*"),
        ("remote.foo.url", "https://example.com/r.git"),
        ("remote.foo.fetch", "+refs/heads/*:refs/remotes/bar/*"),
    ] {
        run_git(repo, &["config", key, value]);
    }
    commit_as(repo, "base", "base.txt");
    remote_only_commit(repo, "refs/remotes/team/main", "team-main.txt");
    remote_only_commit(repo, "refs/remotes/team/bots/a", "team-bot.txt");
    remote_only_commit(repo, "refs/remotes/team/x/a", "team-x.txt");
    remote_only_commit(repo, "refs/remotes/bar/a", "foo.txt");
    run_git(
        repo,
        &[
            "symbolic-ref",
            "refs/remotes/team/HEAD",
            "refs/remotes/team/main",
        ],
    );
    let opened = GixBackend.open(repo).unwrap();
    let gone = |entry: HiddenBranch| {
        let shown = walked(
            opened.as_ref(),
            &all_branches_without(&[entry]),
            &Default::default(),
        );
        let all = hiding(opened.as_ref(), &[]);
        assert_eq!(all.len(), 5);
        let gone = all.into_iter().filter(|message| !shown.contains(message));
        gone.collect::<Vec<_>>()
    };

    assert_eq!(
        gone(HiddenBranch::branch(Some("team"), "main")),
        ["team-main.txt"],
        "the remote's HEAD names it and goes too"
    );
    assert_eq!(
        gone(HiddenBranch::folder(Some("team"), "bots")),
        ["team-bot.txt"]
    );
    assert!(
        gone(HiddenBranch::folder(Some("team"), "x")).is_empty(),
        "the shown remote `team/x` writes it too"
    );
    assert_eq!(
        gone(HiddenBranch::branch(Some("foo"), "a")),
        ["foo.txt"],
        "`foo`'s refspec writes refs/remotes/bar"
    );
    assert!(gone(HiddenBranch::branch(Some("bar"), "a")).is_empty());
    assert!(gone(HiddenBranch::branch(None, "bots/a")).is_empty());
}

#[test]
fn hiding_the_branch_of_a_single_branch_clone_hides_its_head_alias() {
    let dir = tempfile::tempdir().unwrap();
    let origin = dir.path().join("origin");
    std::fs::create_dir(&origin).unwrap();
    run_git(&origin, &["init", "-q", "-b", "main"]);
    run_git(&origin, &["config", "user.name", "Committer"]);
    run_git(&origin, &["config", "user.email", "committer@example.com"]);
    commit_as(&origin, "base", "base.txt");
    commit_as(&origin, "ahead", "ahead.txt");
    run_git(
        dir.path(),
        &["clone", "-q", "--single-branch", "origin", "clone"],
    );
    let clone = dir.path().join("clone");
    // Behind the remote, so only its branch reaches the newest commit.
    run_git(&clone, &["reset", "-q", "--hard", "HEAD~1"]);
    assert_eq!(
        git_stdout(&clone, &["symbolic-ref", "refs/remotes/origin/HEAD"]),
        "refs/remotes/origin/main"
    );
    assert_eq!(
        git_stdout(&clone, &["config", "remote.origin.fetch"]),
        "+refs/heads/main:refs/remotes/origin/main"
    );

    let opened = GixBackend.open(&clone).unwrap();
    let repo = opened.as_ref();
    assert_eq!(sorted(hiding(repo, &[])), ["ahead.txt", "base.txt"]);
    let main = HiddenBranch::branch(Some("origin"), "main");
    let walk = all_branches_without(&[main]);
    assert_eq!(walked(repo, &walk, &Default::default()), ["base.txt"]);
    assert_eq!(hiding(repo, &["origin"]), ["base.txt"]);
}

fn index_for(repo: &dyn GitRepository, walk: &HistoryWalk) -> HistoryIndexHandle {
    repo.build_history_index(
        walk,
        None,
        &Default::default(),
        &CancellationToken::new(),
        &mut |_| {},
    )
    .unwrap()
    .expect("the gix backend indexes history")
}

/// A T3 Code style checkpoint: a parentless snapshot of the current tree.
fn write_checkpoint(repo: &Path, name: &str) {
    let tree = git_stdout(repo, &["rev-parse", "HEAD^{tree}"]);
    let commit = git_stdout(repo, &["commit-tree", &tree, "-m", name]);
    run_git(repo, &["update-ref", name, &commit]);
}

/// Agent tools write a ref per turn. Shown, every one changes the tips and
/// forces a full index rebuild; hidden, it never reaches the fingerprint.
#[test]
fn a_new_ref_in_a_hidden_namespace_keeps_the_history_index() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    run_git(repo, &["init", "-q", "-b", "main"]);
    run_git(repo, &["config", "user.name", "Committer"]);
    run_git(repo, &["config", "user.email", "committer@example.com"]);
    commit_as(repo, "base", "base.txt");
    write_checkpoint(repo, "refs/t3/checkpoints/thread/turn/0");
    let opened = GixBackend.open(repo).unwrap();
    let repo_handle = opened.as_ref();
    let shown = HistoryWalk::from(HistoryMode::AllBranches);
    let hidden = shown
        .clone()
        .with_hidden_refs(HistoryRefFilter::excluding(["refs/t3"]));

    let shown_before = index_for(repo_handle, &shown);
    let hidden_before = index_for(repo_handle, &hidden);
    assert_eq!(shown_before.len(), 2, "base and the turn 0 checkpoint");
    assert_eq!(hidden_before.len(), 1, "only base");

    write_checkpoint(repo, "refs/t3/checkpoints/thread/turn/1");

    let shown_after = index_for(repo_handle, &shown);
    assert!(
        !Arc::ptr_eq(&shown_before, &shown_after),
        "a shown checkpoint rebuilds the index"
    );
    assert_eq!(shown_after.len(), 3);
    let hidden_after = index_for(repo_handle, &hidden);
    assert!(
        Arc::ptr_eq(&hidden_before, &hidden_after),
        "a hidden checkpoint keeps the built index"
    );
    let summaries: Vec<String> = repo_handle
        .read_history_range(
            &hidden_after,
            0..hidden_after.len(),
            &CancellationToken::new(),
        )
        .unwrap()
        .commits
        .iter()
        .map(|commit| commit.summary.to_string())
        .collect();
    assert_eq!(summaries, ["base.txt"]);
}
