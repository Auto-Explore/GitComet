//! Header rows of the branch sidebar: the section headers (branches,
//! stashes, worktrees, submodules) and the remote and group folders.

use super::*;
use gitcomet_state::history_filter::HistoryFilterMsg;

const REMOTE_HIDDEN_IN_HISTORY_TOOLTIP: &str =
    "Hidden from the history graph (right-click to show it again)";

impl SidebarPaneView {
    /// A section header's click: in place it folds or unfolds the section,
    /// stuck to an edge it scrolls the section into view. The rail's flyout
    /// draws no section header, so this is the expanded sidebar's alone.
    pub(super) fn activate_section_header(
        &mut self,
        ix: usize,
        stuck: bool,
        fold_key: SharedString,
        cx: &mut gpui::Context<Self>,
    ) {
        if stuck {
            self.navigate_sidebar_row(ix, cx);
        } else {
            self.toggle_active_repo_collapse_key(fold_key, cx);
        }
    }

    /// Local / Remote Branches header.
    pub(super) fn sidebar_section_header_row(
        this: &Self,
        ctx: &SidebarRowContext,
        slot: SidebarRowSlot,
        section: BranchSection,
        fold: SectionFold,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let SidebarRowSlot {
            ix,
            stuck,
            row_style,
            row_surface,
        } = slot;
        let fold_key = fold.fold_key();
        let SectionFold {
            collapsed,
            collapse_key,
            count,
        } = fold;
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let (icon_path, label): (&'static str, SharedString) = match section {
            BranchSection::Local => ("icons/computer.svg", "Local Branches".into()),
            BranchSection::Remote => ("icons/cloud.svg", "Remote Branches".into()),
        };
        let tooltip = label.clone();
        let section_key = match section {
            BranchSection::Local => "local",
            BranchSection::Remote => "remote",
        };
        let context_menu_invoker: SharedString =
            format!("branch_section_menu_{}_{}", repo_id.0, section_key).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let context_menu_invoker_for_right_click = context_menu_invoker.clone();
        let row_state = components::InteractiveRowState::default().open(context_menu_active);

        div()
            .id(collapse_key.clone())
            .relative()
            .h(ctx.row_height())
            .w_full()
            .pl(ctx.header_indent_px())
            .pr(ctx.trailing_pad())
            .flex()
            .items_center()
            .gap(ctx.gap())
            .group(ctx.section_row_group(ix))
            .interactive_row(row_style, row_state)
            .child(ctx.section_toggle_slot(ix, collapsed))
            .child(
                ctx.tree_icon_slot(icon_path, ctx.icon_primary, BRANCH_TREE_ICON_PX)
                    .debug_selector(move || format!("sidebar_header_icon_{ix}")),
            )
            .child(ctx.section_title(ix, label, count))
            .child(ctx.section_actions(this, ix, &collapse_key, cx))
            .gitcomet_tooltip(theme, tooltip.clone())
            .on_activate(
                false,
                ctx.header_activation,
                cx.listener(move |this, e: &ClickEvent, _w, cx| {
                    if !e.standard_click() || e.click_count() != 1 {
                        return;
                    }
                    this.activate_section_header(ix, stuck, fold_key.clone(), cx);
                }),
            )
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_popover_at(
                        (PopoverKind::BranchSectionMenu { repo_id, section })
                            .invoked_by(context_menu_invoker_for_right_click.clone()),
                        e.position,
                        window,
                        cx,
                    );
                }),
            )
            .map(|row| ctx.paint_header(row.into_any_element(), row_surface))
            .into_any_element()
    }

    /// Stashes section header, with a spinner while the list loads.
    pub(super) fn sidebar_stash_header_row(
        this: &Self,
        ctx: &SidebarRowContext,
        slot: SidebarRowSlot,
        fold: SectionFold,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let SidebarRowSlot {
            ix,
            stuck,
            row_style,
            row_surface,
        } = slot;
        let fold_key = fold.fold_key();
        let SectionFold {
            collapsed,
            collapse_key,
            count,
        } = fold;
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let show_stash_spinner = this.active_repo().is_some_and(|r| {
            matches!(r.stashes, Loadable::Loading)
                || (!collapsed && matches!(r.stashes, Loadable::NotLoaded))
        });
        let context_menu_invoker: SharedString = format!("stash_section_menu_{}", repo_id.0).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let context_menu_invoker_for_right_click = context_menu_invoker.clone();
        let row_state = components::InteractiveRowState::default().open(context_menu_active);

        div()
            .id(collapse_key.clone())
            .debug_selector(move || format!("stash_section_{ix}"))
            .relative()
            .h(ctx.row_height())
            .w_full()
            .pl(ctx.header_indent_px())
            .pr(ctx.trailing_pad())
            .flex()
            .items_center()
            .gap(ctx.gap())
            .group(ctx.section_row_group(ix))
            .interactive_row(row_style, row_state)
            .child(ctx.section_toggle_slot(ix, collapsed))
            .child(ctx.tree_icon_slot(STASH_ICON_PATH, ctx.icon_primary, BRANCH_TREE_ICON_PX))
            .child(ctx.section_title(ix, "Stashes", count))
            .when(show_stash_spinner, |d| {
                d.child(
                    div()
                        .debug_selector(move || format!("stash_spinner_{}", repo_id.0))
                        .child(ctx.svg_spinner(("stash_spinner", repo_id.0), ctx.icon_muted, 12.0)),
                )
            })
            .child(ctx.section_actions(this, ix, &collapse_key, cx))
            .gitcomet_tooltip(theme, "Stashes (Right-click for actions)".into())
            .on_activate(
                false,
                ctx.header_activation,
                cx.listener(move |this, e: &ClickEvent, _w, cx| {
                    if !e.standard_click() || e.click_count() != 1 {
                        return;
                    }
                    this.activate_section_header(ix, stuck, fold_key.clone(), cx);
                }),
            )
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_popover_at(
                        PopoverKind::StashSectionMenu { repo_id }
                            .invoked_by(context_menu_invoker_for_right_click.clone()),
                        e.position,
                        window,
                        cx,
                    );
                }),
            )
            .map(|row| ctx.paint_header(row.into_any_element(), row_surface))
            .into_any_element()
    }

    /// Tags section header, with a spinner while the list loads.
    pub(super) fn sidebar_tags_header_row(
        this: &Self,
        ctx: &SidebarRowContext,
        slot: SidebarRowSlot,
        fold: SectionFold,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let SidebarRowSlot {
            ix,
            stuck,
            row_style,
            row_surface,
        } = slot;
        let fold_key = fold.fold_key();
        let SectionFold {
            collapsed,
            collapse_key,
            count,
        } = fold;
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let show_tags_spinner = this.active_repo().is_some_and(|r| {
            matches!(r.tags, Loadable::Loading)
                || (!collapsed && matches!(r.tags, Loadable::NotLoaded))
        });
        let context_menu_invoker: SharedString = format!("tags_section_menu_{}", repo_id.0).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let row_state = components::InteractiveRowState::default().open(context_menu_active);

        div()
            .id(collapse_key.clone())
            .debug_selector(move || format!("tags_section_{ix}"))
            .relative()
            .h(ctx.row_height())
            .w_full()
            .pl(ctx.header_indent_px())
            .pr(ctx.trailing_pad())
            .flex()
            .items_center()
            .gap(ctx.gap())
            .group(ctx.section_row_group(ix))
            .interactive_row(row_style, row_state)
            .child(ctx.section_toggle_slot(ix, collapsed))
            .child(ctx.tree_icon_slot("icons/tag.svg", ctx.icon_primary, BRANCH_TREE_ICON_PX))
            .child(ctx.section_title(ix, "Tags", count))
            .when(show_tags_spinner, |d| {
                d.child(
                    div()
                        .debug_selector(move || format!("tags_spinner_{}", repo_id.0))
                        .child(ctx.svg_spinner(("tags_spinner", repo_id.0), ctx.icon_muted, 12.0)),
                )
            })
            .child(ctx.section_actions(this, ix, &collapse_key, cx))
            .gitcomet_tooltip(theme, "Tags (Right-click for actions)".into())
            .on_activate(
                false,
                ctx.header_activation,
                cx.listener(move |this, e: &ClickEvent, _w, cx| {
                    if !e.standard_click() || e.click_count() != 1 {
                        return;
                    }
                    this.activate_section_header(ix, stuck, fold_key.clone(), cx);
                }),
            )
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_popover_at(
                        PopoverKind::TagSectionMenu { repo_id }
                            .invoked_by(context_menu_invoker.clone()),
                        e.position,
                        window,
                        cx,
                    );
                }),
            )
            .map(|row| ctx.paint_header(row.into_any_element(), row_surface))
            .into_any_element()
    }

    /// An extension section's header: a chevron, an icon and a title. A click
    /// folds the section, as on the built-in headers, unless the extension
    /// gave the header an action of its own; the chevron folds it either way.
    /// Stuck to an edge the header always scrolls, as a stuck folder does. The
    /// rail's popover never draws it; a section's rows start below its header
    /// there.
    pub(super) fn sidebar_contribution_header_row(
        this: &Self,
        ctx: &SidebarRowContext,
        slot: SidebarRowSlot,
        section: usize,
        title: SharedString,
        fold: SectionFold,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let SidebarRowSlot {
            ix,
            stuck,
            row_style,
            row_surface,
        } = slot;
        let fold_key = fold.fold_key();
        let SectionFold {
            collapsed,
            collapse_key,
            count,
        } = fold;
        let theme = ctx.theme;
        let toggle_key = fold_key.clone();
        let action = this.contributed_section_header_action(section);
        let tooltip = action.as_ref().map(|action| action.label().clone());
        // Only "Hide"; an extension gives a section no menu entries.
        let menu = this.section_header_menu(
            &CollapsedSidebarSection::Contributed(collapse_key.clone()),
            ctx.repo_id,
        );
        let row_state = components::InteractiveRowState::default().open(menu.as_ref().is_some_and(
            |(invoker, _)| this.active_context_menu_invoker.as_ref() == Some(invoker),
        ));

        div()
            .id(collapse_key.clone())
            .debug_selector(move || format!("sidebar_contribution_header_{section}"))
            .relative()
            .h(ctx.row_height())
            .w_full()
            .pl(ctx.header_indent_px())
            .pr(ctx.trailing_pad())
            .flex()
            .items_center()
            .gap(ctx.gap())
            .group(ctx.section_row_group(ix))
            .interactive_row(row_style, row_state)
            .child(
                ctx.section_toggle_slot(ix, collapsed)
                    .id(("sidebar_section_toggle", ix))
                    .h_full()
                    .on_activate(
                        false,
                        controls::ControlActivation::Nested,
                        cx.listener(move |this, _, _, cx| {
                            this.activate_section_header(ix, stuck, toggle_key.clone(), cx);
                        }),
                    ),
            )
            .child(
                ctx.named_icon_slot(this.contributed_section_icon(section))
                    .debug_selector(move || format!("sidebar_contribution_header_icon_{section}")),
            )
            .child(ctx.section_title(ix, title, count))
            .child(ctx.section_actions(this, ix, &collapse_key, cx))
            .when_some(menu, |row, (invoker, kind)| {
                row.on_pointer_click(
                    MouseButton::Right,
                    cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.open_popover_at(
                            kind.clone().invoked_by(invoker.clone()),
                            e.position,
                            window,
                            cx,
                        );
                    }),
                )
            })
            .on_activate(
                false,
                ctx.header_activation,
                cx.listener(move |this, e: &ClickEvent, _w, cx| {
                    if !e.standard_click() || e.click_count() != 1 {
                        return;
                    }
                    match &action {
                        Some(action) if !stuck => action.invoke(cx),
                        _ => this.activate_section_header(ix, stuck, fold_key.clone(), cx),
                    }
                }),
            )
            .when_some(tooltip, |row, tooltip| row.gitcomet_tooltip(theme, tooltip))
            .map(|row| ctx.paint_header(row.into_any_element(), row_surface))
            .into_any_element()
    }

    /// Worktrees section header, with a spinner while the list loads.
    pub(super) fn sidebar_worktrees_header_row(
        this: &Self,
        ctx: &SidebarRowContext,
        slot: SidebarRowSlot,
        fold: SectionFold,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let SidebarRowSlot {
            ix,
            stuck,
            row_style,
            row_surface,
        } = slot;
        let fold_key = fold.fold_key();
        let SectionFold {
            collapsed,
            collapse_key,
            count,
        } = fold;
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let show_worktrees_spinner = this.active_repo().is_some_and(|r| {
            r.worktrees_in_flight > 0
                || matches!(r.worktrees, Loadable::Loading)
                || (!collapsed && matches!(r.worktrees, Loadable::NotLoaded))
        });
        let context_menu_invoker: SharedString =
            format!("worktrees_section_menu_{}", repo_id.0).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let context_menu_invoker_for_right_click = context_menu_invoker.clone();
        let row_state = components::InteractiveRowState::default().open(context_menu_active);

        div()
            .id(collapse_key.clone())
            .debug_selector(move || format!("worktrees_section_{ix}"))
            .relative()
            .h(ctx.row_height())
            .w_full()
            .pl(ctx.header_indent_px())
            .pr(ctx.trailing_pad())
            .flex()
            .items_center()
            .gap(ctx.gap())
            .group(ctx.section_row_group(ix))
            .interactive_row(row_style, row_state)
            .child(ctx.section_toggle_slot(ix, collapsed))
            .child(ctx.tree_icon_slot(WORKTREE_ICON_PATH, ctx.icon_primary, BRANCH_TREE_ICON_PX))
            .child(ctx.section_title(ix, "Worktrees", count))
            .when(show_worktrees_spinner, |d| {
                d.child(
                    div()
                        .debug_selector(move || format!("worktrees_spinner_{}", repo_id.0))
                        .child(ctx.svg_spinner(
                            ("worktrees_spinner", repo_id.0),
                            ctx.icon_muted,
                            12.0,
                        )),
                )
            })
            .child(ctx.section_actions(this, ix, &collapse_key, cx))
            .gitcomet_tooltip(theme, "Worktrees (Add / Refresh / Open / Remove)".into())
            .on_activate(
                false,
                ctx.header_activation,
                cx.listener(move |this, e: &ClickEvent, _w, cx| {
                    if !e.standard_click() || e.click_count() != 1 {
                        return;
                    }
                    this.activate_section_header(ix, stuck, fold_key.clone(), cx);
                }),
            )
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_popover_at(
                        (PopoverKind::worktree(repo_id, WorktreePopoverKind::SectionMenu))
                            .invoked_by(context_menu_invoker_for_right_click.clone()),
                        e.position,
                        window,
                        cx,
                    );
                }),
            )
            .map(|row| ctx.paint_header(row.into_any_element(), row_surface))
            .into_any_element()
    }

    /// Submodules section header, with a spinner while the list loads.
    pub(super) fn sidebar_submodules_header_row(
        this: &Self,
        ctx: &SidebarRowContext,
        slot: SidebarRowSlot,
        fold: SectionFold,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let SidebarRowSlot {
            ix,
            stuck,
            row_style,
            row_surface,
        } = slot;
        let fold_key = fold.fold_key();
        let SectionFold {
            collapsed,
            collapse_key,
            count,
        } = fold;
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let show_submodules_spinner = this
            .active_repo()
            .is_some_and(|r| matches!(r.submodules, Loadable::Loading));
        let context_menu_invoker: SharedString =
            format!("submodules_section_menu_{}", repo_id.0).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let context_menu_invoker_for_right_click = context_menu_invoker.clone();
        let row_state = components::InteractiveRowState::default().open(context_menu_active);

        div()
            .id(collapse_key.clone())
            .debug_selector(move || format!("submodules_section_{ix}"))
            .relative()
            .h(ctx.row_height())
            .w_full()
            .pl(ctx.header_indent_px())
            .pr(ctx.trailing_pad())
            .flex()
            .items_center()
            .gap(ctx.gap())
            .group(ctx.section_row_group(ix))
            .interactive_row(row_style, row_state)
            .child(ctx.section_toggle_slot(ix, collapsed))
            .child(ctx.tree_icon_slot("icons/box.svg", ctx.icon_primary, BRANCH_TREE_ICON_PX))
            .child(ctx.section_title(ix, "Submodules", count))
            .when(show_submodules_spinner, |d| {
                d.child(
                    div()
                        .debug_selector(move || format!("submodules_spinner_{}", repo_id.0))
                        .child(ctx.svg_spinner(
                            ("submodules_spinner", repo_id.0),
                            ctx.icon_muted,
                            12.0,
                        )),
                )
            })
            .child(ctx.section_actions(this, ix, &collapse_key, cx))
            .gitcomet_tooltip(theme, "Submodules (Add / Update / Open / Remove)".into())
            .on_activate(
                false,
                ctx.header_activation,
                cx.listener(move |this, e: &ClickEvent, _w, cx| {
                    if !e.standard_click() || e.click_count() != 1 {
                        return;
                    }
                    this.activate_section_header(ix, stuck, fold_key.clone(), cx);
                }),
            )
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_popover_at(
                        (PopoverKind::submodule(repo_id, SubmodulePopoverKind::SectionMenu))
                            .invoked_by(context_menu_invoker_for_right_click.clone()),
                        e.position,
                        window,
                        cx,
                    );
                }),
            )
            .map(|row| ctx.paint_header(row.into_any_element(), row_surface))
            .into_any_element()
    }

    /// One remote's folder row in the Remote Branches section.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn sidebar_remote_header_row(
        this: &Self,
        ctx: &SidebarRowContext,
        slot: SidebarRowSlot,
        name: SharedString,
        collapsed: bool,
        collapse_key: SharedString,
        hidden_in_history: bool,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let SidebarRowSlot {
            ix,
            stuck,
            row_style,
            row_surface,
        } = slot;
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let is_collapsed_popover = ctx.is_collapsed_popover;
        let remote_in_history_focus = ctx
            .history_focus
            .contains(&gitcomet_core::domain::HistoryFocus::remote(name.as_ref()));
        let remote_color = if remote_in_history_focus {
            theme.colors.accent.foreground
        } else {
            ctx.branch_tree_color(BranchSection::Remote)
        };
        let remote_name: String = name.as_ref().to_owned();
        let context_menu_invoker: SharedString =
            format!("remote_menu_{}_{}", repo_id.0, remote_name).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let remote_name_for_right_click: String = name.as_ref().to_owned();
        let context_menu_invoker_for_right_click = context_menu_invoker.clone();
        let row_group: SharedString =
            format!("remote_header_row_{}_{}", repo_id.0, remote_name).into();
        let row_state = components::InteractiveRowState::default().open(context_menu_active);
        // The eye toggles the whole remote, like its menu entry. It reads as
        // partly open while only some of the remote's branches are focused.
        let focus_eye = ctx
            .focus_eye_slot(if remote_in_history_focus {
                FocusEyeState::Focused
            } else if ctx.history_focus.iter().any(|target| {
                matches!(
                    target,
                    gitcomet_core::domain::HistoryFocus::RemoteBranch { remote, .. }
                        if remote.as_ref() == name.as_ref()
                )
            }) {
                FocusEyeState::Partly
            } else {
                FocusEyeState::Unfocused
            })
            .map(|eye| {
                let focus_target = gitcomet_core::domain::HistoryFocus::remote(name.as_ref());
                eye.id(("sidebar_focus_eye", ix))
                    .debug_selector(move || format!("sidebar_focus_eye_{ix}"))
                    .gitcomet_tooltip(
                        theme,
                        if remote_in_history_focus {
                            "Stop focus"
                        } else {
                            "Focus"
                        }
                        .into(),
                    )
                    .on_activate(
                        false,
                        controls::ControlActivation::Nested,
                        cx.listener(move |this, _, _, _| {
                            this.store.dispatch(HistoryFilterMsg::ToggleFocus {
                                repo_id,
                                target: focus_target.clone(),
                            });
                        }),
                    )
            });

        div()
            .id(collapse_key.clone())
            .relative()
            .h(ctx.row_height())
            .w_full()
            .pl(ctx.indent_px(0))
            .pr(ctx.trailing_pad())
            .group(row_group.clone())
            .flex()
            .items_center()
            .gap(ctx.gap())
            .interactive_row(row_style, row_state)
            .text_size(theme.ui_text(14.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(remote_color)
            .children(focus_eye)
            .child(if is_collapsed_popover {
                ctx.tree_toggle_slot(Some(collapsed)).into_any_element()
            } else {
                let key = collapse_key.clone();
                ctx.tree_toggle_slot(Some(collapsed))
                    .id(("sidebar_group_toggle", ix))
                    .debug_selector(move || format!("sidebar_group_toggle_{ix}"))
                    .h_full()
                    .on_activate(
                        false,
                        controls::ControlActivation::Nested,
                        cx.listener(move |this, _, _, cx| {
                            if stuck {
                                this.navigate_sidebar_row(ix, cx);
                            } else {
                                this.toggle_active_repo_collapse_key(key.clone(), cx);
                            }
                        }),
                    )
                    .into_any_element()
            })
            .child(ctx.tree_icon_slot(
                crate::view::file_icons::folder_icon(!collapsed),
                remote_color,
                BRANCH_TREE_ICON_PX,
            ))
            .child(
                components::FadingText::new(
                    div()
                        .when(hidden_in_history, |text| text.line_through())
                        .child(name),
                    row_style.resolved_background(row_state),
                )
                .hover_bg(
                    row_group.clone(),
                    row_style.resolved_hover_background(row_state),
                )
                .render(ctx.ui_scale_percent)
                .flex_1(),
            )
            .when(hidden_in_history, |row| {
                row.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .debug_selector(move || format!("sidebar_remote_hidden_in_history_{ix}"))
                        .child(ctx.svg_icon("icons/eye_off.svg", ctx.icon_primary, 14.0)),
                )
                .gitcomet_tooltip(theme, REMOTE_HIDDEN_IN_HISTORY_TOOLTIP.into())
            })
            .on_activate(
                false,
                ctx.header_activation,
                cx.listener(move |this, e: &ClickEvent, _w, cx| {
                    if !e.standard_click() || e.click_count() != 1 {
                        return;
                    }
                    if stuck {
                        this.navigate_sidebar_row(ix, cx);
                    } else {
                        this.toggle_active_repo_collapse_key(collapse_key.clone(), cx);
                    }
                }),
            )
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_popover_at(
                        (PopoverKind::remote(
                            repo_id,
                            RemotePopoverKind::Menu {
                                name: remote_name_for_right_click.clone(),
                            },
                        ))
                        .invoked_by(context_menu_invoker_for_right_click.clone()),
                        e.position,
                        window,
                        cx,
                    );
                }),
            )
            .map(|row| ctx.paint_header(row.into_any_element(), row_surface))
            .into_any_element()
    }

    /// A branch-name folder (`feat/`), in the tree or among the pins.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn sidebar_group_header_row(
        this: &Self,
        ctx: &SidebarRowContext,
        slot: SidebarRowSlot,
        label: SharedString,
        path: SharedString,
        remote: Option<SharedString>,
        section: BranchSection,
        depth: u16,
        collapsed: bool,
        collapse_key: SharedString,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let SidebarRowSlot {
            ix,
            stuck,
            row_style,
            row_surface,
        } = slot;
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let is_collapsed_popover = ctx.is_collapsed_popover;
        let from_pins = ix < ctx.pin_count;
        let pinned_root = from_pins && depth == 0;
        let prefix = if from_pins { "pinned_" } else { "" };
        let row_group: SharedString =
            format!("{prefix}branch_group_row_{}_{}", repo_id.0, ix).into();
        let section_key = match section {
            BranchSection::Local => "local",
            BranchSection::Remote => "remote",
        };
        let context_menu_invoker: SharedString = format!(
            "{prefix}branch_group_menu_{}_{}_{}_{}",
            repo_id.0,
            section_key,
            remote.as_deref().unwrap_or_default(),
            path
        )
        .into();
        let context_menu_invoker: SharedString = if from_pins {
            format!("{context_menu_invoker}_{ix}").into()
        } else {
            context_menu_invoker
        };
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let context_menu_invoker_for_right_click = context_menu_invoker.clone();
        let menu_kind = PopoverKind::BranchGroupMenu {
            repo_id,
            section,
            remote: remote.as_ref().map(|remote| remote.to_string()),
            path: path.to_string(),
        };
        let menu_kind_for_right_click = menu_kind.clone();
        let row_state = components::InteractiveRowState::default().open(context_menu_active);
        // The eye acts on the members the row is showing, like the group's menu:
        // it focuses them all unless every one already is, then unfocuses them.
        let focus_eye = ctx
            .focus_eyes
            .then(|| {
                this.active_repo().map(|repo| {
                    branch_sidebar::group_focus_state(
                        repo,
                        &ctx.filter_query,
                        section,
                        remote.as_deref(),
                        &path,
                    )
                })
            })
            .flatten()
            .filter(|state| state.members > 0)
            .and_then(|state| {
                let eye_state = if state.all_focused() {
                    FocusEyeState::Focused
                } else if state.focused > 0 {
                    FocusEyeState::Partly
                } else {
                    FocusEyeState::Unfocused
                };
                ctx.focus_eye_slot(eye_state)
                    .map(|eye| (eye, state.all_focused()))
            })
            .map(|(eye, all_focused)| {
                let search = ctx.filter_query.clone();
                let remote = remote.as_ref().map(|remote| remote.to_string());
                let path = path.to_string();
                eye.id(("sidebar_focus_eye", ix))
                    .debug_selector(move || format!("{prefix}sidebar_focus_eye_{ix}"))
                    .gitcomet_tooltip(
                        theme,
                        if all_focused {
                            "Stop focusing group"
                        } else {
                            "Focus group"
                        }
                        .into(),
                    )
                    .on_activate(
                        false,
                        controls::ControlActivation::Nested,
                        cx.listener(move |this, _, _, _| {
                            let Some(repo) = this.active_repo() else {
                                return;
                            };
                            // Re-read at click time: the focus may have moved
                            // since this row was painted.
                            let state = branch_sidebar::group_focus_state(
                                repo,
                                &search,
                                section,
                                remote.as_deref(),
                                &path,
                            );
                            let targets = branch_sidebar::group_focus_targets(
                                repo,
                                &search,
                                section,
                                remote.as_deref(),
                                &path,
                            );
                            if !targets.is_empty() {
                                this.store.dispatch(HistoryFilterMsg::FocusRefs {
                                    repo_id,
                                    targets,
                                    focused: !state.all_focused(),
                                });
                            }
                        }),
                    )
            });

        div()
            .id(("branch_group", ix))
            .debug_selector(move || format!("{prefix}branch_group_{ix}"))
            .relative()
            .h(ctx.row_height())
            .w_full()
            .pl(ctx.indent_px(usize::from(depth)))
            .pr(ctx.trailing_pad())
            .group(row_group.clone())
            .flex()
            .items_center()
            .gap(ctx.gap())
            .interactive_row(row_style, row_state)
            .text_size(theme.ui_text(12.0))
            .font_weight(FontWeight::NORMAL)
            .text_color(if from_pins {
                theme.colors.foreground.primary
            } else {
                theme.colors.foreground.secondary
            })
            .children(focus_eye)
            .child(if is_collapsed_popover {
                ctx.tree_toggle_slot(Some(collapsed)).into_any_element()
            } else {
                let key = collapse_key.clone();
                ctx.tree_toggle_slot(Some(collapsed))
                    .id(("sidebar_group_toggle", ix))
                    .debug_selector(move || format!("{prefix}sidebar_group_toggle_{ix}"))
                    .h_full()
                    .on_activate(
                        false,
                        controls::ControlActivation::Nested,
                        cx.listener(move |this, _, _, cx| {
                            if stuck {
                                this.navigate_sidebar_row(ix, cx);
                            } else {
                                this.toggle_active_repo_collapse_key(key.clone(), cx);
                            }
                        }),
                    )
                    .into_any_element()
            })
            .child(
                ctx.tree_icon_slot(
                    if pinned_root {
                        "icons/pin.svg"
                    } else {
                        crate::view::file_icons::folder_icon(!collapsed)
                    },
                    ctx.icon_primary,
                    14.0,
                )
                .when(pinned_root, |icon| {
                    icon.debug_selector(move || format!("sidebar_group_pin_marker_{ix}"))
                }),
            )
            .child(
                components::FadingText::new(
                    filtered_label_element(
                        label,
                        Some(&remote.as_ref().map_or_else(
                            || format!("{path}/"),
                            |remote| format!("{remote}/{path}/"),
                        )),
                        &ctx.filter_query,
                        if from_pins {
                            theme.colors.foreground.primary
                        } else {
                            theme.colors.foreground.secondary
                        },
                        theme.colors.accent.foreground,
                        gpui::rems(0.75).into(),
                        FontWeight::NORMAL,
                        cx,
                    ),
                    row_style.resolved_background(row_state),
                )
                .hover_bg(
                    row_group.clone(),
                    row_style.resolved_hover_background(row_state),
                )
                .render(ctx.ui_scale_percent)
                .flex_1(),
            )
            .on_activate(
                false,
                ctx.header_activation,
                cx.listener(move |this, e: &ClickEvent, _w, cx| {
                    if !e.standard_click() || e.click_count() != 1 {
                        return;
                    }
                    if stuck {
                        this.navigate_sidebar_row(ix, cx);
                    } else {
                        this.toggle_active_repo_collapse_key(collapse_key.clone(), cx);
                    }
                }),
            )
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_popover_at(
                        menu_kind_for_right_click
                            .clone()
                            .invoked_by(context_menu_invoker_for_right_click.clone()),
                        e.position,
                        window,
                        cx,
                    );
                }),
            )
            .map(|row| ctx.paint_header(row.into_any_element(), row_surface))
            .into_any_element()
    }
}
