use super::explorer_operations::push_group;
use super::*;
use gitcomet_core::domain::FileSource;

/// Context menu for a folder row in the sidebar file browser, and for the
/// listing's root (the empty path) when the space below the rows is
/// right-clicked.
pub(super) fn model(
    this: &PopoverHost,
    repo_id: RepoId,
    path: &std::path::Path,
    is_expanded: bool,
) -> ContextMenuModel {
    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id);
    let source = repo
        .map(|repo| repo.file_browser.source.clone())
        .unwrap_or_default();
    let filtered_by_search = repo.is_some_and(|repo| {
        crate::view::panes::file_browser_search_is_active(&repo.file_browser.search_query)
    });

    let root = path.as_os_str().is_empty();
    let ops = super::explorer_operations::ExplorerOps::new(this, repo_id, path, &source);
    let mut items = Vec::new();
    // The root is never collapsed and recursive expansion refuses it, so its
    // tree entries would do nothing.
    if !root {
        push_group(&mut items, |items| {
            items.push(ContextMenuItem::Entry {
                label: if is_expanded { "Collapse" } else { "Expand" }.into(),
                icon: Some(
                    if is_expanded {
                        "icons/chevron_up.svg"
                    } else {
                        "icons/chevron_down.svg"
                    }
                    .into(),
                ),
                shortcut: None,
                disabled_reason: None,
                action: Box::new(ContextMenuAction::ToggleFileBrowserDir {
                    repo_id,
                    path: path.to_path_buf(),
                }),
            });
            items.push(ContextMenuItem::Entry {
                label: "Expand all under here".into(),
                icon: Some("icons/chevron_down.svg".into()),
                shortcut: None,
                disabled_reason: (filtered_by_search).then_some(
                    "Clear the file search to expand or collapse nested folders.".into(),
                ),
                action: Box::new(ContextMenuAction::SetFileBrowserDirExpandedRecursive {
                    repo_id,
                    path: path.to_path_buf(),
                    expanded: true,
                }),
            });
            items.push(ContextMenuItem::Entry {
                label: "Collapse all under here".into(),
                icon: Some("icons/chevron_up.svg".into()),
                shortcut: None,
                disabled_reason: (filtered_by_search).then_some(
                    "Clear the file search to expand or collapse nested folders.".into(),
                ),
                action: Box::new(ContextMenuAction::SetFileBrowserDirExpandedRecursive {
                    repo_id,
                    path: path.to_path_buf(),
                    expanded: false,
                }),
            });
        });
    }
    if let Some(ops) = &ops {
        push_group(&mut items, |items| ops.push_create(items));
        push_group(&mut items, |items| ops.push_clipboard(items));
        push_group(&mut items, |items| ops.push_rename_ignore(items));
    }
    push_group(&mut items, |items| {
        // A folder listed from a commit or a branch has no guaranteed counterpart
        // on disk, so the OS actions are working-tree only — the same line the file
        // menu draws.
        if matches!(source, FileSource::WorkingDirectory) {
            items.push(ContextMenuItem::Entry {
                label: "Open folder location".into(),
                icon: Some("icons/folder.svg".into()),
                shortcut: None,
                disabled_reason: None,
                // `open_file_location` opens a directory rather than revealing it in
                // its parent, so this lands inside the folder.
                action: Box::new(ContextMenuAction::OpenFileLocation {
                    repo_id,
                    path: path.to_path_buf(),
                }),
            });
            // Same gate every other menu applies: without a configured editor the
            // entry can only ever produce a "not configured" error toast.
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
        }
        // The root's history is the History view.
        if !root {
            // The browsed commit need not be in the history of `HEAD`.
            let from = repo
                .filter(|repo| repo.live_file_source().as_ref() != Some(&source))
                .and_then(|repo| repo.browsing_commit().cloned());
            items.push(folder_history_entry(repo_id, path, from));
        }
        push_copy_path_entries(items, this, repo_id, path, None);
    });
    if let Some(ops) = &ops {
        push_group(&mut items, |items| ops.push_destroy(items));
        push_group(&mut items, |items| ops.push_undo_redo(items));
    }

    ContextMenuModel::new(items)
}
