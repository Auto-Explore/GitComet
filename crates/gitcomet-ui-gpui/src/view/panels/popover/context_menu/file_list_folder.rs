use super::*;
use crate::view::rows::FileListId;
use gitcomet_core::domain::{ApplyChangeSource, ApplyChangeTarget};

/// The folder row a menu was opened on.
pub(super) struct FolderMenu<'a> {
    pub(super) repo_id: RepoId,
    pub(super) list: FileListId,
    pub(super) key: &'a Arc<std::path::Path>,
    pub(super) chain: &'a Arc<[Arc<std::path::Path>]>,
    pub(super) collapsed: bool,
    pub(super) apply_source: Option<&'a ApplyChangeSource>,
}

/// `action(collapsed, recursive)` folds or opens the folder.
fn push_collapse_entries(
    items: &mut Vec<ContextMenuItem>,
    collapsed: bool,
    action: impl Fn(bool, bool) -> Box<ContextMenuAction>,
) {
    items.push(ContextMenuItem::Entry {
        label: if collapsed { "Expand" } else { "Collapse" }.into(),
        icon: Some(
            if collapsed {
                "icons/chevron_down.svg"
            } else {
                "icons/chevron_up.svg"
            }
            .into(),
        ),
        shortcut: None,
        disabled_reason: None,
        action: action(!collapsed, false),
    });
    items.push(ContextMenuItem::Entry {
        label: "Expand all under here".into(),
        icon: Some("icons/chevron_down.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: action(false, true),
    });
    items.push(ContextMenuItem::Entry {
        label: "Collapse all under here".into(),
        icon: Some("icons/chevron_up.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: action(true, true),
    });
}

/// Context menu for a folder row in a file list's tree view: opening and
/// closing it, its files' actions applied to the whole folder, and its path.
pub(super) fn model(
    this: &PopoverHost,
    folder: FolderMenu<'_>,
    cx: &gpui::Context<PopoverHost>,
) -> ContextMenuModel {
    let FolderMenu {
        repo_id,
        list,
        key,
        chain,
        collapsed,
        apply_source,
    } = folder;
    let path: &std::path::Path = key;
    let files = this
        .details_pane
        .read(cx)
        .file_list_folder_files(repo_id, list, path);
    let collapse_action = |collapsed: bool, recursive: bool| {
        Box::new(ContextMenuAction::SetFileListFolderCollapsed {
            repo_id,
            list,
            key: Arc::clone(key),
            chain: Arc::clone(chain),
            collapsed,
            recursive,
        })
    };

    let mut items = vec![ContextMenuItem::Header(
        path.file_name()
            .and_then(|name| name.to_str().map(ToOwned::to_owned))
            .unwrap_or_else(|| path.display().to_string())
            .into(),
    )];
    items.push(ContextMenuItem::Label(
        components::ContextMenuText::path_single_line(path.display().to_string()),
    ));
    items.push(ContextMenuItem::Separator);
    push_collapse_entries(&mut items, collapsed, collapse_action);

    match list {
        FileListId::Status(section) => {
            let count = files.len();
            let (verb, icon) = match section.diff_area() {
                DiffArea::Staged => ("Unstage", "icons/minus.svg"),
                DiffArea::Unstaged => ("Stage", "icons/plus.svg"),
            };
            let empty = (count == 0).then_some("There are no matching changes in this folder.");
            items.push(ContextMenuItem::Separator);
            items.push(ContextMenuItem::Entry {
                label: format!("{verb} folder ({count})").into(),
                icon: Some(icon.into()),
                shortcut: Some("S".into()),
                disabled_reason: empty.map(Into::into),
                action: Box::new(ContextMenuAction::StageStatusFolder {
                    repo_id,
                    section,
                    key: Arc::clone(key),
                }),
            });
            items.push(ContextMenuItem::Entry {
                label: "Discard changes".into(),
                icon: Some("icons/refresh.svg".into()),
                shortcut: None,
                disabled_reason: empty.map(Into::into),
                action: Box::new(ContextMenuAction::OpenPopover {
                    kind: PopoverKind::DiscardFolderChangesConfirm {
                        repo_id,
                        section,
                        folder: Arc::clone(key),
                    },
                }),
            });
            items.push(ContextMenuItem::Separator);
            items.push(ContextMenuItem::Entry {
                label: "Open folder location".into(),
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
                    shortcut: None,
                    disabled_reason: None,
                    action: Box::new(ContextMenuAction::OpenInCodeEditor {
                        repo_id: Some(repo_id),
                        path: path.to_path_buf(),
                    }),
                });
            }
            items.push(folder_history_entry(repo_id, path, None));
        }
        FileListId::CommitFiles | FileListId::RangeFiles => {
            items.push(ContextMenuItem::Separator);
            items.push(folder_history_entry(repo_id, path, None));
            // Submodules are left out of `files`; a folder of nothing else
            // has no file change to apply.
            if let Some(source) = apply_source
                && !files.is_empty()
            {
                items.push(ContextMenuItem::Separator);
                items.push(super::commit_file::apply_change_entry(
                    this,
                    repo_id,
                    ApplyChangeTarget {
                        source: source.clone(),
                        paths: files,
                    },
                ));
            }
        }
        // Another checkout, whose history this tab does not list.
        FileListId::WorktreeFiles => {}
    }

    items.push(ContextMenuItem::Separator);
    if list == FileListId::WorktreeFiles {
        // Its paths are relative to the other worktree, which an absolute
        // path resolved against this repository would get wrong.
        items.push(ContextMenuItem::Entry {
            label: "Copy relative path".into(),
            icon: Some("icons/copy.svg".into()),
            shortcut: Some("C".into()),
            disabled_reason: None,
            action: Box::new(ContextMenuAction::copy_text(
                "Relative path",
                path.display().to_string(),
            )),
        });
    } else {
        push_copy_path_entries(&mut items, this, repo_id, path, Some("C".into()));
    }

    ContextMenuModel::new(items)
}
