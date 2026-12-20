use super::*;

use crate::kit::components::secondary_shortcut;

const VALIDATING_REPO: &str = "Wait for the dropped repository to finish loading.";

pub(super) fn location_and_settings(
    path: &std::path::Path,
    settings_disabled: bool,
) -> [ContextMenuItem; 2] {
    [
        ContextMenuItem::Entry {
            label: "Open repository location".into(),
            icon: Some("icons/folder.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::OpenRepositoryLocation {
                path: path.to_owned(),
            }),
        },
        ContextMenuItem::Entry {
            label: crate::menu_labels::REPOSITORY_SETTINGS.into(),
            icon: Some("icons/cog.svg".into()),
            shortcut: None,
            disabled_reason: settings_disabled.then_some(VALIDATING_REPO.into()),
            action: Box::new(ContextMenuAction::OpenSettings(
                SettingsDestination::Repository(path.to_owned()),
            )),
        },
    ]
}

pub(super) fn group_model(
    host: &PopoverHost,
    group: &Arc<RepoGroupClose>,
    cx: &App,
) -> ContextMenuModel {
    let mut items = Vec::new();
    if let Some(id) = crate::workspaces::with_workspace_for_window(cx, host.window_id, |ws| ws.id) {
        items.push(ContextMenuItem::Entry {
            label: "Rename group".into(),
            icon: Some("icons/pencil.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::OpenSettings(
                SettingsDestination::TabGroup {
                    workspace: id,
                    key: group.key.clone(),
                    name: group.name.clone(),
                },
            )),
        });
    }
    items.push(ContextMenuItem::Entry {
        label: "Close group".into(),
        icon: Some("icons/repo_tab_close.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::CloseRepoGroupConfirm(group.clone()),
        }),
    });
    ContextMenuModel::new(items)
}

pub(super) fn model(host: &PopoverHost, repo_id: RepoId) -> ContextMenuModel {
    let workdir = host
        .state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .map(|repo| repo.spec.workdir.clone());
    let mut model = model_for_state_with_editor(
        host.state.as_ref(),
        repo_id,
        workdir,
        &host.cached_workspaces,
        host.cached_workspace_id,
        host.external_editor_available(),
    );
    if !host.extension_repo_tab_menu.is_empty() && !model.items.is_empty() {
        // Above the Close group, which stays last.
        let at = model
            .items
            .iter()
            .rposition(|item| matches!(item, ContextMenuItem::Separator))
            .unwrap_or(model.items.len());
        let entries = host
            .extension_repo_tab_menu
            .iter()
            .map(|entry| ContextMenuItem::Entry {
                label: entry.label.clone(),
                icon: None,
                shortcut: None,
                disabled_reason: None,
                action: Box::new(ContextMenuAction::RunExtensionCommand {
                    id: entry.id.clone(),
                    repo_id,
                }),
            });
        let block: Vec<ContextMenuItem> = std::iter::once(ContextMenuItem::Separator)
            .chain(entries)
            .collect();
        model.items.splice(at..at, block);
    }
    model
}

#[cfg(test)]
fn model_for_state(
    state: &AppState,
    repo_id: RepoId,
    workdir: Option<std::path::PathBuf>,
    workspaces: &[session::Workspace],
    current_workspace: Option<session::WorkspaceId>,
) -> ContextMenuModel {
    model_for_state_with_editor(
        state,
        repo_id,
        workdir,
        workspaces,
        current_workspace,
        crate::external_editor::configured_setting().is_some(),
    )
}

fn model_for_state_with_editor(
    state: &AppState,
    repo_id: RepoId,
    workdir: Option<std::path::PathBuf>,
    workspaces: &[session::Workspace],
    current_workspace: Option<session::WorkspaceId>,
    editor_available: bool,
) -> ContextMenuModel {
    let order = state.repo_tab_order();
    let Some(repo_ix) = order.iter().position(|id| *id == repo_id) else {
        return ContextMenuModel::new(Vec::new());
    };
    let move_disabled = state
        .repos
        .iter()
        .any(|repo| repo.id == repo_id && repo.is_provisional_external_drop_open());
    let close_to_right = order[repo_ix + 1..].to_vec();
    let close_others: Vec<_> = order.into_iter().filter(|id| *id != repo_id).collect();
    let activate_after_close_to_right = state
        .active_repo
        .filter(|active_repo| close_to_right.contains(active_repo))
        .map(|_| repo_id);

    let mut items = vec![ContextMenuItem::Entry {
        label: "Activate".into(),
        icon: Some("icons/check.svg".into()),
        shortcut: None,
        disabled_reason: (state.active_repo == Some(repo_id))
            .then_some("This repository is already active.".into()),
        action: Box::new(ContextMenuAction::ActivateRepo { repo_id }),
    }];

    if let Some(ref workdir) = workdir {
        items.push(ContextMenuItem::Separator);
        items.extend(location_and_settings(workdir, move_disabled));
    }

    if editor_available && let Some(ref workdir) = workdir {
        items.push(ContextMenuItem::Entry {
            label: "Open in code editor".into(),
            icon: Some("icons/open_external.svg".into()),
            shortcut: Some(secondary_shortcut("Shift+E").into()),
            disabled_reason: None,
            action: Box::new(ContextMenuAction::OpenInCodeEditor {
                repo_id: None,
                path: workdir.clone(),
            }),
        });
    }

    if let Some(ref workdir) = workdir {
        items.push(super::worktree::copy_path_entry(workdir));
        let bare = state
            .repos
            .iter()
            .any(|repo| repo.id == repo_id && repo.is_bare());
        items.push(ContextMenuItem::Entry {
            label: "Scan for nested repositories".into(),
            icon: Some("icons/folder.svg".into()),
            shortcut: None,
            disabled_reason: bare
                .then_some(gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE.into()),
            action: Box::new(ContextMenuAction::ScanNestedRepositories { repo_id }),
        });
    }

    if let Some(ref workdir) = workdir {
        let move_entry = |label, target_workspace| ContextMenuItem::Entry {
            label,
            icon: Some("icons/swap.svg".into()),
            shortcut: None,
            disabled_reason: move_disabled.then_some(VALIDATING_REPO.into()),
            action: Box::new(ContextMenuAction::MoveRepoToWorkspace {
                repo_id,
                path: workdir.clone(),
                target_workspace,
            }),
        };
        let mut destinations = vec![move_entry("Move to new window".into(), None)];
        let mut other_workspaces = workspaces
            .iter()
            .filter(|workspace| Some(workspace.id) != current_workspace)
            .collect::<Vec<_>>();
        other_workspaces
            .sort_by_key(|workspace| std::cmp::Reverse(workspace.last_activation_order));
        for workspace in other_workspaces {
            let name = workspace.display_name().replace(['\r', '\n'], " ");
            destinations.push(move_entry(
                format!("Move to {name}").into(),
                Some(workspace.id),
            ));
        }
        items.push(ContextMenuItem::Separator);
        items.push(ContextMenuItem::submenu(
            "Move",
            "icons/swap.svg",
            ContextMenuModel::new(destinations),
        ));
    }

    items.push(ContextMenuItem::Separator);
    items.extend_from_slice(&[
        ContextMenuItem::Entry {
            label: "Close".into(),
            icon: Some("icons/repo_tab_close.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::CloseRepo { repo_id }),
        },
        ContextMenuItem::Entry {
            label: "Close repositories to the right".into(),
            icon: Some("icons/arrow_right.svg".into()),
            shortcut: None,
            disabled_reason: (close_to_right.is_empty())
                .then_some("There are no repository tabs to the right.".into()),
            action: Box::new(ContextMenuAction::CloseRepos {
                repo_ids: close_to_right,
                activate_after: activate_after_close_to_right,
            }),
        },
        ContextMenuItem::Entry {
            label: "Close other repositories".into(),
            icon: Some("icons/swap.svg".into()),
            shortcut: None,
            disabled_reason: (close_others.is_empty())
                .then_some("This is the only open repository tab.".into()),
            action: Box::new(ContextMenuAction::CloseRepos {
                repo_ids: close_others,
                activate_after: Some(repo_id),
            }),
        },
    ]);

    ContextMenuModel::new(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitcomet_core::domain::RepoSpec;
    use gitcomet_state::model::RepoState;
    use std::path::PathBuf;

    fn state_with_repo_tabs(active_repo: RepoId, repo_count: u64) -> AppState {
        let mut state = AppState {
            active_repo: Some(active_repo),
            ..AppState::test_default()
        };
        for ix in 1..=repo_count {
            state.repos.push(RepoState::new_opening(
                RepoId(ix),
                RepoSpec {
                    workdir: PathBuf::from(format!("/tmp/repo-tab-menu-{ix}")),
                },
            ));
        }
        state
    }

    fn entry_with_label<'a>(model: &'a ContextMenuModel, expected: &str) -> &'a ContextMenuItem {
        model
            .items
            .iter()
            .find(|item| {
                matches!(
                    item,
                    ContextMenuItem::Entry { label, .. } if label.as_ref() == expected
                )
            })
            .unwrap_or_else(|| panic!("expected {expected} menu item"))
    }

    fn entry_action<'a>(
        model: &'a ContextMenuModel,
        expected: &str,
    ) -> (bool, &'a ContextMenuAction) {
        let ContextMenuItem::Entry {
            disabled_reason,
            action,
            ..
        } = entry_with_label(model, expected)
        else {
            panic!("expected {expected} menu item to be an entry");
        };
        (disabled_reason.is_some(), action.as_ref())
    }

    fn test_model(state: &AppState, repo_id: RepoId, workdir: Option<PathBuf>) -> ContextMenuModel {
        model_for_state(state, repo_id, workdir, &[], None)
    }

    #[test]
    fn closing_a_tab_has_a_neutral_icon() {
        let state = state_with_repo_tabs(RepoId(1), 3);
        let model = test_model(&state, RepoId(2), None);
        let ContextMenuItem::Entry {
            label,
            icon,
            action,
            ..
        } = entry_with_label(&model, "Close")
        else {
            panic!("expected Close entry");
        };
        let (_, tone) =
            crate::view::menu_presentation::entry_presentation(label, icon.clone(), action, false);
        assert_eq!(tone, components::ContextMenuTone::Neutral);
    }

    #[test]
    fn activate_entry_activates_inactive_repo_tab() {
        let state = state_with_repo_tabs(RepoId(1), 3);
        let model = test_model(&state, RepoId(2), None);

        let (disabled, action) = entry_action(&model, "Activate");

        assert!(!disabled);
        assert!(matches!(
            action,
            ContextMenuAction::ActivateRepo { repo_id } if *repo_id == RepoId(2)
        ));
    }

    #[test]
    fn activate_entry_is_disabled_for_active_repo_tab() {
        let state = state_with_repo_tabs(RepoId(2), 3);
        let model = test_model(&state, RepoId(2), None);

        let (disabled, action) = entry_action(&model, "Activate");

        assert!(disabled);
        assert!(matches!(
            action,
            ContextMenuAction::ActivateRepo { repo_id } if *repo_id == RepoId(2)
        ));
    }

    #[test]
    fn close_repo_entry_uses_repo_tab_close_icon() {
        let state = state_with_repo_tabs(RepoId(1), 3);
        let model = test_model(&state, RepoId(2), None);

        let ContextMenuItem::Entry {
            icon,
            disabled_reason,
            action,
            ..
        } = entry_with_label(&model, "Close")
        else {
            panic!("expected Close menu item to be an entry");
        };

        assert_eq!(
            icon.as_ref().map(|icon| icon.as_ref()),
            Some("icons/repo_tab_close.svg")
        );
        assert!(disabled_reason.is_none());
        assert!(matches!(
            action.as_ref(),
            ContextMenuAction::CloseRepo { repo_id } if *repo_id == RepoId(2)
        ));
    }

    #[test]
    fn open_repository_location_entry_targets_the_repository_workdir() {
        let state = state_with_repo_tabs(RepoId(1), 3);
        let workdir = PathBuf::from("/tmp/repo-tab-menu-2");
        let model = test_model(&state, RepoId(2), Some(workdir.clone()));

        assert!(
            model
                .entry_labels()
                .windows(2)
                .any(|labels| { labels == ["Open repository location", "Repository Settings"] })
        );
        let (disabled, action) = entry_action(&model, "Open repository location");

        assert!(!disabled);
        assert!(matches!(
            action,
            ContextMenuAction::OpenRepositoryLocation { path } if path == &workdir
        ));
        let (disabled, action) = entry_action(&model, "Repository Settings");
        assert!(!disabled);
        assert!(
            matches!(action, ContextMenuAction::OpenSettings(SettingsDestination::Repository(path)) if path == &workdir)
        );
    }

    #[test]
    fn copy_worktree_path_entry_copies_the_tab_workdir() {
        let state = state_with_repo_tabs(RepoId(1), 3);
        let workdir = PathBuf::from("/tmp/repo-tab-menu-2");
        let model = test_model(&state, RepoId(2), Some(workdir.clone()));

        let (disabled, action) = entry_action(&model, "Copy worktree path");
        assert!(!disabled);
        assert!(matches!(
            action,
            ContextMenuAction::CopyText { subject: "Worktree path", text }
                if *text == super::super::path_text_for_copy(&workdir)
        ));
    }

    #[test]
    fn move_submenu_lists_other_workspaces_by_recency_and_targets_the_clicked_tab() {
        let state = state_with_repo_tabs(RepoId(1), 2);
        let workdir = state.repos[1].spec.workdir.clone();
        let workspace = |name: &str, order| {
            let mut workspace = session::Workspace::new(Vec::new());
            workspace.custom_name = Some(name.to_string());
            workspace.last_activation_order = order;
            workspace
        };
        let workspaces = [
            workspace("Client\nWork", 1),
            workspace("Current", 3),
            workspace("Recent", 2),
        ];
        let model = model_for_state(
            &state,
            RepoId(2),
            Some(workdir.clone()),
            &workspaces,
            Some(workspaces[1].id),
        );
        let moves = model.submenu("Move");
        let expected = [
            ("Move to new window", None),
            ("Move to Recent", Some(workspaces[2].id)),
            ("Move to Client Work", Some(workspaces[0].id)),
        ];
        assert_eq!(moves.entry_labels(), expected.map(|(label, _)| label));
        for (label, destination) in expected {
            assert!(!model.entry_labels().contains(&label));
            let (disabled, action) = entry_action(moves, label);
            assert!(!disabled);
            assert!(matches!(
                action,
                ContextMenuAction::MoveRepoToWorkspace {
                    repo_id: RepoId(2),
                    path,
                    target_workspace,
                } if path == &workdir && *target_workspace == destination
            ));
        }
    }

    #[test]
    fn repo_tab_menu_shows_the_platform_shortcut_for_the_editor() {
        let state = state_with_repo_tabs(RepoId(1), 3);
        let model = model_for_state_with_editor(
            &state,
            RepoId(2),
            Some(PathBuf::from("/tmp/repo-tab-menu-2")),
            &[],
            None,
            true,
        );
        let ContextMenuItem::Entry { shortcut, .. } =
            entry_with_label(&model, "Open in code editor")
        else {
            panic!("expected editor entry");
        };
        let expected = if cfg!(target_os = "macos") {
            "Cmd+Shift+E"
        } else {
            "Ctrl+Shift+E"
        };
        assert_eq!(shortcut.as_deref(), Some(expected));
    }

    #[test]
    fn close_right_entry_targets_only_repos_to_the_right() {
        let state = state_with_repo_tabs(RepoId(3), 3);
        let model = test_model(&state, RepoId(2), None);

        let (disabled, action) = entry_action(&model, "Close repositories to the right");

        assert!(!disabled);
        let ContextMenuAction::CloseRepos {
            repo_ids,
            activate_after,
        } = action
        else {
            panic!("expected Close repositories to the right to close multiple repos");
        };
        assert_eq!(repo_ids, &vec![RepoId(3)]);
        assert_eq!(*activate_after, Some(RepoId(2)));
    }

    #[test]
    fn close_right_uses_worktree_order_without_closing_siblings_on_the_left() {
        let mut state = state_with_repo_tabs(RepoId(2), 4);
        for index in [0, 2] {
            state.repos[index].common_dir =
                Some(std::sync::Arc::from(std::path::Path::new("one/.git")));
        }
        state.repos[2].is_linked_worktree = true;
        let model = test_model(&state, RepoId(3), None);
        let (_, action) = entry_action(&model, "Close repositories to the right");
        let ContextMenuAction::CloseRepos {
            repo_ids,
            activate_after,
        } = action
        else {
            panic!("expected a bulk close");
        };
        assert_eq!(repo_ids, &[RepoId(2), RepoId(4)]);
        assert_eq!(*activate_after, Some(RepoId(3)));
    }

    #[test]
    fn close_right_entry_is_disabled_for_last_repo_tab() {
        let state = state_with_repo_tabs(RepoId(2), 3);
        let model = test_model(&state, RepoId(3), None);

        let (disabled, action) = entry_action(&model, "Close repositories to the right");

        assert!(disabled);
        let ContextMenuAction::CloseRepos {
            repo_ids,
            activate_after,
        } = action
        else {
            panic!("expected Close repositories to the right to close multiple repos");
        };
        assert!(repo_ids.is_empty());
        assert_eq!(*activate_after, None);
    }

    #[test]
    fn close_other_repositories_entry_targets_every_repo_except_selected() {
        let state = state_with_repo_tabs(RepoId(1), 3);
        let model = test_model(&state, RepoId(2), None);

        let (disabled, action) = entry_action(&model, "Close other repositories");

        assert!(!disabled);
        let ContextMenuAction::CloseRepos {
            repo_ids,
            activate_after,
        } = action
        else {
            panic!("expected Close other repositories to close multiple repos");
        };
        assert_eq!(repo_ids, &vec![RepoId(1), RepoId(3)]);
        assert_eq!(*activate_after, Some(RepoId(2)));
    }

    #[test]
    fn close_other_repositories_entry_is_disabled_for_single_repo_tab() {
        let state = state_with_repo_tabs(RepoId(1), 1);
        let model = test_model(&state, RepoId(1), None);

        let (disabled, action) = entry_action(&model, "Close other repositories");

        assert!(disabled);
        let ContextMenuAction::CloseRepos {
            repo_ids,
            activate_after,
        } = action
        else {
            panic!("expected Close other repositories to close multiple repos");
        };
        assert!(repo_ids.is_empty());
        assert_eq!(*activate_after, Some(RepoId(1)));
    }

    #[test]
    fn missing_repo_tab_returns_empty_menu_model() {
        let state = state_with_repo_tabs(RepoId(1), 3);

        assert!(test_model(&state, RepoId(99), None).items.is_empty());
    }

    #[test]
    fn move_entries_wait_for_external_drop_validation() {
        use gitcomet_core::services::{GitBackend, GitRepository};
        use std::sync::{Arc, Mutex, mpsc};
        use std::time::{Duration, Instant};

        struct Backend {
            entered: mpsc::Sender<()>,
            release: Mutex<mpsc::Receiver<()>>,
        }
        impl GitBackend for Backend {
            fn open(
                &self,
                workdir: &std::path::Path,
            ) -> gitcomet_core::services::Result<Arc<dyn GitRepository>> {
                let _ = self.entered.send(());
                let _ = self.release.lock().unwrap().recv();
                Ok(Arc::new(
                    gitcomet_core::test_support::UnconfiguredRepository::new(workdir),
                ))
            }
        }
        let directory = tempfile::tempdir().unwrap();
        let workdir = directory.path().canonicalize().unwrap();
        let (entered, started) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let (store, _events) = gitcomet_state::store::AppStore::new_test(Arc::new(Backend {
            entered,
            release: Mutex::new(wait),
        }));
        store.dispatch(Msg::OpenRepoFromExternalDrop(workdir.clone()));
        started.recv_timeout(Duration::from_secs(30)).unwrap();
        let provisional = store.snapshot();
        let repo_id = provisional.repos[0].id;
        let mut target = session::Workspace::new(Vec::new());
        target.custom_name = Some("Target".to_string());
        let check = |state: &AppState, disabled: bool| {
            let model = model_for_state(
                state,
                repo_id,
                Some(workdir.clone()),
                std::slice::from_ref(&target),
                None,
            );
            assert!(!entry_action(&model, "Open repository location").0);
            assert_eq!(entry_action(&model, "Repository Settings").0, disabled);
            let moves = model.submenu("Move");
            assert_eq!(entry_action(moves, "Move to new window").0, disabled);
            assert_eq!(entry_action(moves, "Move to Target").0, disabled);
            assert!(model.items.iter().any(|item| {
                matches!(item, ContextMenuItem::Submenu { label, .. } if label.as_ref() == "Move")
                    && item.is_selectable() != disabled
            }));
            assert!(!entry_action(&model, "Close").0);
        };
        check(&provisional, true);
        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let state = store.snapshot();
            if !state.repos[0].is_provisional_external_drop_open() {
                check(&state, false);
                break;
            }
            assert!(Instant::now() < deadline, "validate dropped repository");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
