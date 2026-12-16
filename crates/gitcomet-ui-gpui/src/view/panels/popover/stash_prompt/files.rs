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

pub(super) struct Section {
    pub kind: StatusSection,
    pub controller: SharedFileListController,
    pub list: Entity<ChangedFileListView>,
    scroll: gpui::UniformListScrollHandle,
    offset: usize,
}

impl Section {
    fn new(
        kind: StatusSection,
        files: Vec<CommitFileChange>,
        offset: usize,
        host: &PopoverHost,
        repo_id: RepoId,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> Self {
        let source = if kind != StatusSection::Staged
            && host.change_tracking_view != ChangeTrackingView::SplitUntracked
        {
            StatusSection::CombinedUnstaged
        } else {
            kind
        };
        let details = host.details_pane.read(cx);
        let id = rows::FileListId::Status(source);
        let controller = BuiltinFileList::default().controller;
        {
            let mut list = controller.borrow_mut();
            list.set_mode(mode_for(details.file_list_layout_for(repo_id, id)));
            list.set_sort(details.file_list_sort_for(id));
            list.copy_collapsed_from(&details.file_controller(repo_id, id).borrow());
            list.set_files(Arc::new(files), 0);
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
            offset,
        }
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
        let (row, tooltip) = rows::changed_file_row(
            rows::ChangedFileRow {
                element_id: ("stash_file", index).into(),
                row_group: format!("stash_file_{index}").into(),
                selector: move || format!("stash_file_{index}"),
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
        let kind = group_label(group_of(file.kind));
        let label = match draft.selection.counts(&path, area) {
            Some((n, total)) if checked == CheckState::Mixed => format!("{n}/{total} lines"),
            _ => kind.to_owned(),
        };
        let invalid = draft.selection.errors.contains_key(&path);
        Some(
            row.child(
                div()
                    .flex_none()
                    .text_size(theme.ui_text(12.0))
                    .text_color(if invalid {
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
            .gitcomet_tooltip(theme, format!("{tooltip} · {kind}").into())
            .into_any_element(),
        )
    }

    fn panel(&self, draft: &Draft, theme: AppTheme, cx: &mut gpui::Context<PopoverHost>) -> Div {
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
        let mut count = 0;
        let mut full = 0;
        for file in files.iter() {
            let checked = draft.selection.area_state(&file.path, area);
            count += usize::from(checked != CheckState::Clear);
            full += usize::from(checked == CheckState::Checked);
        }
        let mark = if count == 0 {
            CheckState::Clear
        } else if full == total {
            CheckState::Checked
        } else {
            CheckState::Mixed
        };
        let header_height = components::content_header_height(scale);
        let row_height = rows::sidebar::sidebar_list_row_height(theme, scale.percent());
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .px_2()
            .h(header_height)
            .flex_none()
            .child(
                div()
                    .id(SharedString::from(format!("stash_{name}_all")))
                    .debug_selector(move || format!("stash_{name}_all"))
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(total > 0, |row| row.cursor_pointer())
                    .child(checkbox_mark(mark, theme, cx))
                    .child(
                        div()
                            .text_size(theme.ui_text(14.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(title),
                    )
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
                            let paths: Vec<_> =
                                files.iter().map(|file| file.path.clone()).collect();
                            host.set_stash_area(&paths, area, mark != CheckState::Checked, cx);
                        }),
                    ),
            )
            .when(total > 0, |header| header.child(self.controls(theme, cx)));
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
                    self.list.clone(),
                ))
            });
        section.style().flex_grow = Some(row_count.min(12) as f32);
        section.style().flex_basis = Some(gpui::relative(0.0).into());
        section
    }
}

impl PopoverHost {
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
        cancel: &CancellationToken,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> Self {
        let selection = Selection::from_seed(seed, &snapshot);
        let mut offset = 0;
        let sections = [
            StatusSection::Unstaged,
            StatusSection::Untracked,
            StatusSection::Staged,
        ]
        .into_iter()
        .map(|section| {
            let files: Vec<_> = snapshot
                .files
                .iter()
                .filter_map(|(path, file)| {
                    let kind = match section {
                        StatusSection::Staged => file.staged?,
                        StatusSection::Untracked => file
                            .unstaged
                            .filter(|kind| *kind == FileStatusKind::Untracked)?,
                        _ => file
                            .unstaged
                            .filter(|kind| *kind != FileStatusKind::Untracked)?,
                    };
                    let mut row = CommitFileChange::new(path.clone(), kind);
                    if kind == FileStatusKind::Renamed {
                        row.old_path = file.rename_from.clone();
                    }
                    Some(row)
                })
                .collect();
            let start = offset;
            offset += files.len();
            Section::new(section, files, start, host, repo_id, cx)
        })
        .collect();
        Self {
            snapshot: Arc::new(snapshot),
            selection,
            sections,
            checking: false,
            active: None,
            view_mode: host.primary_diff_renderer.read(cx).diff_view,
            preview: Loadable::NotLoaded,
            preview_cancel: CancellationToken::new().with_parent(cancel.clone()),
        }
    }

    pub(super) fn section(&self, kind: StatusSection) -> Option<&Section> {
        self.sections.iter().find(|section| section.kind == kind)
    }

    pub(super) fn fill_line_stats(&self, repo: &gitcomet_state::model::RepoState) {
        for section in &self.sections {
            let mut list = section.controller.borrow_mut();
            if list.files_rev == 0
                && let Some(stats) = repo.line_stats_for_area(section.kind.diff_area())
            {
                let files = with_line_stats(&list.files, stats);
                list.set_files(files, 1);
            }
        }
    }

    fn header(&self, theme: AppTheme, narrow: bool, cx: &mut gpui::Context<PopoverHost>) -> Div {
        let count = self.selection.len();
        let total = self.snapshot.files.len();
        let mark = if count == 0 {
            CheckState::Clear
        } else if count == total
            && self
                .selection
                .paths()
                .all(|path| self.selection.file_state(path) == CheckState::Checked)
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
                                draft.notify_preview(cx);
                                cx.notify();
                            }
                        }),
                    ),
            )
            .when(
                !narrow
                    && self.active.is_none()
                    && self.snapshot.files.values().any(StashFile::supports_lines),
                |row| {
                    row.child(popover_detail(
                        theme,
                        "Click a tracked file to select chunks or lines.",
                    ))
                },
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
        width: Pixels,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> Div {
        if self.snapshot.files.is_empty() {
            return popover_detail(theme, "No changes to stash.");
        }
        let has_preview = self.active.is_some();
        let narrow = width < super::super::popover_scaled_px_fn(cx)(700.0);
        let files = div()
            .id("stash_sections")
            .flex()
            .flex_col()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .overflow_y_scroll()
            .when(!has_preview, |list| list.flex_1())
            .when(has_preview && narrow, |list| {
                list.h(gpui::relative(0.50)).w_full()
            })
            .when(has_preview && !narrow, |list| {
                list.w(gpui::relative(0.38)).h_full()
            })
            .children(
                self.sections
                    .iter()
                    .map(|section| section.panel(self, theme, cx)),
            );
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
                        let preview_width = if narrow {
                            width
                        } else {
                            width * 0.62 - px(1.0)
                        };
                        row.child(self.preview_panel(theme, narrow, preview_width, cx))
                    }),
            )
            .when(self.checking && !self.selection.ready(), |body| {
                body.child(popover_detail(
                    theme,
                    "Checking staged and unstaged changes…",
                ))
            })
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
