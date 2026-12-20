#![expect(
    clippy::disallowed_methods,
    reason = "tells a folder entry from a file while the menu is built"
)]
use super::*;
use gitcomet_core::domain::FileStatusKind;
use gitcomet_core::permalink;
use gitcomet_state::msg::RepoPathList;

use crate::kit::components::secondary_shortcut;

fn file_permalink(repo: &RepoState, path: &std::path::Path) -> Option<String> {
    let remotes = repo.remotes.ready()?;
    let head = repo.head_branch.ready()?;
    if head.is_empty()
        || head == "HEAD"
        || repo.remote_branches.ready().is_some_and(|branches| {
            !permalink::branch_exists_on_permalink_remote(remotes, branches, head)
        })
    {
        return None;
    }
    permalink::file_permalink(remotes, &repo.ssh_config, head, &path.display().to_string())
}

pub(super) fn model(
    this: &PopoverHost,
    repo_id: RepoId,
    area: DiffArea,
    path: &std::path::Path,
    row_kind: Option<FileStatusKind>,
    cx: &gpui::Context<PopoverHost>,
) -> ContextMenuModel {
    let (paths, use_selection) = this.status_paths_for_action(repo_id, area, &path.to_owned(), cx);
    let selected_count = paths.len();

    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id);
    let kind = |requested| {
        if requested == area && row_kind.is_some() {
            return row_kind;
        }
        repo.and_then(|repo| repo.status_entry_for_path(requested, path))
            .map(|entry| entry.kind)
    };
    let unstaged = kind(DiffArea::Unstaged);
    let staged = kind(DiffArea::Staged);
    let change = match area {
        DiffArea::Staged => staged,
        DiffArea::Unstaged => unstaged,
    };
    let is_deleted = change == Some(FileStatusKind::Deleted);
    let is_unstaged_conflicted = unstaged == Some(FileStatusKind::Conflicted);
    let is_conflicted = is_unstaged_conflicted || staged == Some(FileStatusKind::Conflicted);
    let file_type = repo.and_then(|repo| worktree_file_type(repo, path));

    let submodule_menu_state = change.and_then(|kind| {
        if kind == FileStatusKind::Untracked {
            return None;
        }

        let menu_state = submodule::menu_state(this, repo_id, path);
        if menu_state.status.is_some()
            || (file_type.is_some_and(|kind| kind.is_dir())
                && (menu_state.can_open || (area == DiffArea::Unstaged && !is_deleted)))
        {
            Some(menu_state)
        } else {
            None
        }
    });

    if let Some(submodule_menu_state) = submodule_menu_state {
        return submodule_status_model(
            this,
            repo_id,
            area,
            path,
            (&paths, use_selection),
            selected_count,
            is_conflicted,
            submodule_menu_state,
        );
    }

    let paths = RepoPathList::new(paths);
    // Same helper the dialog seeds itself from, so the entry can never offer an
    // action the dialog would then refuse.
    let can_add_to_gitignore = this
        .add_to_gitignore_target(repo_id, area, &path.to_path_buf(), cx)
        .is_some();

    let mut items = vec![ContextMenuItem::Header(
        path.file_name()
            .and_then(|p| p.to_str().map(ToOwned::to_owned))
            .unwrap_or_else(|| format!("{path:?}"))
            .into(),
    )];
    items.push(ContextMenuItem::Label(
        components::ContextMenuText::path_single_line(path.display().to_string()),
    ));
    items.push(ContextMenuItem::Separator);

    if is_conflicted {
        items.push(ContextMenuItem::Entry {
            label: "Resolve conflicts".into(),
            icon: Some("icons/pencil.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::SelectConflictDiff {
                repo_id,
                path: path.to_path_buf(),
            }),
        });
        if area == DiffArea::Unstaged && is_unstaged_conflicted {
            items.push(external_merge_entry(
                repo_id,
                path,
                use_selection,
                file_type,
            ));
        }
    }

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
        disabled_reason: if is_deleted {
            Some("The file has been deleted.".into())
        } else {
            super::edit_file_disabled_reason(path)
        },
        action: Box::new(ContextMenuAction::EditFile {
            repo_id,
            path: path.to_path_buf(),
        }),
    });
    // Shown only while the editor is holding unsaved text for this file, so it
    // cannot be mistaken for the "Discard changes" that reverts the file itself.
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
    if !is_conflicted && let Some(kind) = change {
        items.push(external_diff_entry(
            repo_id,
            DiffTarget::working_tree(path.to_path_buf(), area),
            kind,
        ));
    }
    items.push(file_history_entry(repo_id, path));
    if is_conflicted {
        items.push(ContextMenuItem::Separator);
        push_conflict_resolve_entries(&mut items, repo_id, area, path, selected_count);
    } else {
        match area {
            DiffArea::Unstaged => items.push(ContextMenuItem::Entry {
                label: if use_selection {
                    format!("Stage ({})", selected_count).into()
                } else {
                    "Stage".into()
                },
                icon: Some("icons/plus.svg".into()),
                shortcut: Some(secondary_shortcut("S").into()),
                disabled_reason: None,
                action: Box::new(ContextMenuAction::StageSelectionOrPath {
                    repo_id,
                    area,
                    path: path.to_path_buf(),
                }),
            }),
            DiffArea::Staged => items.push(ContextMenuItem::Entry {
                label: if use_selection {
                    format!("Unstage ({})", selected_count).into()
                } else {
                    "Unstage".into()
                },
                icon: Some("icons/minus.svg".into()),
                shortcut: Some(secondary_shortcut("U").into()),
                disabled_reason: None,
                action: Box::new(ContextMenuAction::UnstageSelectionOrPath {
                    repo_id,
                    area,
                    path: path.to_path_buf(),
                }),
            }),
        };
        items.extend(stash_and_commit_entries(
            this,
            repo_id,
            repo,
            area,
            paths.clone(),
            cx,
        ));
    }

    // Unstaged lists only: Discard shares Ctrl/Cmd+U with the staged list's
    // Unstage, so one menu never shows both. Validated when it runs; a
    // conflict is discarded by keeping ours.
    if area == DiffArea::Unstaged {
        items.push(discard_changes_entry(
            repo_id,
            area,
            path,
            use_selection,
            selected_count,
            false,
        ));
    }

    // Only untracked paths: `.gitignore` has no effect on anything already in
    // the index, so offering this for a tracked file would write a line that
    // changes nothing and leave the row exactly where it was. Hidden rather
    // than disabled — there is no action to explain.
    if can_add_to_gitignore {
        items.push(ContextMenuItem::Entry {
            label: if use_selection {
                format!("Add {selected_count} files to .gitignore").into()
            } else {
                "Add to .gitignore".into()
            },
            icon: Some("icons/unlink.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::AddToGitignoreSelectionOrPath {
                repo_id,
                area,
                path: path.to_path_buf(),
            }),
        });
    }

    if let Some(repo) = repo {
        let is_untracked = change == Some(FileStatusKind::Untracked);
        items.extend(super::large_file::status_file_items(
            &this.state,
            repo,
            area,
            path,
            paths.as_slice(),
            is_untracked,
        ));
        items.extend(super::annex::status_file_items(
            &this.state,
            repo,
            area,
            path,
            paths.as_slice(),
            is_untracked,
        ));
    }

    items.push(ContextMenuItem::Separator);
    if let Some(permalink) = repo.and_then(|repo| file_permalink(repo, path)) {
        items.push(ContextMenuItem::Entry {
            label: "Copy file permalink".into(),
            icon: Some("icons/copy.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::copy_text("File link", permalink)),
        });
    }
    // The diff panel's Ctrl+Shift+C has always copied the repo-relative path,
    // so the label sits on the entry that matches it.
    push_copy_path_entries(
        &mut items,
        this,
        repo_id,
        path,
        Some(secondary_shortcut("Shift+C").into()),
    );

    let extension_slot = items.len();
    if let Some(repo) = repo
        && !is_conflicted
        && !is_deleted
        && file_type.is_some_and(|kind| kind.is_file() || kind.is_symlink())
    {
        items.push(ContextMenuItem::Separator);
        items.push(delete_entry(this, repo, area, paths, use_selection));
    }
    ContextMenuModel::new(items).with_extension_slot(extension_slot)
}

/// Stash the picked changes, or commit picked changes, from the checklist.
fn stash_and_commit_entries(
    this: &PopoverHost,
    repo_id: RepoId,
    repo: Option<&RepoState>,
    area: DiffArea,
    paths: RepoPathList,
    cx: &gpui::Context<PopoverHost>,
) -> [ContextMenuItem; 2] {
    let stash = ContextMenuItem::Entry {
        label: format!("Stash selected changes ({})", paths.len()).into(),
        icon: Some(crate::view::icons::STASH_ICON_PATH.into()),
        shortcut: None,
        disabled_reason: (paths.is_empty())
            .then_some("Select at least one change to stash.".into()),
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::StashPrompt(StashSeed::Selected {
                repo_id,
                area,
                paths,
            }),
        }),
    };
    let commit = ContextMenuItem::Entry {
        label: "Commit selected changes…".into(),
        icon: Some("icons/check.svg".into()),
        shortcut: None,
        disabled_reason: repo
            .and_then(crate::view::panels::layout::selected_commit_unavailable)
            .map(Into::into),
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::StashPrompt(StashSeed::Commit {
                repo_id,
                push_after: false,
                message: this.details_pane.read(cx).commit_form_message(cx),
            }),
        }),
    };
    [stash, commit]
}

fn delete_entry(
    this: &PopoverHost,
    repo: &RepoState,
    area: DiffArea,
    paths: RepoPathList,
    use_selection: bool,
) -> ContextMenuItem {
    let selected_count = paths.len();
    ContextMenuItem::Entry {
        label: if use_selection {
            format!("Delete {selected_count} files").into()
        } else {
            "Delete file".into()
        },
        icon: Some("icons/trash.svg".into()),
        shortcut: None,
        disabled_reason: trash_files_confirm::disabled_reason(
            this,
            &this.state,
            repo,
            area,
            &paths,
        )
        .map(Into::into),
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::TrashFilesConfirm {
                repo_id: repo.id,
                lifetime: repo.lifetime(),
                area,
                paths,
            },
        }),
    }
}

pub(super) fn conflict_model(
    this: &PopoverHost,
    repo_id: RepoId,
    area: DiffArea,
    path: &std::path::Path,
    cx: &gpui::Context<PopoverHost>,
) -> ContextMenuModel {
    let Some(repo) = this.state.repos.iter().find(|r| r.id == repo_id) else {
        return model(this, repo_id, area, path, None, cx);
    };
    let is_unstaged_conflicted = matches!(
        repo.status_entry_for_path(DiffArea::Unstaged, path)
            .map(|status| status.kind),
        Some(gitcomet_core::domain::FileStatusKind::Conflicted)
    );
    let file_type = worktree_file_type(repo, path);
    let is_submodule = submodule::menu_state(this, repo_id, path).status.is_some()
        || file_type.is_some_and(|kind| kind.is_dir());
    if !is_unstaged_conflicted || is_submodule {
        return model(this, repo_id, area, path, None, cx);
    }

    let selection_len = {
        let pane = this.details_pane.read(cx);
        let selection = pane
            .status_multi_selection
            .get(&repo_id)
            .map(|sel| sel.selected_paths_for_area(area))
            .unwrap_or(&[]);
        (selection.len() > 1 && selection.iter().any(|p| p.as_path() == path))
            .then_some(selection.len())
    };
    let use_selection = selection_len.is_some();
    let selected_count = selection_len.unwrap_or(1);

    let mut items = vec![ContextMenuItem::Header(
        path.file_name()
            .and_then(|p| p.to_str().map(ToOwned::to_owned))
            .unwrap_or_else(|| format!("{path:?}"))
            .into(),
    )];
    items.push(ContextMenuItem::Label(
        components::ContextMenuText::path_single_line(path.display().to_string()),
    ));
    items.push(ContextMenuItem::Separator);
    push_conflict_resolve_entries(&mut items, repo_id, area, path, selected_count);
    if area == DiffArea::Unstaged {
        items.push(external_merge_entry(
            repo_id,
            path,
            use_selection,
            file_type,
        ));
    }
    items.push(ContextMenuItem::Separator);
    items.push(discard_changes_entry(
        repo_id,
        area,
        path,
        use_selection,
        selected_count,
        false,
    ));
    ContextMenuModel::new(items)
}

fn worktree_file_type(repo: &RepoState, path: &std::path::Path) -> Option<std::fs::FileType> {
    let path = gitcomet_core::path_utils::validated_repo_relative_path(path).ok()?;
    repo.spec
        .workdir
        .join(path)
        .symlink_metadata()
        .ok()
        .map(|metadata| metadata.file_type())
}

fn push_conflict_resolve_entries(
    items: &mut Vec<ContextMenuItem>,
    repo_id: RepoId,
    area: DiffArea,
    path: &std::path::Path,
    selected_count: usize,
) {
    let use_selection = selected_count > 1;
    let n = selected_count;
    items.push(ContextMenuItem::Entry {
        label: if use_selection {
            format!("Resolve selected using ours ({n})").into()
        } else {
            "Resolve using ours".into()
        },
        icon: Some("icons/arrow_left.svg".into()),
        shortcut: Some(secondary_shortcut("O").into()),
        disabled_reason: None,
        action: Box::new(ContextMenuAction::CheckoutConflictSideSelectionOrPath {
            repo_id,
            area,
            path: path.to_path_buf(),
            side: gitcomet_core::services::ConflictSide::Ours,
        }),
    });
    items.push(ContextMenuItem::Entry {
        label: if use_selection {
            format!("Resolve selected using theirs ({n})").into()
        } else {
            "Resolve using theirs".into()
        },
        icon: Some("icons/arrow_right.svg".into()),
        shortcut: Some(secondary_shortcut("T").into()),
        disabled_reason: None,
        action: Box::new(ContextMenuAction::CheckoutConflictSideSelectionOrPath {
            repo_id,
            area,
            path: path.to_path_buf(),
            side: gitcomet_core::services::ConflictSide::Theirs,
        }),
    });
}

fn external_merge_entry(
    repo_id: RepoId,
    path: &std::path::Path,
    use_selection: bool,
    file_type: Option<std::fs::FileType>,
) -> ContextMenuItem {
    ContextMenuItem::Entry {
        label: if use_selection {
            format!("{EXTERNAL_MERGE_LABEL} (select 1 file)").into()
        } else {
            EXTERNAL_MERGE_LABEL.into()
        },
        icon: Some("icons/open_external.svg".into()),
        shortcut: None,
        disabled_reason: if use_selection {
            Some("Select one file to open the merge tool.".into())
        } else {
            file_type
                .is_some_and(|kind| kind.is_symlink())
                .then_some("The merge tool cannot edit symbolic links.".into())
        },
        action: Box::new(ContextMenuAction::LaunchMergetool {
            repo_id,
            path: path.to_path_buf(),
        }),
    }
}

fn discard_changes_entry(
    repo_id: RepoId,
    area: DiffArea,
    path: &std::path::Path,
    use_selection: bool,
    selected_count: usize,
    conflicted_submodule: bool,
) -> ContextMenuItem {
    ContextMenuItem::Entry {
        label: if use_selection {
            format!("Discard ({selected_count})").into()
        } else {
            "Discard changes".into()
        },
        icon: Some("icons/refresh.svg".into()),
        // In the staged list, Ctrl/Cmd+U is Unstage.
        shortcut: (area == DiffArea::Unstaged).then(|| secondary_shortcut("U").into()),
        disabled_reason: conflicted_submodule
            .then_some("Resolve the submodule conflict before discarding changes.".into()),
        action: Box::new(ContextMenuAction::DiscardWorktreeChangesSelectionOrPath {
            repo_id,
            area,
            path: path.to_path_buf(),
        }),
    }
}

#[allow(clippy::too_many_arguments)]
fn submodule_status_model(
    this: &PopoverHost,
    repo_id: RepoId,
    area: DiffArea,
    path: &std::path::Path,
    // The action's paths and whether they are the selection, as
    // `status_paths_for_action` gives them.
    (paths, use_selection): (&[std::path::PathBuf], bool),
    selected_count: usize,
    is_conflicted: bool,
    submodule_menu_state: submodule::SubmoduleMenuState,
) -> ContextMenuModel {
    let discard_selection =
        super::discard_changes_confirm::discard_takes_selection(area, paths, path);
    let mut items = vec![ContextMenuItem::Header("Submodule".into())];
    items.push(ContextMenuItem::Label(path.display().to_string().into()));
    if let Some(status_label) = submodule::status_label(&submodule_menu_state) {
        items.push(ContextMenuItem::Label(status_label.into()));
    }
    items.push(ContextMenuItem::Separator);

    items.push(ContextMenuItem::Entry {
        label: "Open submodule".into(),
        icon: Some(crate::view::icons::SUBMODULE_ICON_PATH.into()),
        shortcut: None,
        disabled_reason: submodule_menu_state.disabled_reason(),
        action: Box::new(ContextMenuAction::OpenRepo {
            path: submodule_menu_state.open_path.clone().unwrap_or_default(),
        }),
    });
    if this.external_editor_available() {
        items.push(ContextMenuItem::Entry {
            label: "Open in code editor".into(),
            icon: Some("icons/open_external.svg".into()),
            shortcut: Some(secondary_shortcut("E").into()),
            disabled_reason: submodule_menu_state.disabled_reason(),
            action: Box::new(ContextMenuAction::OpenInCodeEditor {
                repo_id: Some(repo_id),
                path: path.to_path_buf(),
            }),
        });
    }
    if submodule_menu_state.show_load {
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
    items.push(ContextMenuItem::Entry {
        label: "Change pointer".into(),
        icon: Some("icons/swap.svg".into()),
        shortcut: None,
        disabled_reason: submodule_menu_state.disabled_reason(),
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::submodule(
                repo_id,
                SubmodulePopoverKind::ChangePointerPrompt {
                    path: path.to_path_buf(),
                },
            ),
        }),
    });
    items.push(ContextMenuItem::Entry {
        label: "Remove".into(),
        icon: Some("icons/trash.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::submodule(
                repo_id,
                SubmodulePopoverKind::RemoveConfirm {
                    path: path.to_path_buf(),
                },
            ),
        }),
    });

    if !is_conflicted {
        items.push(ContextMenuItem::Separator);
        match area {
            DiffArea::Unstaged => items.push(ContextMenuItem::Entry {
                label: if use_selection {
                    format!("Stage ({selected_count})").into()
                } else {
                    "Stage".into()
                },
                icon: Some("icons/plus.svg".into()),
                shortcut: Some(secondary_shortcut("S").into()),
                disabled_reason: None,
                action: Box::new(ContextMenuAction::StageSelectionOrPath {
                    repo_id,
                    area,
                    path: path.to_path_buf(),
                }),
            }),
            DiffArea::Staged => items.push(ContextMenuItem::Entry {
                label: if use_selection {
                    format!("Unstage ({selected_count})").into()
                } else {
                    "Unstage".into()
                },
                icon: Some("icons/minus.svg".into()),
                shortcut: Some(secondary_shortcut("U").into()),
                disabled_reason: None,
                action: Box::new(ContextMenuAction::UnstageSelectionOrPath {
                    repo_id,
                    area,
                    path: path.to_path_buf(),
                }),
            }),
        }
    }

    // Unlike a file's, a staged submodule pointer discards too: the pointer
    // goes back to HEAD's and the submodule is checked out there.
    items.push(discard_changes_entry(
        repo_id,
        area,
        path,
        discard_selection,
        selected_count,
        is_conflicted,
    ));

    items.push(ContextMenuItem::Separator);
    push_copy_path_entries(
        &mut items,
        this,
        repo_id,
        path,
        Some(secondary_shortcut("Shift+C").into()),
    );

    ContextMenuModel::new(items)
}
