//! Branches and folders hidden from the history graph.
use super::repository_preferences::{hidden_remotes_state, hiding_all, load_log_walk};
use super::*;
use crate::model::{HiddenBy, HiddenFromHistory, RepositoryPreferenceUpdate};
use crate::msg::{InternalMsg, LoadedRemotes, PersistenceEffect};
use crate::store::repository_runtime::RepositoryRuntimes;
use gitcomet_core::domain::{
    Branch, HistoryFocus, HistoryFocusSet, HistoryMode, Remote, RemoteBranch,
};
use gitcomet_core::hidden_branches::HiddenBranch;
use std::sync::atomic::AtomicU64;

struct Repo {
    repos: RepositoryRuntimes,
    ids: AtomicU64,
    state: AppState,
    key: crate::model::RepositoryKey,
    revision: u64,
}

impl Repo {
    fn new(scope: HistoryMode) -> Self {
        let (state, key) = hidden_remotes_state(scope);
        Self {
            repos: Default::default(),
            ids: AtomicU64::new(2),
            state,
            key,
            revision: 1,
        }
    }

    fn run(&mut self, msg: Msg) -> Vec<Effect> {
        reduce(&mut self.repos, &self.ids, &mut self.state, msg)
    }

    fn hide(&mut self, hidden: HiddenFromHistory) -> Vec<Effect> {
        let Msg::ApplyRepositoryPreferences(mut snapshot) =
            hiding_all(&self.key, self.repo().history_state.history_scope, hidden)
        else {
            panic!("preferences are applied");
        };
        self.revision += 1;
        snapshot.revision = self.revision;
        self.run(Msg::ApplyRepositoryPreferences(snapshot))
    }

    fn repo(&self) -> &RepoState {
        &self.state.repos[0]
    }

    fn list_branches(&mut self, names: &[&str]) -> Vec<Effect> {
        let result = Ok(names.iter().map(|name| branch(name)).collect());
        self.run(Msg::Internal(InternalMsg::BranchesLoaded {
            repo_id: RepoId(1),
            result,
        }))
    }

    fn list_remote_branches(&mut self, names: &[(&str, &str)]) -> Vec<Effect> {
        let branches = names
            .iter()
            .map(|(remote, name)| remote_branch(remote, name));
        self.run(Msg::Internal(InternalMsg::RemoteBranchesLoaded {
            repo_id: RepoId(1),
            result: Ok(branches.collect()),
        }))
    }

    fn list_remotes(&mut self, names: &[&str]) -> Vec<Effect> {
        let remotes = names.iter().map(|name| Remote {
            name: name.to_string(),
            url: None,
            default_branch: None,
        });
        self.run(Msg::Internal(InternalMsg::RemotesLoaded {
            repo_id: RepoId(1),
            result: Ok(LoadedRemotes {
                push_destinations: Default::default(),
                remotes: remotes.collect(),
                ssh_config: Default::default(),
            }),
        }))
    }
}

fn branch(name: &str) -> Branch {
    Branch {
        name: name.into(),
        target: CommitId("a".repeat(40).into()),
        upstream: None,
        divergence: None,
        publication: Default::default(),
        committed_at: None,
    }
}

fn remote_branch(remote: &str, name: &str) -> RemoteBranch {
    RemoteBranch {
        remote: remote.into(),
        name: name.into(),
        target: CommitId("a".repeat(40).into()),
    }
}

fn entries(branches: impl IntoIterator<Item = HiddenBranch>) -> HiddenFromHistory {
    HiddenFromHistory {
        branches: branches.into_iter().collect(),
        ..Default::default()
    }
}

/// What the effects show again: one item for each preference update.
fn shown_again(effects: &[Effect]) -> Vec<HiddenFromHistory> {
    let updates = effects.iter().filter_map(|effect| match effect {
        Effect::Persistence(PersistenceEffect::UpdateRepositoryPreferences {
            update: RepositoryPreferenceUpdate::HistoryVisibility { entries, hidden },
            ..
        }) => {
            assert!(!hidden);
            Some(entries.clone())
        }
        _ => None,
    });
    updates.collect()
}

fn names(repo: &RepoState) -> (Vec<&str>, Vec<(&str, &str)>) {
    let local = repo.history_branches_iter().map(|b| b.name.as_str());
    let remote = repo.history_remote_branches_iter();
    let remote = remote.map(|b| (b.remote.as_str(), b.name.as_str()));
    (local.collect(), remote.collect())
}

#[test]
fn hiding_a_branch_restarts_only_the_walk_that_shows_it() {
    let hidden = entries([HiddenBranch::branch(None, "wip")]);
    let mut all = Repo::new(HistoryMode::AllBranches);
    let effects = all.hide(hidden.clone());
    let (_, walk) = load_log_walk(&effects).expect("the walk restarts");
    assert_eq!(walk.hidden_branches(), &hidden.branches);
    assert!(
        load_log_walk(&all.hide(hidden.clone())).is_none(),
        "the same set"
    );
    let effects = all.hide(HiddenFromHistory::default());
    let (_, walk) = load_log_walk(&effects).expect("shown again");
    assert_eq!(walk, HistoryMode::AllBranches.into());

    let mut head = Repo::new(HistoryMode::FirstParent);
    assert!(load_log_walk(&head.hide(hidden)).is_none());
}

#[test]
fn hidden_badges_leave_except_the_checked_out_and_the_focused_branch() {
    let mut repo = Repo::new(HistoryMode::FirstParent);
    repo.list_branches(&["main", "wip", "bots/a", "bots/b"]);
    repo.list_remote_branches(&[("origin", "main"), ("origin", "bots/a"), ("fork", "wip")]);
    repo.state.repos[0].set_head_branch(Loadable::Ready("wip".into()));
    let loaded = repo.repo().branches.ready().unwrap().clone();
    assert!(Arc::ptr_eq(&loaded, &repo.repo().history_branches()));

    repo.hide(HiddenFromHistory {
        remotes: ["fork".to_string()].into(),
        ..entries([
            HiddenBranch::branch(None, "wip"),
            HiddenBranch::folder(None, "bots"),
            HiddenBranch::folder(Some("origin"), "bots"),
        ])
    });
    assert_eq!(
        names(repo.repo()),
        (vec!["main", "wip"], vec![("origin", "main")])
    );
    assert_eq!(repo.repo().history_branches().len(), 2);
    assert_eq!(repo.repo().branch_hidden_by(None, "wip"), None);

    repo.state.repos[0].set_head_branch(Loadable::Ready("main".into()));
    repo.state.repos[0].history_state.history_focus = HistoryFocusSet::from_iter([
        HistoryFocus::local_branch("bots/b"),
        HistoryFocus::remote("fork"),
    ]);
    assert_eq!(
        names(repo.repo()),
        (
            vec!["main", "bots/b"],
            vec![("origin", "main"), ("fork", "wip")]
        )
    );
    let by = repo.repo().branch_hidden_by(None, "wip");
    assert_eq!(by.map(HiddenBy::label).as_deref(), Some("wip"));
}

#[test]
fn deleted_branches_are_forgotten_in_one_update_and_folders_stay() {
    let local = ["a", "b"].map(|name| HiddenBranch::branch(None, name));
    let remote = ["a", "b"].map(|name| HiddenBranch::branch(Some("origin"), name));
    let mut repo = Repo::new(HistoryMode::FirstParent);
    repo.hide(entries(
        [
            HiddenBranch::branch(None, "elsewhere"),
            HiddenBranch::folder(None, "bots"),
            HiddenBranch::folder(Some("origin"), "bots"),
        ]
        .into_iter()
        .chain(local.clone())
        .chain(remote.clone()),
    ));

    let first = repo.list_branches(&["main", "a", "b", "bots/a"]);
    assert!(shown_again(&first).is_empty(), "nothing was listed before");
    let same = repo.list_branches(&["main", "a", "b", "bots/a"]);
    assert!(shown_again(&same).is_empty());
    let gone = repo.list_branches(&["main"]);
    assert_eq!(shown_again(&gone), [entries(local)]);

    repo.list_branches(&["main", "bots"]);
    let gone = repo.list_branches(&["main"]);
    assert!(
        shown_again(&gone).is_empty(),
        "that was a branch, not `bots/`"
    );

    repo.list_remote_branches(&[("origin", "a"), ("origin", "b"), ("origin", "bots/a")]);
    let gone = repo.list_remote_branches(&[("fork", "a")]);
    assert_eq!(shown_again(&gone), [entries(remote)]);
}

#[test]
fn a_removed_remote_takes_what_is_hidden_in_it() {
    let on_origin = [
        HiddenBranch::folder(Some("origin"), "bots"),
        HiddenBranch::branch(Some("origin"), "wip"),
    ];
    let mut repo = Repo::new(HistoryMode::FirstParent);
    repo.hide(entries(on_origin.clone().into_iter().chain([
        HiddenBranch::folder(Some("fork"), "bots"),
        HiddenBranch::folder(None, "origin"),
    ])));
    assert!(shown_again(&repo.list_remotes(&["origin", "fork"])).is_empty());
    assert_eq!(
        shown_again(&repo.list_remotes(&["fork"])),
        [entries(on_origin)]
    );
}
