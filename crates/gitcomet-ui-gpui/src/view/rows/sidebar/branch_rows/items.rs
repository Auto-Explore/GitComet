//! Leaf rows of the tag and worktree sections.

use super::*;
use crate::view::sidebar_details::DetailsOwner;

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
        let SidebarRowSlot { ix, row_style, .. } = slot;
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
        let row_state = components::InteractiveRowState::default().open(context_menu_active);
        let target_for_click = target.clone();
        let name_for_click = name.clone();
        let tooltip_name = name.clone();
        let in_history_focus = ctx.history_focus.covers_tag(&name);
        let label_color = if in_history_focus {
            theme.colors.accent.foreground
        } else {
            theme.colors.foreground.primary
        };
        let focus_eye = ctx.ref_focus_eye(
            ix,
            in_history_focus,
            || gitcomet_core::domain::HistoryFocus::tag(&name),
            cx,
        );

        let menu_key = gitcomet_extension_api::BuiltinRowKey::Tag(name.to_string());
        let tag_menu = PopoverKind::TagMenu {
            repo_id,
            commit_id: target.clone(),
            name: Some(name.to_string()),
        };
        let patch = ctx.patch_for(gitcomet_extension_api::BuiltinRowKey::Tag(name.to_string()));
        let toggle = ctx.details_toggle(slot, || DetailsOwner::Tag(name.clone()));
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
                    theme.colors.accent.foreground,
                    theme.ui_text(14.0),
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
            .gap(ctx.gap())
            .pl(ctx.leaf_indent_px())
            .pr(ctx.trailing_pad())
            .h(ctx.row_height())
            .w_full()
            .interactive_row(row_style, row_state)
            .children(focus_eye)
            .children(ctx.leaf_fold_hint(toggle.as_ref(), row_group.clone()))
            .child(ctx.tree_icon_slot("icons/tag.svg", ctx.icon_primary, BRANCH_TREE_ICON_PX))
            .child(line)
            .child(ctx.time_or_actions(
                format!("tag_age_{ix}"),
                row_group.clone(),
                age.map(SharedString::from),
                context_menu_active,
                ctx.details_open(ix),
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
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_popover_at(
                        tag_menu
                            .clone()
                            .invoked_by(context_menu_invoker.clone())
                            .with_extension_items(this.extension_row_menu(menu_key.clone(), cx)),
                        e.position,
                        window,
                        cx,
                    );
                }),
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

    /// The ↓/↑ counts and deleted-upstream mark of a worktree's branch.
    fn worktree_sync_marks(
        &self,
        ctx: &SidebarRowContext,
        ix: usize,
        branch: Option<&str>,
        detached: bool,
    ) -> smallvec::SmallVec<[AnyElement; 3]> {
        let Some(branch) = branch.filter(|_| !detached).and_then(|name| {
            self.active_repo()?
                .branches
                .ready()?
                .iter()
                .find(|branch| branch.name == name)
        }) else {
            return smallvec::SmallVec::new();
        };
        let (ahead, behind, upstream) =
            crate::view::branch_sidebar::branch_sidebar_sync_marks(branch);
        ctx.sync_marks("worktree", ix, ahead, behind, upstream)
    }

    /// A worktree's uncommitted changes as (added, modified, deleted), or
    /// `None` while they are unknown.
    pub(in crate::view) fn worktree_change_counts(
        &self,
        path: &std::path::Path,
    ) -> Option<(usize, usize, usize)> {
        crate::view::sidebar_details::worktree_change_counts(self.active_repo()?, path)
    }

    fn worktree_dirty_counts(
        &self,
        ctx: &SidebarRowContext,
        ix: usize,
        path: &std::path::Path,
    ) -> Option<WorktreeChanges> {
        let (added, modified, deleted) = self.worktree_change_counts(path)?;
        let theme = ctx.theme;
        let warning = theme.colors.status.warning.foreground;
        let counts = [
            ("icons/pencil.svg", warning, modified),
            (
                "icons/plus.svg",
                theme.colors.status.success.foreground,
                added,
            ),
            (
                "icons/minus.svg",
                theme.colors.status.danger.foreground,
                deleted,
            ),
        ];
        let count = |(icon, color, count): (&'static str, gpui::Rgba, usize)| {
            div()
                .flex()
                .items_center()
                .gap(ctx.px(2.0))
                .child(ctx.svg_icon(icon, color, 11.0))
                .child(count.to_string())
        };
        let kinds = counts.iter().filter(|(_, _, count)| *count > 0).count();
        if kinds == 0 {
            return None;
        }
        let breakdown = div()
            .debug_selector(move || format!("worktree_dirty_counts_{ix}"))
            .flex_none()
            .flex()
            .items_center()
            .gap(ctx.px(6.0))
            .children(
                counts
                    .into_iter()
                    .filter(|(_, _, count)| *count > 0)
                    .map(count),
            );
        if kinds == 1 {
            return Some(WorktreeChanges {
                counts: breakdown.into_any_element(),
                total: None,
            });
        }
        // Several kinds fold to their total where the breakdown does not fit.
        // The total's place is sized by its digits, with no text measured.
        let total = added + modified + deleted;
        let digits = total.checked_ilog10().unwrap_or(0) + 1;
        let place_width = ctx.px(WORKTREE_CHANGE_TOTAL_MARK_PX + 7.0 * digits as f32);
        let fold = components::FoldPlace::default();
        let short = div().size_full().flex().items_center().child(
            count(("icons/pencil.svg", warning, total))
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

    fn worktree_row_selected(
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

    /// One linked worktree with its branch pill; double-click opens it.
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
        let SidebarRowSlot { ix, row_style, .. } = slot;
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let path_for_open = path.clone();
        let worktree_menu = PopoverKind::worktree(
            repo_id,
            WorktreePopoverKind::Menu {
                path: path.clone(),
                branch: branch.as_ref().map(|name| name.to_string()),
            },
        );
        let name = worktree_folder_name(&path);
        let listed = this.listed_worktree(&path);
        let missing = listed.is_some_and(|worktree| worktree.missing);
        let menu_key = gitcomet_extension_api::BuiltinRowKey::Worktree(path.clone());
        let patch = ctx.patch_for(menu_key.clone()).cloned();
        let selected = this.worktree_row_selected(
            ctx,
            &path,
            listed.and_then(|tree| tree.head.as_ref()),
            branch.as_deref().filter(|_| !detached),
        );
        let activity: SharedString = listed
            .and_then(|worktree| worktree.last_activity)
            .map(|at| {
                let secs = at
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |since| since.as_secs() as i64);
                date_time::format_relative_time_short(secs, ctx.now).into()
            })
            .unwrap_or_default();
        let context_menu_invoker: SharedString =
            format!("worktree_menu_{}_{}", repo_id.0, path.display()).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let open_worktree_repo = this.open_repo_for_workdir(&path);
        let head = WorktreeHead::of(branch.as_ref(), detached, open_worktree_repo);
        let lane = ctx.lane_colors.listed_worktree(listed, open_worktree_repo);
        let row_group: SharedString = format!("worktree_row_{}_{}", repo_id.0, ix).into();
        let row_debug_selector = row_group.as_ref().to_owned();
        let toggle = ctx.details_toggle(slot, || DetailsOwner::Worktree(path.clone()));
        let row_state = components::InteractiveRowState::default()
            .selected(selected, selected_branch_row_bg(theme))
            .open(context_menu_active);
        // The checked-out branch's push and pull state, as on its branch row.
        let worktree_sync_marks = this.worktree_sync_marks(ctx, ix, branch.as_deref(), detached);
        // Uncommitted changes, counted as the log's worktree changes row counts them.
        let dirty_counts = this.worktree_dirty_counts(ctx, ix, &path);
        let name_color = if selected {
            selected_branch_label_color(theme)
        } else {
            theme.colors.foreground.primary
        };

        // One line: what is checked out names the row, and the folder follows
        // only when it says something the branch has not. Detached or missing
        // leads the status at the row's end.
        let attached = head.branch();
        let label: SharedString = attached.cloned().unwrap_or_else(|| name.clone());
        let folder_note = attached
            .filter(|branch| !folder_repeats_branch(&name, branch))
            .map(|_| name.clone());
        let state_note: Option<(SharedString, gpui::Rgba)> = if missing {
            Some((
                "folder missing".into(),
                theme.colors.status.warning.foreground,
            ))
        } else if attached.is_none() {
            Some(("detached".into(), theme.colors.foreground.secondary))
        } else {
            None
        };
        let note_text = |text: SharedString, color: gpui::Rgba| {
            components::TruncatedText::new(text.clone(), theme.ui_text(12.0))
                .highlights(search_label_highlights(
                    &ctx.filter_query,
                    &text,
                    theme.colors.accent.foreground,
                ))
                // Explicit: TruncatedText's deferred measure misses ancestor colours.
                .text_color(color)
                .render(cx)
        };
        // Short of room, the folder note, then an extension's note take only
        // what the name leaves, then the name shortens to its floor. Then the
        // status gives way to keep that much name, each step an inner line of
        // the next: the state note first, since the row's icon says the same,
        // then the changes fold to their total, then an extension's spans go,
        // then the arrows, then the total.
        let gap = ctx.part_gap();
        let floor = || ctx.label_floor(&label);
        let folder_note = folder_note.map(|folder| {
            div()
                .debug_selector(move || format!("worktree_folder_note_{ix}"))
                .flex()
                .items_center()
                .gap(ctx.gap())
                .child(div().flex_none().child("\u{b7}"))
                .child(note_text(folder, theme.colors.foreground.secondary))
        });
        // An extension's detail is a note right after the name, e.g. a merge
        // state, which the row shows nowhere else; the folder gives way first.
        let extension_note = patch
            .as_ref()
            .and_then(|patch| patch.detail.as_ref())
            .and_then(|detail| {
                ctx.extension_note(&detail.spans, format!("worktree_extension_detail_{ix}"), cx)
            });
        let mut middle = ctx.name_and_note(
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
                        theme.colors.accent.foreground,
                        theme.ui_text(14.0),
                    )
                    .id(("worktree_path_text", ix))
                    .render(cx),
                ),
            ctx.notes(extension_note, folder_note, ctx.px(ROW_NOTE_GAP_PX)),
        );
        if let Some((text, color)) = state_note {
            middle = ctx
                .fitted_line(gap)
                .child(ctx.lead_box(floor(), middle))
                .child(
                    div()
                        .debug_selector(move || format!("worktree_state_note_{ix}"))
                        .flex_none()
                        .child(note_text(text, color)),
                );
        }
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
            .text_size(theme.ui_text(12.0))
            .text_color(theme.colors.foreground.secondary)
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
            Some(activity.clone()),
            context_menu_active,
            ctx.details_open(ix),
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
        let lead = if missing {
            ctx.tree_icon_slot(
                "icons/warning.svg",
                theme.colors.status.warning.foreground,
                BRANCH_TREE_ICON_PX,
            )
        } else if is_active {
            ctx.tree_icon_slot("icons/check.svg", lane_color, BRANCH_TREE_ICON_PX)
        } else if attached.is_none() {
            ctx.tree_icon_slot(
                "icons/git_commit.svg",
                ctx.icon_primary,
                BRANCH_TREE_ICON_PX,
            )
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
            .gap(ctx.gap())
            .pl(ctx.leaf_indent_px())
            .pr(ctx.trailing_pad())
            .interactive_row(row_style, row_state)
            .when(selected, |row| {
                row.row_accent(theme.colors.accent.foreground)
            })
            .gitcomet_rich_tooltip(theme, {
                // Built when the tooltip opens, so the list pays only for the
                // hovered row, from the state at that moment.
                let sidebar = cx.weak_entity();
                let name = name.clone();
                let path = path.clone();
                let branch = branch.clone();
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
                            this.listed_worktree(&path)
                                .and_then(|worktree| worktree.head.as_ref()),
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
            .children(ctx.leaf_fold_hint(toggle.as_ref(), row_group_for_hint))
            .child(lead.debug_selector(move || format!("worktree_icon_{ix}")))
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
const WORKTREE_CHANGE_TOTAL_MARK_PX: f32 = 14.0;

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
    let muted = theme.colors.foreground.secondary;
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
                theme.colors.status.warning.foreground
            } else if is_current {
                theme.colors.accent.foreground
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
