use super::{
    AppState, AppTheme, ConfirmDialog, DIALOG_440_WIDTH, DiffArea, PopoverHost, RepoId, RepoState,
    SharedString, components, dialog_cancel_button,
};
use crate::view::gitcomet_view_requests::{RootRequest, RootRequests as _};
use gitcomet_core::domain::FileStatusKind;
use gitcomet_state::msg::RepoPathList;
use gpui::InteractiveElement as _;
use rustc_hash::FxHashMap;

pub(super) fn eligible(
    host: &PopoverHost,
    state: &AppState,
    repo: &RepoState,
    area: DiffArea,
    paths: &RepoPathList,
) -> bool {
    if !host.store.admits_save(false)
        || host.store.shows_linked_worktree(state)
        || host.store.binding.is_some_and(|binding| {
            binding.repo_id != repo.id || binding.repository(state).is_none()
        })
        || paths.is_empty()
        || repo.is_bare()
        || repo.bare_mode_conversion.is_busy()
        || repo.git_operation_in_flight()
        || repo.local_actions_in_flight > 0
    {
        return false;
    }
    let Some(entries) = repo.status_entries_for_area(area) else {
        return false;
    };
    let mut selected: FxHashMap<_, _> = paths.as_slice().iter().map(|path| (path, false)).collect();
    if selected.len() != paths.len()
        || selected.keys().any(|path| {
            gitcomet_core::path_utils::validated_repo_relative_path(path).is_err()
                || repo.head_gitlink_paths.contains(*path)
        })
        || repo.submodules.ready().is_some_and(|modules| {
            modules
                .iter()
                .any(|module| selected.contains_key(&module.path))
        })
    {
        return false;
    }

    let other = match area {
        DiffArea::Staged => DiffArea::Unstaged,
        DiffArea::Unstaged => DiffArea::Staged,
    };
    if repo.status_entries_for_area(other).is_some_and(|entries| {
        entries.iter().any(|entry| {
            (entry.kind == FileStatusKind::Conflicted
                || (other == DiffArea::Unstaged && entry.kind == FileStatusKind::Deleted))
                && selected.contains_key(&entry.path)
        })
    }) {
        return false;
    }
    for entry in entries {
        if let Some(found) = selected.get_mut(&entry.path) {
            if matches!(
                entry.kind,
                FileStatusKind::Deleted | FileStatusKind::Conflicted
            ) {
                return false;
            }
            *found = true;
        }
    }
    selected.values().all(|found| *found)
}

pub(super) fn panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    lifetime: u64,
    area: DiffArea,
    paths: RepoPathList,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let detail = match paths.len() {
        1 => "Move this file to Trash?".to_string(),
        count => format!("Move these {count} files to Trash?"),
    };
    let names: Vec<SharedString> = paths
        .as_slice()
        .iter()
        .map(|path| path.display().to_string().into())
        .collect();
    let target = move |this: &PopoverHost, state: &AppState, paths: &RepoPathList| {
        state
            .repos
            .iter()
            .find(|repo| {
                repo.id == repo_id
                    && repo.lifetime() == lifetime
                    && eligible(this, state, repo, area, paths)
            })
            .map(|repo| repo.spec.workdir.clone())
    };
    let enabled = target(this, &this.state, &paths).is_some();
    let note = if enabled {
        "Only working tree files will be removed. Staged changes will stay in the index."
    } else {
        "The selection is no longer available. Check the file list and try again."
    };
    ConfirmDialog::new(
        if paths.len() == 1 {
            "Delete file"
        } else {
            "Delete files"
        },
        DIALOG_440_WIDTH,
    )
    .text(theme, detail)
    .file_list(theme, &names)
    .note(theme, note)
    .render(
        theme,
        dialog_cancel_button("trash_files_cancel", "trash_files_cancel_hint", theme, cx),
        components::Button::new("trash_files_confirm", "Move to Trash")
            .style(components::ButtonStyle::Danger)
            .disabled(!enabled)
            .on_click(theme, cx, move |this, _e, window, cx| {
                let Some(worktree) = this
                    .store
                    .snapshot()
                    .and_then(|state| target(this, &state, &paths))
                else {
                    this.push_toast(
                        components::ToastKind::Warning,
                        "The file list changed. Check the selection and try again.".to_string(),
                        cx,
                    );
                    this.close_popover_and_restore_focus(window, cx);
                    return;
                };
                let sources = paths
                    .as_slice()
                    .iter()
                    .map(|path| worktree.join(path))
                    .collect();
                let _ = this.root_view.request(
                    RootRequest::TrashWorktreeFiles { worktree, sources },
                    Some(window),
                    cx,
                );
                this.close_popover_and_restore_focus(window, cx);
            })
            .debug_selector(|| "trash_files_confirm".to_string()),
        cx,
    )
}
