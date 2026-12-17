#![expect(
    clippy::disallowed_methods,
    reason = "checks a worktree folder on a background task"
)]
use super::*;

use crate::kit::components::secondary_shortcut;

pub(super) fn row_model(
    this: &PopoverHost,
    repo_id: RepoId,
    path: &std::path::Path,
    branch: Option<&str>,
) -> ContextMenuModel {
    let location_available = this
        .worktree_menu_location
        .as_ref()
        .is_some_and(|(cached_path, available)| cached_path == path && *available);
    let stale = worktree_remove_confirm::stale(this, repo_id, path);
    let mut menu = model(
        repo_id,
        path,
        branch,
        this.external_editor_available(),
        location_available,
        stale,
    );
    if let Some(name) = branch.filter(|_| !stale) {
        menu.items.push(ContextMenuItem::Separator);
        menu.items.extend(super::branch::items(
            this,
            repo_id,
            &BranchMenuTarget::local(name),
        ));
    }
    menu
}

fn model(
    repo_id: RepoId,
    path: &std::path::Path,
    branch: Option<&str>,
    editor_available: bool,
    location_available: bool,
    stale: bool,
) -> ContextMenuModel {
    let mut items = vec![ContextMenuItem::Header("Worktree".into())];
    items.push(ContextMenuItem::Label(
        components::ContextMenuText::path_single_line(
            crate::view::path_display::home_relative_display(path).to_string(),
        ),
    ));
    items.push(ContextMenuItem::Separator);
    items.push(ContextMenuItem::Entry {
        label: "Open in new tab".into(),
        icon: Some("icons/open_external.svg".into()),
        shortcut: None,
        disabled: false,
        action: Box::new(ContextMenuAction::OpenRepo {
            path: path.to_path_buf(),
        }),
    });
    items.push(ContextMenuItem::Entry {
        label: "Open folder location".into(),
        icon: Some("icons/folder.svg".into()),
        shortcut: None,
        disabled: !location_available,
        action: Box::new(ContextMenuAction::OpenRepositoryLocation {
            path: path.to_path_buf(),
        }),
    });
    if editor_available {
        items.push(ContextMenuItem::Entry {
            label: "Open in code editor".into(),
            icon: Some("icons/open_external.svg".into()),
            shortcut: Some(secondary_shortcut("Shift+E").into()),
            disabled: false,
            action: Box::new(ContextMenuAction::OpenInCodeEditor {
                repo_id: None,
                path: path.to_path_buf(),
            }),
        });
    }
    let extension_slot = items.len();
    items.push(ContextMenuItem::Separator);
    items.push(ContextMenuItem::Entry {
        label: "Remove worktree".into(),
        icon: Some("icons/trash.svg".into()),
        shortcut: None,
        disabled: stale,
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::worktree(
                repo_id,
                WorktreePopoverKind::RemoveConfirm {
                    path: path.to_path_buf(),
                    branch: branch.map(ToOwned::to_owned),
                },
            ),
        }),
    });

    ContextMenuModel::new(items).with_extension_slot(extension_slot)
}

/// The worktrees on one history row, each opening in a tab.
pub(super) fn commit_model(
    this: &PopoverHost,
    repo_id: RepoId,
    commit_id: &CommitId,
) -> ContextMenuModel {
    let sha = commit_id.as_ref();
    let mut model = ContextMenuModel::new(vec![
        ContextMenuItem::Header(format!("Worktrees on {}", sha.get(..8).unwrap_or(sha)).into()),
        ContextMenuItem::Separator,
    ]);
    let Some(repo) = this.state.repos.iter().find(|repo| repo.id == repo_id) else {
        return model;
    };
    let Loadable::Ready(worktrees) = &repo.worktrees else {
        return model;
    };
    let dirty = match &repo.worktree_dirty {
        Loadable::Ready(dirty) => dirty.as_slice(),
        _ => &[],
    };
    let chips = crate::view::caches::history_commit_worktree_chips(
        &crate::view::caches::history_worktree_chips_by_head(worktrees, &repo.spec.workdir),
        commit_id,
        dirty,
    );
    for (chip_ix, chip) in chips.into_iter().enumerate() {
        let index = model.items.len();
        model.entry_tooltips.insert(
            index,
            crate::view::path_display::home_relative_display(&chip.path),
        );
        model
            .entry_debug_selectors
            .insert(index, format!("history_worktree_menu_{chip_ix}").into());
        model.items.push(ContextMenuItem::Entry {
            label: chip.label,
            icon: Some("icons/git_worktree.svg".into()),
            shortcut: None,
            disabled: false,
            action: Box::new(ContextMenuAction::OpenRepo { path: chip.path }),
        });
    }
    model
}

impl PopoverHost {
    /// Snapshot availability once per menu opening, away from the UI thread.
    /// A stat on an offline network share may never return; the menu remains
    /// usable with the location action disabled while the check is pending.
    pub(in super::super) fn prepare_worktree_menu_location(
        &mut self,
        kind: Option<&PopoverKind>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.worktree_menu_location_task = None;
        self.worktree_menu_location = None;
        let Some(PopoverKind::Repo {
            kind: RepoPopoverKind::Worktree(WorktreePopoverKind::Menu { path, .. }),
            ..
        }) = kind
        else {
            return;
        };
        let path = path.clone();
        self.worktree_menu_location = Some((path.clone(), false));
        let check_path = path.clone();
        let check = cx
            .background_executor()
            .spawn(async move { check_path.is_dir() });
        self.worktree_menu_location_task = Some(cx.spawn(async move |host, cx| {
            let available = check.await;
            let _ = host.update(cx, |host, cx| {
                if let Some((current_path, current_available)) = &mut host.worktree_menu_location
                    && *current_path == path
                {
                    *current_available = available;
                    cx.notify();
                }
            });
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_location_uses_cached_availability_without_checking_disk() {
        let path = std::path::Path::new("/unavailable/checkout");
        for available in [false, true] {
            let menu = model(RepoId(1), path, None, false, available, false);
            let disabled = menu.items.iter().find_map(|item| match item {
                ContextMenuItem::Entry {
                    action, disabled, ..
                } if matches!(
                    action.as_ref(),
                    ContextMenuAction::OpenRepositoryLocation { .. }
                ) =>
                {
                    Some(*disabled)
                }
                _ => None,
            });
            assert_eq!(disabled, Some(!available));
        }
    }

    #[test]
    fn extension_entries_sit_above_remove() {
        use gitcomet_extension_api::{HostedAction, HostedMenuItem};
        let path = std::path::Path::new("/tmp/worktree");
        let menu = model(RepoId(1), path, None, false, true, false).with_extension_entries(vec![
            HostedMenuItem::action(HostedAction::new("Open #3", |_| {})).with_tooltip("why"),
        ]);
        assert_eq!(
            menu.entry_labels(),
            [
                "Open in new tab",
                "Open folder location",
                "Open #3",
                "Remove worktree"
            ]
        );
        let hosted = menu
            .items
            .iter()
            .position(|item| {
                matches!(item, ContextMenuItem::Entry { label, .. } if label.as_ref() == "Open #3")
            })
            .expect("the extension's entry");
        assert!(matches!(menu.items[hosted - 1], ContextMenuItem::Separator));
        assert!(matches!(menu.items[hosted + 1], ContextMenuItem::Separator));
        assert_eq!(
            menu.entry_tooltips.get(&hosted).map(AsRef::as_ref),
            Some("why")
        );
    }

    #[test]
    fn a_stale_worktree_keeps_open_available_and_disables_removal() {
        let menu = model(
            RepoId(1),
            std::path::Path::new("/work"),
            None,
            false,
            false,
            true,
        );
        for (entry, blocked) in [("Remove worktree", true), ("Open in new tab", false)] {
            assert!(menu.items.iter().any(|item| matches!(item,
                ContextMenuItem::Entry { label, disabled, .. } if label.as_ref() == entry && *disabled == blocked)));
        }
    }

    #[test]
    fn model_includes_open_in_new_tab() {
        let repo_id = RepoId(1);
        let path = std::path::PathBuf::from("/tmp/worktree");
        let model = model(repo_id, &path, None, false, true, false);

        let open_action = model
            .items
            .iter()
            .find_map(|item| match item {
                ContextMenuItem::Entry { label, action, .. }
                    if label.as_ref() == "Open in new tab" =>
                {
                    Some((**action).clone())
                }
                _ => None,
            })
            .expect("expected Open in new tab entry");

        assert!(matches!(
            open_action,
            ContextMenuAction::OpenRepo { path: open_path } if open_path == path
        ));
    }

    #[test]
    fn model_routes_remove_through_branch_aware_confirm_when_branch_is_provided() {
        let repo_id = RepoId(1);
        let path = std::path::PathBuf::from("/tmp/worktree");
        let model = model(
            repo_id,
            &path,
            Some("feature/workspace"),
            false,
            true,
            false,
        );

        let remove_action = model
            .items
            .iter()
            .find_map(|item| match item {
                ContextMenuItem::Entry { label, action, .. }
                    if label.as_ref() == "Remove worktree" =>
                {
                    Some((**action).clone())
                }
                _ => None,
            })
            .expect("expected Remove entry");

        assert!(matches!(
            remove_action,
            ContextMenuAction::OpenPopover {
                kind: PopoverKind::Repo {
                    repo_id: rid,
                    kind: RepoPopoverKind::Worktree(WorktreePopoverKind::RemoveConfirm {
                        path: remove_path,
                        branch: Some(branch),
                    }),
                },
            } if rid == repo_id && remove_path == path && branch == "feature/workspace"
        ));
    }

    #[test]
    fn window_editor_override_exposes_the_worktree_action() {
        let path = std::path::Path::new("/tmp/worktree");
        let has_editor = |available| {
            model(RepoId(1), path, None, available, true, false)
                .items
                .iter()
                .any(|item| {
                    matches!(item, ContextMenuItem::Entry { action, .. }
                if matches!(**action, ContextMenuAction::OpenInCodeEditor { .. }))
                })
        };
        assert!(!has_editor(false));
        assert!(has_editor(true));
    }
}
