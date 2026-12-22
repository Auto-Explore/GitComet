//! Local and remote branch rows, with their divergence, upstream and
//! worktree badges.

use super::*;
use gitcomet_core::hidden_branches::HiddenBranchKind;

impl SidebarRowContext {
    /// The current and the selected branch draw their icon in their lane's
    /// colour; other branches keep the muted icon colour.
    fn active_branch_color(
        &self,
        target: &BranchMenuTarget,
        is_head: bool,
        selected: bool,
    ) -> Option<gpui::Rgba> {
        if !is_head && !selected {
            return None;
        }
        // The selected tip's node colour wins: the tip can be shared or hidden.
        let tip = if selected {
            self.selected_graph_commit.as_ref()
        } else {
            None
        };
        Some(self.lane_selection.branch_icon_color(
            self.theme,
            &self.lane_colors,
            target.branch_name(),
            tip,
        ))
    }
}

/// What a branch row's tooltip needs from its row.
struct BranchRowTooltip {
    name: SharedString,
    target: BranchMenuTarget,
    worktree: Option<std::path::PathBuf>,
    extension: Option<SharedString>,
    is_head: bool,
    is_upstream: bool,
    hidden_in_history: bool,
}

/// Built when the tooltip opens, from the state at that moment: a list of rows
/// pays only for the one being hovered.
fn branch_row_tooltip(
    sidebar: WeakEntity<SidebarPaneView>,
    theme: AppTheme,
    row: BranchRowTooltip,
) -> impl Fn(&mut App) -> gitcomet_ui_kit::tooltip::RichTooltip + 'static {
    move |cx| {
        use crate::view::branch_sidebar::{TooltipBranch, TooltipWorktree};
        let Some(sidebar) = sidebar.upgrade() else {
            return gitcomet_ui_kit::tooltip::RichTooltip::default();
        };
        let this = sidebar.read(cx);
        let Some(repo) = this.active_repo() else {
            return gitcomet_ui_kit::tooltip::RichTooltip::default();
        };
        let kind = match &row.target {
            BranchMenuTarget::Local { .. } => TooltipBranch::Local {
                branch: repo.local_branch(&row.name),
                is_head: row.is_head,
                worktree: row.worktree.as_deref().map(|path| TooltipWorktree {
                    path,
                    missing: this
                        .listed_worktree(path)
                        .is_some_and(|worktree| worktree.missing),
                    changes: this.worktree_change_counts(path),
                }),
            },
            BranchMenuTarget::Remote { remote, branch } => TooltipBranch::Remote {
                remote: repo.remote_branch(remote, branch),
                // Remote tips are dated from ref metadata, which the
                // row requests when the pointer enters it.
                committed_at: repo
                    .ref_metadata
                    .ready()
                    .and_then(|metadata| metadata.get(row.name.as_ref()))
                    .map(|metadata| metadata.committed_at),
                is_upstream: row.is_upstream,
            },
        };
        let mut tooltip = crate::view::branch_sidebar::branch_sidebar_branch_tooltip(
            theme,
            row.name.as_ref(),
            kind,
            std::time::SystemTime::now(),
        );
        if row.hidden_in_history {
            let tone = gitcomet_ui_kit::tooltip::TooltipTone::Muted;
            let (remote, branch) = row.target.parts();
            let note = hidden_in_history_note(repo.hidden_from_history().above(remote, branch));
            tooltip = tooltip.line().text(note, tone);
        }
        with_extension_tooltip_line(tooltip, row.extension.as_ref())
    }
}

impl SidebarPaneView {
    fn upstream_badge_lane(
        &self,
        ctx: &SidebarRowContext,
        target: &BranchMenuTarget,
        selected_color: Option<gpui::Rgba>,
    ) -> Option<(gpui::Rgba, LaneTone)> {
        if let Some(color) = selected_color {
            return Some((color, LaneTone::Full));
        }
        let (_, branch) = target.remote_parts()?;
        let color = ctx.lane_colors.remote(branch)?;
        let tone = self
            .active_repo()
            .and_then(|repo| branch_commit_id(repo, target))
            .and_then(|tip| ctx.lane_selection.commits.branch_tone(&tip, color))
            .unwrap_or_else(|| ctx.lane_selection.branch_tone(branch, color));
        Some((lane_rgba(ctx.theme, color, tone), tone))
    }

    /// One local or remote branch, in the tree or among the pins.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn sidebar_branch_row(
        this: &Self,
        ctx: &SidebarRowContext,
        slot: SidebarRowSlot,
        name: SharedString,
        target: BranchMenuTarget,
        section: BranchSection,
        depth: u16,
        muted: bool,
        divergence_ahead: Option<NonZeroU32>,
        divergence_behind: Option<NonZeroU32>,
        upstream: crate::view::branch_sidebar::SidebarUpstream,
        is_head: bool,
        is_upstream: bool,
        committed_at: Option<i64>,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let SidebarRowSlot {
            ix, row_surface, ..
        } = slot;
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let full_name_for_checkout: SharedString = name.clone();
        let surface = if ix < ctx.pin_count {
            SidebarRowSurface::Pins
        } else {
            ctx.surface
        };
        let pin_key = (ix < ctx.pin_count).then(|| ctx.row_keys[ix].clone());
        let full_name_for_tooltip: SharedString = name.clone();
        let target_for_reveal = target.clone();
        let target_for_checkout = target.clone();
        let branch_menu = this.item_menu(ctx, ix);
        let context_menu_invoker: SharedString =
            format!("branch_menu_{}_{}", repo_id.0, ctx.row_keys[ix]).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let full_label = (surface == SidebarRowSurface::Pins && depth == 0)
            || matches!(surface, SidebarRowSurface::Sticky { compact: true });
        let label = target.row_label(&name, full_label);
        let badge_worktree_path = (section == BranchSection::Local)
            .then(|| ctx.worktree_badges.listed_path(name.as_ref()).cloned())
            .flatten();
        let active_worktree_path = (section == BranchSection::Local)
            .then(|| ctx.worktree_badges.active_path(name.as_ref()).cloned())
            .flatten();
        let worktree_badge_path = branch_worktree_badge_path(
            badge_worktree_path.as_deref(),
            active_worktree_path.as_deref(),
        );
        let patch = ctx.branch_patch(&target).cloned();
        let branch_selected = this.item_selected(ctx, ix);
        let row_group: SharedString = if surface == SidebarRowSurface::Pins {
            format!("pinned_branch_row_{}_{}", repo_id.0, ix).into()
        } else {
            format!("branch_row_{}_{}", repo_id.0, ix).into()
        };
        let row_debug_selector = row_group.as_ref().to_owned();
        let in_history_focus = branch_in_history_focus(&ctx.history_focus, &target);
        let (remote, branch_name) = target.parts();
        let hidden_in_history = !is_head
            && ctx
                .hidden_from_history
                .branches
                .find(remote, branch_name, HiddenBranchKind::Branch)
                .is_some();
        let history_focus_color = theme.colors.sidebar.accent;
        let branch_text_color = if in_history_focus {
            history_focus_color
        } else if surface == SidebarRowSurface::Pins {
            theme.colors.sidebar.foreground
        } else if muted {
            theme.colors.sidebar.secondary
        } else {
            ctx.branch_tree_color(section)
        };
        let branch_selected_label_color = if in_history_focus {
            history_focus_color
        } else if branch_selected {
            selected_branch_label_color(theme)
        } else {
            branch_text_color
        };
        let branch_icon = match section {
            BranchSection::Local if is_head => "icons/check.svg",
            BranchSection::Local => "icons/git_branch.svg",
            BranchSection::Remote => "icons/cloud.svg",
        };
        let active_color = ctx.active_branch_color(&target, is_head, branch_selected);
        let branch_icon_color = active_color.unwrap_or(ctx.icon_muted);
        let focus_eye = ctx.ref_focus_eye(ix, in_history_focus, || target.history_focus(), cx);
        let gap = ctx.part_gap();
        let toggle = ctx.details_toggle(slot);
        let pin_marker = surface == SidebarRowSurface::Pins && depth == 0;
        let lead = if pin_marker {
            ctx.tree_icon_slot("icons/pin.svg", branch_icon_color, 13.0)
        } else {
            ctx.icon_slot(
                ctx.svg_icon(
                    branch_icon,
                    branch_icon_color,
                    if is_head { 15.0 } else { BRANCH_TREE_ICON_PX },
                )
                .debug_selector(|| format!("sidebar_branch_glyph_{branch_icon}_{ix}")),
            )
        };
        let (row_style, row_state) = ctx.item_row_look(slot, branch_selected, context_menu_active);
        let committed_at = committed_at.or_else(|| {
            this.active_repo()?
                .ref_metadata
                .ready()?
                .get(name.as_ref())
                .map(|metadata| metadata.committed_at)
        });
        let actions = ctx.time_or_actions(
            format!("branch_end_{ix}"),
            row_group.clone(),
            committed_at.map(|at| date_time::format_relative_time_short(at, ctx.now).into()),
            context_menu_active,
            ctx.entry_open(slot),
            branch_menu.clone().invoked_by(context_menu_invoker.clone()),
            None,
            cx,
        );

        let mut row = div()
            .id(("branch_item", ix))
            .debug_selector(move || row_debug_selector.clone())
            .relative()
            .h(ctx.row_height())
            .w_full()
            .group(row_group.clone())
            .flex()
            .items_center()
            .gap(ctx.part_gap())
            .pl(ctx.indent_px(if full_label { 0 } else { usize::from(depth) }))
            .pr(ctx.trailing_pad())
            .bg(row_surface)
            .interactive_row(row_style, row_state)
            .text_color(branch_text_color)
            .children(focus_eye)
            .child(
                ctx.item_icon(lead, toggle.as_ref(), row_group.clone(), active_color)
                    .debug_selector(move || {
                        if pin_marker {
                            format!("sidebar_pin_marker_{ix}")
                        } else {
                            format!("sidebar_branch_icon_{surface:?}_{ix}")
                        }
                    }),
            );

        // The name is what the row is for. Short of room it shortens to its
        // floor; then the worktree badge folds to its icon, and what is
        // left of the row's end goes, last first, to keep that much name.
        let mut line = ctx
            .fitted_line(gap)
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .child(
                ctx.lead_box(
                    ctx.name_floor(&label, BRANCH_NAME_FLOOR_PX),
                    div()
                        .debug_selector(move || format!("sidebar_branch_label_{ix}"))
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .child(
                            ref_name_text(
                                label,
                                Some(&name),
                                &ctx.filter_query,
                                branch_selected_label_color,
                                theme,
                                is_head,
                            )
                            .line_through(hidden_in_history)
                            .render(cx),
                        ),
                ),
            )
            .children(ctx.sync_marks("branch", ix, divergence_ahead, divergence_behind, upstream));

        if is_upstream && section == BranchSection::Remote {
            let lane = this.upstream_badge_lane(ctx, &target, active_color);
            let invoker = format!("upstream_{context_menu_invoker}").into();
            let open = ctx.active_menu() == Some(&invoker);
            line = line.child(
                ctx.upstream_badge(lane, ix, open)
                    .flex_none()
                    .on_pointer_click(
                        MouseButton::Right,
                        sidebar_menu_click(branch_menu.clone().invoked_by(invoker), None, cx),
                    ),
            );
        }

        // An extension's spans, such as a pull request's number, follow the
        // branch's own status and give way before it; the worktree badge
        // still ends the row, folding to its icon first.
        line = line.children(patch.as_ref().and_then(|patch| {
            ctx.trailing_spans(&patch.trailing, format!("branch_extension_spans_{ix}"))
        }));

        if let Some(path) = worktree_badge_path.clone() {
            let badge = |icon_only: bool, cx: &mut gpui::Context<Self>| {
                Self::sidebar_branch_worktree_badge(
                    ctx,
                    ix,
                    &name,
                    path.clone(),
                    active_worktree_path.is_some(),
                    icon_only,
                    cx,
                )
            };
            // The icon's place stays on the line; the whole badge lies over
            // it and is the part that wraps away.
            let icon_width = ctx.px(BRANCH_WORKTREE_ICON_BADGE_W_PX);
            let fold = components::FoldPlace::default();
            let whole = badge(false, cx).ml(-(icon_width + gap));
            let icon = div()
                .size_full()
                .flex()
                .items_center()
                .child(badge(true, cx));
            line = line
                .child(fold.mark(div().flex_none().w(icon_width).h_full()))
                .child(fold.fold(whole, icon));
        }
        row = row
            .child(line)
            .children(hidden_in_history.then(|| ctx.hidden_in_history_eye(ix)))
            .child(actions);

        let tooltip = branch_row_tooltip(
            cx.weak_entity(),
            theme,
            BranchRowTooltip {
                name: full_name_for_tooltip.clone(),
                target,
                worktree: worktree_badge_path.clone(),
                extension: patch.as_ref().and_then(|patch| patch.tooltip.clone()),
                is_head,
                is_upstream: is_upstream && section == BranchSection::Remote,
                hidden_in_history,
            },
        );

        if section == BranchSection::Remote {
            // A remote tip's date is in ref metadata, loaded on demand; the
            // tooltip opens after a delay that usually covers the load.
            row = row.on_hover(cx.listener(|this, hovered: &bool, _window, _cx| {
                if *hovered {
                    this.request_ref_metadata();
                }
            }));
        }
        row = row
            .on_activate(
                false,
                controls::ControlActivation::Composite,
                cx.listener(move |this, e: &ClickEvent, window, cx| {
                    let Some(click) = controls::RowClick::from_event(e) else {
                        return;
                    };
                    match click {
                        controls::RowClick::Single => {
                            if toggle
                                .as_ref()
                                .is_some_and(|toggle| this.click_row_details(toggle, cx))
                            {
                                return;
                            }
                            if this.reveal_branch(&target_for_reveal, is_head, pin_key.clone(), cx)
                            {
                                this.retain_sidebar_click_target(ix, surface, e);
                            }
                        }
                        controls::RowClick::Double => match section {
                            BranchSection::Local => this.run_local_branch_double_click(
                                repo_id,
                                local_branch_double_click_action(
                                    full_name_for_checkout.as_ref(),
                                    badge_worktree_path.as_deref(),
                                ),
                                window,
                                cx,
                            ),
                            BranchSection::Remote => {
                                if let Some((remote, branch)) = target_for_checkout.remote_parts() {
                                    this.open_popover_at(
                                        PopoverKind::CheckoutRemoteBranchPrompt {
                                            repo_id,
                                            remote: remote.to_string(),
                                            branch: branch.to_string(),
                                        },
                                        e.position(),
                                        window,
                                        cx,
                                    );
                                    cx.notify();
                                }
                            }
                        },
                    }
                }),
            )
            .on_pointer_click(
                MouseButton::Right,
                sidebar_menu_click(branch_menu.invoked_by(context_menu_invoker), None, cx),
            )
            .gitcomet_rich_tooltip(theme, tooltip);

        row.into_any_element()
    }

    fn run_local_branch_double_click(
        &mut self,
        repo_id: RepoId,
        action: LocalBranchDoubleClickAction,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) {
        match action {
            LocalBranchDoubleClickAction::CheckoutBranch { name } => {
                if self.active_repo().is_some_and(RepoState::is_bare) {
                    self.explain_working_tree_required(cx);
                    return;
                }
                self.store.dispatch(Msg::CheckoutBranch { repo_id, name });
                self.rebuild_diff_cache(cx);
            }
            LocalBranchDoubleClickAction::OpenWorktree { path } => {
                crate::app::open_repository_from_view(cx, window.window_handle().window_id(), path);
            }
        }
        cx.notify();
    }

    /// The pill naming the worktree a local branch is checked out in.
    fn sidebar_branch_worktree_badge(
        ctx: &SidebarRowContext,
        ix: usize,
        name: &SharedString,
        worktree_badge_path: std::path::PathBuf,
        has_active_worktree: bool,
        // Folded to its icon, with the folder left to the tooltip.
        icon_only: bool,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = ctx.theme;
        let invoker: SharedString = format!(
            "branch_worktree_menu_{}_{}",
            ctx.repo_id.0, ctx.row_keys[ix]
        )
        .into();
        let worktree_menu_active = ctx.active_menu() == Some(&invoker);
        let menu = PopoverKind::worktree(
            ctx.repo_id,
            WorktreePopoverKind::Menu {
                path: worktree_badge_path.clone(),
                branch: Some(name.to_string()),
            },
        )
        .invoked_by(invoker);
        let right_click = sidebar_menu_click(menu.clone(), None, cx);
        let worktree_badge_label = crate::view::path_display::repo_path_name(&worktree_badge_path);
        let worktree_badge_tooltip: SharedString = worktree_badge_path.display().to_string().into();
        let badge_colors = lane_badge_colors(
            theme,
            worktree_badge_colors(ctx.worktree_badge_palette, has_active_worktree),
            Some(ctx.worktree_lane(&worktree_badge_path, name)),
        )
        .with_menu_open(theme, worktree_menu_active);
        let badge = div()
            .flex()
            .items_center()
            .gap(ctx.px(3.0))
            .px(ctx.px(6.0))
            .h(worktree_badge_height(
                ui_scale::UiScale::from_percent(ctx.ui_scale_percent)
                    .with_appearance(theme.metrics),
            ))
            // Squared off on the control radius the buttons and
            // tabs use, matching the upstream status chip rather
            // than the fully-round decorative pills.
            .rounded(px(theme.radii.control))
            .border_1()
            .border_color(badge_colors.border)
            .text_size(theme.ui_text(11.0))
            .text_color(badge_colors.text)
            .flex_none()
            .overflow_hidden()
            .child(
                ctx.svg_icon(WORKTREE_ICON_PATH, badge_colors.icon, 9.0)
                    .when(icon_only, |icon| {
                        icon.debug_selector(move || format!("branch_worktree_badge_icon_{ix}"))
                    })
                    .flex_none(),
            );
        let badge = if icon_only {
            badge
                .id(("branch_worktree_badge_icon", ix))
                .w(ctx.px(BRANCH_WORKTREE_ICON_BADGE_W_PX))
                .justify_center()
        } else {
            badge
                .id(("branch_worktree_badge", ix))
                // A worktree folder can outrun the pane. Cap and truncate
                // the pill rather than let it take the name's room.
                .max_w(ctx.px(BRANCH_WORKTREE_BADGE_MAX_W_PX))
                .child(
                    div().min_w(px(0.0)).overflow_hidden().child(
                        components::TruncatedText::new(worktree_badge_label, theme.ui_text(11.0))
                            .id(("branch_worktree_badge_text", ix))
                            // Explicit color: TruncatedText resolves an
                            // unset one from the ambient text style in a
                            // deferred measure closure that never sees the
                            // pill's `.text_color`.
                            .text_color(badge_colors.text)
                            .render(cx),
                    ),
                )
        };
        badge
            .debug_selector(move || format!("branch_worktree_badge_{ix}"))
            .control_interaction(
                worktree_badge_interaction(theme, badge_colors),
                controls::InteractionState::default()
                    .selected(has_active_worktree, ctx.worktree_badge_palette.active_bg)
                    .open(worktree_menu_active),
            )
            .on_activate(
                false,
                controls::ControlActivation::Nested,
                cx.listener(move |this, e: &ClickEvent, window, cx| {
                    if !e.standard_click() {
                        return;
                    }
                    cx.stop_propagation();
                    match controls::RowClick::from_event(e) {
                        Some(controls::RowClick::Single) => {
                            this.open_popover_at(menu.clone(), e.position(), window, cx);
                        }
                        Some(controls::RowClick::Double) => {
                            crate::app::open_repository_from_view(
                                cx,
                                window.window_handle().window_id(),
                                worktree_badge_path.clone(),
                            );
                            cx.notify();
                        }
                        None => {}
                    }
                }),
            )
            .on_pointer_click(MouseButton::Right, right_click)
            .gitcomet_tooltip(theme, worktree_badge_tooltip.clone())
    }
}
