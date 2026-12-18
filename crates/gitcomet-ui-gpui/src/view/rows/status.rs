use super::*;
use crate::kit::click::PointerClickExt as _;
use crate::kit::interaction::{self as controls, ControlInteractionExt as _};
use gitcomet_core::domain::SubmoduleStatus;
use std::sync::Arc;

const STATUS_ROW_HEIGHT_PX: f32 = 24.0;

pub(in crate::view) fn status_row_height(scale: crate::ui_scale::UiScale) -> Pixels {
    scale.row_height(STATUS_ROW_HEIGHT_PX, 32.0)
}
/// Line box for the path label, in UI-font units so it tracks the font
/// setting like the label's own size.
const STATUS_ROW_LINE_HEIGHT_PX: f32 = 18.0;

#[cfg(test)]
fn status_selection_scan_steps() -> u64 {
    STATUS_SELECTION_SCAN_STEPS.with(Cell::get)
}

#[cfg(test)]
fn reset_status_selection_scan_steps() {
    STATUS_SELECTION_SCAN_STEPS.with(|steps| steps.set(0));
}

#[cfg(test)]
thread_local! {
    static STATUS_SELECTION_SCAN_STEPS: Cell<u64> = const { Cell::new(0) };
}

struct StatusMultiSelectionSlice<'a> {
    selected: &'a mut Vec<std::path::PathBuf>,
    anchor: &'a mut Option<std::path::PathBuf>,
    anchor_index: &'a mut Option<usize>,
    anchor_order_rev: &'a mut Option<u64>,
}

fn set_status_multi_selection_single(
    selection: StatusMultiSelectionSlice<'_>,
    clicked_path: std::path::PathBuf,
    clicked_index: Option<usize>,
    order_rev: Option<u64>,
) {
    selection.selected.clear();
    selection.selected.push(clicked_path.clone());
    *selection.anchor = Some(clicked_path);
    *selection.anchor_index = clicked_index;
    *selection.anchor_order_rev = order_rev;
}

fn apply_status_multi_selection_to_slice(
    selection: StatusMultiSelectionSlice<'_>,
    clicked_path: std::path::PathBuf,
    clicked_index: Option<usize>,
    modifiers: gpui::Modifiers,
    order_rev: Option<u64>,
    trust_clicked_index: bool,
    entries: Option<&[std::path::PathBuf]>,
) {
    if modifiers.shift {
        let Some(entries) = entries else {
            set_status_multi_selection_single(selection, clicked_path, clicked_index, order_rev);
            return;
        };

        let Some(clicked_ix) = status_selection_entry_index(
            entries,
            clicked_path.as_path(),
            clicked_index,
            trust_clicked_index,
        ) else {
            set_status_multi_selection_single(selection, clicked_path, clicked_index, order_rev);
            return;
        };

        let anchor_ix = if let Some(anchor_path) = selection.anchor.as_deref() {
            let trust_anchor_index = order_rev
                .zip(*selection.anchor_order_rev)
                .is_some_and(|(current, anchor_rev)| current == anchor_rev);
            status_selection_entry_index(
                entries,
                anchor_path,
                *selection.anchor_index,
                trust_anchor_index,
            )
            .unwrap_or(clicked_ix)
        } else {
            clicked_ix
        };
        let (a, b) = if anchor_ix <= clicked_ix {
            (anchor_ix, clicked_ix)
        } else {
            (clicked_ix, anchor_ix)
        };
        selection.selected.clear();
        selection.selected.extend(entries[a..=b].iter().cloned());
        if selection.anchor.is_none() {
            *selection.anchor = Some(clicked_path.clone());
        }
        *selection.anchor_index = Some(anchor_ix);
        *selection.anchor_order_rev = order_rev;
        return;
    }

    if modifiers.secondary() || modifiers.control || modifiers.platform {
        if let Some(ix) = selection.selected.iter().position(|p| p == &clicked_path) {
            selection.selected.remove(ix);
            if selection.selected.is_empty() {
                *selection.anchor = None;
                *selection.anchor_index = None;
                *selection.anchor_order_rev = None;
            }
        } else {
            selection.selected.push(clicked_path.clone());
            *selection.anchor = Some(clicked_path);
            *selection.anchor_index = clicked_index;
            *selection.anchor_order_rev = order_rev;
        }
        return;
    }

    set_status_multi_selection_single(selection, clicked_path, clicked_index, order_rev);
}

/// A commit or comparison file list click, by the status lists' rules on a
/// single lane.
pub(in crate::view) fn apply_file_list_selection_click(
    selection: &mut FileListMultiSelection,
    clicked_path: std::path::PathBuf,
    clicked_index: Option<usize>,
    modifiers: gpui::Modifiers,
    order_rev: Option<u64>,
    entries: Option<&[std::path::PathBuf]>,
) {
    apply_status_multi_selection_to_slice(
        StatusMultiSelectionSlice {
            selected: &mut selection.paths,
            anchor: &mut selection.anchor,
            anchor_index: &mut selection.anchor_index,
            anchor_order_rev: &mut selection.anchor_order_rev,
        },
        clicked_path,
        clicked_index,
        modifiers,
        order_rev,
        true,
        entries,
    );
}

fn status_selection_entry_index_hint(
    entries: &[std::path::PathBuf],
    target: &std::path::Path,
    index_hint: Option<usize>,
    trust_hint: bool,
) -> Option<usize> {
    if trust_hint {
        return index_hint.filter(|&ix| entries.get(ix).is_some());
    }
    index_hint.filter(|&ix| entries.get(ix).is_some_and(|path| path.as_path() == target))
}

fn status_selection_entry_index(
    entries: &[std::path::PathBuf],
    target: &std::path::Path,
    index_hint: Option<usize>,
    trust_hint: bool,
) -> Option<usize> {
    status_selection_entry_index_hint(entries, target, index_hint, trust_hint).or_else(|| {
        entries
            .iter()
            .inspect(|_| {
                #[cfg(test)]
                STATUS_SELECTION_SCAN_STEPS.with(|steps| steps.set(steps.get() + 1));
            })
            .position(|path| path.as_path() == target)
    })
}

pub(super) fn apply_status_multi_selection_click(
    selection: &mut StatusMultiSelection,
    section: StatusSection,
    clicked_path: std::path::PathBuf,
    clicked_index: Option<usize>,
    modifiers: gpui::Modifiers,
    order_rev: Option<u64>,
    trust_clicked_index: bool,
    entries: Option<&[std::path::PathBuf]>,
) {
    selection.explicit_section = Some(section);
    match section {
        StatusSection::CombinedUnstaged | StatusSection::Unstaged => {
            selection.untracked.clear();
            selection.untracked_anchor = None;
            selection.staged.clear();
            selection.staged_anchor = None;
            selection.staged_anchor_index = None;
            selection.staged_anchor_order_rev = None;
            apply_status_multi_selection_to_slice(
                StatusMultiSelectionSlice {
                    selected: &mut selection.unstaged,
                    anchor: &mut selection.unstaged_anchor,
                    anchor_index: &mut selection.unstaged_anchor_index,
                    anchor_order_rev: &mut selection.unstaged_anchor_order_rev,
                },
                clicked_path,
                clicked_index,
                modifiers,
                order_rev,
                trust_clicked_index,
                entries,
            );
        }
        StatusSection::Untracked => {
            selection.unstaged.clear();
            selection.unstaged_anchor = None;
            selection.unstaged_anchor_index = None;
            selection.unstaged_anchor_order_rev = None;
            selection.staged.clear();
            selection.staged_anchor = None;
            selection.staged_anchor_index = None;
            selection.staged_anchor_order_rev = None;
            let mut untracked_anchor_index = None;
            let mut untracked_anchor_order_rev = None;
            apply_status_multi_selection_to_slice(
                StatusMultiSelectionSlice {
                    selected: &mut selection.untracked,
                    anchor: &mut selection.untracked_anchor,
                    anchor_index: &mut untracked_anchor_index,
                    anchor_order_rev: &mut untracked_anchor_order_rev,
                },
                clicked_path,
                clicked_index,
                modifiers,
                order_rev,
                trust_clicked_index,
                entries,
            );
        }
        StatusSection::Staged => {
            selection.untracked.clear();
            selection.untracked_anchor = None;
            selection.unstaged.clear();
            selection.unstaged_anchor = None;
            selection.unstaged_anchor_index = None;
            selection.unstaged_anchor_order_rev = None;
            apply_status_multi_selection_to_slice(
                StatusMultiSelectionSlice {
                    selected: &mut selection.staged,
                    anchor: &mut selection.staged_anchor,
                    anchor_index: &mut selection.staged_anchor_index,
                    anchor_order_rev: &mut selection.staged_anchor_order_rev,
                },
                clicked_path,
                clicked_index,
                modifiers,
                order_rev,
                trust_clicked_index,
                entries,
            );
        }
    }
}

fn status_submodule(
    repo: &RepoState,
    lookup: &FxHashMap<&std::path::Path, SubmoduleStatus>,
    entry: &FileStatus,
) -> (bool, Option<SubmoduleStatus>) {
    if entry.kind == FileStatusKind::Untracked {
        return (false, None);
    }
    let status = lookup.get(entry.path.as_path()).copied();
    let deleted =
        entry.kind == FileStatusKind::Deleted && repo.head_gitlink_paths.contains(&entry.path);
    (status.is_some() || deleted, status)
}

fn submodule_status_lookup(repo: &RepoState) -> FxHashMap<&std::path::Path, SubmoduleStatus> {
    let mut lookup = FxHashMap::default();
    if let Loadable::Ready(submodules) = &repo.submodules {
        lookup.reserve(submodules.len());
        for submodule in submodules.iter() {
            lookup.insert(submodule.path.as_path(), submodule.status);
        }
    }
    lookup
}

impl DetailsPaneView {
    /// Drop the row selection because an action has gone ahead with it. Kept
    /// separate from reading it: an action that can still be called off — a
    /// confirmation dialog the user cancels — must not cost the user a selection
    /// they spent clicks building.
    pub(in crate::view) fn clear_status_multi_selection(&mut self, repo_id: RepoId) {
        self.status_multi_selection.remove(&repo_id);
    }

    /// The paths an action on `clicked_path` covers, plus whether they came from
    /// the row selection rather than from the clicked path alone. Reads only;
    /// [`Self::clear_status_multi_selection`] is what consumes the selection, and
    /// callers owe it that call once the action is settled.
    pub(in crate::view) fn status_selected_paths_for_action(
        &self,
        repo_id: RepoId,
        area: DiffArea,
        clicked_path: &std::path::PathBuf,
    ) -> (Vec<std::path::PathBuf>, bool) {
        let selection = self.status_selected_paths_for_area(repo_id, area);
        let use_selection = selection.len() > 1 && selection.iter().any(|p| p == clicked_path);
        if !use_selection {
            return (vec![clicked_path.clone()], false);
        }
        (selection.to_vec(), true)
    }

    fn status_multi_selection_for_repo_mut(
        &mut self,
        repo_id: RepoId,
    ) -> &mut StatusMultiSelection {
        self.status_multi_selection.entry(repo_id).or_default()
    }

    pub(in crate::view) fn status_selected_paths_for_area(
        &self,
        repo_id: RepoId,
        area: DiffArea,
    ) -> &[std::path::PathBuf] {
        let Some(sel) = self.status_multi_selection.get(&repo_id) else {
            return &[];
        };
        sel.selected_paths_for_area(area)
    }

    fn status_selection_apply_click(
        &mut self,
        repo_id: RepoId,
        section: StatusSection,
        clicked_path: std::path::PathBuf,
        clicked_index: Option<usize>,
        modifiers: gpui::Modifiers,
        entries: Option<&[std::path::PathBuf]>,
    ) {
        let order_rev = self
            .active_repo()
            .filter(|repo| repo.id == repo_id)
            .map(|repo| self.status_anchor_order_rev(repo, section));
        let sel = self.status_multi_selection_for_repo_mut(repo_id);
        apply_status_multi_selection_click(
            sel,
            section,
            clicked_path,
            clicked_index,
            modifiers,
            order_rev,
            true,
            entries,
        );
    }

    pub(in super::super) fn render_unstaged_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        render_status_rows_for_section(this, range, StatusSection::CombinedUnstaged, cx)
    }

    pub(in super::super) fn render_untracked_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        render_status_rows_for_section(this, range, StatusSection::Untracked, cx)
    }

    pub(in super::super) fn render_split_unstaged_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        render_status_rows_for_section(this, range, StatusSection::Unstaged, cx)
    }

    pub(in super::super) fn render_staged_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        render_status_rows_for_section(this, range, StatusSection::Staged, cx)
    }
}

fn render_status_rows_for_section(
    this: &mut DetailsPaneView,
    range: Range<usize>,
    section: StatusSection,
    cx: &mut gpui::Context<DetailsPaneView>,
) -> Vec<AnyElement> {
    let Some(repo) = this.active_repo() else {
        return Vec::new();
    };
    let Some(entries) = this.status_section_entries(repo, section) else {
        return Vec::new();
    };
    let plan = this.status_file_plan(repo, section);
    let is_tree = plan.is_tree();
    let line_stats = repo.line_stats_for_area(section.diff_area());
    // Measured from the section's prepaint probe; unmeasured reads as roomy.
    let detail_width = this
        .current_status_sections_bounds()
        .map(|bounds| bounds.size.width)
        .unwrap_or(gpui::Pixels::MAX);
    let repo_id = repo.id;
    let selected = repo.diff_state.diff_target.as_ref();
    // Hashed once per batch: a scan per visible row made multi-select cost
    // visible × selected path compares per frame.
    let selected_paths: FxHashSet<&std::path::Path> = this
        .status_selected_paths_for_area(repo.id, section.diff_area())
        .iter()
        .map(std::path::PathBuf::as_path)
        .collect();
    let multi_select_active = this
        .status_multi_selection
        .get(&repo.id)
        .is_some_and(|selection| selection.explicit_section.is_some())
        || !selected_paths.is_empty();
    let submodule_statuses = submodule_status_lookup(repo);
    // Build once for the visible batch, instead of scanning all locks per row.
    let locked_paths: FxHashSet<&std::path::Path> = repo
        .lfs_locks
        .ready()
        .into_iter()
        .flat_map(|locks| locks.iter().map(|lock| lock.path.as_path()))
        .collect();
    let theme = AppTheme::current(cx);
    let ui_scale = this.ui_scale();
    let visible_signature = this.status_visible_signature(repo, section, &range, entries.len());
    // Leaf names have no shared prefix to align, and a row that reported into
    // the group would anchor it on the shortest file name.
    let path_alignment_group = (!is_tree).then(|| {
        this.status_path_alignment_group(section)
            .visible_rows(visible_signature)
    });

    let rows: Vec<(usize, crate::view::rows::FileListRow)> = range
        .filter_map(|row_ix| {
            plan.row_at(crate::view::rows::RowIx(row_ix))
                .map(|row| (row_ix, row))
        })
        .collect();

    rows.into_iter()
        .filter_map(|(ix, row)| {
            let (ordinal, depth) = match row {
                crate::view::rows::FileListRow::Directory {
                    key,
                    label,
                    depth,
                    collapsed,
                    chain,
                    subtree: _,
                    additions: subtree_additions,
                    deletions: subtree_deletions,
                } => {
                    let group: SharedString =
                        format!("status_dir_{}_{}_{}", repo_id.0, section.id_label(), ix).into();
                    let detail: crate::view::rows::DirectoryRowDetail =
                        crate::view::rows::directory_row_detail_for_width(
                            detail_width,
                            depth,
                            subtree_additions.is_some() || subtree_deletions.is_some(),
                            this.ui_scale_percent,
                        );
                    let action = status_folder_action(
                        theme,
                        ix,
                        section,
                        repo_id,
                        Arc::clone(&key),
                        group.clone(),
                        cx,
                    );
                    let list = crate::view::rows::FileListId::Status(section);
                    let menu_invoker =
                        crate::view::rows::file_list_folder_menu_invoker(repo_id.0, list, &key);
                    let menu_open =
                        this.active_context_menu_invoker.as_ref() == Some(&menu_invoker);
                    let menu_key = Arc::clone(&key);
                    let menu_chain = Arc::clone(&chain);
                    return Some(
                        crate::view::rows::directory_row(crate::view::rows::DirectoryRowProps {
                            theme,
                            ui_scale_percent: this.ui_scale_percent,
                            id: ("status_dir", ix).into(),
                            label: &label,
                            depth,
                            collapsed,
                            additions: subtree_additions,
                            deletions: subtree_deletions,
                            row_height: crate::ui_scale::UiScale::current(cx)
                                .row_height(STATUS_ROW_HEIGHT_PX, 32.0),
                            row_group: Some(group),
                            detail,
                            menu_open,
                        })
                        .debug_selector(move || {
                            format!("status_dir_{}_{}_{}", repo_id.0, section.id_label(), ix)
                        })
                        .child(action)
                        .on_activate(
                            false,
                            controls::ControlActivation::Composite,
                            cx.listener(move |this, e: &ClickEvent, _window, cx| {
                                if !e.standard_click() {
                                    return;
                                }
                                this.toggle_file_list_dir(
                                    repo_id,
                                    crate::view::rows::FileListId::Status(section),
                                    Arc::clone(&key),
                                    Arc::clone(&chain),
                                    collapsed,
                                    cx,
                                );
                            }),
                        )
                        .on_pointer_click(
                            MouseButton::Right,
                            cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.open_popover_at(
                                    PopoverKind::FileListFolderMenu {
                                        repo_id,
                                        list,
                                        key: Arc::clone(&menu_key),
                                        chain: Arc::clone(&menu_chain),
                                        collapsed,
                                        apply_source: None,
                                    }
                                    .invoked_by(menu_invoker.clone()),
                                    e.position,
                                    window,
                                    cx,
                                );
                                cx.notify();
                            }),
                        )
                        .into_any_element(),
                    );
                }
                crate::view::rows::FileListRow::File { ordinal, depth } => (ordinal, depth),
                crate::view::rows::FileListRow::Group {
                    group,
                    label,
                    count,
                    collapsed,
                } => {
                    let pane = cx.weak_entity();
                    let list = crate::view::rows::FileListId::Status(section);
                    let ui_scale = crate::ui_scale::UiScale::current(cx);
                    return Some(crate::view::rows::group_header_row(
                        crate::view::rows::GroupHeaderProps {
                            id: ("status_group", group),
                            selector: format!(
                                "status_group_{}_{}_{label}",
                                repo_id.0,
                                section.id_label()
                            ),
                            label,
                            count,
                            collapsed,
                        },
                        theme,
                        ui_scale,
                        ui_scale.row_height(STATUS_ROW_HEIGHT_PX, 32.0),
                        move |cx| {
                            let _ = pane.update(cx, |pane, cx| {
                                pane.toggle_file_list_group(repo_id, list, group, cx)
                            });
                        },
                    ));
                }
            };
            let entry = entries.get(ordinal.0)?;
            let path_display = if is_tree {
                SharedString::from(
                    entry
                        .path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| entry.path.display().to_string()),
                )
            } else {
                this.cached_path_display(&entry.path)
            };
            let is_selected = if multi_select_active {
                selected_paths.contains(entry.path.as_path())
            } else {
                selected.is_some_and(|t| match t {
                    DiffTarget::WorkingTree { path, area, .. } => {
                        *area == section.diff_area() && path == &entry.path
                    }
                    _ => false,
                })
            };
            let (is_submodule, submodule_status) =
                status_submodule(repo, &submodule_statuses, entry);
            Some(status_row(
                StatusRowCtx {
                    theme,
                    ui_scale,
                    row_ix: ix,
                    display_position: plan.display_position(ordinal).unwrap_or(ordinal.0),
                    depth,
                    is_tree,
                    section,
                    repo_id,
                    is_selected,
                    is_submodule,
                    submodule_status,
                    line_stats: line_stats.and_then(|stats| stats.get(&entry.path)).copied(),
                    large_file: repo
                        .large_file_state(section.diff_area(), &entry.path)
                        .cloned(),
                    locked: locked_paths.contains(entry.path.as_path()),
                },
                entry,
                path_display,
                this.tooltip_host.clone(),
                path_alignment_group.clone(),
                this.active_context_menu_invoker.as_ref(),
                cx,
            ))
        })
        .collect()
}

pub(in crate::view) fn status_file_menu(
    repo_id: RepoId,
    section: StatusSection,
    path: &std::path::Path,
) -> PopoverRequest {
    PopoverKind::StatusFileMenu {
        repo_id,
        area: section.diff_area(),
        path: path.to_path_buf(),
    }
    .invoked_by(status_file_menu_invoker(repo_id, section, path))
}

fn status_file_menu_invoker(
    repo_id: RepoId,
    section: StatusSection,
    path: &std::path::Path,
) -> SharedString {
    format!(
        "status_file_menu_{}_{}_{}",
        repo_id.0,
        section.id_label(),
        path.display()
    )
    .into()
}

/// `active == status_file_menu_invoker(repo_id, section, path)` without
/// building the string.
fn status_file_menu_invoker_matches(
    active: &str,
    repo_id: RepoId,
    section: StatusSection,
    path: &std::path::Path,
) -> bool {
    let Some(rest) = active.strip_prefix("status_file_menu_") else {
        return false;
    };
    let Some((repo, rest)) = rest.split_once('_') else {
        return false;
    };
    if repo.parse::<u64>() != Ok(repo_id.0) {
        return false;
    }
    let Some(rest) = rest.strip_prefix(section.id_label()) else {
        return false;
    };
    let Some(rest) = rest.strip_prefix('_') else {
        return false;
    };
    path.to_str().is_some_and(|path| path == rest) || path.display().to_string() == rest
}

struct StatusRowCtx {
    theme: AppTheme,
    ui_scale: crate::ui_scale::UiScale,
    /// Display row, which is what element ids and debug selectors key on.
    row_ix: usize,
    /// Position among the drawn file rows, which selection ranges span.
    display_position: usize,
    depth: usize,
    is_tree: bool,
    section: StatusSection,
    repo_id: RepoId,
    is_selected: bool,
    is_submodule: bool,
    submodule_status: Option<SubmoduleStatus>,
    /// `None` when unknown (binary, say) or before the counts have loaded.
    line_stats: Option<gitcomet_core::domain::LineStats>,
    /// Set when Git LFS or git-annex manages the path.
    large_file: Option<gitcomet_core::large_files::LargeFileState>,
    /// An LFS lock is held on the path.
    locked: bool,
}

/// Stage/Unstage a whole folder, revealed at the row's right edge on hover.
///
/// Acts on the subtree alone, ignoring any multi-selection: clicking Stage on
/// `src/` and having it stage files in `docs/` would be a surprise. Passes
/// explicit paths, not a directory pathspec — `unstage_impl` filters conflicted
/// paths by exact match, and a directory would slip past it.
fn status_folder_action(
    theme: AppTheme,
    ix: usize,
    section: StatusSection,
    repo_id: RepoId,
    key: Arc<std::path::Path>,
    row_group: SharedString,
    cx: &mut gpui::Context<DetailsPaneView>,
) -> AnyElement {
    let area = section.diff_area();
    let label = match area {
        DiffArea::Unstaged => "Stage",
        DiffArea::Staged => "Unstage",
    };
    let button = components::Button::new(format!("status_dir_action_btn_{ix}"), label)
        .style(components::ButtonStyle::Solid)
        .on_click(theme, cx, move |this, e, window, cx| {
            cx.stop_propagation();
            let paths = this.status_folder_subtree_paths(repo_id, section, key.as_ref());
            if paths.is_empty() {
                return;
            }

            if area == DiffArea::Unstaged {
                this.stage_status_paths(repo_id, paths, false, e.position(), window, cx);
            } else {
                crate::view::status_actions::stage_or_unstage_paths(
                    &this.store,
                    repo_id,
                    area,
                    paths,
                );
            }
            cx.notify();
        })
        .gitcomet_tooltip(theme, format!("{label} this folder").into());

    div()
        .debug_selector(move || {
            format!(
                "status_dir_action_{}_{}_{}",
                repo_id.0,
                section.id_label(),
                ix
            )
        })
        .absolute()
        .right_0()
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .invisible()
        .group_hover_style(row_group, |d| d.visible())
        .child(button)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn status_row(
    ctx: StatusRowCtx,
    entry: &FileStatus,
    path_display: SharedString,
    tooltip_host: WeakEntity<TooltipHost>,
    path_alignment_group: Option<components::PathTruncationAlignmentGroup>,
    active_context_menu_invoker: Option<&SharedString>,
    cx: &mut gpui::Context<DetailsPaneView>,
) -> AnyElement {
    let StatusRowCtx {
        theme,
        ui_scale,
        row_ix,
        display_position,
        depth,
        is_tree,
        section,
        repo_id,
        is_selected: selected,
        is_submodule,
        submodule_status,
        line_stats,
        large_file,
        locked,
    } = ctx;
    let ix = row_ix;
    let scaled_px = crate::ui_scale::scaler(ui_scale);
    let area = section.diff_area();
    let (icon, color) = if is_submodule {
        let color = match submodule_status {
            Some(SubmoduleStatus::NotInitialized) => with_alpha(
                theme.colors.foreground.secondary,
                if theme.is_dark { 0.78 } else { 0.92 },
            ),
            Some(SubmoduleStatus::HeadMismatch) => theme.colors.status.warning.foreground,
            Some(SubmoduleStatus::MergeConflict | SubmoduleStatus::MissingMapping) => {
                theme.colors.status.danger.foreground
            }
            Some(SubmoduleStatus::UpToDate | SubmoduleStatus::Unknown(_)) | None => {
                theme.colors.accent.foreground
            }
        };
        (crate::view::icons::SUBMODULE_ICON_PATH, color)
    } else if entry.kind == FileStatusKind::Untracked && area == DiffArea::Staged {
        // An untracked path in the staged lane is an anomaly, not a file type
        // worth naming -- keep flagging it.
        ("icons/question.svg", theme.colors.status.warning.foreground)
    } else {
        crate::view::rows::file_row_icon(&entry.path, entry.kind, &theme)
    };
    // The change kind rides the icon background (added/removed), optional row
    // tint (renamed/conflicted), and a badge on the icon's corner.
    let tint = crate::view::rows::file_kind_row_tint(entry.kind, &theme);
    let icon_bg = crate::view::rows::file_row_icon_background(entry.kind, &theme);
    let badge = crate::view::rows::file_row_kind_badge(entry.kind, &theme);

    let path = Arc::new(entry.path.clone());
    let path_for_stage = Arc::clone(&path);
    let path_for_row = Arc::clone(&path);
    let path_for_menu = Arc::clone(&path);
    let is_conflicted = entry.kind == FileStatusKind::Conflicted;
    let stage_label = if is_conflicted {
        "Resolve…"
    } else {
        match area {
            DiffArea::Unstaged => "Stage",
            DiffArea::Staged => "Unstage",
        }
    };
    let stage_tooltip: SharedString = match stage_label {
        "Stage" => "Stage file".into(),
        "Unstage" => "Unstage file".into(),
        "Resolve…" => "Resolve conflict".into(),
        _ => format!("{stage_label} file").into(),
    };
    // The invoker string is only needed when a menu is open (to mark its row)
    // or when this row opens one; the handlers build it on demand instead of
    // every row paying for it each frame.
    let context_menu_active = active_context_menu_invoker.is_some_and(|active| {
        status_file_menu_invoker_matches(active, repo_id, section, &entry.path)
    });
    let row_group: SharedString =
        format!("status_row_{}_{}_{}", repo_id.0, section.id_label(), ix).into();

    let stage_button = components::Button::new(format!("stage_btn_{ix}"), stage_label)
        .style(components::ButtonStyle::Solid)
        .on_click(theme, cx, move |this, e, window, cx| {
            cx.stop_propagation();
            this.focus_diff_panel_in_window(window, cx);

            if is_conflicted {
                this.open_popover_at(
                    (PopoverKind::StatusConflictMenu {
                        repo_id,
                        area,
                        path: (*path_for_stage).clone(),
                    })
                    .invoked_by(status_file_menu_invoker(
                        repo_id,
                        section,
                        &path_for_stage,
                    )),
                    e.position(),
                    window,
                    cx,
                );
                return;
            }

            // Staging is what marks a conflict resolved, so confirm first if any
            // of these files still has conflict markers in the worktree. The
            // selection is read but not consumed until past that point, so
            // cancelling the dialog leaves it standing.
            let (paths, used_selection) =
                this.status_selected_paths_for_action(repo_id, area, path_for_stage.as_ref());

            if area == DiffArea::Unstaged {
                this.stage_status_paths(repo_id, paths, used_selection, e.position(), window, cx);
            } else {
                if used_selection {
                    this.clear_status_multi_selection(repo_id);
                }
                crate::view::status_actions::stage_or_unstage_paths(
                    &this.store,
                    repo_id,
                    area,
                    paths,
                );
            }
            cx.notify();
        })
        .debug_selector(move || {
            format!(
                "status_stage_button_{}_{}_{}",
                repo_id.0,
                section.id_label(),
                ix
            )
        })
        .gitcomet_tooltip(theme, stage_tooltip.clone())
        // Sits in the row rather than filling it, so the row keeps some air.
        .h(components::in_row_control_height(
            crate::ui_scale::UiScale::current(cx).with_appearance(theme.metrics),
        ));

    let interaction =
        crate::view::rows::FileRowInteraction::new(theme, tint, selected, context_menu_active);
    let badge_disc = interaction.badge_disc(row_group.clone());

    let path_display_for_label = path_display.clone();

    div()
        .id(ix)
        .debug_selector(move || format!("status_row_{}_{}_{}", repo_id.0, section.id_label(), ix))
        .relative()
        .group(row_group.clone())
        .flex()
        .items_center()
        .gap(scaled_px(8.0))
        // Tree rows indent instead of taking a flat left pad; the right pad is
        // the same either way.
        .pl(if is_tree {
            crate::view::rows::file_row_indent_px(depth, ui_scale.percent())
        } else {
            scaled_px(8.0)
        })
        .pr(scaled_px(8.0))
        .h(crate::ui_scale::UiScale::current(cx).row_height(STATUS_ROW_HEIGHT_PX, 32.0))
        .w_full()
        .map(|row| interaction.apply(row))
        .on_pointer_click(
            MouseButton::Right,
            cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                // Right-click only opens the menu: it must not open the diff (that is
                // left-click's job) and must not touch the left-click selection. The
                // right-clicked row is marked separately via the context menu invoker.

                this.open_popover_at(
                    status_file_menu(repo_id, section, &path_for_menu),
                    e.position,
                    window,
                    cx,
                );
                cx.notify();
            }),
        )
        .child(crate::view::rows::file_row_icon_slot(
            icon,
            color,
            icon_bg,
            badge,
            badge_disc,
            14.0,
            16.0,
            ui_scale.percent(),
        ))
        .child(
            div()
                .text_size(theme.ui_text(14.0))
                .line_height(theme.ui_text(STATUS_ROW_LINE_HEIGHT_PX))
                .flex_1()
                .min_w(px(0.0))
                .child(
                    match path_alignment_group {
                        Some(group) => components::TruncatedText::aligned_path(
                            path_display_for_label.clone(),
                            theme.ui_text(14.0),
                            group,
                        ),
                        // A tree row's label is a bare file name, so there is no
                        // path to align against.
                        None => components::TruncatedText::new(
                            path_display_for_label.clone(),
                            theme.ui_text(14.0),
                        ),
                    }
                    .id(("status_row_path", ix))
                    // The folders recede; the file name keeps full contrast.
                    .text_color(theme.colors.foreground.secondary)
                    .path_leaf_color(theme.colors.foreground.primary)
                    .full_text_tooltip(tooltip_host)
                    .render(cx),
                ),
        )
        .when_some(large_file, |row, state| {
            row.child(
                components::large_file_chip(theme, ui_scale, &state, locked)
                    .debug_selector(move || format!("status_row_large_file_{ix}")),
            )
        })
        .child(div().flex_none().child(components::diff_stat_optional(
            theme,
            ui_scale,
            line_stats.and_then(|stats| stats.additions),
            line_stats.and_then(|stats| stats.deletions),
        )))
        .child(
            div()
                .debug_selector(move || {
                    format!(
                        "status_row_action_{}_{}_{}",
                        repo_id.0,
                        section.id_label(),
                        ix
                    )
                })
                .absolute()
                .right_0()
                .top_0()
                .bottom_0()
                .flex()
                .items_center()
                .invisible()
                .group_hover_style(row_group.clone(), |d| d.visible())
                .gap(scaled_px(4.0))
                .child(stage_button),
        )
        .on_activate(
            false,
            controls::ControlActivation::Composite,
            cx.listener(move |this, _e: &ClickEvent, window, cx| {
                let modifiers = _e.modifiers();
                this.focus_status_section(section, window, cx);
                let modifies_selection = modifiers.shift || modifiers.control || modifiers.platform;
                let target = DiffTarget::working_tree((*path_for_row).clone(), area);
                let should_unselect = _e.standard_click()
                    && this.status_selected_paths_for_area(repo_id, area)
                        == std::slice::from_ref(path_for_row.as_ref())
                    && this.active_repo().is_some_and(|repo| {
                        repo.id == repo_id && repo.diff_state.diff_target.as_ref() == Some(&target)
                    });
                let entries = if modifiers.shift {
                    Some(this.status_display_order_paths(repo_id, section))
                } else {
                    None
                };
                this.status_selection_apply_click(
                    repo_id,
                    section,
                    (*path_for_row).clone(),
                    // Drawn-row position: not the row index (directories count
                    // too), not the ordinal (a tree reorders it).
                    Some(display_position),
                    modifiers,
                    entries.as_deref(),
                );
                if modifies_selection {
                    cx.notify();
                    return;
                }
                if should_unselect {
                    this.clear_status_multi_selection(repo_id);
                    this.store.dispatch(Msg::ClearDiffSelection { repo_id });
                } else if is_conflicted && area == DiffArea::Unstaged {
                    this.store.dispatch(Msg::SelectConflictDiff {
                        repo_id,
                        path: (*path_for_row).clone(),
                    });
                } else {
                    this.store.dispatch(Msg::SelectDiff { repo_id, target });
                }
                cx.notify();
            }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests;
