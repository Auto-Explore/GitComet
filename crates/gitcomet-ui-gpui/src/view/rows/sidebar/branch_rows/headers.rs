//! Header rows of the branch sidebar: the section headers (branches,
//! stashes, worktrees, submodules) and the remote and group folders.

use super::*;
use gitcomet_state::history_filter::HistoryFilterMsg;

const REMOTE_HIDDEN_IN_HISTORY_TOOLTIP: &str =
    "Hidden from the history graph (right-click to show it again)";

impl SidebarRowContext {
    fn folder_label(&self, ix: usize, label: impl IntoElement, count: usize) -> gpui::Div {
        div()
            .flex()
            .items_center()
            .gap(self.px(7.0))
            .child(
                div()
                    .debug_selector(move || format!("sidebar_folder_label_{ix}"))
                    .child(label),
            )
            .child(
                div()
                    .debug_selector(move || format!("sidebar_folder_count_{ix}"))
                    .text_size(self.theme.ui_text(12.5))
                    .text_color(self.theme.colors.sidebar.muted)
                    .child(count.to_string()),
            )
    }
}

impl SidebarPaneView {
    pub(in crate::view) fn activate_section_header(
        &mut self,
        key: &SharedString,
        collapsed: bool,
        stuck: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if collapsed || !stuck {
            self.set_active_repo_collapse_key(
                branch_sidebar::section_fold_storage_key(key).into(),
                !collapsed,
                cx,
            );
        }
        if collapsed || stuck {
            self.navigate_sidebar_header(key.clone(), cx);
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
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let label: SharedString = match section {
            BranchSection::Local => "Local Branches".into(),
            BranchSection::Remote => "Remote Branches".into(),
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

        ctx.section_row(ix, fold.collapse_key.clone())
            .interactive_row(row_style, row_state)
            .child(ctx.section_title(ix, label, &fold))
            .child(ctx.section_actions(this, ix, &fold.collapse_key, cx))
            .gitcomet_tooltip(theme, tooltip.clone())
            .on_activate(
                false,
                controls::ControlActivation::Composite,
                cx.listener(move |this, e: &ClickEvent, _w, cx| {
                    if !e.standard_click() || e.click_count() != 1 {
                        return;
                    }
                    this.activate_section_header(&fold.collapse_key, fold.collapsed, stuck, cx);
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
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let show_stash_spinner = this.active_repo().is_some_and(|r| {
            matches!(r.stashes, Loadable::Loading)
                || (!fold.collapsed && matches!(r.stashes, Loadable::NotLoaded))
        });
        let context_menu_invoker: SharedString = format!("stash_section_menu_{}", repo_id.0).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let context_menu_invoker_for_right_click = context_menu_invoker.clone();
        let row_state = components::InteractiveRowState::default().open(context_menu_active);

        ctx.section_row(ix, fold.collapse_key.clone())
            .debug_selector(move || format!("stash_section_{ix}"))
            .interactive_row(row_style, row_state)
            .child(ctx.section_title(ix, "Stashes", &fold))
            .when(show_stash_spinner, |d| {
                d.child(
                    div()
                        .debug_selector(move || format!("stash_spinner_{}", repo_id.0))
                        .child(ctx.svg_spinner(("stash_spinner", repo_id.0), ctx.icon_muted, 12.0)),
                )
            })
            .child(ctx.section_actions(this, ix, &fold.collapse_key, cx))
            .gitcomet_tooltip(theme, "Stashes (Right-click for actions)".into())
            .on_activate(
                false,
                controls::ControlActivation::Composite,
                cx.listener(move |this, e: &ClickEvent, _w, cx| {
                    if !e.standard_click() || e.click_count() != 1 {
                        return;
                    }
                    this.activate_section_header(&fold.collapse_key, fold.collapsed, stuck, cx);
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
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let show_tags_spinner = this.active_repo().is_some_and(|r| {
            matches!(r.tags, Loadable::Loading)
                || (!fold.collapsed && matches!(r.tags, Loadable::NotLoaded))
        });
        let context_menu_invoker: SharedString = format!("tags_section_menu_{}", repo_id.0).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let row_state = components::InteractiveRowState::default().open(context_menu_active);

        ctx.section_row(ix, fold.collapse_key.clone())
            .debug_selector(move || format!("tags_section_{ix}"))
            .interactive_row(row_style, row_state)
            .child(ctx.section_title(ix, "Tags", &fold))
            .when(show_tags_spinner, |d| {
                d.child(
                    div()
                        .debug_selector(move || format!("tags_spinner_{}", repo_id.0))
                        .child(ctx.svg_spinner(("tags_spinner", repo_id.0), ctx.icon_muted, 12.0)),
                )
            })
            .child(ctx.section_actions(this, ix, &fold.collapse_key, cx))
            .gitcomet_tooltip(theme, "Tags (Right-click for actions)".into())
            .on_activate(
                false,
                controls::ControlActivation::Composite,
                cx.listener(move |this, e: &ClickEvent, _w, cx| {
                    if !e.standard_click() || e.click_count() != 1 {
                        return;
                    }
                    this.activate_section_header(&fold.collapse_key, fold.collapsed, stuck, cx);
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

    /// An extension section's header has the same layout as built-in sections. A click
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
        let theme = ctx.theme;
        let toggle = fold.clone();
        let action = this.contributed_section_header_action(section);
        let tooltip = action.as_ref().map(|action| action.label().clone());
        // Only "Hide"; an extension gives a section no menu entries.
        let menu = this.section_header_menu(
            &CollapsedSidebarSection::Contributed(fold.collapse_key.clone()),
            ctx.repo_id,
        );
        let row_state = components::InteractiveRowState::default().open(menu.as_ref().is_some_and(
            |(invoker, _)| this.active_context_menu_invoker.as_ref() == Some(invoker),
        ));

        ctx.section_row(ix, fold.collapse_key.clone())
            .debug_selector(move || format!("sidebar_contribution_header_{section}"))
            .interactive_row(row_style, row_state)
            .child(
                ctx.section_label(ix, title, fold.count).child(
                    div()
                        .id(("sidebar_section_toggle", ix))
                        .flex_none()
                        .h_full()
                        .flex()
                        .items_center()
                        .child(ctx.section_toggle_slot(ix, fold.collapsed))
                        .on_activate(
                            false,
                            controls::ControlActivation::Nested,
                            cx.listener(move |this, _, _, cx| {
                                this.activate_section_header(
                                    &toggle.collapse_key,
                                    toggle.collapsed,
                                    stuck,
                                    cx,
                                );
                            }),
                        ),
                ),
            )
            .child(ctx.section_actions(this, ix, &fold.collapse_key, cx))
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
                controls::ControlActivation::Composite,
                cx.listener(move |this, e: &ClickEvent, _w, cx| {
                    if !e.standard_click() || e.click_count() != 1 {
                        return;
                    }
                    match &action {
                        Some(action) if !stuck && !fold.collapsed => action.invoke(cx),
                        _ => this.activate_section_header(
                            &fold.collapse_key,
                            fold.collapsed,
                            stuck,
                            cx,
                        ),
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
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let scale = ui_scale::UiScale::current(cx);
        let button_size = components::in_row_control_height(scale);
        let compact = this.sidebar_width(cx) <= scale.px(components::SIDEBAR_COMPACT_WIDTH_PX);
        let show_worktrees_spinner = this.active_repo().is_some_and(|r| {
            r.worktrees_in_flight > 0
                || matches!(r.worktrees, Loadable::Loading)
                || (!fold.collapsed && matches!(r.worktrees, Loadable::NotLoaded))
        });
        let context_menu_invoker: SharedString =
            format!("worktrees_section_menu_{}", repo_id.0).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let context_menu_invoker_for_right_click = context_menu_invoker.clone();
        let row_state = components::InteractiveRowState::default().open(context_menu_active);

        ctx.section_row(ix, fold.collapse_key.clone())
            .debug_selector(move || format!("worktrees_section_{ix}"))
            .interactive_row(row_style, row_state)
            .child(ctx.section_title(ix, "Worktrees", &fold))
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
            .child(ctx.section_actions(this, ix, &fold.collapse_key, cx))
            .child(this.worktree_sort_button(theme, button_size, cx))
            .when(!compact, |row| {
                row.child(
                    components::Button::new("sidebar_add_worktree", "")
                        .square(button_size)
                        .borderless()
                        .start_slot(ctx.svg_icon(
                            "icons/plus.svg",
                            theme.colors.sidebar.secondary,
                            15.0,
                        ))
                        .on_click(
                            theme,
                            cx,
                            move |this: &mut SidebarPaneView, e, window, cx| {
                                cx.stop_propagation();
                                this.open_popover_at(
                                    PopoverKind::worktree(repo_id, WorktreePopoverKind::AddPrompt),
                                    e.position(),
                                    window,
                                    cx,
                                );
                            },
                        )
                        .gitcomet_tooltip(theme, "Add worktree".into()),
                )
            })
            .gitcomet_tooltip(
                theme,
                "Worktrees (Sort / Add / Refresh / Open / Remove)".into(),
            )
            .on_activate(
                false,
                controls::ControlActivation::Composite,
                cx.listener(move |this, e: &ClickEvent, _w, cx| {
                    if !e.standard_click() || e.click_count() != 1 {
                        return;
                    }
                    this.activate_section_header(&fold.collapse_key, fold.collapsed, stuck, cx);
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

        ctx.section_row(ix, fold.collapse_key.clone())
            .debug_selector(move || format!("submodules_section_{ix}"))
            .interactive_row(row_style, row_state)
            .child(ctx.section_title(ix, "Submodules", &fold))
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
            .child(ctx.section_actions(this, ix, &fold.collapse_key, cx))
            .gitcomet_tooltip(theme, "Submodules (Add / Update / Open / Remove)".into())
            .on_activate(
                false,
                controls::ControlActivation::Composite,
                cx.listener(move |this, e: &ClickEvent, _w, cx| {
                    if !e.standard_click() || e.click_count() != 1 {
                        return;
                    }
                    this.activate_section_header(&fold.collapse_key, fold.collapsed, stuck, cx);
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
        count: usize,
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
            theme.colors.sidebar.accent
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
            .gap(ctx.part_gap())
            .interactive_row(row_style, row_state)
            .text_size(theme.ui_text(13.5))
            .font_weight(FontWeight::NORMAL)
            .text_color(remote_color)
            .children(focus_eye)
            .child(if is_collapsed_popover {
                ctx.header_chevron_slot(collapsed).into_any_element()
            } else {
                let key = collapse_key.clone();
                ctx.header_chevron_slot(collapsed)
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
            .child(
                components::FadingText::new(
                    ctx.folder_label(
                        ix,
                        div()
                            .when(hidden_in_history, |text| text.line_through())
                            .child(name),
                        count,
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
                controls::ControlActivation::Composite,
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
        count: usize,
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
            collapsed,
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

        let lead = ctx.header_chevron_slot(collapsed);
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
            .gap(ctx.part_gap())
            .interactive_row(row_style, row_state)
            .text_size(theme.ui_text(13.5))
            .font_weight(FontWeight::NORMAL)
            .text_color(if from_pins {
                theme.colors.sidebar.foreground
            } else {
                theme.colors.sidebar.secondary
            })
            .children(focus_eye)
            .child(if is_collapsed_popover {
                lead.into_any_element()
            } else {
                let key = collapse_key.clone();
                lead.id(("sidebar_group_toggle", ix))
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
                components::FadingText::new(
                    ctx.folder_label(
                        ix,
                        filtered_label_element(
                            label,
                            Some(&remote.as_ref().map_or_else(
                                || format!("{path}/"),
                                |remote| format!("{remote}/{path}/"),
                            )),
                            &ctx.filter_query,
                            if from_pins {
                                theme.colors.sidebar.foreground
                            } else {
                                theme.colors.sidebar.secondary
                            },
                            theme.colors.sidebar.accent,
                            theme.ui_text(13.5).into(),
                            FontWeight::NORMAL,
                            cx,
                        ),
                        count,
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
            .when(pinned_root, |row| {
                row.child(
                    ctx.tree_icon_slot("icons/pin.svg", ctx.icon_primary, 13.0)
                        .debug_selector(move || format!("sidebar_group_pin_marker_{ix}")),
                )
            })
            .on_activate(
                false,
                controls::ControlActivation::Composite,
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
