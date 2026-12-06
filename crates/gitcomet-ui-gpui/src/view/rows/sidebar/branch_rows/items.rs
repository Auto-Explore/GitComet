//! Leaf rows of the stash, worktree and submodule sections.

use super::*;
use gitcomet_core::worktree_merge::WorktreeMergeState;

impl SidebarPaneView {
    /// One stash entry; click reveals its commit, double-click applies it.
    pub(super) fn sidebar_stash_item_row(
        this: &Self,
        ctx: &SidebarRowContext,
        slot: SidebarRowSlot,
        index: usize,
        id: CommitId,
        message: SharedString,
        tooltip: SharedString,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let SidebarRowSlot { row_style, .. } = slot;
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let tooltip = tooltip.clone();
        let stash_message_for_menu = message.as_ref().to_owned();
        let context_menu_invoker: SharedString =
            format!("stash_menu_{}_{}", repo_id.0, index).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let context_menu_invoker_for_right_click = context_menu_invoker.clone();
        let stash_message_for_right_click = stash_message_for_menu.clone();
        let row_group: SharedString = format!("stash_row_{}_{}", repo_id.0, index).into();
        let row_state = components::InteractiveRowState::default().open(context_menu_active);

        let menu_key = gitcomet_extension_api::BuiltinRowKey::Stash(id.clone());
        let patch = ctx.patch_for(gitcomet_extension_api::BuiltinRowKey::Stash(id.clone()));
        let row = div()
            .id(("stash_sidebar_row", index))
            .debug_selector(move || format!("stash_sidebar_row_{index}"))
            .relative()
            .group(row_group.clone())
            .flex()
            .items_center()
            .gap(ctx.gap())
            .pl(ctx.leaf_indent_px())
            .pr(ctx.trailing_pad())
            .h(ctx.item_height(patch))
            .w_full()
            .interactive_row(row_style, row_state)
            .child(ctx.tree_icon_slot(STASH_ICON_PATH, ctx.icon_primary, BRANCH_TREE_ICON_PX))
            .child(
                components::FadingText::new(
                    div()
                        .text_size(theme.ui_text(14.0))
                        .child(filtered_label_element(
                            message.clone(),
                            None,
                            &ctx.filter_query,
                            theme.colors.foreground.primary,
                            theme.colors.accent.foreground,
                            theme.ui_text(14.0).into(),
                            FontWeight::NORMAL,
                            cx,
                        )),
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
                controls::ControlActivation::Composite,
                cx.listener(move |this, e: &ClickEvent, _w, cx| {
                    if !e.standard_click() {
                        return;
                    }
                    if e.click_count() == 1 {
                        this.reveal_ref_commit(repo_id, id.clone(), cx);
                        return;
                    }
                    this.store.dispatch(Msg::ApplyStash { repo_id, index });
                    cx.notify();
                }),
            )
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_popover_at(
                        (PopoverKind::StashMenu {
                            repo_id,
                            index,
                            message: stash_message_for_right_click.clone(),
                        })
                        .invoked_by(context_menu_invoker_for_right_click.clone())
                        .with_extension_items(this.extension_row_menu(menu_key.clone(), cx)),
                        e.position,
                        window,
                        cx,
                    );
                }),
            )
            .when_some(
                ctx.with_extension_tooltip(
                    Some(tooltip.clone()),
                    patch.and_then(|patch| patch.tooltip.as_ref()),
                ),
                |row, tooltip| row.gitcomet_tooltip(theme, tooltip),
            );
        ctx.decorate_item_row(row, patch, format!("stash_detail_{index}"))
            .into_any_element()
    }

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
        if age.is_some() {
            ctx.shows_relative_time();
        }
        let context_menu_invoker: SharedString = format!("tag_menu_{}_{}", repo_id.0, name).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let row_group: SharedString = format!("tag_row_{}_{}", repo_id.0, name).into();
        let row_state = components::InteractiveRowState::default().open(context_menu_active);
        let target_for_click = target.clone();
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
        let patch = ctx.patch_for(gitcomet_extension_api::BuiltinRowKey::Tag(name.to_string()));
        let row = div()
            .id(("tag_sidebar_row", ix))
            .debug_selector(move || format!("tag_sidebar_row_{ix}"))
            .relative()
            .group(row_group.clone())
            .flex()
            .items_center()
            .gap(ctx.gap())
            .pl(ctx.leaf_indent_px())
            .pr(ctx.trailing_pad())
            .h(ctx.item_height(patch))
            .w_full()
            .interactive_row(row_style, row_state)
            .children(focus_eye)
            .child(ctx.tree_icon_slot("icons/tag.svg", ctx.icon_primary, BRANCH_TREE_ICON_PX))
            .child(
                components::FadingText::new(
                    div()
                        .text_size(theme.ui_text(14.0))
                        .text_color(label_color)
                        .child(filtered_label_element(
                            name.clone(),
                            None,
                            &ctx.filter_query,
                            label_color,
                            theme.colors.accent.foreground,
                            theme.ui_text(14.0).into(),
                            FontWeight::NORMAL,
                            cx,
                        )),
                    row_style.resolved_background(row_state),
                )
                .hover_bg(
                    row_group.clone(),
                    row_style.resolved_hover_background(row_state),
                )
                .render(ctx.ui_scale_percent)
                .flex_1(),
            )
            .when_some(age, |row, age| {
                row.child(
                    div()
                        .debug_selector(move || format!("tag_age_{ix}"))
                        .flex_none()
                        .whitespace_nowrap()
                        .text_size(theme.ui_text(12.0))
                        .text_color(theme.colors.foreground.secondary)
                        .child(age),
                )
            })
            .on_activate(
                false,
                controls::ControlActivation::Composite,
                cx.listener(move |this, e: &ClickEvent, _w, cx| {
                    if !e.standard_click() || e.click_count() != 1 {
                        return;
                    }
                    this.reveal_ref_commit(repo_id, target_for_click.clone(), cx);
                }),
            )
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_popover_at(
                        (PopoverKind::TagMenu {
                            repo_id,
                            commit_id: target.clone(),
                            name: Some(name.to_string()),
                        })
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
            );
        ctx.decorate_item_row(row, patch, format!("tag_detail_{ix}"))
            .into_any_element()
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
        let branch = branch.clone();
        let path_for_open = path.clone();
        let path_for_menu = path.clone();
        let branch_for_menu = branch.as_ref().map(|name| name.to_string());
        let (name, path_label) = worktree_name_and_location(&path);
        let listed = this.listed_worktree(&path);
        let menu_key = gitcomet_extension_api::BuiltinRowKey::Worktree(path.clone());
        let patch = ctx
            .patch_for(gitcomet_extension_api::BuiltinRowKey::Worktree(
                path.clone(),
            ))
            .cloned();
        // Like a branch row, selected while the history's selected commit is
        // this worktree's head.
        let selected = listed
            .and_then(|worktree| worktree.head.as_ref())
            .is_some_and(|head| ctx.selected_commit.as_ref() == Some(head));
        let activity: SharedString = listed
            .and_then(|worktree| worktree.last_activity)
            .map(|at| {
                let secs = at
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |since| since.as_secs() as i64);
                date_time::format_relative_time(secs, ctx.now).into()
            })
            .unwrap_or_default();
        let has_activity = !activity.is_empty();
        if has_activity {
            ctx.shows_relative_time();
        }
        // An extension's merge state stands in for the host's word and its tooltip.
        let extension_merge = patch.as_ref().and_then(|patch| patch.merge.as_ref());
        let merge = this
            .listed_worktree_merge(&path)
            .filter(|_| extension_merge.is_none());
        let merge_label = merge.and_then(worktree_merge_label);
        let merge_sentence = merge.and_then(worktree_merge_sentence);
        let context_menu_invoker: SharedString =
            format!("worktree_menu_{}_{}", repo_id.0, path.display()).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let open_worktree_repo = this.open_repo_for_workdir(&path);
        let worktree_tab_open = open_worktree_repo.is_some();
        let branch_badge_label =
            worktree_branch_badge_label(branch.as_ref(), detached, open_worktree_repo);
        // The badge names a branch, so it opens that branch's menu.
        let badge_branch = branch.clone().filter(|_| !detached);
        let branch_menu_invoker: SharedString =
            format!("worktree_branch_menu_{}_{}", repo_id.0, path.display()).into();
        let branch_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&branch_menu_invoker);
        let branch_badge_colors = worktree_badge_colors(
            ctx.worktree_badge_palette,
            worktree_tab_open,
            context_menu_active || branch_menu_active,
        );
        let context_menu_invoker_for_right_click = context_menu_invoker.clone();
        let row_group: SharedString = format!("worktree_row_{}_{}", repo_id.0, ix).into();
        let row_debug_selector = row_group.as_ref().to_owned();
        let active_background = with_alpha(
            theme.colors.accent.foreground,
            if theme.is_dark { 0.18 } else { 0.12 },
        );
        let row_state = components::InteractiveRowState::default()
            .selected(
                is_active || selected,
                if selected {
                    selected_branch_row_bg(theme)
                } else {
                    active_background
                },
            )
            .open(context_menu_active);
        let name_color = if selected {
            selected_branch_label_color(theme)
        } else {
            theme.colors.foreground.primary
        };

        let name_line = div()
            .min_w(px(0.0))
            .text_size(theme.ui_text(14.0))
            .flex()
            .items_center()
            .overflow_hidden()
            .gap(ctx.px(5.0))
            .child(
                div()
                    .debug_selector(move || format!("worktree_path_label_{ix}"))
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .child(
                        components::TruncatedText::new(name.clone(), theme.ui_text(14.0))
                            .id(("worktree_path_text", ix))
                            .highlights(search_label_highlights(
                                &ctx.filter_query,
                                &name,
                                theme.colors.accent.foreground,
                            ))
                            // Set the color explicitly: TruncatedText
                            // resolves an unset color from the ambient text
                            // style inside a deferred measure closure, which
                            // doesn't see ancestor `text_color` — so in the
                            // collapsed popover it would render near-black.
                            .text_color(name_color)
                            .render(cx),
                    ),
            )
            .when_some(branch_badge_label.clone(), |row, badge_label| {
                row.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(ctx.px(3.0))
                        .px(ctx.px(6.0))
                        .h(worktree_badge_height(
                            ui_scale::UiScale::from_percent(ctx.ui_scale_percent)
                                .with_appearance(theme.metrics),
                        ))
                        // Same control radius as the branch
                        // rows' worktree badge; the two are
                        // the same chip in two lists.
                        .rounded(px(theme.radii.control))
                        .border_1()
                        .border_color(branch_badge_colors.border)
                        .bg(branch_badge_colors.bg)
                        .text_size(theme.ui_text(11.0))
                        .text_color(branch_badge_colors.text)
                        .id(("worktree_branch_badge", ix))
                        .debug_selector(move || format!("worktree_branch_badge_{ix}"))
                        .max_w_1_2()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .child(ctx.svg_icon("icons/git_branch.svg", branch_badge_colors.icon, 9.0))
                        .child(
                            div()
                                .debug_selector(move || format!("worktree_branch_badge_label_{ix}"))
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .child(
                                    components::TruncatedText::new(
                                        badge_label.clone(),
                                        theme.ui_text(11.0),
                                    )
                                    .id(("worktree_branch_badge_text", ix))
                                    .highlights(search_label_highlights(
                                        &ctx.filter_query,
                                        &badge_label,
                                        theme.colors.accent.foreground,
                                    ))
                                    // Explicit color: TruncatedText resolves an
                                    // unset color from the ambient text style in
                                    // a deferred measure closure that misses the
                                    // pill's `.text_color`, rendering near-black
                                    // in the collapsed popover.
                                    .text_color(branch_badge_colors.text)
                                    .full_text_tooltip(this.tooltip_host.clone())
                                    .render(cx),
                                ),
                        )
                        .when_some(badge_branch, |badge, branch| {
                            badge.on_pointer_click(
                                MouseButton::Right,
                                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.open_popover_at(
                                        (PopoverKind::BranchMenu {
                                            repo_id,
                                            target: BranchMenuTarget::local(branch.as_ref()),
                                        })
                                        .invoked_by(branch_menu_invoker.clone()),
                                        e.position,
                                        window,
                                        cx,
                                    );
                                }),
                            )
                        }),
                )
            });
        let name_line = match &patch {
            Some(patch) => name_line.children(
                ctx.trailing_spans(&patch.trailing, format!("worktree_extension_spans_{ix}")),
            ),
            None => name_line,
        };
        // The row's extra height is this line's; the default line height overflows it.
        let detail_height = sidebar_detail_line_height(ctx.ui_scale_percent);
        let full_path = crate::view::path_display::home_relative_display(&path);
        let detail_line = div()
            .id(("worktree_detail", ix))
            .debug_selector(move || format!("worktree_detail_{ix}"))
            // The whole path, since this line leaves out the folder's own name.
            .gitcomet_tooltip(theme, full_path)
            .h(detail_height)
            .line_height(detail_height)
            .min_w(px(0.0))
            .flex()
            .items_center()
            .gap(ctx.gap())
            .text_size(theme.ui_text(12.0))
            .text_color(theme.colors.foreground.secondary)
            .child(
                div()
                    .debug_selector(move || format!("worktree_path_detail_{ix}"))
                    .flex_1()
                    .min_w(ctx.px(WORKTREE_PATH_MIN_W_PX))
                    .overflow_hidden()
                    .child(
                        components::TruncatedText::path(path_label.clone(), theme.ui_text(12.0))
                            .id(("worktree_path_detail_text", ix))
                            .highlights(search_label_highlights(
                                &ctx.filter_query,
                                &path_label,
                                theme.colors.accent.foreground,
                            ))
                            // Explicit: TruncatedText's deferred measure misses ancestor colours.
                            .text_color(theme.colors.foreground.secondary)
                            .render(cx),
                    ),
            )
            .child(
                div()
                    .debug_selector(move || format!("worktree_activity_{ix}"))
                    .flex_none()
                    .whitespace_nowrap()
                    .child(activity),
            )
            // Truncates before the path gives up its minimum.
            .when(extension_merge.is_some() || merge_label.is_some(), |line| {
                line.child(
                    div()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .gap(ctx.gap())
                        .when(has_activity, |slot| {
                            slot.child(div().flex_none().child("·"))
                        })
                        .map(|slot| match extension_merge {
                            Some(merge) => slot.child(
                                div()
                                    .debug_selector(move || {
                                        format!("worktree_extension_merge_{ix}")
                                    })
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .gap(ctx.gap())
                                    .children(ctx.spans(
                                        &merge.spans,
                                        &format!("worktree_extension_merge_{ix}"),
                                    )),
                            ),
                            None => slot.when_some(merge_label, |slot, label| {
                                slot.child(
                                    div()
                                        .id(("worktree_merge", ix))
                                        .debug_selector(move || format!("worktree_merge_{ix}"))
                                        .when_some(merge_sentence, |word, sentence| {
                                            word.gitcomet_tooltip(theme, sentence)
                                        })
                                        .min_w(px(0.0))
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(label),
                                )
                            }),
                        }),
                )
            })
            // An extension's detail follows the merge state.
            .when_some(
                patch.as_ref().and_then(|patch| patch.detail.as_ref()),
                |line, detail| {
                    line.child(
                        div()
                            .debug_selector(move || format!("worktree_extension_detail_{ix}"))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(ctx.gap())
                            .children(
                                ctx.spans(
                                    &detail.spans,
                                    &format!("worktree_extension_detail_{ix}"),
                                ),
                            ),
                    )
                },
            );

        div()
            .id(("worktree_item", ix))
            .debug_selector(move || row_debug_selector.clone())
            .relative()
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
            .when_some(
                ctx.with_extension_tooltip(
                    None,
                    patch.as_ref().and_then(|patch| patch.tooltip.as_ref()),
                ),
                |row, tooltip| row.gitcomet_tooltip(theme, tooltip),
            )
            // One icon centred on both lines.
            .child(
                ctx.tree_icon_slot(WORKTREE_ICON_PATH, ctx.icon_primary, BRANCH_TREE_ICON_PX)
                    .debug_selector(move || format!("worktree_icon_{ix}")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .child(name_line)
                    .child(detail_line),
            )
            .on_activate(
                false,
                controls::ControlActivation::Composite,
                cx.listener(move |this, e: &ClickEvent, window, cx| {
                    if !e.standard_click() {
                        return;
                    }
                    if e.click_count() >= 2 {
                        crate::app::open_repository_from_view(
                            cx,
                            window.window_handle().window_id(),
                            path_for_open.clone(),
                        );
                        cx.notify();
                        return;
                    }
                    // Single click mirrors a branch row: scroll the log
                    // to this worktree and select its row, without
                    // leaving the tab.
                    this.reveal_worktree_in_history(repo_id, path_for_open.clone(), is_active, cx);
                    cx.notify();
                }),
            )
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_popover_at(
                        (PopoverKind::worktree(
                            repo_id,
                            WorktreePopoverKind::Menu {
                                path: path_for_menu.clone(),
                                branch: branch_for_menu.clone(),
                            },
                        ))
                        .invoked_by(context_menu_invoker_for_right_click.clone())
                        .with_extension_items(this.extension_row_menu(menu_key.clone(), cx)),
                        e.position,
                        window,
                        cx,
                    );
                }),
            )
            .into_any_element()
    }

    /// The submodules placeholder, with a Load button when loading is deferred.
    pub(super) fn sidebar_submodule_placeholder_row(
        ctx: &SidebarRowContext,
        ix: usize,
        message: SharedString,
        can_load: bool,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let inner = div()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .line_clamp(1)
                    .whitespace_nowrap()
                    .child(message),
            )
            .when(can_load, |row| {
                row.child(
                    components::Button::new(
                        format!("submodule_placeholder_load_{}", repo_id.0),
                        "Load",
                    )
                    .borderless()
                    .on_click(theme, cx, move |this, _e, _window, _cx| {
                        this.store.dispatch(Msg::LoadSubmodules { repo_id });
                    }),
                )
            });
        ctx.placeholder_card("submodule_placeholder", ix, inner)
            .into_any_element()
    }

    /// One submodule with its status pill; double-click opens it.
    pub(super) fn sidebar_submodule_item_row(
        this: &Self,
        ctx: &SidebarRowContext,
        slot: SidebarRowSlot,
        path: std::path::PathBuf,
        status: SubmoduleStatus,
        recorded_head: CommitId,
        checked_out_head: Option<CommitId>,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let SidebarRowSlot { ix, row_style, .. } = slot;
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let path_for_open = path.clone();
        let path_for_menu = path.clone();
        let repo_workdir_for_open = ctx.repo_workdir.clone();
        let path_label = this.cached_path_display(&path);
        let (icon_color, badge_label, can_open, tooltip) = {
            let badge_label = match status {
                SubmoduleStatus::NotInitialized => Some("Not loaded"),
                SubmoduleStatus::HeadMismatch => Some("Head mismatch"),
                SubmoduleStatus::MergeConflict => Some("Conflict"),
                SubmoduleStatus::MissingMapping => Some("Missing mapping"),
                SubmoduleStatus::Unknown(_) => Some("Unknown"),
                SubmoduleStatus::UpToDate => None,
            };
            let icon_color = match status {
                SubmoduleStatus::NotInitialized => with_alpha(
                    theme.colors.foreground.secondary,
                    if theme.is_dark { 0.78 } else { 0.92 },
                ),
                SubmoduleStatus::HeadMismatch => theme.colors.status.warning.foreground,
                SubmoduleStatus::MergeConflict | SubmoduleStatus::MissingMapping => {
                    theme.colors.status.danger.foreground
                }
                SubmoduleStatus::UpToDate | SubmoduleStatus::Unknown(_) => ctx.icon_primary,
            };
            let can_open = !matches!(
                status,
                SubmoduleStatus::NotInitialized
                    | SubmoduleStatus::MergeConflict
                    | SubmoduleStatus::MissingMapping
            );
            let checked_out = checked_out_head
                .as_ref()
                .map(|head| head.as_ref())
                .unwrap_or("not loaded");
            let tooltip: SharedString = format!(
                "{}\nRecorded: {}\nChecked out: {}",
                path.display(),
                recorded_head.as_ref(),
                checked_out,
            )
            .into();
            (icon_color, badge_label, can_open, tooltip)
        };
        let context_menu_invoker: SharedString =
            format!("submodule_menu_{}_{}", repo_id.0, path.display()).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let context_menu_invoker_for_right_click = context_menu_invoker.clone();
        let row_state = components::InteractiveRowState::default().open(context_menu_active);

        let menu_key = gitcomet_extension_api::BuiltinRowKey::Submodule(path.clone());
        let patch = ctx.patch_for(gitcomet_extension_api::BuiltinRowKey::Submodule(
            path.clone(),
        ));
        let row = div()
            .id(("submodule_item", ix))
            .relative()
            .h(ctx.item_height(patch))
            .w_full()
            .flex()
            .items_center()
            .gap(ctx.gap())
            .pl(ctx.leaf_indent_px())
            .pr(ctx.trailing_pad())
            .interactive_row(row_style, row_state)
            .child(ctx.tree_icon_slot("icons/box.svg", icon_color, BRANCH_TREE_ICON_PX))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(theme.ui_text(14.0))
                    .line_clamp(1)
                    .whitespace_nowrap()
                    .debug_selector(move || format!("submodule_label_{ix}"))
                    // The folders recede; the submodule's own folder keeps the
                    // primary colour. The row's tooltip leads with the whole
                    // path.
                    .child(
                        components::TruncatedText::path(path_label.clone(), theme.ui_text(14.0))
                            .highlights(search_label_highlights(
                                &ctx.filter_query,
                                &path_label,
                                theme.colors.accent.foreground,
                            ))
                            .text_color(theme.colors.foreground.secondary)
                            .path_leaf_color(theme.colors.foreground.primary)
                            .render(cx),
                    ),
            )
            .when_some(badge_label, |row, badge_label| {
                row.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(ctx.px(3.0))
                        .px(ctx.px(4.0))
                        .py(ctx.px(0.0))
                        .rounded(px(theme.radii.pill))
                        .border_1()
                        .border_color(if context_menu_active {
                            theme.colors.stroke.default
                        } else {
                            with_alpha(
                                theme.colors.foreground.secondary,
                                if theme.is_dark { 0.32 } else { 0.24 },
                            )
                        })
                        .bg(with_alpha(
                            theme.colors.surface.panel,
                            if theme.is_dark { 0.9 } else { 0.7 },
                        ))
                        .text_size(theme.ui_text(11.0))
                        .text_color(theme.colors.foreground.secondary)
                        .child(badge_label),
                )
            })
            .on_activate(
                false,
                controls::ControlActivation::Composite,
                cx.listener(move |_this, e: &ClickEvent, window, cx| {
                    if !e.standard_click() || e.click_count() < 2 {
                        return;
                    }
                    if !can_open {
                        return;
                    }
                    let Some(base) = repo_workdir_for_open.clone() else {
                        return;
                    };
                    crate::app::open_repository_from_view(
                        cx,
                        window.window_handle().window_id(),
                        base.join(&path_for_open),
                    );
                    cx.notify();
                }),
            )
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_popover_at(
                        (PopoverKind::submodule(
                            repo_id,
                            SubmodulePopoverKind::Menu {
                                path: path_for_menu.clone(),
                            },
                        ))
                        .invoked_by(context_menu_invoker_for_right_click.clone())
                        .with_extension_items(this.extension_row_menu(menu_key.clone(), cx)),
                        e.position,
                        window,
                        cx,
                    );
                }),
            )
            .when_some(
                ctx.with_extension_tooltip(
                    Some(tooltip.clone()),
                    patch.and_then(|patch| patch.tooltip.as_ref()),
                ),
                |row, tooltip| row.gitcomet_tooltip(theme, tooltip),
            );
        ctx.decorate_item_row(row, patch, format!("submodule_detail_{ix}"))
            .into_any_element()
    }
}

/// Line 2 keeps this much path however crowded the rest is.
const WORKTREE_PATH_MIN_W_PX: f32 = 56.0;

/// Line 2's word for a state; the base and an unknown state show none.
fn worktree_merge_label(state: &WorktreeMergeState) -> Option<SharedString> {
    match state {
        WorktreeMergeState::NothingToMerge => Some("no new commits".into()),
        WorktreeMergeState::MergedViaMergeCommit { .. } => Some("merged".into()),
        WorktreeMergeState::NotMerged => Some("not merged".into()),
        WorktreeMergeState::Base | WorktreeMergeState::Unknown(_) => None,
    }
}

/// The tooltip's sentence; like line 2, an unknown state says nothing.
fn worktree_merge_sentence(state: &WorktreeMergeState) -> Option<SharedString> {
    match state {
        WorktreeMergeState::Base => Some("On the base branch.".into()),
        WorktreeMergeState::NothingToMerge => Some("No commits of its own to merge.".into()),
        WorktreeMergeState::MergedViaMergeCommit { into } => {
            Some(format!("Merged into {into} by a merge commit.").into())
        }
        WorktreeMergeState::NotMerged => {
            Some("Has commits not merged into the base branch.".into())
        }
        WorktreeMergeState::Unknown(_) => None,
    }
}
