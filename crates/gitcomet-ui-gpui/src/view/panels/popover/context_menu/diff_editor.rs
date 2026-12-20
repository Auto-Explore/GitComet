use super::*;

use crate::kit::components::secondary_shortcut;

fn action_label(singular: &'static str, count: usize) -> SharedString {
    if count > 1 {
        format!("{singular}s ({count})").into()
    } else {
        singular.into()
    }
}

fn owner<'a>(
    host: &'a PopoverHost,
    target: &DiffTarget,
    cx: &App,
) -> Option<&'a Entity<DiffRenderer>> {
    let pane = host.diff_renderer.read(cx);
    if pane.is_stream_section() {
        let primary = &host.primary_diff_renderer;
        let stream = primary.read(cx).stream_body()?.read(cx);
        return (stream.file_renderer(target) == Some(&host.diff_renderer)).then_some(primary);
    }
    (pane.stream_body().is_some() || pane.rendered_diff_target() == Some(target))
        .then_some(&host.diff_renderer)
}

fn edit_entry(host: &PopoverHost, target: &DiffTarget, cx: &App) -> Option<ContextMenuItem> {
    let pane = owner(host, target, cx)?.read(cx);
    let repo_id = pane.active_repo_id()?;
    let editing = pane.is_file_editor_active();
    if !editing && !pane.store.policy.allow_edit {
        return None;
    }
    let disabled_reason = if editing {
        None
    } else if let Some(stream) = pane.stream_body() {
        (!stream.read(cx).target_is_editable(target, cx))
            .then_some("This file cannot be edited in this view.")
    } else {
        pane.file_edit_disabled_reason(cx)
    };
    Some(ContextMenuItem::Entry {
        label: if editing { "Exit editing" } else { "Edit file" }.into(),
        icon: Some("icons/pencil.svg".into()),
        shortcut: Some(components::alt_shortcut("E").into()),
        disabled_reason: disabled_reason.map(Into::into),
        action: Box::new(ContextMenuAction::EditFile {
            repo_id,
            file: FileEdit::Diff {
                target: target.clone(),
                editing,
            },
        }),
    })
}

pub(super) fn toggle_editor(
    host: &PopoverHost,
    repo_id: RepoId,
    target: &DiffTarget,
    editing: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(owner) = owner(host, target, cx) else {
        return;
    };
    let pane = owner.read(cx);
    if pane.active_repo_id() != Some(repo_id) || pane.is_file_editor_active() != editing {
        return;
    }
    if let Some(stream) = pane.stream_body().cloned() {
        if stream.update(cx, |stream, cx| stream.edit_target(target, cx)) {
            owner.read(cx).focus_file_editor_next_frame(window);
        }
    } else if editing || pane.file_edit_disabled_reason(cx).is_none() {
        owner.update(cx, |pane, cx| pane.toggle_file_editor(window, cx));
    }
}

pub(super) fn file_edit_entry(
    host: &PopoverHost,
    repo_id: RepoId,
    path: &std::path::Path,
    disabled_reason: Option<SharedString>,
    cx: &App,
) -> ContextMenuItem {
    if let Some(target) = host.menu.diff_file.as_deref()
        && let Some(entry) = edit_entry(host, target, cx)
    {
        return entry;
    }
    ContextMenuItem::Entry {
        label: "Edit file".into(),
        icon: Some("icons/pencil.svg".into()),
        shortcut: None,
        disabled_reason: if host.menu.diff_file.is_some() {
            Some("This file is no longer open.".into())
        } else {
            disabled_reason
        },
        action: Box::new(ContextMenuAction::EditFile {
            repo_id,
            file: FileEdit::WorkingTree(path.to_owned()),
        }),
    }
}

pub(super) fn hosted_file(
    host: &PopoverHost,
    target: &DiffTarget,
    cx: &App,
) -> Option<ContextMenuModel> {
    let pane = host.diff_renderer.read(cx);
    let path = target.file_path()?;
    let repo_id = pane.active_repo_id()?;
    let mut items = vec![
        ContextMenuItem::Header("File".into()),
        ContextMenuItem::Label(components::ContextMenuText::path_single_line(
            path.display().to_string(),
        )),
        ContextMenuItem::Separator,
    ];
    push_file_entries(
        &mut items,
        repo_id,
        path,
        host.external_editor_available(),
        edit_entry(host, target, cx),
    );
    push_copy_path_entries(&mut items, host, repo_id, path, Some("C".into()));
    Some(ContextMenuModel::new(items))
}

fn structural(
    host: &PopoverHost,
    items: &[gitcomet_extension_api::HostedMenuItem],
    cx: &App,
) -> ContextMenuModel {
    let (mut entries, tooltips) =
        crate::view::panels::popover::extension_dialog::hosted_menu_entries(items.to_vec(), 0);
    push_edit_entry(host, &mut entries, cx);
    ContextMenuModel::new(entries).with_entry_tooltips(tooltips)
}

pub(super) fn push_edit_entry(host: &PopoverHost, entries: &mut Vec<ContextMenuItem>, cx: &App) {
    if let Some(target) = host.diff_renderer.read(cx).rendered_diff_target()
        && target.file_path().is_some()
        && let Some(edit) = edit_entry(host, target, cx)
    {
        entries.push(ContextMenuItem::Separator);
        entries.push(edit);
    }
}

pub(super) fn external_editor_entry(repo_id: RepoId, path: &std::path::Path) -> ContextMenuItem {
    ContextMenuItem::Entry {
        label: "Open in code editor".into(),
        icon: Some("icons/open_external.svg".into()),
        shortcut: Some(secondary_shortcut("E").into()),
        disabled_reason: None,
        action: Box::new(ContextMenuAction::OpenInCodeEditor {
            repo_id: Some(repo_id),
            path: path.to_path_buf(),
        }),
    }
}

fn push_file_entries(
    items: &mut Vec<ContextMenuItem>,
    repo_id: RepoId,
    path: &std::path::Path,
    editor_available: bool,
    edit: Option<ContextMenuItem>,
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
        items.push(external_editor_entry(repo_id, path));
    }
    items.extend(edit);
    items.push(file_history_entry(repo_id, path));
    items.push(ContextMenuItem::Separator);
}

pub(super) fn model(host: &PopoverHost, kind: &PopoverKind, cx: &App) -> Option<ContextMenuModel> {
    if let PopoverKind::DiffStructuralMenu { items } = kind {
        return Some(structural(host, items, cx));
    }
    let PopoverKind::DiffEditorMenu {
        context_actions,
        repo_id,
        area,
        path,
        hunk_patch,
        hunks_count,
        lines_patch,
        discard_lines_patch,
        lines_count,
        copy_text,
        copy_target,
    } = kind
    else {
        return None;
    };
    let pane = host.diff_renderer.read(cx);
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
    if let Some(repo_id) = *repo_id {
        let (line_label, line_icon, line_shortcut, line_reverse) = match area {
            DiffArea::Unstaged => ("Stage line", "icons/plus.svg", Some("S"), false),
            DiffArea::Staged => ("Unstage line", "icons/minus.svg", Some("U"), true),
        };
        items.push(ContextMenuItem::Entry {
            label: action_label(line_label, *lines_count),
            icon: Some(line_icon.into()),
            shortcut: line_shortcut.map(Into::into),
            disabled_reason: pane.index_patch_disabled_reason(lines_patch.is_some()),
            action: Box::new(ContextMenuAction::ApplyIndexPatch {
                repo_id,
                patch: lines_patch.clone().unwrap_or_default(),
                reverse: line_reverse,
            }),
        });

        if *area == DiffArea::Unstaged {
            items.push(ContextMenuItem::Entry {
                label: action_label("Discard line", *lines_count),
                icon: Some("icons/refresh.svg".into()),
                // U, not D: discard must not sit beside S on the keyboard.
                // Unstage is U too, but only in a staged diff.
                shortcut: Some("U".into()),
                disabled_reason: pane.discard_patch_disabled_reason(discard_lines_patch.is_some()),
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
            label: action_label(hunk_label, *hunks_count),
            icon: Some(hunk_icon.into()),
            shortcut: None,
            disabled_reason: pane.index_patch_disabled_reason(hunk_patch.is_some()),
            action: Box::new(ContextMenuAction::ApplyIndexPatch {
                repo_id,
                patch: hunk_patch.clone().unwrap_or_default(),
                reverse: hunk_reverse,
            }),
        });

        if *area == DiffArea::Unstaged {
            items.push(ContextMenuItem::Entry {
                label: action_label("Discard hunk", *hunks_count),
                icon: Some("icons/refresh.svg".into()),
                shortcut: None,
                disabled_reason: pane.discard_patch_disabled_reason(hunk_patch.is_some()),
                action: Box::new(ContextMenuAction::ApplyWorktreePatch {
                    repo_id,
                    patch: hunk_patch.clone().unwrap_or_default(),
                    reverse: true,
                }),
            });
        }

        items.push(ContextMenuItem::Separator);
        if let Some(path) = path {
            let edit = pane
                .rendered_diff_target()
                .filter(|target| target.file_path() == Some(path.as_path()))
                .and_then(|target| edit_entry(host, target, cx));
            push_file_entries(
                &mut items,
                repo_id,
                path,
                host.external_editor_available(),
                edit,
            );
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
    Some(ContextMenuModel::new(items))
}
