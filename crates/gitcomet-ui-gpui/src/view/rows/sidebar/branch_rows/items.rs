//! Leaf rows of the stash, worktree and submodule sections.

use super::*;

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

    /// A worktree's uncommitted changes as (added, modified, deleted): the
    /// repository's own status for the worktree this tab is in, the per-worktree
    /// scan for a linked one. `None` while they are unknown.
    pub(in crate::view) fn worktree_change_counts(
        &self,
        path: &std::path::Path,
    ) -> Option<(usize, usize, usize)> {
        let repo = self.active_repo()?;
        if path == repo.spec.workdir {
            let count = |entries: Option<&[gitcomet_core::domain::FileStatus]>| {
                entries.map_or((0, 0, 0), gitcomet_core::domain::count_file_statuses)
            };
            if repo.worktree_status_entries().is_none() && repo.staged_status_entries().is_none() {
                return None;
            }
            let (unstaged, staged) = (
                count(repo.worktree_status_entries()),
                count(repo.staged_status_entries()),
            );
            return Some((
                unstaged.0 + staged.0,
                unstaged.1 + staged.1,
                unstaged.2 + staged.2,
            ));
        }
        repo.worktree_dirty
            .ready()?
            .iter()
            .find(|summary| summary.path == path)
            .map(|summary| (summary.added, summary.modified, summary.deleted))
    }

    fn worktree_dirty_counts(
        &self,
        ctx: &SidebarRowContext,
        ix: usize,
        path: &std::path::Path,
    ) -> Option<AnyElement> {
        let (added, modified, deleted) = self.worktree_change_counts(path)?;
        let theme = ctx.theme;
        let counts = [
            (
                "icons/pencil.svg",
                theme.colors.status.warning.foreground,
                modified,
            ),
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
        if counts.iter().all(|(_, _, count)| *count == 0) {
            return None;
        }
        Some(
            div()
                .debug_selector(move || format!("worktree_dirty_counts_{ix}"))
                .flex_none()
                .flex()
                .items_center()
                .gap(ctx.px(6.0))
                .children(counts.into_iter().filter(|(_, _, count)| *count > 0).map(
                    |(icon, color, count)| {
                        div()
                            .flex()
                            .items_center()
                            .gap(ctx.px(2.0))
                            .child(ctx.svg_icon(icon, color, 11.0))
                            .child(count.to_string())
                    },
                ))
                .into_any_element(),
        )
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
        let missing = listed.is_some_and(|worktree| worktree.missing);
        let menu_key = gitcomet_extension_api::BuiltinRowKey::Worktree(path.clone());
        let patch = ctx
            .patch_for(gitcomet_extension_api::BuiltinRowKey::Worktree(
                path.clone(),
            ))
            .cloned();
        // Like a branch row, selected while the history's selected commit is
        // this worktree's head, or its changes row is selected.
        let selected = ctx.selected_worktree.as_ref() == Some(&path)
            || listed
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
        let branch_badge_colors = ctx.lane_badge_colors(
            LaneBranch::Local(branch.as_ref().map_or("", |name| name.as_ref())),
            selected,
            worktree_badge_colors(
                ctx.worktree_badge_palette,
                worktree_tab_open,
                context_menu_active || branch_menu_active,
            ),
        );
        let context_menu_invoker_for_right_click = context_menu_invoker.clone();
        let row_group: SharedString = format!("worktree_row_{}_{}", repo_id.0, ix).into();
        let row_debug_selector = row_group.as_ref().to_owned();
        // The current worktree is marked by its checked icon, not a background.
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
            // Push and pull marks sit before the badge, as on a branch row.
            .children(worktree_sync_marks)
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
        let detail_line =
            div()
                .id(("worktree_detail", ix))
                .debug_selector(move || format!("worktree_detail_{ix}"))
                .h(detail_height)
                .line_height(detail_height)
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap(ctx.gap())
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                .child(
                    div().flex_1().min_w(px(0.0)).overflow_hidden().child(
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
                .children(dirty_counts)
                .child(
                    div()
                        .debug_selector(move || format!("worktree_activity_{ix}"))
                        .flex_none()
                        .whitespace_nowrap()
                        .child(activity.clone()),
                )
                // An extension's detail follows the host's time, e.g. a merge state.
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
                                .children(ctx.spans(
                                    &detail.spans,
                                    &format!("worktree_extension_detail_{ix}"),
                                )),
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
            // One icon centred on both lines: a warning when the directory is
            // gone, a checked folder for the worktree this tab is in.
            .child(
                if missing {
                    ctx.tree_icon_slot(
                        "icons/warning.svg",
                        theme.colors.status.warning.foreground,
                        BRANCH_TREE_ICON_PX,
                    )
                } else if is_active {
                    ctx.tree_icon_slot(
                        CURRENT_WORKTREE_ICON_PATH,
                        ctx.icon_current,
                        BRANCH_TREE_ICON_PX,
                    )
                } else {
                    ctx.tree_icon_slot(WORKTREE_ICON_PATH, ctx.icon_primary, BRANCH_TREE_ICON_PX)
                }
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

/// The worktree this tab is in: a folder with a check, in place of the plain
/// worktree icon and the background it used to be marked with.
const CURRENT_WORKTREE_ICON_PATH: &str = "icons/folder_check.svg";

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
            "gone\n/work/gone\nThis directory does not exist on disk.\n\
             Remove the worktree to clear it from Git.\nDetached HEAD"
        );
    }
}
