use super::*;
use crate::msg::InternalMsg;
use crate::shelf::{ShelfEffect, ShelfMsg};
use gitcomet_core::shelf::{
    PatchName, ShelfEntry, ShelfFile, ShelfFileStatus, ShelfId, ShelfRequest,
};

fn send(state: &mut AppState, msg: Msg) -> Vec<Effect> {
    let mut repos = RepositoryRuntimes::default();
    let id_alloc = AtomicU64::new(1);
    reduce(&mut repos, &id_alloc, state, msg)
}

fn state_with_repo() -> AppState {
    let mut repo = RepoState::new_opening(
        RepoId(1),
        RepoSpec {
            workdir: PathBuf::from("/tmp/shelf-repo"),
        },
    );
    repo.open = Loadable::Ready(());
    let mut state = AppState::test_default();
    state.repos.push(repo);
    state.active_repo = Some(RepoId(1));
    state
}

fn entry(id: &str) -> ShelfEntry {
    ShelfEntry {
        id: ShelfId::parse(id).unwrap(),
        time: 1_700_000_000,
        branch: Some("main".into()),
        base: CommitId("0".repeat(40).into()),
        name: "parked".into(),
        files: vec![ShelfFile {
            status: ShelfFileStatus::Modified,
            patch: PatchName::numbered(0),
            path: PathBuf::from("a.txt"),
            old_path: None,
        }],
    }
}

fn load_request(effects: &[Effect]) -> u64 {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Shelf(ShelfEffect::Load { request, .. }) => Some(*request),
            _ => None,
        })
        .expect("a shelf load")
}

fn loaded(request: u64, entries: Vec<ShelfEntry>) -> Msg {
    Msg::Internal(InternalMsg::ShelfLoaded {
        repo_id: RepoId(1),
        request,
        result: Ok(entries),
    })
}

fn repo(state: &AppState) -> &RepoState {
    &state.repos[0]
}

#[test]
fn an_older_list_reply_is_dropped() {
    let mut state = state_with_repo();
    let first = load_request(&send(
        &mut state,
        Msg::Shelf(ShelfMsg::Load { repo_id: RepoId(1) }),
    ));
    let second = load_request(&send(
        &mut state,
        Msg::Shelf(ShelfMsg::Load { repo_id: RepoId(1) }),
    ));
    assert_ne!(first, second);

    send(&mut state, loaded(first, vec![entry("shelf-1-1")]));
    assert!(matches!(repo(&state).shelf.entries, Loadable::Loading));
    send(&mut state, loaded(second, vec![entry("shelf-2-2")]));
    let Loadable::Ready(entries) = &repo(&state).shelf.entries else {
        panic!("the newest reply is stored");
    };
    assert_eq!(entries[0].id.as_str(), "shelf-2-2");
}

/// The sidebar keeps its rows until the repository's sidebar revision moves.
#[test]
fn a_loaded_list_refreshes_the_sidebar() {
    let mut state = state_with_repo();
    let request = load_request(&send(
        &mut state,
        Msg::Shelf(ShelfMsg::Load { repo_id: RepoId(1) }),
    ));
    let before = repo(&state).branch_sidebar_cache_rev();
    send(&mut state, loaded(request, vec![entry("shelf-1-1")]));
    assert_ne!(repo(&state).branch_sidebar_cache_rev(), before);
}

#[test]
fn a_reply_after_a_reload_or_close_is_dropped() {
    let mut state = state_with_repo();
    let request = load_request(&send(
        &mut state,
        Msg::Shelf(ShelfMsg::Load { repo_id: RepoId(1) }),
    ));
    state.repos[0].shelf.reset();
    send(&mut state, loaded(request, vec![entry("shelf-1-1")]));
    assert!(matches!(repo(&state).shelf.entries, Loadable::NotLoaded));

    state.repos.clear();
    assert!(send(&mut state, loaded(request, vec![entry("shelf-1-1")])).is_empty());
}

#[test]
fn commands_run_as_repo_actions_and_are_refused_while_busy() {
    let mut state = state_with_repo();
    let request = ShelfRequest {
        name: "parked".into(),
        paths: vec![PathBuf::from("a.txt")],
        keep_local: false,
        expected_head: CommitId("0".repeat(40).into()),
    };
    let effects = send(
        &mut state,
        Msg::Shelf(ShelfMsg::Shelve {
            repo_id: RepoId(1),
            request: request.clone(),
        }),
    );
    assert!(matches!(
        effects.as_slice(),
        [Effect::Shelf(ShelfEffect::Shelve { .. })]
    ));
    assert_eq!(repo(&state).local_actions_in_flight, 1);

    let notices = state.notifications.len();
    let refused = send(
        &mut state,
        Msg::Shelf(ShelfMsg::Delete {
            repo_id: RepoId(1),
            id: ShelfId::parse("shelf-1-1").unwrap(),
        }),
    );
    assert!(refused.is_empty(), "another operation is running");
    assert_eq!(state.notifications.len(), notices + 1);

    // The action's completion frees the repository again.
    send(
        &mut state,
        Msg::Internal(InternalMsg::RepoActionFinished {
            repo_id: RepoId(1),
            action: crate::msg::RepoActionKind::Shelve,
            result: Ok(()),
        }),
    );
    assert_eq!(repo(&state).local_actions_in_flight, 0);
    let effects = send(
        &mut state,
        Msg::Shelf(ShelfMsg::Unshelve {
            repo_id: RepoId(1),
            id: ShelfId::parse("shelf-1-1").unwrap(),
            paths: None,
            keep: true,
        }),
    );
    assert!(matches!(
        effects.as_slice(),
        [Effect::Shelf(ShelfEffect::Unshelve { keep: true, .. })]
    ));
}

#[test]
fn invalid_requests_never_reach_git() {
    let mut state = state_with_repo();
    let effects = send(
        &mut state,
        Msg::Shelf(ShelfMsg::Shelve {
            repo_id: RepoId(1),
            request: ShelfRequest {
                name: " ".into(),
                paths: vec![PathBuf::from("a.txt")],
                keep_local: false,
                expected_head: CommitId("0".repeat(40).into()),
            },
        }),
    );
    assert!(effects.is_empty());
    let effects = send(
        &mut state,
        Msg::Shelf(ShelfMsg::Unshelve {
            repo_id: RepoId(1),
            id: ShelfId::parse("shelf-1-1").unwrap(),
            paths: Some(Vec::new()),
            keep: false,
        }),
    );
    assert!(effects.is_empty());
    assert_eq!(repo(&state).local_actions_in_flight, 0);
}

#[test]
fn the_preview_keeps_only_the_newest_patch() {
    let mut state = state_with_repo();
    let request = load_request(&send(
        &mut state,
        Msg::Shelf(ShelfMsg::Load { repo_id: RepoId(1) }),
    ));
    send(&mut state, loaded(request, vec![entry("shelf-1-1")]));
    let preview = |state: &mut AppState| {
        send(
            state,
            Msg::Shelf(ShelfMsg::Preview {
                repo_id: RepoId(1),
                id: ShelfId::parse("shelf-1-1").unwrap(),
                path: PathBuf::from("a.txt"),
            }),
        )
        .iter()
        .find_map(|effect| match effect {
            Effect::Shelf(ShelfEffect::Patch { request, .. }) => Some(*request),
            _ => None,
        })
        .expect("a patch load")
    };
    let old = preview(&mut state);
    let new = preview(&mut state);
    let patch = |request, text: &str| {
        Msg::Internal(InternalMsg::ShelfPatchLoaded {
            repo_id: RepoId(1),
            request,
            result: Ok(text.into()),
        })
    };
    send(&mut state, patch(old, "old"));
    assert!(matches!(
        repo(&state).shelf.preview.as_ref().unwrap().patch,
        Loadable::Loading
    ));
    send(&mut state, patch(new, "+new"));
    let Loadable::Ready(text) = &repo(&state).shelf.preview.as_ref().unwrap().patch else {
        panic!("the newest patch is stored");
    };
    assert_eq!(&**text, "+new");

    // A file the entry does not have opens nothing.
    let none = send(
        &mut state,
        Msg::Shelf(ShelfMsg::Preview {
            repo_id: RepoId(1),
            id: ShelfId::parse("shelf-1-1").unwrap(),
            path: PathBuf::from("other.txt"),
        }),
    );
    assert!(none.is_empty());

    // A reload that drops the entry closes its preview.
    let request = load_request(&send(
        &mut state,
        Msg::Shelf(ShelfMsg::Load { repo_id: RepoId(1) }),
    ));
    send(&mut state, loaded(request, Vec::new()));
    assert!(repo(&state).shelf.preview.is_none());
}

#[test]
fn the_sidebar_loads_the_shelf_with_the_stashes() {
    let mut state = state_with_repo();
    let effects = send(
        &mut state,
        Msg::EnsureSidebarData {
            repo_id: RepoId(1),
            request: crate::model::SidebarDataRequest {
                stashes: true,
                ..Default::default()
            },
        },
    );
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Shelf(ShelfEffect::Load { .. })))
    );
}

#[test]
fn a_backend_without_a_shelf_lists_it_empty_and_other_errors_show() {
    let mut state = state_with_repo();
    let request = load_request(&send(
        &mut state,
        Msg::Shelf(ShelfMsg::Load { repo_id: RepoId(1) }),
    ));
    send(
        &mut state,
        Msg::Internal(InternalMsg::ShelfLoaded {
            repo_id: RepoId(1),
            request,
            result: Err(gitcomet_core::error::Error::new(
                gitcomet_core::error::ErrorKind::Unsupported("the shelf"),
            )),
        }),
    );
    assert!(matches!(&repo(&state).shelf.entries, Loadable::Ready(entries) if entries.is_empty()));

    let request = load_request(&send(
        &mut state,
        Msg::Shelf(ShelfMsg::Load { repo_id: RepoId(1) }),
    ));
    send(
        &mut state,
        Msg::Internal(InternalMsg::ShelfLoaded {
            repo_id: RepoId(1),
            request,
            result: Err(gitcomet_core::error::Error::new(
                gitcomet_core::error::ErrorKind::Backend("unreadable".into()),
            )),
        }),
    );
    assert!(matches!(&repo(&state).shelf.entries, Loadable::Error(_)));
}
