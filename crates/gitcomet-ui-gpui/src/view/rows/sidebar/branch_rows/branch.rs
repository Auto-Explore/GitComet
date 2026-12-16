//! Local and remote branch rows, with their divergence, upstream and
//! worktree badges.

use super::*;

impl SidebarPaneView {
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
        let full_name_for_menu: SharedString = name.clone();
        let full_name_for_tooltip: SharedString = name.clone();
        let target_for_reveal = target.clone();
        let target_for_checkout = target.clone();
        let branch_menu = PopoverKind::BranchMenu {
            repo_id,
            target: target.clone(),
        };
        let section_key = match section {
            BranchSection::Local => "local",
            BranchSection::Remote => "remote",
        };
        let menu_prefix = if surface == SidebarRowSurface::Pins {
            "pinned_"
        } else {
            ""
        };
        let context_menu_invoker: SharedString = format!(
            "{menu_prefix}branch_menu_{}_{}_{}",
            repo_id.0,
            section_key,
            full_name_for_menu.as_ref()
        )
        .into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let full_label = (surface == SidebarRowSurface::Pins && depth == 0)
            || matches!(surface, SidebarRowSurface::Sticky { compact: true });
        let label: SharedString = if full_label {
            name.clone()
        } else {
            crate::view::branch_sidebar::branch_sidebar_branch_label(name.as_ref())
                .to_owned()
                .into()
        };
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
        let branch_selected = this.branch_selected(ctx, ix, &name, &target, section);
        let row_group: SharedString = if surface == SidebarRowSurface::Pins {
            format!("pinned_branch_row_{}_{}", repo_id.0, ix).into()
        } else {
            format!("branch_row_{}_{}", repo_id.0, ix).into()
        };
        let row_debug_selector = row_group.as_ref().to_owned();
        let in_history_focus = branch_in_history_focus(&ctx.history_focus, &target);
        let history_focus_color = theme.colors.accent.foreground;
        let branch_text_color = if in_history_focus {
            history_focus_color
        } else if surface == SidebarRowSurface::Pins {
            theme.colors.foreground.primary
        } else if muted {
            theme.colors.foreground.secondary
        } else {
            ctx.branch_tree_color(section)
        };
        let selected_icon = branch_selected.then(|| {
            lane_rgba(
                theme,
                ctx.lane_colors.branch(target.branch_name()),
                LaneTone::Full,
            )
        });
        let branch_selected_label_color = if in_history_focus {
            history_focus_color
        } else if branch_selected {
            selected_branch_label_color(theme)
        } else {
            branch_text_color
        };
        let branch_icon = match section {
            BranchSection::Local => "icons/git_branch.svg",
            BranchSection::Remote => "icons/cloud.svg",
        };
        let branch_icon_color =
            selected_icon.unwrap_or(if muted || section == BranchSection::Remote {
                ctx.icon_muted
            } else {
                ctx.icon_primary
            });
        let focus_eye = ctx.ref_focus_eye(
            ix,
            in_history_focus,
            || focus_target_for_branch(&target),
            cx,
        );
        let gap = ctx.part_gap();
        let toggle = ctx.details_toggle(slot, || {
            crate::view::sidebar_details::DetailsOwner::Branch(target.clone())
        });
        let pin_marker = surface == SidebarRowSurface::Pins && depth == 0;
        // The fold arrow takes the slot while the pointer is on the row; a
        // pin's marker gives it the room.
        let toggle_slot = ctx
            .tree_toggle_slot(None)
            .relative()
            .h_full()
            .when(pin_marker, |toggle_slot| {
                toggle_slot
                    .debug_selector(move || format!("sidebar_pin_marker_{ix}"))
                    .child(
                        div()
                            .flex()
                            .when(toggle.is_some(), |marker| {
                                marker.group_hover_style(row_group.clone(), |marker| {
                                    marker.invisible()
                                })
                            })
                            .child(ctx.svg_icon("icons/pin.svg", ctx.icon_primary, 12.0)),
                    )
            })
            .when_some(toggle.as_ref(), |toggle_slot, toggle| {
                toggle_slot.child(div().absolute().inset_0().child(ctx.fold_hint(
                    toggle.ix,
                    ctx.details_open(toggle.ix),
                    row_group.clone(),
                )))
            });
        let (row_style, row_state) = ctx.item_row_look(slot, branch_selected, context_menu_active);
        let actions = ctx.end_or_actions(
            format!("branch_end_{ix}_actions"),
            row_group.clone(),
            None,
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
            .gap(ctx.gap())
            .pl(ctx.indent_px(if full_label { 0 } else { usize::from(depth) }))
            .pr(ctx.trailing_pad())
            .bg(row_surface)
            .interactive_row(row_style, row_state)
            .when(branch_selected, |row| {
                row.row_accent(theme.colors.accent.foreground)
            })
            .text_color(branch_text_color)
            .children(focus_eye)
            .child(toggle_slot)
            .child(
                ctx.icon_slot(
                    ctx.svg_icon(branch_icon, branch_icon_color, BRANCH_TREE_ICON_PX)
                        .debug_selector(|| format!("sidebar_branch_glyph_{branch_icon}_{ix}")),
                )
                .debug_selector(move || format!("sidebar_branch_icon_{surface:?}_{ix}")),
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
                                theme.colors.accent.foreground,
                                gpui::rems(0.875),
                            )
                            .render(cx),
                        ),
                ),
            )
            .children(ctx.sync_marks("branch", ix, divergence_ahead, divergence_behind, upstream));

        if is_upstream && section == BranchSection::Remote {
            let invoker = format!("upstream_{context_menu_invoker}").into();
            let open = ctx.active_menu() == Some(&invoker);
            line = line.child(
                ctx.upstream_badge(&name, branch_selected, ix, open)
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
                    menu_prefix,
                    active_worktree_path.is_some(),
                    branch_selected,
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
        row = row.child(line).child(actions);

        // Built when the tooltip opens, from the state at that moment: a list
        // of rows pays only for the one being hovered.
        let tooltip = {
            let sidebar = cx.weak_entity();
            let name = full_name_for_tooltip.clone();
            let worktree = worktree_badge_path.clone();
            let extension = patch.as_ref().and_then(|patch| patch.tooltip.clone());
            let is_upstream = is_upstream && section == BranchSection::Remote;
            move |cx: &mut App| {
                use crate::view::branch_sidebar::{TooltipBranch, TooltipWorktree};
                let Some(sidebar) = sidebar.upgrade() else {
                    return gitcomet_ui_kit::tooltip::RichTooltip::default();
                };
                let this = sidebar.read(cx);
                let Some(repo) = this.active_repo() else {
                    return gitcomet_ui_kit::tooltip::RichTooltip::default();
                };
                let kind = match section {
                    BranchSection::Local => TooltipBranch::Local {
                        branch: repo.branches.ready().and_then(|branches| {
                            branches.iter().find(|branch| branch.name == name.as_ref())
                        }),
                        is_head,
                        worktree: worktree.as_deref().map(|path| TooltipWorktree {
                            path,
                            missing: this
                                .listed_worktree(path)
                                .is_some_and(|worktree| worktree.missing),
                            changes: this.worktree_change_counts(path),
                        }),
                    },
                    BranchSection::Remote => TooltipBranch::Remote {
                        remote: repo.remote_branches.ready().and_then(|remotes| {
                            remotes.iter().find(|remote| {
                                name.strip_prefix(remote.remote.as_str())
                                    .and_then(|rest| rest.strip_prefix('/'))
                                    == Some(remote.name.as_str())
                            })
                        }),
                        // Remote tips are dated from ref metadata, which the
                        // row requests when the pointer enters it.
                        committed_at: repo
                            .ref_metadata
                            .ready()
                            .and_then(|metadata| metadata.get(name.as_ref()))
                            .map(|metadata| metadata.committed_at),
                        is_upstream,
                    },
                };
                with_extension_tooltip_line(
                    crate::view::branch_sidebar::branch_sidebar_branch_tooltip(
                        theme,
                        name.as_ref(),
                        kind,
                        std::time::SystemTime::now(),
                    ),
                    extension.as_ref(),
                )
            }
        };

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
        menu_prefix: &str,
        has_active_worktree: bool,
        row_selected: bool,
        // Folded to its icon, with the folder left to the tooltip.
        icon_only: bool,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = ctx.theme;
        let invoker: SharedString = format!(
            "{menu_prefix}branch_worktree_menu_{}_{}",
            ctx.repo_id.0, name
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
        let badge_colors = ctx
            .lane_badge_colors(
                ctx.lane_colors.local(name),
                ctx.worktree_badge_tone(&worktree_badge_path, row_selected),
                worktree_badge_colors(ctx.worktree_badge_palette, has_active_worktree),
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
