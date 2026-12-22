use super::explorer_operations::push_group;
use super::*;
use gitcomet_core::domain::FileSource;
use gitcomet_core::permalink;

fn file_permalink(repo: &RepoState, source: &FileSource, path: &std::path::Path) -> Option<String> {
    let remotes = match &repo.remotes {
        Loadable::Ready(remotes) => remotes,
        _ => return None,
    };
    // The browsed source decides the permalink reference: the commit
    // or branch being browsed, or the current branch for the working
    // directory.
    let (reference, is_branch) = match source {
        FileSource::Commit(commit_id) => (commit_id.as_ref().to_string(), false),
        FileSource::Branch(name) => (name.clone(), true),
        FileSource::WorkingDirectory => match &repo.head_branch {
            Loadable::Ready(head) if !head.is_empty() && head != "HEAD" => (head.clone(), true),
            _ => return None,
        },
    };
    // A branch permalink is a `blob/<branch>` link that only resolves
    // while the branch exists on the permalink's remote. For a
    // local-only branch (never pushed) it would point at a nonexistent
    // source, so don't offer the action in that case.
    if is_branch
        && let Loadable::Ready(remote_branches) = &repo.remote_branches
        && !permalink::branch_exists_on_permalink_remote(remotes, remote_branches, &reference)
    {
        return None;
    }
    permalink::file_permalink(
        remotes,
        &repo.ssh_config,
        &reference,
        &path.display().to_string(),
    )
}

/// Context menu for a file row in the sidebar file browser. The browsed source
/// (working directory / commit) is read from state so the menu offers the right
/// actions for each.
pub(super) fn model(
    this: &PopoverHost,
    repo_id: RepoId,
    path: &std::path::Path,
    cx: &gpui::Context<PopoverHost>,
) -> ContextMenuModel {
    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id);
    let from_diff = this.menu.diff_file.is_some();
    let source = if from_diff {
        FileSource::WorkingDirectory
    } else {
        repo.map(|repo| repo.file_browser.source.clone())
            .unwrap_or_default()
    };
    let file_permalink = repo.and_then(|repo| file_permalink(repo, &source, path));

    let ops = super::explorer_operations::ExplorerOps::new(this, repo_id, path, &source)
        .filter(|_| !from_diff);
    let mut items = Vec::new();
    push_group(&mut items, |items| {
        if !from_diff {
            items.push(ContextMenuItem::Entry {
                label: "Open".into(),
                icon: Some("icons/file.svg".into()),
                shortcut: None,
                disabled_reason: None,
                action: Box::new(ContextMenuAction::OpenFileContent {
                    repo_id,
                    source: source.clone(),
                    path: path.to_path_buf(),
                }),
            });
        }

        items.push(super::diff_editor::file_edit_entry(
            this,
            repo_id,
            path,
            if matches!(source, FileSource::Branch(_)) {
                Some("Switch to the working tree to edit this file.".into())
            } else {
                super::edit_file_disabled_reason(path)
            },
            cx,
        ));

        // Only offered for a file the editor is actually holding unsaved text for —
        // an always-present "Discard changes" would read as "revert the file", which
        // is what the status list's discard does and is a different, far more
        // destructive thing.
        if this
            .diff_renderer
            .read(cx)
            .file_edits_are_unsaved_for(repo_id, path)
        {
            items.push(ContextMenuItem::Entry {
                label: "Discard unsaved edits".into(),
                icon: Some("icons/undo.svg".into()),
                shortcut: None,
                disabled_reason: None,
                action: Box::new(ContextMenuAction::DiscardFileEdits {
                    repo_id,
                    path: path.to_path_buf(),
                }),
            });
        }
    });
    if let Some(ops) = &ops {
        push_group(&mut items, |items| ops.push_create(items));
        push_group(&mut items, |items| ops.push_clipboard(items));
        push_group(&mut items, |items| ops.push_rename_ignore(items));
    }
    if let FileSource::Commit(commit_id) = &source {
        push_group(&mut items, |items| {
            items.push(super::commit_file::restore_paths_entry(
                this,
                repo_id,
                commit_id,
                vec![path.to_path_buf()],
            ));
        });
    }
    // The file elsewhere: on disk, in history, or as text to paste.
    push_group(&mut items, |items| {
        // The working-tree file is on disk, so these OS actions only apply there.
        if matches!(source, FileSource::WorkingDirectory) {
            items.push(ContextMenuItem::Entry {
                label: "Open file".into(),
                icon: Some("icons/open_external.svg".into()),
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
        }

        if from_diff && this.external_editor_available() {
            items.push(super::diff_editor::external_editor_entry(repo_id, path));
        }
        items.push(ContextMenuItem::Entry {
            label: "File history".into(),
            icon: Some("icons/history.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::OpenFileHistory {
                repo_id,
                path: path.to_path_buf(),
            }),
        });

        push_copy_path_entries(items, this, repo_id, path, None);
        if let Some(permalink) = file_permalink {
            items.push(ContextMenuItem::Entry {
                label: "Copy file permalink".into(),
                icon: Some("icons/copy.svg".into()),
                shortcut: None,
                disabled_reason: None,
                action: Box::new(ContextMenuAction::copy_text("File link", permalink)),
            });
        }
    });
    if let Some(ops) = &ops {
        push_group(&mut items, |items| ops.push_destroy(items));
        push_group(&mut items, |items| ops.push_undo_redo(items));
    }

    ContextMenuModel::new(items)
}
