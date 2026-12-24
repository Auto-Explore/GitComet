//! An item's details under its row: one fixed-height line per fact, cut
//! with an ellipsis rather than wrapped, and a line of the row's actions.

use super::{
    BRANCH_TREE_ICON_SLOT_PX, ROW_NOTE_MIN_W_PX, SidebarRowContext, SidebarRowSlot,
    sidebar_menu_click,
};
use crate::kit::click::PointerClickExt as _;
use crate::kit::interaction::{self as controls, ControlInteractionExt as _};
use crate::view::branch_sidebar::BranchSidebarRow;
use crate::view::branch_sidebar::{
    SidebarUpstream, branch_sidebar_divergence_count, worktree_change_kinds,
};
use crate::view::rows::sidebar::{WORKTREE_ICON_PATH, sidebar_details_line_height};
use crate::view::sidebar_details::{DetailAction, DetailLine, UpstreamFact};
use crate::view::{GitCometTooltipExt as _, SidebarPaneView, components};
use gitcomet_core::domain::{CommitId, SubmoduleStatus};
use gitcomet_text::date_time;
use gpui::prelude::*;
use gpui::{AnyElement, ClickEvent, MouseButton, Pixels, SharedString, div, px};

/// A detail line's icon, smaller than a row's.
const DETAILS_ICON_PX: f32 = 12.0;
/// A copy button beside a value.
const DETAILS_COPY_PX: f32 = 18.0;
/// An action button, a little under the line's height.
const DETAILS_BUTTON_H_PX: f32 = 20.0;
const DETAILS_BUTTON_PAD_X_PX: f32 = 6.0;

impl SidebarRowContext {
    /// Where an item's details start: under the item's icon, so their icons
    /// line up with it and their text with its name.
    fn details_indent(&self, owner: &BranchSidebarRow) -> Pixels {
        match owner {
            BranchSidebarRow::Branch { depth, .. } => self.indent_px(usize::from(*depth)),
            _ => self.leading_pad(),
        }
    }

    fn details_line(&self, ix: usize, line: usize) -> gpui::Div {
        div()
            .debug_selector(move || format!("sidebar_details_{ix}_line_{line}"))
            .h(sidebar_details_line_height(self.ui_scale_percent))
            .w_full()
            .min_w(px(0.0))
            .flex()
            .items_center()
            .gap(self.part_gap())
            .overflow_hidden()
            .whitespace_nowrap()
    }

    fn details_icon(&self, path: &'static str, color: gpui::Rgba) -> gpui::Div {
        self.tree_icon_slot(path, color, DETAILS_ICON_PX)
    }

    /// Text that keeps its width; what follows it gives way first.
    fn kept(&self, text: impl Into<SharedString>, color: gpui::Rgba) -> gpui::Div {
        div().flex_none().text_color(color).child(text.into())
    }

    fn cut(&self, text: impl Into<SharedString>, color: gpui::Rgba) -> gpui::Div {
        div()
            .min_w(px(0.0))
            .overflow_hidden()
            .text_ellipsis()
            .text_color(color)
            .child(text.into())
    }

    fn full_date(&self, at: std::time::SystemTime) -> String {
        let mut date = String::with_capacity(24);
        date_time::format_datetime_into(
            &mut date,
            at,
            self.date_time_format,
            self.timezone,
            self.show_timezone,
        );
        date
    }

    fn short_sha(&self, id: &CommitId) -> gpui::Div {
        self.kept(
            crate::view::caches::short_commit_sha(id.as_ref()).to_owned(),
            self.theme.colors.sidebar.foreground,
        )
        .font_family(crate::view::UI_MONOSPACE_FONT_FAMILY)
    }

    /// A button that copies a value, as its row's menu copies it.
    fn copy_button(
        &self,
        ix: usize,
        line: &DetailLine,
        cx: &mut gpui::Context<SidebarPaneView>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let action = line.copy_action()?;
        let tooltip = action.label();
        let repo_id = self.repo_id;
        let theme = self.theme;
        let selector = format!("sidebar_details_{ix}_copy");
        Some(
            div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector.clone())
                .flex_none()
                .size(self.px(DETAILS_COPY_PX))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(theme.radii.control))
                .control_interaction(
                    controls::InteractionStyle::new(theme),
                    controls::InteractionState::default(),
                )
                .gitcomet_tooltip(theme, tooltip.into())
                .child(self.svg_icon("icons/copy.svg", theme.colors.sidebar.secondary, 11.0))
                // Its own click: the details' click does not follow.
                .on_activate(
                    false,
                    controls::ControlActivation::Nested,
                    cx.listener(move |this, e: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.run_details_action(repo_id, &action, e.position(), window, cx);
                    }),
                ),
        )
    }

    /// The row's actions, as small buttons under the facts. Their labels
    /// are short enough to fit side by side and are never cut; each button's
    /// tooltip names its menu entry.
    fn action_buttons(
        &self,
        ix: usize,
        actions: &[DetailAction],
        cx: &mut gpui::Context<SidebarPaneView>,
    ) -> Vec<AnyElement> {
        let theme = self.theme;
        let repo_id = self.repo_id;
        actions
            .iter()
            .enumerate()
            .map(|(n, action)| {
                let menu_label = action.menu_label();
                let action = action.clone();
                components::Button::new(format!("sidebar_details_{ix}_action_{n}"), action.label())
                    .style(components::ButtonStyle::Outlined)
                    .on_click(
                        theme,
                        cx,
                        move |this: &mut SidebarPaneView, e, window, cx| {
                            cx.stop_propagation();
                            this.run_details_action(repo_id, &action, e.position(), window, cx);
                        },
                    )
                    .flex_none()
                    .h(self.px(DETAILS_BUTTON_H_PX))
                    .px(self.px(DETAILS_BUTTON_PAD_X_PX))
                    .text_size(theme.ui_text(12.5))
                    .gitcomet_tooltip(theme, menu_label.into())
                    .into_any_element()
            })
            .collect()
    }

    /// A short status that is never cut, with its full sentence on hover.
    fn status(
        &self,
        id: (&'static str, usize),
        text: &'static str,
        sentence: String,
        color: gpui::Rgba,
    ) -> gpui::Stateful<gpui::Div> {
        self.kept(text, color)
            .id(id)
            .gitcomet_tooltip(self.theme, sentence.into())
    }

    fn tracked_branch(&self, ix: usize, name: SharedString) -> gpui::Div {
        let colors = self.theme.colors.foreground;
        self.fitted_line(self.gap())
            .flex_row_reverse()
            .min_w(px(0.0))
            .h_full()
            .child(
                div()
                    .flex_1()
                    .flex_basis(self.px(ROW_NOTE_MIN_W_PX))
                    .min_w(px(0.0))
                    .h_full()
                    .flex()
                    .items_center()
                    .child(
                        self.cut(name, colors.primary)
                            .debug_selector(|| format!("sidebar_details_{ix}_tracked_branch")),
                    ),
            )
            .child(
                self.kept("Tracks", colors.secondary)
                    .debug_selector(|| format!("sidebar_details_{ix}_tracks")),
            )
    }

    fn detail_sync_marks(
        &self,
        ix: usize,
        ahead: usize,
        behind: usize,
        upstream: SidebarUpstream,
    ) -> gpui::Div {
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(self.part_gap())
            .children(self.sync_marks(
                "sidebar_details",
                ix,
                branch_sidebar_divergence_count(ahead),
                branch_sidebar_divergence_count(behind),
                upstream,
            ))
    }

    fn upstream_line(&self, row: gpui::Div, ix: usize, fact: &UpstreamFact) -> gpui::Div {
        let theme = self.theme;
        let secondary = theme.colors.sidebar.secondary;
        match fact {
            UpstreamFact::Tracks {
                name,
                ahead,
                behind,
            } => {
                let sync = if *ahead == 0 && *behind == 0 {
                    self.kept("· up to date", secondary)
                } else {
                    self.detail_sync_marks(ix, *ahead, *behind, SidebarUpstream::Tracked)
                };
                let mut sentence = format!("Tracks {name}");
                for (count, what) in [(*ahead, "to push"), (*behind, "to pull")] {
                    if count > 0 {
                        let commits = if count == 1 { "commit" } else { "commits" };
                        sentence.push_str(&format!("\n{count} {commits} {what}"));
                    }
                }
                row.child(self.details_icon("icons/cloud.svg", secondary))
                    .child(self.tracked_branch(ix, name.clone()))
                    .child(
                        sync.id(("sidebar_details_sync", ix))
                            .gitcomet_tooltip(theme, sentence.into()),
                    )
            }
            UpstreamFact::Gone => row
                .child(self.details_icon("icons/cloud_off.svg", secondary))
                .child(self.status(
                    ("sidebar_details_upstream", ix),
                    "Upstream deleted",
                    "Its remote branch was deleted".to_owned(),
                    secondary,
                )),
            UpstreamFact::None { unpushed } => {
                let unpushed = *unpushed;
                row.child(
                    self.details_icon(gitcomet_ui_kit::icons::NO_UPSTREAM_ICON_PATH, secondary),
                )
                .child(self.cut("No upstream", secondary))
                .when(unpushed > 0, |row| {
                    let commits = if unpushed == 1 { "commit" } else { "commits" };
                    row.child(
                        self.detail_sync_marks(ix, unpushed, 0, SidebarUpstream::Untracked)
                            .id(("sidebar_details_unpushed", ix))
                            .gitcomet_tooltip(
                                theme,
                                format!("{unpushed} {commits} only on this computer").into(),
                            ),
                    )
                })
            }
        }
    }

    fn worktree_changes_line(
        &self,
        row: gpui::Div,
        ix: usize,
        changes: (usize, usize, usize),
    ) -> gpui::Div {
        let theme = self.theme;
        let secondary = theme.colors.sidebar.secondary;
        let primary = theme.colors.sidebar.foreground;
        let sentence = worktree_change_kinds(theme, changes)
            .map(|(_, _, count, word)| format!("{count} {word}"))
            .collect::<Vec<_>>()
            .join(" · ");
        row.child(self.details_icon("icons/file.svg", secondary))
            .child(
                self.fitted_line(self.px(6.0))
                    .min_w(px(0.0))
                    .h_full()
                    .id(("sidebar_details_changes", ix))
                    .debug_selector(|| format!("sidebar_details_{ix}_changes"))
                    .child(
                        self.worktree_change_breakdown(changes)
                            .h_full()
                            .text_color(primary),
                    )
                    .child(self.kept("uncommitted", secondary))
                    .gitcomet_tooltip(theme, sentence.into()),
            )
    }

    fn last_activity_line(
        &self,
        row: gpui::Div,
        ix: usize,
        last_activity: Option<std::time::SystemTime>,
    ) -> gpui::Div {
        let theme = self.theme;
        let secondary = theme.colors.sidebar.secondary;
        let primary = theme.colors.sidebar.foreground;
        row.when_some(last_activity, |row, at| {
            row.child(self.details_icon("icons/clock.svg", secondary))
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .child(self.kept("Last activity · ", secondary))
                        .child(self.kept(
                            self.short_time(at),
                            if theme.is_dark { primary } else { secondary },
                        ))
                        .id(("sidebar_details_activity", ix))
                        .debug_selector(|| format!("sidebar_details_{ix}_activity"))
                        .gitcomet_tooltip(theme, self.full_date(at).into()),
                )
        })
    }

    fn submodule_status_line(
        &self,
        row: gpui::Div,
        ix: usize,
        status: &SubmoduleStatus,
    ) -> gpui::Div {
        let theme = self.theme;
        let secondary = theme.colors.sidebar.secondary;
        let primary = theme.colors.sidebar.foreground;
        let warning = theme.colors.sidebar.warning;
        let danger = theme.colors.sidebar.danger;
        let (icon, color, text, sentence) = match status {
            SubmoduleStatus::UpToDate => (
                "icons/circle_check.svg",
                theme.colors.sidebar.success,
                "At the recorded commit",
                "Checked out at the recorded commit".to_owned(),
            ),
            SubmoduleStatus::NotInitialized => (
                crate::view::icons::SUBMODULE_ICON_PATH,
                secondary,
                "Not loaded",
                "Not cloned or checked out yet".to_owned(),
            ),
            SubmoduleStatus::HeadMismatch => (
                "icons/warning.svg",
                warning,
                "Checked out ≠ recorded",
                "Its checked-out commit differs from the one this repository records".to_owned(),
            ),
            SubmoduleStatus::MergeConflict => (
                "icons/circle_alert.svg",
                danger,
                "Pointer in conflict",
                "Its pointer is in a merge conflict".to_owned(),
            ),
            SubmoduleStatus::MissingMapping => (
                "icons/warning.svg",
                danger,
                "Not in .gitmodules",
                "Not listed in .gitmodules".to_owned(),
            ),
            SubmoduleStatus::Unknown(marker) => (
                "icons/question.svg",
                secondary,
                "Unknown status",
                format!("Unknown status ‘{marker}’"),
            ),
        };
        row.child(self.details_icon(icon, color)).child(self.status(
            ("sidebar_details_status", ix),
            text,
            sentence,
            primary,
        ))
    }

    /// A linked worktree's counts against the main worktree, or its lock.
    fn worktree_ops_line(&self, row: gpui::Div, ix: usize, line: &DetailLine) -> gpui::Div {
        let theme = self.theme;
        let primary = theme.colors.sidebar.foreground;
        let secondary = theme.colors.sidebar.secondary;
        let warning = theme.colors.sidebar.warning;
        match line {
            DetailLine::MainCounts(counts) => row
                .child(self.details_icon("icons/git_compare.svg", secondary))
                .child(
                    self.cut(counts.clone(), primary)
                        .id(("sidebar_details_main_counts", ix))
                        .debug_selector(|| format!("sidebar_details_{ix}_main_counts"))
                        .gitcomet_tooltip(
                            theme,
                            crate::view::sidebar_details::MAIN_COUNTS_TOOLTIP.into(),
                        ),
                ),
            DetailLine::Locked(reason) => {
                let why = "Git will not prune, move or remove it until it is unlocked.";
                row.child(self.details_icon("icons/lock.svg", warning))
                    .child(self.status(
                        ("sidebar_details_locked", ix),
                        "Locked",
                        if reason.is_empty() {
                            why.to_owned()
                        } else {
                            format!("Locked: {reason}\n{why}")
                        },
                        primary,
                    ))
                    .when(!reason.is_empty(), |row| {
                        row.child(self.cut(format!(" · {reason}"), secondary))
                    })
            }
            _ => row,
        }
    }

    fn detail_line_element(
        &self,
        ix: usize,
        n: usize,
        line: &DetailLine,
        changes: Option<(usize, usize, usize)>,
        last_activity: Option<std::time::SystemTime>,
        cx: &mut gpui::Context<SidebarPaneView>,
    ) -> gpui::Div {
        let theme = self.theme;
        let primary = theme.colors.sidebar.foreground;
        let secondary = theme.colors.sidebar.secondary;
        let warning = theme.colors.sidebar.warning;
        let row = self.details_line(ix, n);
        match line {
            DetailLine::Folder(path) => {
                let shown = crate::view::path_display::home_relative_display(path);
                row.child(self.details_icon("icons/folder.svg", secondary))
                    .child(
                        div().min_w(px(0.0)).overflow_hidden().child(
                            // Its start and its own name stay; the middle goes.
                            components::TruncatedText::new(shown, theme.ui_text(12.5))
                                .profile(components::TextTruncationProfile::Middle)
                                .id(("sidebar_details_path", ix))
                                // Explicit: its deferred measure misses ancestor colours.
                                .text_color(primary)
                                .render(cx),
                        ),
                    )
                    .children(self.copy_button(ix, line, cx))
            }
            DetailLine::MissingFolder => row
                .child(self.details_icon("icons/warning.svg", warning))
                .child(
                    self.status(
                        ("sidebar_details_missing", ix),
                        "Folder missing",
                        "This directory is missing or is no longer a Git worktree.\n\
                     Remove the worktree to clear it from Git."
                            .to_owned(),
                        primary,
                    ),
                ),
            DetailLine::Upstream(fact) => self.upstream_line(row, ix, fact),
            DetailLine::Changes => self.worktree_changes_line(row, ix, changes.unwrap_or_default()),
            DetailLine::LastActivity => self.last_activity_line(row, ix, last_activity),
            DetailLine::MainCounts(_) | DetailLine::Locked(_) => {
                self.worktree_ops_line(row, ix, line)
            }
            DetailLine::CheckedOutIn(path) => row
                .child(self.details_icon(WORKTREE_ICON_PATH, secondary))
                .child(self.kept("Checked out in ", secondary))
                .child(
                    self.cut(crate::view::path_display::repo_path_name(path), primary)
                        .id(("sidebar_details_checked_out_in", ix))
                        .gitcomet_tooltip(theme, path.display().to_string().into()),
                ),
            DetailLine::Remote(remote) => row
                .child(self.details_icon("icons/cloud.svg", secondary))
                .child(self.kept("Remote ", secondary))
                .child(self.cut(remote.clone(), primary)),
            DetailLine::TrackedBy(head) => row
                .child(self.details_icon("icons/link.svg", secondary))
                .child(self.kept("Upstream of ", secondary))
                .child(
                    self.cut(head.clone(), primary)
                        .id(("sidebar_details_tracked_by", ix))
                        .gitcomet_tooltip(theme, "Upstream of the current branch".into()),
                ),
            DetailLine::Stash { index, id } => row
                .child(self.details_icon("icons/git_commit.svg", secondary))
                .child(self.kept(format!("stash@{{{index}}} · "), secondary))
                .child(self.short_sha(id))
                .children(self.copy_button(ix, line, cx)),
            DetailLine::Date(at) => row
                .child(self.details_icon("icons/clock.svg", secondary))
                .child(self.kept(self.full_date(*at), secondary)),
            DetailLine::MadeOn(branch) => row
                .child(self.details_icon("icons/git_branch.svg", secondary))
                .child(match branch {
                    Some(branch) => div()
                        .flex()
                        .min_w(px(0.0))
                        .child(self.kept("On ", secondary))
                        .child(self.cut(branch.clone(), primary)),
                    None => self.kept("Detached HEAD", secondary),
                }),
            DetailLine::SubmoduleStatus(status) => self.submodule_status_line(row, ix, status),
            DetailLine::Recorded(id) => row
                .child(self.details_icon("icons/git_commit.svg", secondary))
                .child(self.kept("Recorded", secondary))
                .child(self.short_sha(id))
                .children(self.copy_button(ix, line, cx)),
            DetailLine::CheckedOut { id, branch } => row
                .child(self.details_icon(
                    if branch.is_some() {
                        "icons/git_branch.svg"
                    } else {
                        "icons/git_commit.svg"
                    },
                    secondary,
                ))
                .child(
                    self.kept(
                        if branch.is_some() { "HEAD" } else { "Detached" },
                        secondary,
                    )
                    .id(("sidebar_details_head", ix))
                    .gitcomet_tooltip(theme, "The commit it has checked out".into()),
                )
                .child(
                    self.short_sha(id)
                        .debug_selector(|| format!("sidebar_details_{ix}_checked_out_sha")),
                )
                .when_some(branch.as_ref(), |row, branch| {
                    row.child(self.cut(format!("· {branch}"), primary))
                }),
            DetailLine::Commit(id) => row
                .child(self.details_icon("icons/git_commit.svg", secondary))
                .child(self.short_sha(id))
                .children(self.copy_button(ix, line, cx)),
            DetailLine::Actions(actions) => row
                // Past the icon column, under the facts' text.
                .pl(self.px(BRANCH_TREE_ICON_SLOT_PX) + self.part_gap())
                .gap(self.px(6.0))
                .children(self.action_buttons(ix, actions, cx)),
        }
    }
}

impl SidebarPaneView {
    /// The details under item row `slot.ix - 1`. A click in them, off their
    /// buttons, does what a single click on the row does, and folds nothing.
    /// They and their row are one entry, on one fill.
    pub(super) fn sidebar_item_details_row(
        this: &Self,
        ctx: &SidebarRowContext,
        slot: SidebarRowSlot,
        lines: std::rc::Rc<[DetailLine]>,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let ix = slot.ix;
        let owner_ix = ix - 1;
        let owner = ctx.rows[owner_ix].clone();
        let owner_key = ctx.row_keys[owner_ix].clone();
        let pinned = owner_ix < ctx.pin_count;
        let theme = ctx.theme;
        let invoker = SharedString::from(format!(
            "sidebar_details_menu_{}_{}",
            ctx.repo_id.0, ctx.row_keys[owner_ix]
        ));
        let background = if ctx.active_menu() == Some(&invoker) {
            theme.active_overlay()
        } else {
            ctx.entry_background(slot.row_surface, this.item_selected(ctx, owner_ix))
        };
        let menu = this.item_menu(ctx, owner_ix).invoked_by(invoker);
        let menu_key = crate::view::sidebar_presentation::builtin_row_key(&owner);
        let (changes, last_activity, current_worktree) = match &owner {
            BranchSidebarRow::WorktreeItem {
                path, is_active, ..
            } => (
                this.worktree_change_counts(path),
                this.listed_worktree(path)
                    .and_then(|tree| tree.last_activity),
                *is_active,
            ),
            _ => (None, None, false),
        };
        let elements: Vec<_> = lines
            .iter()
            .enumerate()
            .map(|(n, line)| ctx.detail_line_element(ix, n, line, changes, last_activity, cx))
            .collect();
        div()
            .id(("sidebar_item_details", ix))
            .debug_selector(move || format!("sidebar_item_details_{ix}"))
            .size_full()
            .flex()
            .flex_col()
            .pl(ctx.details_indent(&owner))
            .pr(ctx.trailing_pad())
            .bg(background)
            .text_size(theme.ui_text(12.5))
            .text_color(theme.colors.sidebar.secondary)
            .when(current_worktree, |body| {
                body.relative().child(ctx.worktree_marker(ix))
            })
            .children(elements)
            .on_pointer_click(MouseButton::Right, sidebar_menu_click(menu, menu_key, cx))
            .on_activate(
                false,
                controls::ControlActivation::Composite,
                cx.listener(move |this, e: &ClickEvent, window, cx| {
                    if controls::RowClick::from_event(e) != Some(controls::RowClick::Single) {
                        return;
                    }
                    this.focus_sidebar_row(owner_ix, owner_key.clone(), window, cx);
                    this.reveal_sidebar_item(&owner, pinned.then(|| owner_key.clone()), cx);
                }),
            )
            .into_any_element()
    }
}
