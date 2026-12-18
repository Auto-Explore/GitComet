use super::{
    AppState, AppTheme, ConfirmDialog, DIALOG_440_WIDTH, DiffArea, PopoverHost, RepoId, RepoState,
    SharedString, components, dialog_cancel_button,
};
use crate::view::gitcomet_view_requests::{RootRequest, RootRequests as _};
use gitcomet_core::domain::FileStatusKind;
use gitcomet_state::msg::RepoPathList;
use gpui::InteractiveElement as _;
use rustc_hash::FxHashMap;

const SELECTION_CHANGED: &str = "The file list changed. Check the selection and try again.";

pub(super) fn disabled_reason(
    host: &PopoverHost,
    state: &AppState,
    repo: &RepoState,
    area: DiffArea,
    paths: &RepoPathList,
) -> Option<&'static str> {
    if !host.store.admits_save(false)
        || host.store.shows_linked_worktree(state)
        || host.store.binding.is_some_and(|binding| {
            binding.repo_id != repo.id || binding.repository(state).is_none()
        })
    {
        return Some("Open the working tree in its own repository tab to delete files.");
    }
    if paths.is_empty() {
        return Some("Select a file to move to Trash.");
    }
    if repo.is_bare() {
        return Some(gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE);
    }
    if repo.bare_mode_conversion.is_busy()
        || repo.git_operation_in_flight()
        || repo.local_actions_in_flight > 0
    {
        return Some("Wait for the current Git operation to finish.");
    }
    let Some(entries) = repo.status_entries_for_area(area) else {
        return Some("Wait for the file list to load.");
    };
    let mut selected: FxHashMap<_, _> = paths.as_slice().iter().map(|path| (path, false)).collect();
    if selected.len() != paths.len()
        || selected
            .keys()
            .any(|path| gitcomet_core::path_utils::validated_repo_relative_path(path).is_err())
    {
        return Some("Select distinct files inside this working tree.");
    }
    if selected
        .keys()
        .any(|path| repo.head_gitlink_paths.contains(*path))
        || repo.submodules.ready().is_some_and(|modules| {
            modules
                .iter()
                .any(|module| selected.contains_key(&module.path))
        })
    {
        return Some("Use Remove submodule to remove a submodule.");
    }
    let other = match area {
        DiffArea::Staged => DiffArea::Unstaged,
        DiffArea::Unstaged => DiffArea::Staged,
    };
    let blocked = |kind, check_deleted| match kind {
        FileStatusKind::Conflicted => Some("Resolve the selected conflicts before deleting files."),
        FileStatusKind::Deleted if check_deleted => {
            Some("A selected file has already been deleted.")
        }
        _ => None,
    };
    for entry in repo.status_entries_for_area(other).unwrap_or_default() {
        if selected.contains_key(&entry.path)
            && let Some(reason) = blocked(entry.kind, other == DiffArea::Unstaged)
        {
            return Some(reason);
        }
    }
    for entry in entries {
        if let Some(found) = selected.get_mut(&entry.path) {
            if let Some(reason) = blocked(entry.kind, true) {
                return Some(reason);
            }
            *found = true;
        }
    }
    selected
        .values()
        .any(|found| !found)
        .then_some(SELECTION_CHANGED)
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
                    && disabled_reason(this, state, repo, area, paths).is_none()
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
                        SELECTION_CHANGED.to_string(),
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
