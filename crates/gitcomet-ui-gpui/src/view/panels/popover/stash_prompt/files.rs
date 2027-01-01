use super::super::{
    checkbox_mark, popover_detail, popover_rule, popover_ui_scale, popover_ui_scale_percent,
};
use super::{CheckState, Draft, PopoverHost, Selection, StashSeed, components};
use crate::kit::interaction::{ControlActivation, ControlInteractionExt as _};
use crate::theme::AppTheme;
use crate::view::changed_file_list::{
    BuiltinFileList, ChangedFileListView, SharedFileListController,
};
use crate::view::file_list_controller::{
    group_label, group_of, layout_for, mode_for, with_line_stats,
};
use crate::view::panels::layout::status_view::{status_section_header, status_section_title};
use crate::view::{
    ChangeTrackingView, DetailsPaneView, GitCometTooltipExt as _, StatusSection, rows,
};
use gitcomet_core::domain::{CommitFileChange, FileStatusKind};
use gitcomet_core::services::CancellationToken;
use gitcomet_core::stash::{StashFile, StashSnapshot};
use gitcomet_state::model::{Loadable, RepoId};
use gpui::{AnyElement, ClickEvent, Div, Entity, Pixels, SharedString, div, prelude::*, px};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

/// Keep the file controls and section layout out of the preview's scroll frames.
/// Changes to the draft invalidate this view through its owner.
pub(super) struct StashFileList {
    owner: gpui::WeakEntity<PopoverHost>,
    #[cfg(test)]
    pub(super) render_count: usize,
}

impl gpui::Render for StashFileList {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.render_count += 1;
        }
        self.owner
            .update(cx, |host, cx| {
                let draft = host.stash_prompt.as_ref()?.draft.ready()?;
                let theme = AppTheme::current(cx);
                Some(
                    div()
                        .id("stash_sections")
                        .size_full()
                        .bg(theme.colors.surface.canvas)
                        .flex()
                        .flex_col()
                        .overflow_y_scroll()
                        .children(
                            draft
                                .sections
                                .iter()
                                .map(|section| section.panel(theme, cx)),
                        )
                        .into_any_element(),
                )
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| div().into_any_element())
    }
}

pub(super) struct Section {
    pub kind: StatusSection,
    pub controller: SharedFileListController,
    pub list: Entity<ChangedFileListView>,
    scroll: gpui::UniformListScrollHandle,
    offset: usize,
    selected: usize,
    mark: CheckState,
}

impl Section {
    fn new(
        kind: StatusSection,
        details_pane: &Entity<DetailsPaneView>,
        repo_id: RepoId,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> Self {
        let details = details_pane.read(cx);
        let id = rows::FileListId::Status(kind);
        let controller = BuiltinFileList::default().controller;
        {
            let mut list = controller.borrow_mut();
            list.set_mode(mode_for(details.file_list_layout_for(repo_id, id)));
            list.set_sort(details.file_list_sort_for(id));
            list.copy_collapsed_from(&details.file_controller(repo_id, id).borrow());
        }
        let owner = cx.weak_entity();
        let scroll = gpui::UniformListScrollHandle::default();
        let list = cx.new(|_| {
            ChangedFileListView::new(
                Rc::clone(&controller),
                SharedString::from(format!("stash_{}_files", kind.id_label())),
                scroll.clone(),
                move |range, _, app| {
                    owner
                        .update(app, |host, cx| {
                            let draft = host.stash_prompt.as_ref()?.draft.ready()?;
                            Some(draft.section(kind)?.rows(draft, range, cx))
                        })
                        .ok()
                        .flatten()
                        .unwrap_or_default()
                },
            )
        });
        Self {
            kind,
            controller,
            list,
            scroll,
            offset: 0,
            selected: 0,
            mark: CheckState::Clear,
        }
    }

    pub(super) fn notify_rows(&self, cx: &mut gpui::App) {
        self.list.update(cx, |_, cx| cx.notify());
    }

    fn plan(&self) -> Arc<rows::FileListPlan> {
        let mut controller = self.controller.borrow_mut();
        let layout = layout_for(controller.mode);
        controller.plan_for_layout(layout)
    }

    fn rows(
        &self,
        draft: &Draft,
        range: Range<usize>,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> Vec<AnyElement> {
        let plan = self.plan();
        let theme = AppTheme::current(cx);
        let scale = popover_ui_scale(cx);
        let kind = self.kind;
        let name = kind.id_label();
        range
            .filter_map(|ix| match plan.row_at(rows::RowIx(ix))? {
                rows::FileListRow::File { ordinal, depth } => {
                    self.row(draft, ordinal.0, depth, plan.is_tree(), cx)
                }
                rows::FileListRow::Group {
                    group,
                    label,
                    count,
                    collapsed,
                } => {
                    let owner = cx.weak_entity();
                    Some(rows::group_header_row(
                        rows::GroupHeaderProps {
                            id: (name, group),
                            selector: format!("stash_{name}_group_{group}"),
                            label,
                            count,
                            collapsed,
                        },
                        theme,
                        scale,
                        rows::sidebar::sidebar_list_row_height(theme, scale.percent()),
                        move |app| {
                            let _ = owner.update(app, |host, cx| {
                                if let Some(list) =
                                    host.editing_stash().and_then(|draft| draft.section(kind))
                                {
                                    list.controller.borrow_mut().toggle_group(group);
                                    list.notify_rows(cx);
                                    cx.notify();
                                }
                            });
                        },
                    ))
                }
                directory => {
                    let (element, toggle) = rows::changed_file_directory_row(
                        (name, ix).into(),
                        move || format!("stash_{name}_dir_{ix}"),
                        directory,
                        false,
                        theme,
                        scale.percent(),
                    )?;
                    Some(
                        element
                            .on_activate(
                                false,
                                ControlActivation::Composite,
                                cx.listener(move |host, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(list) =
                                        host.editing_stash().and_then(|draft| draft.section(kind))
                                    {
                                        list.controller.borrow_mut().toggle_dir(
                                            Arc::clone(&toggle.key),
                                            &toggle.chain,
                                            toggle.collapsed,
                                        );
                                        list.notify_rows(cx);
                                        cx.notify();
                                    }
                                }),
                            )
                            .into_any_element(),
                    )
                }
            })
            .collect()
    }

    fn row(
        &self,
        draft: &Draft,
        ordinal: usize,
        depth: usize,
        tree: bool,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> Option<AnyElement> {
        let mut controller = self.controller.borrow_mut();
        let index = self.offset + controller.shown().get(ordinal)?;
        let (file, presentation) = controller.presentation_at_ordinal(ordinal)?;
        let theme = AppTheme::current(cx);
        let path = file.path.clone();
        let area = self.kind.diff_area();
        let checked = draft.selection.area_state(&path, area);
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
                    host.set_stash_area(
                        std::slice::from_ref(&path),
                        area,
                        checked != CheckState::Checked,
                        cx,
                    );
                }),
            );
        let kind = group_label(group_of(file.kind));
        let row = rows::changed_file_row(
            rows::ChangedFileRow {
                id: rows::ChangedFileRowId {
                    element_id: ("stash_file", index).into(),
                    row_group: format!("stash_file_{index}").into(),
                    selector: move || format!("stash_file_{index}"),
                },
                tooltip_detail: Some(kind),
                file: &file,
                presentation: &presentation,
                is_tree: tree,
                depth,
                selected: draft
                    .active
                    .as_ref()
                    .is_some_and(|(path, side)| *side == area && *path == file.path),
                context_menu_active: false,
                path_alignment_group: None,
                diff_stat: true,
                leading: Some(check.into_any_element()),
            },
            theme,
            popover_ui_scale_percent(cx),
            cx,
        );
        let path = file.path;
        let changed = draft.path_changed(&path);
        let label = match draft.selection.counts(&path, area) {
            _ if changed => "Changed on disk".to_owned(),
            Some((n, total)) if checked == CheckState::Mixed => format!("{n}/{total} lines"),
            _ => kind.to_owned(),
        };
        let invalid = draft.selection.errors.contains_key(&path);
        Some(
            row.child(
                div()
                    .flex_none()
                    .text_size(theme.ui_text(12.0))
                    .text_color(if changed {
                        theme.colors.status.warning.foreground
                    } else if invalid {
                        theme.colors.status.danger.foreground
                    } else if checked == CheckState::Mixed {
                        theme.colors.accent.foreground
                    } else {
                        theme.colors.foreground.secondary
                    })
                    .child(label),
            )
            .on_activate(
                false,
                ControlActivation::Action,
                cx.listener(move |host, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    host.open_stash_file(path.clone(), area, window, cx);
                }),
            )
            .into_any_element(),
        )
    }

    // The overlay renders on every diff scroll. Count paths only when the
    // file list or selection changes.
    pub(super) fn update_selection(&mut self, selection: &Selection) {
        let area = self.kind.diff_area();
        let list = self.controller.borrow();
        let mut count = 0;
        let mut full = 0;
        for file in list.files.iter() {
            let checked = selection.area_state(&file.path, area);
            count += usize::from(checked != CheckState::Clear);
            full += usize::from(checked == CheckState::Checked);
        }
        self.selected = count;
        self.mark = if count == 0 {
            CheckState::Clear
        } else if full == list.files.len() {
            CheckState::Checked
        } else {
            CheckState::Mixed
        };
    }

    fn panel(&self, theme: AppTheme, cx: &mut gpui::Context<PopoverHost>) -> Div {
        let scale = popover_ui_scale(cx);
        let kind = self.kind;
        let name = kind.id_label();
        let title = match kind {
            StatusSection::Staged => "Staged",
            StatusSection::Untracked => "Untracked",
            _ => "Unstaged",
        };
        let area = kind.diff_area();
        let files = Arc::clone(&self.controller.borrow().files);
        let total = files.len();
        let count = self.selected;
        let mark = self.mark;
        let header_height = components::content_header_height(scale);
        let row_height = rows::sidebar::sidebar_list_row_height(theme, scale.percent());
        let title = div()
            .id(SharedString::from(format!("stash_{name}_all")))
            .debug_selector(move || format!("stash_{name}_all"))
            .flex()
            .items_center()
            .gap_2()
            .when(total > 0, |row| row.cursor_pointer())
            .when(total == 0, |row| {
                row.gitcomet_disabled_tooltip(
                    theme,
                    format!("There are no {name} files to select."),
                )
            })
            .child(checkbox_mark(mark, theme, cx))
            .child(status_section_title(theme, title))
            .child(
                div()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(format!("{count}/{total}")),
            )
            .on_activate(
                total == 0,
                ControlActivation::Action,
                cx.listener(move |host, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    let paths: Vec<_> = files.iter().map(|file| file.path.clone()).collect();
                    host.set_stash_area(&paths, area, mark != CheckState::Checked, cx);
                }),
            );
        let header = status_section_header(
            header_height,
            format!("stash_{name}_header"),
            title.into_any_element(),
            None,
            (total > 0).then(|| self.controls(theme, cx).into_any_element()),
        );
        let row_count = self.plan().row_len();
        self.list
            .update(cx, |list, _| list.refresh(Some(row_count), None));
        let mut section = div()
            .flex()
            .flex_col()
            .overflow_hidden()
            .border_b_1()
            .border_color(theme.colors.stroke.default)
            .min_h(header_height + row_height * row_count.min(1) as f32 + px(1.0))
            .child(header)
            .when(row_count > 0, |section| {
                section.child(DetailsPaneView::vertical_scroll_frame_content(
                    theme,
                    SharedString::from(format!("stash_{name}_container")),
                    SharedString::from(format!("stash_{name}_scrollbar")),
                    &self.scroll,
                    None,
                    crate::view::stable_cached_fill_view(self.list.clone()),
                ))
            });
        section.style().flex_grow = Some(row_count.min(12) as f32);
        section.style().flex_basis = Some(gpui::relative(0.0).into());
        section
    }
}

impl PopoverHost {
    pub(in super::super) fn sync_stash_sections(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(state) = self.stash_prompt.as_mut() else {
            return;
        };
        let Loadable::Ready(draft) = &mut state.draft else {
            return;
        };
        draft.set_sections(
            self.change_tracking_view,
            &self.details_pane,
            state.repo_id,
            cx,
        );
        super::super::picker_row_menu::close(self, cx);
        cx.notify();
    }

    fn set_stash_area(
        &mut self,
        paths: &[std::path::PathBuf],
        area: super::DiffArea,
        select: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(draft) = self.editing_stash() else {
            return;
        };
        for path in paths {
            let patch = draft
                .active
                .as_ref()
                .filter(|(active, _)| active == path)
                .and_then(|_| draft.preview.ready())
                .and_then(|preview| preview.patch.as_ref());
            draft
                .selection
                .set_area(path, &draft.snapshot.files[path], area, select, patch);
        }
        draft.notify_preview(cx);
        self.check_stash_sides(cx);
        cx.notify();
    }
}

impl Draft {
    pub(super) fn new(
        host: &PopoverHost,
        repo_id: RepoId,
        seed: StashSeed,
        snapshot: StashSnapshot,
        revision: u64,
        cancel: &CancellationToken,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> Self {
        let selection = Selection::from_seed(seed, &snapshot);
        let owner = cx.entity();
        let file_list = cx.new(|cx| {
            cx.observe(&owner, |_, _, cx| cx.notify()).detach();
            StashFileList {
                owner: owner.downgrade(),
                #[cfg(test)]
                render_count: 0,
            }
        });
        let mut draft = Self {
            file_list,
            snapshot: Arc::new(snapshot),
            watch: super::changes::Watch::new(revision),
            selection,
            sections: Box::default(),
            checking: false,
            active: None,
            diff_preferences: host.stash_diff_preferences(cx),
            engine_override: None,
            preview: Loadable::NotLoaded,
            preview_cancel: CancellationToken::new().with_parent(cancel.clone()),
            preview_queue: Default::default(),
        };
        draft.set_sections(host.change_tracking_view, &host.details_pane, repo_id, cx);
        draft
    }

    fn set_sections(
        &mut self,
        view: ChangeTrackingView,
        details_pane: &Entity<DetailsPaneView>,
        repo_id: RepoId,
        cx: &mut gpui::Context<PopoverHost>,
    ) {
        use StatusSection::{CombinedUnstaged, Staged, Unstaged, Untracked};
        let order: &[StatusSection] = match view {
            ChangeTrackingView::Combined => &[CombinedUnstaged, Staged],
            ChangeTrackingView::SplitUntracked => &[Untracked, Unstaged, Staged],
        };
        let mut previous = std::mem::take(&mut self.sections).into_vec();
        self.sections = order
            .iter()
            .map(
                |&kind| match previous.iter().position(|section| section.kind == kind) {
                    Some(i) => previous.remove(i),
                    None => Section::new(kind, details_pane, repo_id, cx),
                },
            )
            .collect();
        self.populate_sections();
        for section in &self.sections {
            section.notify_rows(cx);
        }
    }

    pub(super) fn populate_sections(&mut self) {
        let mut offset = 0;
        for section in &mut self.sections {
            let files: Vec<_> = self
                .snapshot
                .files
                .iter()
                .filter_map(|(path, file)| {
                    let kind = match section.kind {
                        StatusSection::Staged => file.staged?,
                        _ => file
                            .unstaged
                            .filter(|kind| section.kind.includes_kind(*kind))?,
                    };
                    let mut row = CommitFileChange::new(path.clone(), kind);
                    if kind == FileStatusKind::Renamed {
                        row.old_path = file.rename_from.clone();
                    }
                    Some(row)
                })
                .collect();
            section.offset = offset;
            offset += files.len();
            section
                .controller
                .borrow_mut()
                .set_files(Arc::new(files), 0);
            section.update_selection(&self.selection);
        }
    }

    pub(super) fn section(&self, kind: StatusSection) -> Option<&Section> {
        self.sections.iter().find(|section| section.kind == kind)
    }

    pub(super) fn fill_line_stats(
        &self,
        repo: &gitcomet_state::model::RepoState,
        cx: &mut gpui::App,
    ) {
        if self.has_change_notice() {
            return;
        }
        for section in &self.sections {
            let mut list = section.controller.borrow_mut();
            let area = section.kind.diff_area();
            let revision = repo.line_stats_rev(area).wrapping_add(1);
            if list.files_rev != revision
                && let Some(stats) = repo.line_stats_for_area(area)
            {
                let files = with_line_stats(&list.files, stats);
                list.set_files(files, revision);
                section.notify_rows(cx);
            }
        }
    }

    fn header(&self, theme: AppTheme, narrow: bool, cx: &mut gpui::Context<PopoverHost>) -> Div {
        let count = self.selection.len();
        let total = self.snapshot.files.len();
        let mark = if count == 0 {
            CheckState::Clear
        } else if count == total && self.selection.all_whole() {
            CheckState::Checked
        } else {
            CheckState::Mixed
        };
        let hint = if self.checking && count > 0 && self.selection.disabled_reason().is_some() {
            Some("Checking changes…")
        } else if !narrow
            && self.active.is_none()
            && self.snapshot.files.values().any(StashFile::supports_lines)
        {
            Some("Click a tracked file to select chunks or lines.")
        } else {
            None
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
                    .flex_none()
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
                                draft.notify_preview(cx);
                                cx.notify();
                            }
                        }),
                    ),
            )
            .when_some(hint, |row, hint| {
                row.child(popover_detail(theme, hint).min_w(px(0.0)).truncate())
            })
            .child(
                popover_detail(
                    theme,
                    format!(
                        "{count} of {total} {} selected",
                        if total == 1 { "file" } else { "files" }
                    ),
                )
                .flex_none(),
            )
    }

    pub(super) fn body(
        &self,
        theme: AppTheme,
        width: Pixels,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> Div {
        if self.snapshot.files.is_empty() {
            return if self.has_change_notice() {
                div()
            } else {
                popover_detail(theme, "No changes to stash.")
                    .debug_selector(|| "stash_empty".to_owned())
            };
        }
        let has_preview = self.active.is_some();
        let narrow = width < super::super::popover_scaled_px_fn(cx)(700.0);
        let files = div()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .overflow_hidden()
            .when(!has_preview, |list| list.flex_1())
            .when(has_preview && narrow, |list| {
                list.h(gpui::relative(0.50)).w_full()
            })
            .when(has_preview && !narrow, |list| {
                list.w(gpui::relative(0.38)).h_full()
            })
            .child(crate::view::stable_cached_fill_view(self.file_list.clone()));
        div()
            .flex_1()
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .child(self.header(theme, narrow, cx))
            .child(popover_rule(theme))
            .child(
                div()
                    .flex()
                    .when(narrow, |row| row.flex_col())
                    .min_h(px(0.0))
                    .flex_1()
                    .overflow_hidden()
                    .child(files)
                    .when(has_preview, |row| {
                        row.child(self.preview_panel(theme, narrow))
                    }),
            )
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
