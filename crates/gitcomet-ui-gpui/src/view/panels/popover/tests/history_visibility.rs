//! The menu entries that hide branches and folders from the history graph.
use super::*;
use gitcomet_core::hidden_branches::HiddenBranch;
use gitcomet_state::model::HiddenFromHistory;

const REPO: RepoId = RepoId(41);

fn tip() -> CommitId {
    CommitId("a".repeat(40).into())
}

fn menus<const N: usize>(
    cx: &mut gpui::TestAppContext,
    filter: &str,
    kinds: [PopoverKind; N],
) -> [ContextMenuModel; N] {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = GitCometView::open_test_window(cx, store, events);
    let mut repo = RepoState::new_opening(
        REPO,
        gitcomet_core::domain::RepoSpec {
            workdir: std::env::temp_dir().join("gitcomet_ui_test_history_visibility"),
        },
    );
    repo.head_branch = Loadable::Ready("feat/now".into());
    repo.branches = Loadable::Ready(Arc::new(
        ["topic", "wip"]
            .map(|name| gitcomet_core::domain::Branch {
                name: name.into(),
                target: tip(),
                upstream: None,
                divergence: None,
                publication: Default::default(),
                committed_at: None,
            })
            .to_vec(),
    ));
    crate::view::test_support::hide_in_history(
        &mut repo,
        HiddenFromHistory {
            remotes: ["fork".to_string()].into(),
            branches: [
                HiddenBranch::branch(None, "wip"),
                HiddenBranch::folder(Some("origin"), "bots"),
            ]
            .into_iter()
            .collect(),
        },
    );
    let state = Arc::new(AppState {
        repos: vec![repo],
        active_repo: Some(REPO),
        ..AppState::test_default()
    });
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            crate::view::test_support::push_test_state(this, state, cx);
        });
    });
    // The menu host receives the state once that update has ended.
    cx.update(|_, app| {
        view.read(app).popover_host.clone().update(app, |host, cx| {
            host.set_branch_filter_query(filter.into(), cx);
            kinds.map(|kind| host.context_menu_model(&kind, cx).expect("a menu"))
        })
    })
}

/// The entry's label, why it is off, what it hides or shows, and whether it hides.
fn visibility(menu: &ContextMenuModel) -> (String, Option<String>, String, bool) {
    menu.items
        .iter()
        .find_map(|item| match item {
            ContextMenuItem::Entry {
                label,
                disabled_reason,
                action,
                ..
            } => match action.as_ref() {
                ContextMenuAction::SetHistoryVisibility {
                    repo_id: REPO,
                    entries,
                    hidden,
                } => {
                    let names = entries.branches.iter().map(HiddenBranch::label);
                    let names: Vec<_> = entries.remotes.iter().cloned().chain(names).collect();
                    Some((
                        label.to_string(),
                        disabled_reason.as_ref().map(ToString::to_string),
                        names.join(", "),
                        *hidden,
                    ))
                }
                _ => None,
            },
            _ => None,
        })
        .expect("a history visibility entry")
}

fn branch(target: BranchMenuTarget) -> PopoverKind {
    PopoverKind::BranchMenu {
        repo_id: REPO,
        target,
    }
}

fn folder(remote: Option<&str>, path: &str) -> PopoverKind {
    PopoverKind::BranchGroupMenu {
        repo_id: REPO,
        section: if remote.is_some() {
            BranchSection::Remote
        } else {
            BranchSection::Local
        },
        remote: remote.map(ToOwned::to_owned),
        path: path.into(),
        collapsed: false,
    }
}

const HIDE: &str = "Hide from history graph";
const SHOW: &str = "Show in history graph";

#[gpui::test]
fn a_branch_or_folder_is_hidden_and_shown_from_its_menu(cx: &mut gpui::TestAppContext) {
    let expected = [
        (HIDE, None, "topic", true),
        (SHOW, None, "wip", false),
        (HIDE, None, "origin/topic", true),
        (HIDE, None, "feat/", true),
        (SHOW, None, "origin/bots/", false),
    ];
    let menus = menus(
        cx,
        "",
        [
            branch(BranchMenuTarget::local("topic")),
            branch(BranchMenuTarget::local("wip")),
            branch(BranchMenuTarget::remote("origin", "topic")),
            folder(None, "feat"),
            folder(Some("origin"), "bots"),
        ],
    );
    for (menu, (label, reason, entry, hidden)) in menus.iter().zip(expected) {
        assert_eq!(
            visibility(menu),
            (label.into(), reason, entry.into(), hidden)
        );
    }
}

#[gpui::test]
fn the_entry_is_off_where_it_would_change_nothing(cx: &mut gpui::TestAppContext) {
    let menus = menus(
        cx,
        "",
        [
            branch(BranchMenuTarget::local("feat/now")),
            branch(BranchMenuTarget::remote("origin", "bots/a")),
            folder(Some("origin"), "bots/deep"),
            branch(BranchMenuTarget::remote("fork", "topic")),
            folder(Some("fork"), "bots"),
        ],
    );
    let expected = [
        "The checked-out branch is always shown.",
        "origin/bots/ is hidden from the history graph.",
        "origin/bots/ is hidden from the history graph.",
        "fork is hidden from the history graph.",
        "fork is hidden from the history graph.",
    ];
    for (menu, reason) in menus.iter().zip(expected) {
        assert_eq!(visibility(menu).1.as_deref(), Some(reason));
    }
}

#[gpui::test]
fn a_filtered_folder_says_that_all_of_it_is_hidden(cx: &mut gpui::TestAppContext) {
    let [menu] = menus(cx, "no", [folder(None, "feat")]);
    let (label, _, entry, hidden) = visibility(&menu);
    assert_eq!(label, "Hide all of feat/ from history graph");
    assert_eq!((entry.as_str(), hidden), ("feat/", true));
}

#[gpui::test]
fn the_history_mode_menu_counts_what_is_hidden_and_shows_it_all(cx: &mut gpui::TestAppContext) {
    let [menu] = menus(cx, "", [PopoverKind::HistoryBranchFilter { repo_id: REPO }]);
    assert!(menu.items.iter().any(|item| matches!(
        item,
        ContextMenuItem::Header(text) if text.as_ref() == "Hidden from graph: 3"
    )));
    assert_eq!(
        visibility(&menu),
        (
            "Show all".into(),
            None,
            "fork, wip, origin/bots/".into(),
            false
        )
    );
}

#[gpui::test]
fn a_commits_menu_leaves_out_its_hidden_branch(cx: &mut gpui::TestAppContext) {
    let kind = PopoverKind::CommitMenu {
        repo_id: REPO,
        commit_id: tip(),
        refs: CommitMenuRefs::All,
    };
    let [menu] = menus(cx, "", [kind]);
    let labels: Vec<_> = menu
        .items
        .iter()
        .filter_map(|item| match item {
            ContextMenuItem::Entry { label, .. } => Some(label.to_string()),
            _ => None,
        })
        .collect();
    assert!(labels.iter().any(|label| label == "Local branch topic"));
    assert!(
        !labels.iter().any(|label| label.contains("wip")),
        "{labels:?}"
    );
}
