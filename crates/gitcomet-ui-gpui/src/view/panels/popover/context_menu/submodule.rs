#![expect(
    clippy::disallowed_methods,
    reason = "checks whether a submodule is checked out while its menu is built"
)]
use super::*;
use gitcomet_core::domain::{Submodule, SubmoduleStatus};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct SubmoduleMenuState {
    pub(super) open_path: Option<std::path::PathBuf>,
    pub(super) status: Option<SubmoduleStatus>,
    pub(super) can_open: bool,
    pub(super) can_change_pointer: bool,
    pub(super) show_load: bool,
}

fn fallback_submodule_initialized(path: Option<&std::path::Path>) -> bool {
    path.is_some_and(|path| path.join(".git").exists())
}

pub(super) fn menu_state(
    this: &PopoverHost,
    repo_id: RepoId,
    path: &std::path::Path,
) -> SubmoduleMenuState {
    state_and_listing(this, repo_id, path).0
}

fn state_and_listing<'a>(
    this: &'a PopoverHost,
    repo_id: RepoId,
    path: &std::path::Path,
) -> (SubmoduleMenuState, Option<&'a Submodule>) {
    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id);
    let open_path = repo.map(|repo| repo.spec.workdir.join(path));
    let listed = repo
        .and_then(|repo| repo.submodules.ready())
        .and_then(|submodules| submodules.iter().find(|submodule| submodule.path == path));
    let status = listed.map(|submodule| submodule.status);

    let fallback_initialized = fallback_submodule_initialized(open_path.as_deref());
    let initialized = match status {
        Some(SubmoduleStatus::NotInitialized) => false,
        Some(SubmoduleStatus::MergeConflict | SubmoduleStatus::MissingMapping) => false,
        Some(_) => true,
        None => fallback_initialized,
    };
    let show_load = matches!(status, Some(SubmoduleStatus::NotInitialized))
        || (status.is_none() && !fallback_initialized);
    let can_open = open_path.is_some() && initialized;
    let can_change_pointer = can_open
        && !matches!(
            status,
            Some(SubmoduleStatus::MergeConflict | SubmoduleStatus::MissingMapping)
        );

    let state = SubmoduleMenuState {
        open_path,
        status,
        can_open,
        can_change_pointer,
        show_load,
    };
    (state, listed)
}

pub(super) fn status_label(status: Option<SubmoduleStatus>) -> Option<&'static str> {
    match status {
        Some(SubmoduleStatus::NotInitialized) => Some("Not loaded"),
        Some(SubmoduleStatus::HeadMismatch) => Some("Head mismatch"),
        Some(SubmoduleStatus::MergeConflict) => Some("Conflict"),
        Some(SubmoduleStatus::MissingMapping) => Some("Missing mapping"),
        Some(SubmoduleStatus::Unknown(_)) => Some("Unknown"),
        Some(SubmoduleStatus::UpToDate) | None => None,
    }
}

/// What a status means for the submodule, under its name in the menu.
fn status_description(status: Option<SubmoduleStatus>) -> Option<&'static str> {
    match status? {
        SubmoduleStatus::NotInitialized => Some("Not cloned or checked out yet."),
        SubmoduleStatus::HeadMismatch => {
            Some("Its checked-out commit differs from the one this repository records.")
        }
        SubmoduleStatus::MergeConflict => Some("Its pointer is in a merge conflict."),
        SubmoduleStatus::MissingMapping => Some("Not listed in .gitmodules."),
        SubmoduleStatus::UpToDate | SubmoduleStatus::Unknown(_) => None,
    }
}

/// The menu a submodule popover shows; the others are dialogs and pickers.
pub(super) fn menu_model(
    this: &PopoverHost,
    repo_id: RepoId,
    kind: &SubmodulePopoverKind,
) -> Option<ContextMenuModel> {
    match kind {
        SubmodulePopoverKind::SectionMenu => Some(super::submodule_section::model(repo_id)),
        SubmodulePopoverKind::Menu { path } => Some(model(this, repo_id, path)),
        SubmodulePopoverKind::AddPrompt
        | SubmodulePopoverKind::ChangePointerPrompt { .. }
        | SubmodulePopoverKind::TrustConfirm
        | SubmodulePopoverKind::OpenPicker
        | SubmodulePopoverKind::RemovePicker
        | SubmodulePopoverKind::RemoveConfirm { .. } => None,
    }
}

/// A submodule's menu: what its status means, using it (open, load or check
/// out the recorded commit, change the pointer), finding it on disk, copying
/// it, and removing it.
pub(super) fn model(
    this: &PopoverHost,
    repo_id: RepoId,
    path: &std::path::Path,
) -> ContextMenuModel {
    let (state, listed) = state_and_listing(this, repo_id, path);
    let mut tooltips = FxHashMap::default();
    let mut items = vec![ContextMenuItem::Header("Submodule".into())];
    items.push(ContextMenuItem::Label(
        components::ContextMenuText::path_single_line(path.display().to_string()),
    ));
    if let Some(status_label) = status_label(state.status) {
        items.push(ContextMenuItem::Label(status_label.into()));
    }
    if let Some(description) = status_description(state.status) {
        items.push(ContextMenuItem::Description(description.into()));
    }
    items.push(ContextMenuItem::Separator);

    items.push(ContextMenuItem::Entry {
        label: "Open submodule".into(),
        icon: Some("icons/open_external.svg".into()),
        shortcut: Some("O".into()),
        disabled: !state.can_open,
        action: Box::new(ContextMenuAction::OpenRepo {
            path: state.open_path.clone().unwrap_or_default(),
        }),
    });
    // Why nothing in the submodule's folder can be opened yet.
    let closed_reason = SharedString::from(if state.show_load {
        "Load the submodule first"
    } else {
        "Resolve its status first"
    });
    if !state.can_open {
        tooltips.insert(items.len() - 1, closed_reason.clone());
    }

    // Loading runs `git submodule update --init` for this path, which also
    // moves a mismatched checkout back to the recorded commit.
    let load_label = match state.status {
        Some(SubmoduleStatus::HeadMismatch) => Some("Check out recorded commit"),
        _ if state.show_load => Some("Load submodule"),
        _ => None,
    };
    if let Some(label) = load_label {
        items.push(ContextMenuItem::Entry {
            label: label.into(),
            icon: Some("icons/arrow_down_to_line.svg".into()),
            shortcut: Some("L".into()),
            disabled: false,
            action: Box::new(ContextMenuAction::LoadSubmodule {
                repo_id,
                path: path.to_path_buf(),
            }),
        });
    }

    items.push(ContextMenuItem::Entry {
        label: "Change pointer…".into(),
        icon: Some("icons/swap.svg".into()),
        shortcut: None,
        disabled: !state.can_change_pointer,
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::submodule(
                repo_id,
                SubmodulePopoverKind::ChangePointerPrompt {
                    path: path.to_path_buf(),
                },
            ),
        }),
    });

    if let Some(open_path) = state.open_path.clone() {
        items.push(ContextMenuItem::Separator);
        if this.external_editor_available() {
            items.push(ContextMenuItem::Entry {
                label: "Open in code editor".into(),
                icon: Some("icons/code.svg".into()),
                shortcut: Some(crate::kit::components::secondary_shortcut("Shift+E").into()),
                disabled: !state.can_open,
                action: Box::new(ContextMenuAction::OpenInCodeEditor {
                    repo_id: None,
                    path: open_path.clone(),
                }),
            });
            if !state.can_open {
                tooltips.insert(items.len() - 1, closed_reason.clone());
            }
        }
        items.push(ContextMenuItem::Entry {
            label: "Reveal in file manager".into(),
            icon: Some("icons/folder.svg".into()),
            shortcut: None,
            disabled: !state.can_open,
            action: Box::new(ContextMenuAction::OpenRepositoryLocation { path: open_path }),
        });
        if !state.can_open {
            tooltips.insert(items.len() - 1, closed_reason);
        }
    }

    items.push(ContextMenuItem::Separator);
    items.push(ContextMenuItem::Entry {
        label: "Copy path".into(),
        icon: Some("icons/copy.svg".into()),
        shortcut: None,
        disabled: false,
        action: Box::new(ContextMenuAction::CopyText {
            text: path.display().to_string(),
        }),
    });
    if let Some(url) = listed.and_then(|submodule| submodule.url.as_deref()) {
        items.push(ContextMenuItem::Entry {
            label: "Copy URL".into(),
            icon: Some("icons/link.svg".into()),
            shortcut: None,
            disabled: false,
            action: Box::new(ContextMenuAction::CopyText {
                text: url.to_owned(),
            }),
        });
    }
    if let Some(submodule) =
        listed.filter(|submodule| submodule.recorded_head.as_ref().bytes().any(|b| b != b'0'))
    {
        items.push(ContextMenuItem::Entry {
            label: "Copy recorded SHA".into(),
            icon: Some("icons/copy.svg".into()),
            shortcut: None,
            disabled: false,
            action: Box::new(ContextMenuAction::CopyCommitSha {
                commit_id: submodule.recorded_head.clone(),
            }),
        });
    }

    let extension_slot = items.len();
    items.push(ContextMenuItem::Separator);
    items.push(ContextMenuItem::Entry {
        label: "Remove…".into(),
        icon: Some("icons/trash.svg".into()),
        shortcut: None,
        disabled: false,
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::submodule(
                repo_id,
                SubmodulePopoverKind::RemoveConfirm {
                    path: path.to_path_buf(),
                },
            ),
        }),
    });

    ContextMenuModel::new(items)
        .with_entry_tooltips(tooltips)
        .with_extension_slot(extension_slot)
}
