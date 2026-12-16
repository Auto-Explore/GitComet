//! Leaf rows of the tag and worktree sections.

use super::*;
use crate::view::branch_sidebar::worktree_change_kinds;

impl crate::view::sidebar_presentation::SyncColumn {
    pub(super) fn width_for(self, available: Pixels, scale: u32) -> Option<Pixels> {
        let px = ui_scale::scaler(scale);
        let mut width: f32 = if self.has_icon { 11.0 } else { 0.0 };
        if self.single_digits > 0 {
            width = width.max(14.0 + 7.5 * self.single_digits as f32);
        }
        if self.paired_digits > 0 {
            width = width.max(2.0 * 14.0 + 9.0 + 7.5 * self.paired_digits as f32);
        }
        (width > 0.0 && available >= px(340.0 + width)).then(|| px(width))
    }
}

impl SidebarRowContext {
    fn change_mark(&self, icon: &'static str, color: gpui::Rgba, count: usize) -> gpui::Div {
        div()
            .flex()
            .items_center()
            .gap(self.px(3.0))
            .text_size(self.theme.ui_text(12.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(color)
            .child(self.svg_icon(icon, color, 12.0))
            .child(count.to_string())
    }

    pub(super) fn worktree_change_breakdown(&self, changes: (usize, usize, usize)) -> gpui::Div {
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(self.px(6.0))
            .children(
                worktree_change_kinds(self.theme, changes)
                    .map(|(icon, color, count, _)| self.change_mark(icon, color, count)),
            )
    }
}

impl SidebarPaneView {
    /// One tag; click reveals its commit, right-click opens the tag actions.
    pub(super) fn sidebar_tag_item_row(
        this: &Self,
        ctx: &SidebarRowContext,
        slot: SidebarRowSlot,
        name: SharedString,
        target: CommitId,
        created: Option<std::time::SystemTime>,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let ix = slot.ix;
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let age = created.map(|at| {
            let secs = at
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_secs() as i64);
            date_time::format_age_or_date(secs, ctx.now, ctx.timezone)
        });
        let context_menu_invoker: SharedString = format!("tag_menu_{}_{}", repo_id.0, name).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let row_group: SharedString = format!("tag_row_{}_{}", repo_id.0, name).into();
        let selected = this.item_selected(ctx, ix);
        let (row_style, row_state) = ctx.item_row_look(slot, selected, context_menu_active);
        let target_for_click = target.clone();
        let name_for_click = name.clone();
        let tooltip_name = name.clone();
        let in_history_focus = ctx.history_focus.covers_tag(&name);
        let label_color = if in_history_focus {
            theme.colors.sidebar.accent
        } else if selected {
            selected_branch_label_color(theme)
        } else {
            theme.colors.sidebar.foreground
        };
        let focus_eye = ctx.ref_focus_eye(
            ix,
            in_history_focus,
            || gitcomet_core::domain::HistoryFocus::tag(&name),
            cx,
        );

        let menu_key = gitcomet_extension_api::BuiltinRowKey::Tag(name.to_string());
        let tag_menu = this.item_menu(ctx, ix);
        let patch = ctx.patch_for(gitcomet_extension_api::BuiltinRowKey::Tag(name.to_string()));
        let toggle = ctx.details_toggle(slot);
        let label = div()
            .debug_selector(move || format!("tag_label_{ix}"))
            .min_w(px(0.0))
            .overflow_hidden()
            .child(
                ref_name_text(
                    name.clone(),
                    None,
                    &ctx.filter_query,
                    label_color,
                    theme,
                    false,
                )
                .render(cx),
            );
        // An extension's detail is a note after the name that gives way
        // before it is cut; its spans are status before the age.
        let note = patch
            .and_then(|patch| patch.detail.as_ref())
            .and_then(|detail| {
                ctx.extension_note(&detail.spans, format!("tag_extension_detail_{ix}"), cx)
            });
        let lead = ctx.name_and_note(label, note);
        let line = match patch.and_then(|patch| {
            ctx.trailing_spans(&patch.trailing, format!("tag_extension_spans_{ix}"))
        }) {
            Some(spans) => {
                ctx.status_line(ctx.label_floor(&name), lead, [spans.into_any_element()])
            }
            None => lead.flex_1().min_w(px(0.0)),
        };
        div()
            .id(("tag_sidebar_row", ix))
            .debug_selector(move || format!("tag_sidebar_row_{ix}"))
            .relative()
            .group(row_group.clone())
            .flex()
            .items_center()
            .gap(ctx.part_gap())
            .pl(ctx.leading_pad())
            .pr(ctx.trailing_pad())
            .h(ctx.row_height())
            .w_full()
            .interactive_row(row_style, row_state)
            .children(focus_eye)
            .child(ctx.item_icon(
                ctx.tree_icon_slot("icons/tag.svg", ctx.icon_primary, BRANCH_TREE_ICON_PX),
                toggle.as_ref(),
                row_group.clone(),
            ))
            .child(line)
            .child(ctx.time_or_actions(
                format!("tag_age_{ix}"),
                row_group.clone(),
                age.map(SharedString::from),
                context_menu_active,
                ctx.entry_open(slot),
                tag_menu.clone().invoked_by(context_menu_invoker.clone()),
                Some(menu_key.clone()),
                cx,
            ))
            .on_activate(
                false,
                controls::ControlActivation::Composite,
                cx.listener(move |this, e: &ClickEvent, _w, cx| {
                    if !e.standard_click() || e.click_count() != 1 {
                        return;
                    }
                    if toggle
                        .as_ref()
                        .is_some_and(|toggle| this.click_row_details(toggle, cx))
                    {
                        return;
                    }
                    this.reveal_tag_commit(
                        repo_id,
                        name_for_click.clone(),
                        target_for_click.clone(),
                        cx,
                    );
                }),
            )
            .on_pointer_click(
                MouseButton::Right,
                sidebar_menu_click(
                    tag_menu.invoked_by(context_menu_invoker),
                    Some(menu_key),
                    cx,
                ),
            )
            .when_some(
                ctx.with_extension_tooltip(
                    Some(tooltip_name),
                    patch.and_then(|patch| patch.tooltip.as_ref()),
                ),
                |row, tooltip| row.gitcomet_tooltip(theme, tooltip),
            )
            .into_any_element()
    }

    fn worktree_dirty_counts(
        &self,
        ctx: &SidebarRowContext,
        ix: usize,
        path: &std::path::Path,
    ) -> Option<WorktreeChanges> {
        let changes = self.worktree_change_counts(path)?;
        let kinds = worktree_change_kinds(ctx.theme, changes).count();
        if kinds == 0 {
            return None;
        }
        let breakdown = ctx
            .worktree_change_breakdown(changes)
            .debug_selector(move || format!("worktree_dirty_counts_{ix}"));
        if kinds == 1 {
            return Some(WorktreeChanges {
                counts: breakdown.into_any_element(),
                total: None,
            });
        }
        // Several kinds fold to their total where the breakdown does not fit.
        // The total's place is sized by its digits, with no text measured.
        let (added, modified, deleted) = changes;
        let total = added + modified + deleted;
        let digits = total.checked_ilog10().unwrap_or(0) + 1;
        let place_width = ctx.px(WORKTREE_CHANGE_TOTAL_MARK_PX + 7.0 * digits as f32);
        let fold = components::FoldPlace::default();
        let short = div().size_full().flex().items_center().child(
            ctx.change_mark("icons/pencil.svg", ctx.theme.colors.sidebar.warning, total)
                .debug_selector(move || format!("worktree_dirty_total_{ix}")),
        );
        Some(WorktreeChanges {
            counts: fold
                .fold(breakdown.ml(-(place_width + ctx.part_gap())), short)
                .into_any_element(),
            total: Some((
                fold.mark(div().flex_none().w(place_width).h_full())
                    .into_any_element(),
                place_width,
            )),
        })
    }

    pub(super) fn worktree_row_selected(
        &self,
        ctx: &SidebarRowContext,
        path: &std::path::Path,
        head: Option<&CommitId>,
        branch: Option<&str>,
    ) -> bool {
        if let Some(selected) = &ctx.selected_worktree {
            return selected == path;
        }
        let Some(head) = head.filter(|head| ctx.selected_commit.as_ref() == Some(*head)) else {
            return false;
        };
        ctx.selected_branch_commit_id.as_ref() != Some(head)
            || self
                .selected_branch()
                .is_some_and(|selected| branch == Some(selected.target.branch_name()))
    }

    pub(super) fn sidebar_worktree_item_row(
        this: &Self,
        ctx: &SidebarRowContext,
        slot: SidebarRowSlot,
        path: std::path::PathBuf,
        branch: Option<SharedString>,
        detached: bool,
        is_active: bool,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let ix = slot.ix;
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let path_for_open = path.clone();
        let worktree_menu = this.item_menu(ctx, ix);
        let name = worktree_folder_name(&path);
        let listed = this.listed_worktree(&path);
        let missing = listed.is_some_and(|worktree| worktree.missing);
        let menu_key = gitcomet_extension_api::BuiltinRowKey::Worktree(path.clone());
        let patch = ctx.patch_for(menu_key.clone()).cloned();
        let selected = this.item_selected(ctx, ix);
        let activity: SharedString = listed
            .and_then(|worktree| worktree.last_activity)
            .map(|at| ctx.short_time(at))
            .unwrap_or_default();
        let context_menu_invoker: SharedString =
            format!("worktree_menu_{}_{}", repo_id.0, path.display()).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let open_worktree_repo = this.open_repo_for_workdir(&path);
        let head = WorktreeHead::of(branch.as_ref(), detached, open_worktree_repo);
        let attached = head.branch();
        let detached = matches!(head, WorktreeHead::Detached);
        let lane = ctx.lane_colors.listed_worktree(listed, open_worktree_repo);
        let row_group: SharedString = format!("worktree_row_{}_{}", repo_id.0, ix).into();
        let row_debug_selector = row_group.as_ref().to_owned();
        let removing = this.removing_worktree(&path);
        let toggle = if removing {
            None
        } else {
            ctx.details_toggle(slot)
        };
        let (row_style, row_state) = ctx.item_row_look(slot, selected, context_menu_active);
        let details_open = ctx.entry_open(slot);
        let dirty_counts = (!details_open)
            .then(|| this.worktree_dirty_counts(ctx, ix, &path))
            .flatten();
        let mut worktree_sync_marks = attached
            .filter(|_| !details_open)
            .and_then(|branch| ctx.worktree_badges.sync_marks(branch))
            .map(|(ahead, behind, upstream)| {
                ctx.sync_marks("worktree", ix, ahead, behind, upstream)
            })
            .unwrap_or_default();
        if dirty_counts.is_some()
            && let Some(width) = ctx.sync_column_width
            && patch.as_ref().is_none_or(|patch| patch.trailing.is_empty())
        {
            let column = div()
                .flex_none()
                .flex()
                .items_center()
                .justify_end()
                .min_w(width)
                .ml(ctx.px(12.0) - ctx.part_gap())
                .gap(ctx.px(9.0))
                .children(worktree_sync_marks);
            worktree_sync_marks = smallvec::smallvec![column.into_any_element()];
        }
        let name_color = if selected {
            selected_branch_label_color(theme)
        } else {
            theme.colors.sidebar.foreground
        };

        let label: SharedString = attached.cloned().unwrap_or_else(|| name.clone());
        let folder_note = attached
            .filter(|branch| !folder_repeats_branch(&name, branch))
            .map(|_| name.clone());
        let state_selector = format!("worktree_state_note_{ix}");
        let state_note = if missing {
            Some(ctx.state_note(
                state_selector,
                "folder missing",
                theme.colors.sidebar.warning,
            ))
        } else if detached {
            Some(ctx.state_note(state_selector, "detached", theme.colors.sidebar.foreground))
        } else {
            None
        };
        let gap = ctx.part_gap();
        let floor = || ctx.label_floor(&label);
        let folder_note = folder_note.map(|folder| {
            let text = components::TruncatedText::new(folder.clone(), theme.ui_text(12.5))
                .highlights(search_label_highlights(
                    &ctx.filter_query,
                    &folder,
                    theme.colors.sidebar.accent,
                ));
            ctx.text_note(format!("worktree_folder_note_{ix}"), text, cx)
        });
        let extension_note = patch
            .as_ref()
            .and_then(|patch| patch.detail.as_ref())
            .and_then(|detail| {
                ctx.extension_note(&detail.spans, format!("worktree_extension_detail_{ix}"), cx)
            });
        let mut middle = ctx.name_state_notes(
            div()
                .debug_selector(move || format!("worktree_path_label_{ix}"))
                .min_w(px(0.0))
                .overflow_hidden()
                .child(
                    ref_name_text(
                        label.clone(),
                        None,
                        &ctx.filter_query,
                        name_color,
                        theme,
                        is_active,
                    )
                    .id(("worktree_path_text", ix))
                    .render(cx),
                ),
            state_note,
            ctx.notes(extension_note, folder_note),
        );
        let mut outer_floor = floor();
        let mut lone_count = None;
        match dirty_counts {
            Some(WorktreeChanges {
                counts,
                total: Some((place, place_width)),
            }) => {
                middle = ctx
                    .fitted_line(gap)
                    .child(ctx.lead_box(floor(), middle))
                    .child(place)
                    .child(counts);
                // The outer line keeps room for the total, so the arrows
                // go before it does.
                outer_floor = div()
                    .flex_none()
                    .flex()
                    .child(outer_floor)
                    .child(div().flex_none().w(place_width + gap));
            }
            Some(WorktreeChanges {
                counts,
                total: None,
            }) => lone_count = Some(counts),
            None => {}
        }
        let line = ctx
            .fitted_line(gap)
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .text_size(theme.ui_text(12.5))
            .text_color(theme.colors.sidebar.secondary)
            .child(ctx.lead_box(outer_floor, middle))
            .children(lone_count)
            .children(worktree_sync_marks)
            // An extension's spans follow the row's own status and give way
            // before it.
            .children(patch.as_ref().and_then(|patch| {
                ctx.trailing_spans(&patch.trailing, format!("worktree_extension_spans_{ix}"))
            }));
        let time = ctx.time_or_actions(
            format!("worktree_activity_{ix}"),
            row_group.clone(),
            (!details_open).then(|| activity.clone()),
            context_menu_active,
            details_open,
            worktree_menu
                .clone()
                .invoked_by(context_menu_invoker.clone()),
            Some(menu_key.clone()),
            cx,
        );
        // The lead column says what the row is: this tab's worktree, a missing
        // folder, a detached HEAD, or a branch in its lane colour.
        let lane_color = lane_rgba(
            theme,
            lane.unwrap_or_else(|| {
                crate::view::lane_colors::preferred_color(path.as_os_str().as_encoded_bytes())
            }),
            ctx.worktree_badge_tone(&path, selected)
                .unwrap_or(LaneTone::Full),
        );
        let lead = if removing {
            ctx.icon_slot(
                div()
                    .debug_selector(move || format!("worktree_removal_spinner_{ix}"))
                    .flex()
                    .child(ctx.svg_spinner(
                        ("worktree_removal", ix as u64),
                        ctx.icon_primary,
                        BRANCH_TREE_ICON_PX,
                    )),
            )
        } else if missing {
            ctx.tree_icon_slot(
                "icons/warning.svg",
                theme.colors.sidebar.warning,
                BRANCH_TREE_ICON_PX,
            )
        } else if is_active {
            ctx.tree_icon_slot("icons/check.svg", theme.colors.sidebar.accent, 15.0)
        } else if detached {
            ctx.tree_icon_slot(
                "icons/git_commit.svg",
                ctx.icon_primary,
                BRANCH_TREE_ICON_PX,
            )
        } else if attached.is_none() {
            ctx.tree_icon_slot(WORKTREE_ICON_PATH, ctx.icon_primary, BRANCH_TREE_ICON_PX)
        } else {
            ctx.icon_slot(
                div()
                    .size(ctx.px(WORKTREE_LANE_DOT_PX))
                    .rounded_full()
                    .bg(lane_color),
            )
        };

        let row_group_for_hint = row_group.clone();
        div()
            .id(("worktree_item", ix))
            .debug_selector(move || row_debug_selector.clone())
            .relative()
            .group(row_group)
            .size_full()
            .flex()
            .items_center()
            .gap(ctx.part_gap())
            .pl(ctx.leading_pad())
            .pr(ctx.trailing_pad())
            .interactive_row(row_style, row_state)
            .gitcomet_rich_tooltip(theme, {
                // Built when the tooltip opens, so the list pays only for the
                // hovered row, from the state at that moment.
                let sidebar = cx.weak_entity();
                let name = name.clone();
                let path = path.clone();
                let branch = attached.cloned();
                let activity = activity.clone();
                let extension = patch.as_ref().and_then(|patch| patch.tooltip.clone());
                move |cx: &mut App| {
                    let Some(sidebar) = sidebar.upgrade() else {
                        return gitcomet_ui_kit::tooltip::RichTooltip::default();
                    };
                    let this = sidebar.read(cx);
                    let local = branch.as_deref().and_then(|name| {
                        this.active_repo()?
                            .branches
                            .ready()?
                            .iter()
                            .find(|branch| branch.name == name)
                    });
                    with_extension_tooltip_line(
                        worktree_row_tooltip(
                            theme,
                            &name,
                            &path,
                            branch.as_deref(),
                            local,
                            this.worktree_head(&path).as_ref(),
                            &activity,
                            is_active,
                            detached,
                            missing,
                            this.worktree_change_counts(&path),
                        ),
                        extension.as_ref(),
                    )
                }
            })
            .child(
                ctx.item_icon(lead, toggle.as_ref(), row_group_for_hint)
                    .debug_selector(move || format!("worktree_icon_{ix}")),
            )
            .child(line)
            .child(time)
            .on_activate(
                false,
                controls::ControlActivation::Composite,
                cx.listener(move |this, e: &ClickEvent, window, cx| {
                    match controls::RowClick::from_event(e) {
                        // Single click mirrors a branch row: scroll the log
                        // to this worktree and select its row, without
                        // leaving the tab.
                        Some(controls::RowClick::Single) => {
                            if toggle
                                .as_ref()
                                .is_some_and(|toggle| this.click_row_details(toggle, cx))
                            {
                                return;
                            }
                            this.reveal_worktree_in_history(
                                repo_id,
                                path_for_open.clone(),
                                is_active,
                                cx,
                            );
                            cx.notify();
                        }
                        Some(controls::RowClick::Double) => {
                            crate::app::open_repository_from_view(
                                cx,
                                window.window_handle().window_id(),
                                path_for_open.clone(),
                            );
                            cx.notify();
                        }
                        None => {}
                    }
                }),
            )
            .on_pointer_click(
                MouseButton::Right,
                sidebar_menu_click(
                    worktree_menu.invoked_by(context_menu_invoker),
                    Some(menu_key),
                    cx,
                ),
            )
            .into_any_element()
    }
}

/// The worktree this tab is in, in a tooltip: a folder with a check.
const CURRENT_WORKTREE_ICON_PATH: &str = "icons/folder_check.svg";

/// A worktree's uncommitted changes as its row draws them.
struct WorktreeChanges {
    /// One count, or the breakdown that folds to its total.
    counts: AnyElement,
    /// The place the total takes on the line, and its width.
    total: Option<(AnyElement, Pixels)>,
}

/// A change total's icon and the gap before its digits.
const WORKTREE_CHANGE_TOTAL_MARK_PX: f32 = 15.0;

/// The dot that stands for a worktree's branch, in that branch's lane colour.
const WORKTREE_LANE_DOT_PX: f32 = 7.0;

/// A worktree row's tooltip, styled like the log's branch hover: its name in
/// bold, its full path, when it was last used, a warning when its directory is
/// gone, its branch with that branch's upstream and push and pull state, and
/// its uncommitted changes in status colours.
#[allow(clippy::too_many_arguments)]
fn worktree_row_tooltip(
    theme: AppTheme,
    name: &str,
    path: &std::path::Path,
    branch: Option<&str>,
    // The checked-out branch's record, for its upstream and push/pull state.
    local: Option<&gitcomet_core::domain::Branch>,
    head: Option<&gitcomet_core::domain::CommitId>,
    activity: &str,
    is_current: bool,
    detached: bool,
    missing: bool,
    changes: Option<(usize, usize, usize)>,
) -> gitcomet_ui_kit::tooltip::RichTooltip {
    use crate::view::branch_sidebar::{
        branch_sync_tooltip_lines, changes_tooltip_line, commit_age_tooltip_line,
        missing_worktree_tooltip_lines,
    };
    use gitcomet_ui_kit::tooltip::{RichTooltip, TooltipTone};
    let muted = theme.colors.sidebar.secondary;
    let mut tooltip = RichTooltip::default()
        .icon(
            if missing {
                "icons/warning.svg"
            } else if is_current {
                CURRENT_WORKTREE_ICON_PATH
            } else {
                WORKTREE_ICON_PATH
            },
            if missing {
                theme.colors.sidebar.warning
            } else if is_current {
                theme.colors.sidebar.accent
            } else {
                muted
            },
        )
        .text(name.to_owned(), TooltipTone::Title);
    if is_current {
        tooltip = tooltip.text(" · current worktree", TooltipTone::Muted);
    }
    tooltip = tooltip
        .line()
        .text(path.display().to_string(), TooltipTone::Muted);
    // When the worktree was last used, close under its name.
    tooltip = commit_age_tooltip_line(
        theme,
        tooltip,
        (!activity.is_empty()).then(|| activity.to_owned()),
        head.map(|head| head.as_ref()),
    );
    if missing {
        tooltip = missing_worktree_tooltip_lines(theme, tooltip);
    }
    match branch.filter(|_| !detached) {
        Some(branch) => {
            tooltip = tooltip
                .line()
                .icon("icons/git_branch.svg", muted)
                .text(branch.to_owned(), TooltipTone::Normal);
            if let Some(local) = local {
                tooltip = branch_sync_tooltip_lines(theme, tooltip, local);
            }
        }
        None if detached => {
            tooltip = tooltip
                .line()
                .icon("icons/git_branch.svg", muted)
                .text("Detached HEAD", TooltipTone::Muted);
        }
        None => {}
    }
    match changes {
        Some(changes) => changes_tooltip_line(theme, tooltip, changes),
        None => tooltip,
    }
}

#[cfg(test)]
mod worktree_tooltip_tests {
    use super::worktree_row_tooltip;
    use crate::theme::AppTheme;
    use std::path::Path;

    #[test]
    fn the_tooltip_names_the_worktree_path_branch_and_changes() {
        let tooltip = worktree_row_tooltip(
            AppTheme::gitcomet_dark(),
            "wt-feat",
            Path::new("/work/wt-feat"),
            Some("feat"),
            Some(&gitcomet_core::domain::Branch {
                name: "feat".into(),
                target: gitcomet_core::domain::CommitId("a".into()),
                upstream: Some(gitcomet_core::domain::Upstream {
                    remote: "origin".into(),
                    branch: "feat".into(),
                }),
                divergence: Some(gitcomet_core::domain::UpstreamDivergence {
                    ahead: 1,
                    behind: 2,
                }),
                publication: Default::default(),
                committed_at: None,
            }),
            Some(&gitcomet_core::domain::CommitId("0123456789abcdef".into())),
            "2 hours ago",
            true,
            false,
            false,
            Some((0, 2, 1)),
        );
        // The date sits right under the name and path.
        assert_eq!(
            tooltip.plain_text().as_ref(),
            "wt-feat · current worktree\n/work/wt-feat\n2 hours ago · 0123456\nfeat\n\
             Tracks origin/feat\n1 commit to push\n2 commits to pull\n2 modified  1 deleted"
        );
    }

    #[test]
    fn a_missing_directory_is_called_out_and_clean_worktrees_list_no_changes() {
        let tooltip = worktree_row_tooltip(
            AppTheme::gitcomet_dark(),
            "gone",
            Path::new("/work/gone"),
            None,
            None,
            None,
            "",
            false,
            true,
            true,
            Some((0, 0, 0)),
        );
        assert_eq!(
            tooltip.plain_text().as_ref(),
            "gone\n/work/gone\nThis directory is missing or is no longer a Git worktree.\n\
             Remove the worktree to clear it from Git.\nDetached HEAD"
        );
    }
}
