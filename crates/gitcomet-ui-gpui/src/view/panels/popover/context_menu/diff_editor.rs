use super::*;

use crate::kit::components::secondary_shortcut;

fn action_label(singular: &'static str, count: usize) -> SharedString {
    if count > 1 {
        format!("{singular}s ({count})").into()
    } else {
        singular.into()
    }
}

fn discard_patch_disabled_reason(
    pane: &crate::view::DiffRenderer,
    has_patch: bool,
) -> Option<SharedString> {
    let blocked = pane.store.worktree_patch_disabled_reason().or_else(|| {
        (!has_patch && !pane.store.policy.allow_stage)
            .then_some("This editor requires staging access to prepare line or hunk changes.")
    });
    super::patch_disabled_reason(pane, blocked, has_patch)
}

fn push_file_entries(
    items: &mut Vec<ContextMenuItem>,
    repo_id: RepoId,
    path: &std::path::Path,
    editor_available: bool,
) {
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
        label: "Open file location".into(),
        icon: Some("icons/folder.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::OpenFileLocation {
            repo_id,
            path: path.to_path_buf(),
        }),
    });
    if editor_available {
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
    items.push(ContextMenuItem::Entry {
        label: "File history".into(),
        icon: Some("icons/history.svg".into()),
        // Ctrl on macOS too: Cmd+H hides the app.
        shortcut: Some("Ctrl+H".into()),
        disabled_reason: None,
        action: Box::new(ContextMenuAction::OpenFileHistory {
            repo_id,
            path: path.to_path_buf(),
        }),
    });
    items.push(ContextMenuItem::Separator);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn model(
    pane: &crate::view::DiffRenderer,
    context_actions: &[gitcomet_extension_api::HostedAction],
    repo_id: Option<RepoId>,
    area: DiffArea,
    path: &Option<std::path::PathBuf>,
    hunk_patch: &Option<gitcomet_state::msg::ContentBytes>,
    hunks_count: usize,
    lines_patch: &Option<gitcomet_state::msg::ContentBytes>,
    discard_lines_patch: &Option<gitcomet_state::msg::ContentBytes>,
    lines_count: usize,
    copy_text: &Option<String>,
    copy_target: Option<(usize, DiffTextRegion)>,
    editor_available: bool,
) -> ContextMenuModel {
    let title: SharedString = path
        .as_ref()
        .and_then(|p| {
            p.file_name()
                .and_then(|name| name.to_str().map(ToOwned::to_owned))
                .map(Into::into)
        })
        .unwrap_or_else(|| "Diff".into());

    let mut items = vec![ContextMenuItem::Header(title.into())];
    if let Some(path) = path {
        items.push(ContextMenuItem::Label(
            components::ContextMenuText::path_single_line(path.display().to_string()),
        ));
    }
    items.push(ContextMenuItem::Separator);

    // Repository actions require a real repository. Snapshots still own their
    // text selection and expose Copy through this same menu.
    if let Some(repo_id) = repo_id {
        let (line_label, line_icon, line_shortcut, line_reverse) = match area {
            DiffArea::Unstaged => ("Stage line", "icons/plus.svg", Some("S"), false),
            DiffArea::Staged => ("Unstage line", "icons/minus.svg", Some("U"), true),
        };
        items.push(ContextMenuItem::Entry {
            label: action_label(line_label, lines_count),
            icon: Some(line_icon.into()),
            shortcut: line_shortcut.map(Into::into),
            disabled_reason: super::index_patch_disabled_reason(pane, lines_patch.is_some()),
            action: Box::new(ContextMenuAction::ApplyIndexPatch {
                repo_id,
                patch: lines_patch.clone().unwrap_or_default(),
                reverse: line_reverse,
            }),
        });

        if area == DiffArea::Unstaged {
            items.push(ContextMenuItem::Entry {
                label: action_label("Discard line", lines_count),
                icon: Some("icons/refresh.svg".into()),
                // U, not D: discard must not sit beside S on the keyboard.
                // Unstage is U too, but only in a staged diff.
                shortcut: Some("U".into()),
                disabled_reason: discard_patch_disabled_reason(pane, discard_lines_patch.is_some()),
                action: Box::new(ContextMenuAction::ApplyWorktreePatch {
                    repo_id,
                    patch: discard_lines_patch.clone().unwrap_or_default(),
                    reverse: true,
                }),
            });
        }

        items.push(ContextMenuItem::Separator);

        let (hunk_label, hunk_icon, hunk_reverse) = match area {
            DiffArea::Unstaged => ("Stage hunk", "icons/plus.svg", false),
            DiffArea::Staged => ("Unstage hunk", "icons/minus.svg", true),
        };
        items.push(ContextMenuItem::Entry {
            label: action_label(hunk_label, hunks_count),
            icon: Some(hunk_icon.into()),
            shortcut: None,
            disabled_reason: super::index_patch_disabled_reason(pane, hunk_patch.is_some()),
            action: Box::new(ContextMenuAction::ApplyIndexPatch {
                repo_id,
                patch: hunk_patch.clone().unwrap_or_default(),
                reverse: hunk_reverse,
            }),
        });

        if area == DiffArea::Unstaged {
            items.push(ContextMenuItem::Entry {
                label: action_label("Discard hunk", hunks_count),
                icon: Some("icons/refresh.svg".into()),
                shortcut: None,
                disabled_reason: discard_patch_disabled_reason(pane, hunk_patch.is_some()),
                action: Box::new(ContextMenuAction::ApplyWorktreePatch {
                    repo_id,
                    patch: hunk_patch.clone().unwrap_or_default(),
                    reverse: true,
                }),
            });
        }

        items.push(ContextMenuItem::Separator);
        if let Some(path) = path {
            push_file_entries(&mut items, repo_id, path, editor_available);
        }
    }
    items.push(ContextMenuItem::Entry {
        label: "Copy".into(),
        icon: Some("icons/copy.svg".into()),
        shortcut: Some("C".into()),
        disabled_reason: (copy_text.is_none() && copy_target.is_none())
            .then_some("Select text in the diff to copy.".into()),
        action: Box::new(match copy_text {
            Some(text) => ContextMenuAction::CopyDiffSelection { text: text.clone() },
            None => {
                let (visible_ix, region) = copy_target.unwrap_or((0, DiffTextRegion::Inline));
                ContextMenuAction::CopyDiffText { visible_ix, region }
            }
        }),
    });

    if !context_actions.is_empty() {
        items.push(ContextMenuItem::Separator);
        items.extend(context_actions.iter().map(|action| ContextMenuItem::Entry {
            label: action.label().clone(),
            icon: None,
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::Hosted(action.clone())),
        }));
    }
    ContextMenuModel::new(items)
}
