use super::*;
use crate::view::rows::FileListId;
use gitcomet_core::domain::{ApplyChangeTarget, FileStatusKind};
use gitcomet_core::permalink;

use crate::kit::components::secondary_shortcut;

/// "Apply change" for files of a commit or comparison. Shares cherry-pick's
/// icon and is disabled while history is being rewritten, like cherry-pick.
pub(super) fn apply_change_entry(
    this: &PopoverHost,
    repo_id: RepoId,
    target: ApplyChangeTarget,
) -> ContextMenuItem {
    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id);
    let label = match target.paths.len() {
        1 => "Apply change".into(),
        count => format!("Apply changes ({count})").into(),
    };
    ContextMenuItem::Entry {
        label,
        icon: Some("icons/arrow_up.svg".into()),
        shortcut: Some("A".into()),
        disabled_reason: super::super::merge_commit_confirm::history_action_disabled_reason(repo)
            .map(Into::into),
        action: Box::new(ContextMenuAction::ApplyFileChange { repo_id, target }),
    }
}

pub(super) fn model(
    this: &PopoverHost,
    repo_id: RepoId,
    target: &DiffTarget,
    kind: FileStatusKind,
    is_submodule: bool,
    cx: &gpui::Context<PopoverHost>,
) -> Option<ContextMenuModel> {
    let path = target.file_path()?;
    let (list, tip) = match target {
        DiffTarget::Commit { commit_id, .. } => (FileListId::CommitFiles, Some(commit_id)),
        DiffTarget::CommitRange { to_commit_id, .. } => {
            (FileListId::RangeFiles, to_commit_id.as_ref())
        }
        DiffTarget::WorkingTree { area, .. } => {
            return Some(status_file::model(
                this,
                repo_id,
                *area,
                path,
                Some(kind),
                cx,
            ));
        }
    };
    let mut items = vec![ContextMenuItem::Header(
        path.file_name()
            .and_then(|p| p.to_str().map(ToOwned::to_owned))
            .unwrap_or_else(|| format!("{path:?}"))
            .into(),
    )];
    items.push(ContextMenuItem::Label(
        components::ContextMenuText::path_single_line(path.display().to_string()),
    ));
    if is_submodule {
        let submodule_state = super::submodule::menu_state(this, repo_id, path);
        if let Some(status_label) = super::submodule::status_label(submodule_state.status) {
            items.push(ContextMenuItem::Label(status_label.into()));
        }
        items.push(ContextMenuItem::Separator);
        items.push(ContextMenuItem::Entry {
            label: "Open submodule summary".into(),
            icon: Some(crate::view::icons::SUBMODULE_ICON_PATH.into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::SelectDiff {
                repo_id,
                target: target.clone(),
            }),
        });
        items.push(ContextMenuItem::Entry {
            label: "Open submodule".into(),
            icon: Some(crate::view::icons::SUBMODULE_ICON_PATH.into()),
            shortcut: None,
            disabled_reason: submodule_state.disabled_reason(),
            action: Box::new(ContextMenuAction::OpenRepo {
                path: submodule_state.open_path.clone().unwrap_or_default(),
            }),
        });
        if this.external_editor_available() {
            items.push(ContextMenuItem::Entry {
                label: "Open in code editor".into(),
                icon: Some("icons/open_external.svg".into()),
                shortcut: Some(secondary_shortcut("E").into()),
                disabled_reason: submodule_state.disabled_reason(),
                action: Box::new(ContextMenuAction::OpenInCodeEditor {
                    repo_id: Some(repo_id),
                    path: path.to_path_buf(),
                }),
            });
        }
        if submodule_state.show_load {
            items.push(ContextMenuItem::Entry {
                label: "Load submodule".into(),
                icon: Some("icons/plus.svg".into()),
                shortcut: None,
                disabled_reason: None,
                action: Box::new(ContextMenuAction::LoadSubmodule {
                    repo_id,
                    path: path.to_path_buf(),
                }),
            });
        }
        push_copy_path_entries(&mut items, this, repo_id, path, Some("C".into()));
        return Some(ContextMenuModel::new(items));
    }

    items.push(ContextMenuItem::Separator);
    items.push(ContextMenuItem::Entry {
        label: "Open file".into(),
        icon: Some("icons/file.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::OpenFile {
            repo_id,
            path: path.to_path_buf(),
        }),
    });
    items.push(ContextMenuItem::Entry {
        label: "Edit file".into(),
        icon: Some("icons/pencil.svg".into()),
        shortcut: None,
        disabled_reason: super::edit_file_disabled_reason(path),
        action: Box::new(ContextMenuAction::EditFile {
            repo_id,
            path: path.to_path_buf(),
        }),
    });
    items.push(ContextMenuItem::Entry {
        label: "Open file location".into(),
        icon: Some("icons/folder.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::OpenFileLocation {
            repo_id,
            path: path.to_path_buf(),
        }),
    });
    if this.external_editor_available() {
        items.push(ContextMenuItem::Entry {
            label: "Open in code editor".into(),
            icon: Some("icons/open_external.svg".into()),
            shortcut: Some(secondary_shortcut("E").into()),
            disabled_reason: None,
            action: Box::new(ContextMenuAction::OpenInCodeEditor {
                repo_id: Some(repo_id),
                path: path.to_path_buf(),
            }),
        });
    }
    items.push(external_diff_entry(repo_id, target.clone(), kind));
    items.push(ContextMenuItem::Entry {
        label: "File history".into(),
        icon: Some("icons/history.svg".into()),
        shortcut: Some("H".into()),
        disabled_reason: None,
        action: Box::new(ContextMenuAction::OpenFileHistory {
            repo_id,
            path: path.to_path_buf(),
        }),
    });
    if let Some(mut apply) = ApplyChangeTarget::from_diff_target(target) {
        // A right-click inside a multi-selection applies the whole selection.
        apply.paths = this
            .details_pane
            .read(cx)
            .commit_list_paths_for_action(repo_id, list, path);
        items.push(ContextMenuItem::Separator);
        items.push(apply_change_entry(this, repo_id, apply));
        items.push(ContextMenuItem::Separator);
    }
    if let Some(permalink) = tip.and_then(|tip| {
        let repo = this.state.repos.iter().find(|repo| repo.id == repo_id)?;
        match &repo.remotes {
            Loadable::Ready(remotes) => permalink::file_permalink(
                remotes,
                &repo.ssh_config,
                tip.as_ref(),
                &path.display().to_string(),
            ),
            _ => None,
        }
    }) {
        items.push(ContextMenuItem::Entry {
            label: "Copy file permalink".into(),
            icon: Some("icons/copy.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::copy_text("File link", permalink)),
        });
    }
    push_copy_path_entries(&mut items, this, repo_id, path, Some("C".into()));

    Some(ContextMenuModel::new(items))
}
