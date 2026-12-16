//! The Stashes and Tags header menus, and the stash and submodule row menus.

use super::*;
use gitcomet_core::domain::{Remote, RepoSpec, RepoStatus, StashEntry, Submodule, SubmoduleStatus};

const REPO: RepoId = RepoId(4711);

/// The menu `kind` builds over a repository `edit` has set up.
fn menu_model(
    cx: &mut gpui::TestAppContext,
    edit: impl FnOnce(&mut RepoState),
    kind: PopoverKind,
) -> ContextMenuModel {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) =
        cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            let mut repo = RepoState::new_opening(
                REPO,
                RepoSpec {
                    workdir: std::env::temp_dir().join("gitcomet_ui_test_section_menus"),
                },
            );
            edit(&mut repo);
            let state = Arc::new(AppState {
                repos: vec![repo],
                active_repo: Some(REPO),
                ..AppState::test_default()
            });
            this.state = Arc::clone(&state);
            this.ui_model
                .update(cx, |model, cx| model.set_state(state, cx));
        });
    });
    cx.update(|_window, app| {
        view.update(app, |this, cx| {
            this.popover_host
                .update(cx, |host, cx| host.context_menu_model(&kind, cx))
        })
        .unwrap_or_else(|| panic!("expected a menu for {kind:?}"))
    })
}

/// The entry labelled `label`: whether it is disabled, its reason tooltip and
/// its action.
fn entry<'a>(
    model: &'a ContextMenuModel,
    label: &str,
) -> (bool, Option<&'a SharedString>, &'a ContextMenuAction) {
    model
        .items
        .iter()
        .enumerate()
        .find_map(|(ix, item)| match item {
            ContextMenuItem::Entry {
                label: entry_label,
                disabled,
                action,
                ..
            } if entry_label.as_ref() == label => {
                Some((*disabled, model.entry_tooltips.get(&ix), action.as_ref()))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no entry {label:?} in {:?}", model.entry_labels()))
}

fn description(model: &ContextMenuModel) -> String {
    model
        .items
        .iter()
        .find_map(|item| match item {
            ContextMenuItem::Description(text) => Some(text.as_ref().to_owned()),
            _ => None,
        })
        .expect("expected a description")
}

fn stash(index: usize, id: &str, message: &str) -> StashEntry {
    StashEntry {
        index,
        id: CommitId(id.into()),
        message: message.into(),
        created_at: Some(SystemTime::now()),
    }
}

#[gpui::test]
fn the_stashes_menu_says_why_its_entries_are_off(cx: &mut gpui::TestAppContext) {
    let model = menu_model(
        cx,
        |repo| {
            repo.status = Loadable::Ready(RepoStatus::default().into());
            repo.stashes = Loadable::Ready(Arc::new(Vec::new()));
        },
        PopoverKind::StashSectionMenu { repo_id: REPO },
    );
    let (disabled, reason, _) = entry(&model, "Stash changes…");
    assert!(disabled);
    assert_eq!(reason.map(AsRef::as_ref), Some("No changes to stash"));
    for label in ["Apply stash…", "Pop stash…", "Drop stash…"] {
        let (disabled, reason, _) = entry(&model, label);
        assert!(disabled, "{label}");
        assert_eq!(reason.map(AsRef::as_ref), Some("No stashes"), "{label}");
    }
    assert!(!entry(&model, "Refresh stashes").0);
}

#[gpui::test]
fn the_stashes_menu_opens_the_prompt_and_pickers(cx: &mut gpui::TestAppContext) {
    let model = menu_model(
        cx,
        |repo| {
            repo.status = Loadable::Ready(
                RepoStatus {
                    staged: Arc::new(Vec::new()),
                    unstaged: Arc::new(vec![gitcomet_core::domain::FileStatus {
                        path: "a.txt".into(),
                        kind: gitcomet_core::domain::FileStatusKind::Modified,
                        conflict: None,
                    }]),
                }
                .into(),
            );
            repo.stashes = Loadable::Ready(Arc::new(vec![stash(0, "aaaa", "On main: x")]));
        },
        PopoverKind::StashSectionMenu { repo_id: REPO },
    );
    assert!(matches!(
        entry(&model, "Stash changes…"),
        (
            false,
            None,
            ContextMenuAction::OpenPopover {
                kind: PopoverKind::StashPrompt(StashSeed::All)
            }
        )
    ));
    assert!(matches!(
        entry(&model, "Pop stash…"),
        (
            false,
            None,
            ContextMenuAction::OpenPopover {
                kind: PopoverKind::StashPickerPrompt {
                    purpose: StashPickerPurpose::Pop,
                    ..
                }
            }
        )
    ));
    assert!(matches!(
        entry(&model, "Refresh stashes").2,
        ContextMenuAction::LoadStashes { repo_id: REPO }
    ));
}

#[gpui::test]
fn the_tags_menu_fetches_tags_from_each_remote(cx: &mut gpui::TestAppContext) {
    let model = menu_model(
        cx,
        |repo| {
            repo.remotes = Loadable::Ready(Arc::new(
                ["origin", "upstream"]
                    .into_iter()
                    .map(|name| Remote {
                        name: name.into(),
                        url: None,
                        default_branch: None,
                    })
                    .collect(),
            ));
        },
        PopoverKind::TagSectionMenu { repo_id: REPO },
    );
    assert!(matches!(
        entry(&model, "Create tag on HEAD…").2,
        ContextMenuAction::OpenPopover {
            kind: PopoverKind::CreateTagPrompt { repo_id: REPO, target }
        } if target == "HEAD"
    ));
    for remote in ["origin", "upstream"] {
        assert!(matches!(
            entry(&model, &format!("Fetch tags from {remote}")),
            (false, None, ContextMenuAction::FetchTags { repo_id: REPO, remote: r }) if r == remote
        ));
    }
    assert!(matches!(
        entry(&model, "Prune local tags").2,
        ContextMenuAction::PruneLocalTags { repo_id: REPO }
    ));

    let without_remotes = menu_model(
        cx,
        |repo| repo.remotes = Loadable::Ready(Arc::new(Vec::new())),
        PopoverKind::TagSectionMenu { repo_id: REPO },
    );
    let (disabled, reason, _) = entry(&without_remotes, "Fetch tags");
    assert!(disabled);
    assert_eq!(reason.map(AsRef::as_ref), Some("No remotes"));
}

#[gpui::test]
fn a_stash_menu_describes_the_stash_and_branches_from_it(cx: &mut gpui::TestAppContext) {
    let message = "WIP on main: 1a2b3c4 Add x";
    let model = menu_model(
        cx,
        |repo| {
            repo.stashes = Loadable::Ready(Arc::new(vec![
                stash(0, "aaaa", "On main: newer"),
                stash(1, "bbbb", message),
            ]))
        },
        PopoverKind::StashMenu {
            repo_id: REPO,
            index: 1,
            message: message.into(),
        },
    );
    assert!(description(&model).starts_with("stash@{1} · on main · "));
    assert_eq!(
        model.entry_labels(),
        [
            "Apply stash",
            "Pop stash",
            "Create branch from stash…",
            "Compare with working tree",
            "Copy stash SHA",
            "Copy message",
            "Drop stash…",
        ]
    );
    assert!(matches!(
        entry(&model, "Create branch from stash…").2,
        ContextMenuAction::OpenPopover {
            kind: PopoverKind::StashBranchPrompt { repo_id: REPO, stash, .. }
        } if stash.as_ref() == "bbbb"
    ));
}

fn submodule(status: SubmoduleStatus) -> Submodule {
    Submodule {
        path: "vendor/lib".into(),
        recorded_head: CommitId("1111111aaaa".into()),
        checked_out_head: Some(CommitId("2222222bbbb".into())),
        status,
        branch: Some("main".into()),
        url: Some("https://example.com/lib.git".into()),
    }
}

#[gpui::test]
fn a_submodule_menu_explains_its_status_and_offers_the_recorded_commit(
    cx: &mut gpui::TestAppContext,
) {
    let mismatch = menu_model(
        cx,
        |repo| {
            repo.submodules =
                Loadable::Ready(Arc::new(vec![submodule(SubmoduleStatus::HeadMismatch)]))
        },
        PopoverKind::submodule(
            REPO,
            SubmodulePopoverKind::Menu {
                path: "vendor/lib".into(),
            },
        ),
    );
    assert!(description(&mismatch).contains("differs from the one this repository records"));
    assert!(matches!(
        entry(&mismatch, "Check out recorded commit").2,
        ContextMenuAction::LoadSubmodule { repo_id: REPO, .. }
    ));
    assert!(matches!(
        entry(&mismatch, "Copy URL").2,
        ContextMenuAction::CopyText { text } if text == "https://example.com/lib.git"
    ));
    assert!(matches!(
        entry(&mismatch, "Copy recorded SHA").2,
        ContextMenuAction::CopyCommitSha { commit_id } if commit_id.as_ref() == "1111111aaaa"
    ));
    let labels = mismatch
        .clone()
        .entry_labels_with_extension_entry("Extension entry");
    assert_eq!(
        labels[labels.len() - 2..],
        ["Extension entry", "Remove…"],
        "an extension's entries sit above Remove"
    );

    let unloaded = menu_model(
        cx,
        |repo| {
            repo.submodules = Loadable::Ready(Arc::new(vec![Submodule {
                checked_out_head: None,
                ..submodule(SubmoduleStatus::NotInitialized)
            }]))
        },
        PopoverKind::submodule(
            REPO,
            SubmodulePopoverKind::Menu {
                path: "vendor/lib".into(),
            },
        ),
    );
    let (disabled, reason, _) = entry(&unloaded, "Open submodule");
    assert!(disabled);
    assert_eq!(reason.map(AsRef::as_ref), Some("Load the submodule first"));
    assert!(!entry(&unloaded, "Load submodule").0);
    let (disabled, reason, _) = entry(&unloaded, "Reveal in file manager");
    assert!(disabled);
    assert_eq!(reason.map(AsRef::as_ref), Some("Load the submodule first"));
}
