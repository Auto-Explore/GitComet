use super::super::{checkbox_mark, popover_detail, popover_rule, popover_ui_scale_percent};
use super::{CheckState, Draft, PopoverHost, Selection, StashSeed};
use crate::kit::interaction::{ControlActivation, ControlInteractionExt as _};
use crate::theme::AppTheme;
use crate::view::changed_file_list::{BuiltinFileList, ChangedFileListView};
use crate::view::rows;
use gitcomet_core::domain::{CommitFileChange, FileStatusKind};
use gitcomet_core::stash::{StashFile, StashSelection, StashSnapshot};
use gpui::{AnyElement, ClickEvent, Div, Pixels, div, prelude::*, px};
use std::sync::Arc;

impl Draft {
    pub(super) fn new(
        seed: StashSeed,
        snapshot: StashSnapshot,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> Self {
        let selection = Selection::from_seed(seed, &snapshot);
        let rows: Vec<_> = snapshot
            .files
            .iter()
            .filter_map(|(path, file)| {
                let mut row = CommitFileChange::new(path.clone(), file.staged.or(file.unstaged)?);
                row.old_path = file.rename_from.clone();
                Some(row)
            })
            .collect();
        let presentations = rows::CommitFileRowPresentationCache::default().rows_for(&(), &rows);
        let owner = cx.weak_entity();
        let list = cx.new(|_| {
            let mut list = ChangedFileListView::new(
                BuiltinFileList::default().controller,
                "stash_files",
                Default::default(),
                move |range, _, app| {
                    owner
                        .update(app, |host, cx| {
                            let Some(draft) = host
                                .stash_prompt
                                .as_ref()
                                .and_then(|state| state.draft.ready())
                            else {
                                return Vec::new();
                            };
                            range.filter_map(|index| draft.row(index, cx)).collect()
                        })
                        .unwrap_or_default()
                },
            );
            list.refresh(Some(rows.len()), None);
            list
        });
        Self {
            snapshot: Arc::new(snapshot),
            selection,
            rows,
            presentations,
            list,
        }
    }

    fn row(&self, index: usize, cx: &mut gpui::Context<PopoverHost>) -> Option<AnyElement> {
        let file = self.rows.get(index)?;
        let theme = AppTheme::current(cx);
        let path = file.path.clone();
        let checked = self.selection.file_state(&path);
        let check = div()
            .id(("stash_check", index))
            .debug_selector(move || format!("stash_check_{index}"))
            .flex()
            .items_center()
            .justify_center()
            .h_full()
            .flex_none()
            .cursor_pointer()
            .child(checkbox_mark(checked, theme, cx))
            .on_activate(
                false,
                ControlActivation::Action,
                cx.listener(move |host, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if let Some(draft) = host.editing_stash() {
                        draft.selection.toggle_file(&path);
                        draft.list.update(cx, |_, cx| cx.notify());
                        cx.notify();
                    }
                }),
            );
        let (row, _) = rows::changed_file_row(
            rows::ChangedFileRow {
                element_id: ("stash_file", index).into(),
                row_group: format!("stash_file_{index}").into(),
                selector: move || format!("stash_file_{index}"),
                file,
                presentation: &self.presentations[index],
                is_tree: false,
                depth: 0,
                selected: false,
                context_menu_active: false,
                path_alignment_group: None,
                diff_stat: false,
                leading: Some(check.into_any_element()),
            },
            theme,
            popover_ui_scale_percent(cx),
            cx,
        );
        let path = file.path.clone();
        let label = file_label(&self.snapshot.files[&path]);
        let invalid = self.selection.errors.contains_key(&path);
        Some(
            row.child(
                div()
                    .flex_none()
                    .text_size(theme.ui_text(12.0))
                    .text_color(if invalid {
                        theme.colors.status.danger.foreground
                    } else {
                        theme.colors.foreground.secondary
                    })
                    .child(label),
            )
            .into_any_element(),
        )
    }

    fn header(&self, theme: AppTheme, cx: &mut gpui::Context<PopoverHost>) -> Div {
        let count = self.selection.files.len();
        let total = self.rows.len();
        let mark = if count == 0 {
            CheckState::Clear
        } else if count == total
            && self
                .selection
                .files
                .values()
                .all(|entry| matches!(entry, StashSelection::Whole))
        {
            CheckState::Checked
        } else {
            CheckState::Mixed
        };
        div()
            .flex()
            .items_center()
            .justify_between()
            .px_2()
            .py_1()
            .child(
                div()
                    .id("stash_select_all")
                    .debug_selector(|| "stash_select_all".to_owned())
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .text_size(theme.ui_text(14.0))
                    .child(checkbox_mark(mark, theme, cx))
                    .child("Select all")
                    .on_activate(
                        false,
                        ControlActivation::Action,
                        cx.listener(move |host, _: &ClickEvent, _, cx| {
                            if let Some(draft) = host.editing_stash() {
                                draft.selection = if mark == CheckState::Checked {
                                    Selection::default()
                                } else {
                                    Selection::from_seed(StashSeed::All, &draft.snapshot)
                                };
                                draft.list.update(cx, |_, cx| cx.notify());
                                cx.notify();
                            }
                        }),
                    ),
            )
            .child(popover_detail(
                theme,
                format!(
                    "{count} of {total} {} selected",
                    if total == 1 { "file" } else { "files" }
                ),
            ))
    }

    pub(super) fn body(
        &self,
        theme: AppTheme,
        _width: Pixels,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> Div {
        if self.rows.is_empty() {
            return popover_detail(theme, "No changes to stash.");
        }
        let files = div()
            .flex()
            .flex_col()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .flex_1()
            .child(self.list.clone());
        div()
            .flex_1()
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .child(self.header(theme, cx))
            .child(popover_rule(theme))
            .child(files)
            .when_some(
                self.selection.errors.first_key_value(),
                |body, (path, error)| {
                    body.child(
                        popover_detail(theme, format!("{} · {error}", path.display()))
                            .debug_selector(|| "stash_selection_problem".to_string())
                            .text_color(theme.colors.status.danger.foreground),
                    )
                },
            )
    }
}

fn file_label(file: &StashFile) -> String {
    let kind = |kind| match kind {
        FileStatusKind::Untracked => "Untracked",
        FileStatusKind::Modified => "Modified",
        FileStatusKind::Added => "Added",
        FileStatusKind::Deleted => "Deleted",
        FileStatusKind::Renamed => "Renamed",
        FileStatusKind::Conflicted => "Conflicted",
    };
    match (file.staged, file.unstaged) {
        (Some(a), Some(b)) if a == b => format!("{} · Staged + Unstaged", kind(a)),
        (Some(a), Some(b)) => format!("{} staged · {} unstaged", kind(a), kind(b)),
        (Some(a), None) => format!("{} · Staged", kind(a)),
        (None, Some(FileStatusKind::Untracked)) => "Untracked".into(),
        (None, Some(b)) => format!("{} · Unstaged", kind(b)),
        (None, None) => String::new(),
    }
}
