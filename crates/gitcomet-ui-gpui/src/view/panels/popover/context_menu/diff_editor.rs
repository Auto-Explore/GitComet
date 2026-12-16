use super::*;

use crate::kit::components::secondary_shortcut;

#[allow(clippy::too_many_arguments)]
pub(super) fn model(
    policy: gitcomet_extension_api::DiffPanePolicy,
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
            label: if lines_count > 1 {
                format!("{line_label}s ({lines_count})").into()
            } else {
                line_label.into()
            },
            icon: Some(line_icon.into()),
            shortcut: line_shortcut.map(Into::into),
            disabled: !policy.allow_stage || lines_patch.is_none(),
            action: Box::new(ContextMenuAction::ApplyIndexPatch {
                repo_id,
                patch: lines_patch.clone().unwrap_or_default(),
                reverse: line_reverse,
            }),
        });

        if area == DiffArea::Unstaged {
            items.push(ContextMenuItem::Entry {
                label: if lines_count > 1 {
                    format!("Discard lines ({lines_count})").into()
                } else {
                    "Discard line".into()
                },
                icon: Some("icons/refresh.svg".into()),
                // U, not D: discard must not sit beside S on the keyboard.
                // Unstage is U too, but only in a staged diff.
                shortcut: Some("U".into()),
                disabled: !policy.allow_edit || discard_lines_patch.is_none(),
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
            label: if hunks_count > 1 {
                format!("{}s ({hunks_count})", hunk_label).into()
            } else {
                hunk_label.into()
            },
            icon: Some(hunk_icon.into()),
            shortcut: None,
            disabled: !policy.allow_stage || hunk_patch.is_none(),
            action: Box::new(ContextMenuAction::ApplyIndexPatch {
                repo_id,
                patch: hunk_patch.clone().unwrap_or_default(),
                reverse: hunk_reverse,
            }),
        });

        if area == DiffArea::Unstaged {
            items.push(ContextMenuItem::Entry {
                label: if hunks_count > 1 {
                    format!("Discard hunks ({hunks_count})").into()
                } else {
                    "Discard hunk".into()
                },
                icon: Some("icons/refresh.svg".into()),
                shortcut: None,
                disabled: !policy.allow_edit || hunk_patch.is_none(),
                action: Box::new(ContextMenuAction::ApplyWorktreePatch {
                    repo_id,
                    patch: hunk_patch.clone().unwrap_or_default(),
                    reverse: true,
                }),
            });
        }

        items.push(ContextMenuItem::Separator);
        if let Some(path) = path {
            items.push(ContextMenuItem::Entry {
                label: "Open file".into(),
                icon: Some("icons/file.svg".into()),
                shortcut: None,
                disabled: false,
                action: Box::new(ContextMenuAction::OpenFile {
                    repo_id,
                    path: path.clone(),
                }),
            });
            items.push(ContextMenuItem::Entry {
                label: "Open file location".into(),
                icon: Some("icons/folder.svg".into()),
                shortcut: None,
                disabled: false,
                action: Box::new(ContextMenuAction::OpenFileLocation {
                    repo_id,
                    path: path.clone(),
                }),
            });
            if editor_available {
                items.push(ContextMenuItem::Entry {
                    label: "Open in code editor".into(),
                    icon: Some("icons/open_external.svg".into()),
                    shortcut: Some(secondary_shortcut("E").into()),
                    disabled: false,
                    action: Box::new(ContextMenuAction::OpenInCodeEditor {
                        repo_id: Some(repo_id),
                        path: path.clone(),
                    }),
                });
            }
            items.push(ContextMenuItem::Separator);
        }
    }
    items.push(ContextMenuItem::Entry {
        label: "Copy".into(),
        icon: Some("icons/copy.svg".into()),
        shortcut: Some("C".into()),
        disabled: copy_text
            .as_ref()
            .map(|text| text.trim().is_empty())
            .unwrap_or(copy_target.is_none()),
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
            disabled: false,
            action: Box::new(ContextMenuAction::Hosted(action.clone())),
        }));
    }
    ContextMenuModel::new(items)
}
