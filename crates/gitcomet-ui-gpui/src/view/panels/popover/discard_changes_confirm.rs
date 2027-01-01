use super::*;

/// Discarding a conflicted file keeps our side, so the dialogs say so.
pub(super) fn conflict_discard_note<'a>(
    state: &AppState,
    repo_id: RepoId,
    paths: impl IntoIterator<Item = &'a std::path::Path>,
) -> Option<&'static str> {
    let repo = state.repos.iter().find(|repo| repo.id == repo_id)?;
    // Conflicts are few, so collect them once rather than scanning per path.
    let conflicted: Vec<&std::path::Path> = repo
        .status_entries_for_area(DiffArea::Unstaged)?
        .iter()
        .filter(|entry| entry.kind == FileStatusKind::Conflicted)
        .map(|entry| entry.path.as_path())
        .collect();
    (!conflicted.is_empty() && paths.into_iter().any(|path| conflicted.contains(&path)))
        .then_some("Conflicted files keep your version (ours); the incoming change is dropped.")
}

/// Whether discarding the clicked row acts on the selection: only when the
/// row is part of a larger one, and never in the staged list, which offers
/// Discard for a submodule pointer alone. There the plain discard would
/// delete a new staged file.
pub(super) fn discard_takes_selection(
    area: DiffArea,
    selection: &[std::path::PathBuf],
    clicked: &std::path::Path,
) -> bool {
    area == DiffArea::Unstaged && selection.len() > 1 && selection.iter().any(|p| p == clicked)
}

pub(super) fn panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    area: DiffArea,
    path: Option<std::path::PathBuf>,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let pane = this.details_pane.read(cx);
    let selection = pane
        .status_multi_selection
        .get(&repo_id)
        .map(|sel| sel.selected_paths_for_area(area))
        .unwrap_or(&[]);

    let targets: &[std::path::PathBuf] = match path.as_ref() {
        Some(clicked_path)
            if this.menu.diff_file.is_some()
                || !discard_takes_selection(area, selection, clicked_path) =>
        {
            std::slice::from_ref(clicked_path)
        }
        _ => selection,
    };
    let (detail, can_discard) = match targets {
        [] => ("No files selected.".to_string(), false),
        [single] => (single.display().to_string(), true),
        many => (format!("{} files", many.len()), true),
    };
    let note = conflict_discard_note(&this.state, repo_id, targets.iter().map(|p| p.as_path()));

    let mut dialog = ConfirmDialog::new("Discard changes", DIALOG_420_WIDTH).text(
        theme,
        format!("This will discard working tree changes for {detail}."),
    );
    if let Some(note) = note {
        dialog = dialog.note(theme, note);
    }
    dialog.render(
        theme,
        dialog_cancel_button(
            "discard_changes_cancel",
            "discard_changes_cancel_hint",
            theme,
            cx,
        ),
        components::Button::new("discard_changes_go", "Discard")
            .style(components::ButtonStyle::Danger)
            .disabled_when(!can_discard, "Select a file to discard its changes.")
            .on_click(theme, cx, move |this, _e, window, cx| {
                this.discard_worktree_changes_confirmed(repo_id, area, path.clone(), cx);
                this.close_popover_and_restore_focus(window, cx);
            }),
        cx,
    )
}
