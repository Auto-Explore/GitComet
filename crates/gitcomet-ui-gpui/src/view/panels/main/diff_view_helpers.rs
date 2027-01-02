use super::*;
use crate::kit::click::PointerClickExt as _;
use crate::kit::interaction::{self as controls, ControlInteractionExt as _};
use crate::view::file_paths::{absolute_diff_path, copy_absolute_path};

/// The header title while the stream is the body: its list and file count.
pub(super) fn stream_panel_title(text: SharedString, theme: AppTheme) -> AnyElement {
    div()
        .debug_selector(|| "diff_stream_title".to_string())
        .min_w(px(0.0))
        .text_size(theme.ui_text(14.0))
        .font_weight(FontWeight::BOLD)
        .truncate()
        .child(text)
        .into_any_element()
}

impl DiffRenderer {
    /// The worktree chip for the diff currently on screen, when that diff comes
    /// from a linked worktree rather than this tab. `None` for everything else,
    /// including submodule diffs, which the file list already labels.
    fn foreign_worktree_diff_chip(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let inline = self.active_inline_submodule_diff()?;
        let gitcomet_state::model::ForeignDiffOrigin::Worktree { branch, detached } =
            &inline.origin
        else {
            return None;
        };
        let label = crate::view::rows::sidebar::worktree_origin_label(
            branch.as_deref(),
            *detached,
            &inline.submodule_repo_path,
        );

        let open_path = inline.submodule_repo_path.clone();
        // Scaled like the other two chips (the details pane's and the history
        // row's): an unscaled chip stops matching the title row it sits in.
        let ui_scale = crate::ui_scale::UiScale::current(cx);
        Some(
            crate::view::rows::sidebar::worktree_origin_chip(
                "diff_title_worktree_origin",
                theme,
                label,
                ui_scale.px(10.0),
                crate::view::rows::sidebar::worktree_badge_height(ui_scale),
                ui_scale.px(220.0),
                ui_scale.px(6.0),
            )
            .gitcomet_tooltip(
                theme,
                format!(
                    "Open this worktree in a tab\n{}",
                    inline.submodule_repo_path.display()
                )
                .into(),
            )
            .on_activate(
                false,
                controls::ControlActivation::Nested,
                cx.listener(move |_this, e: &ClickEvent, window, cx| {
                    if !e.standard_click() {
                        return;
                    }
                    cx.stop_propagation();
                    crate::app::open_repository_from_view(
                        cx,
                        window.window_handle().window_id(),
                        open_path.clone(),
                    );
                    cx.notify();
                }),
            )
            .into_any_element(),
        )
    }

    /// How the shown file changed, for the header's icon: from the status
    /// entry, the inline diff's entry, or the commit's or comparison's file
    /// list. `None` when no list knows the file.
    pub(in crate::view) fn rendered_file_change(&self) -> Option<(FileStatusKind, bool)> {
        let repo = self.active_repo()?;
        let target = self.rendered_diff_target()?;
        if let Some(inline) = self.active_inline_submodule_diff()
            && &inline.target == target
        {
            return inline
                .entries
                .get(inline.selected_ix)
                .map(|entry| (entry.kind, false));
        }
        let diff = self.bound_diff_state(repo);
        let summary = diff.diff_target.as_ref() == Some(target)
            && !matches!(diff.submodule_summary, Loadable::NotLoaded);
        let change = match target {
            DiffTarget::WorkingTree { path, area, .. } => {
                self.status_entry_for_path(*area, path).map(|entry| {
                    (
                        entry.kind,
                        summary || repo.status_shows_submodule_summary(entry),
                    )
                })
            }
            DiffTarget::Commit { .. } | DiffTarget::CommitRange { .. } => repo
                .history_state
                .committed_file_change(target)
                .map(|file| (file.kind, file.is_submodule || summary)),
        };
        change.or_else(|| summary.then_some((FileStatusKind::Modified, true)))
    }

    pub(in crate::view) fn file_path_menu(&self, target: &DiffTarget) -> Option<PopoverRequest> {
        use gitcomet_state::model::ForeignDiffOrigin;
        let repo_id = self.active_repo_id()?;
        let path = target.file_path()?;
        self.commands.dispatch.as_ref()?;
        let kind = if let Some(inline) = self.active_inline_submodule_diff() {
            match &inline.origin {
                ForeignDiffOrigin::Submodule => PopoverKind::SubmoduleInnerDiffMenu {
                    repo_id,
                    submodule_repo_path: inline.submodule_repo_path.clone(),
                    target: target.clone(),
                },
                ForeignDiffOrigin::Worktree { .. } => PopoverKind::WorktreeFileMenu {
                    repo_id,
                    worktree_path: inline.submodule_repo_path.clone(),
                    target: target.clone(),
                },
            }
        } else if let Some(worktree) = target.worktree().or_else(|| {
            self.shows_linked_worktree()
                .then(|| self.rendered_diff_workdir())
                .flatten()
        }) {
            PopoverKind::WorktreeFileMenu {
                repo_id,
                worktree_path: worktree.to_path_buf(),
                target: target.clone(),
            }
        } else if let DiffTarget::WorkingTree { area, .. } = target {
            if self.store.binding.is_none()
                && self
                    .active_repo()
                    .is_some_and(|repo| self.bound_diff_state(repo).content_preview)
            {
                PopoverKind::FileBrowserFileMenu {
                    repo_id,
                    path: path.to_owned(),
                }
            } else {
                PopoverKind::StatusFileMenu {
                    repo_id,
                    area: *area,
                    path: path.to_owned(),
                }
            }
        } else {
            let (kind, is_submodule) = self
                .rendered_file_change()
                .unwrap_or((FileStatusKind::Modified, false));
            PopoverKind::ChangeFileMenu {
                repo_id,
                target: target.clone(),
                kind,
                is_submodule,
            }
        };
        Some(
            kind.invoked_by("diff_title_path".into())
                .for_diff_file(target),
        )
    }

    fn diff_title_path(
        &self,
        target: &DiffTarget,
        text: SharedString,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let scale = crate::ui_scale::UiScale::current(cx);
        let name_start = text.rfind(['/', '\\']).map_or(0, |ix| ix + 1);
        let folder = gpui::HighlightStyle {
            color: Some(palette::IntoColor::into_color(
                theme.colors.foreground.secondary,
            )),
            font_weight: Some(FontWeight::NORMAL),
            ..gpui::HighlightStyle::default()
        };
        let name = (target.file_path().is_some() && name_start < text.len())
            .then(|| name_start..text.len());
        let path = div()
            .id("diff_title_path")
            .min_w_0()
            .h(scale.px(20.))
            .flex()
            .items_center()
            .debug_selector(|| "diff_title_text".to_string())
            .text_size(theme.ui_text(14.0))
            .font_weight(FontWeight::BOLD)
            .child(
                components::TruncatedText::path(text, theme.ui_text(14.0))
                    .text_color(theme.colors.foreground.primary)
                    .highlights((name_start > 0).then_some((0..name_start, folder)))
                    .focus_range(name)
                    .id(("diff_title_text", 0usize))
                    .flex(components::TruncatedTextFlex::Shrink)
                    .full_text_tooltip(self.tooltip_host.clone())
                    .render(cx),
            )
            .when_some(self.file_path_menu(target), |path, menu| {
                let right = menu.clone();
                path.tab_index(0)
                    .control_interaction(
                        components::InteractionStyle::header(theme),
                        components::InteractionState::default().open(
                            self.active_context_menu_invoker.as_deref() == Some("diff_title_path"),
                        ),
                    )
                    .rounded(px(theme.radii.row))
                    .on_activate(
                        false,
                        controls::ControlActivation::Nested,
                        cx.listener(move |this, e: &ClickEvent, window, cx| {
                            this.open_popover_at(menu.clone(), e.position(), window, cx);
                        }),
                    )
                    .on_pointer_click(
                        MouseButton::Right,
                        cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                            this.open_popover_at(right.clone(), e.position, window, cx);
                        }),
                    )
            });
        let absolute = self
            .rendered_diff_workdir()
            .and_then(|root| absolute_diff_path(root, target));
        div()
            .flex()
            .min_w_0()
            .items_center()
            .gap_1()
            .child(path)
            .when(
                self.is_file_editor_active() && self.file_editor_is_dirty(),
                |row| {
                    row.child(
                        div()
                            .id("diff_unsaved")
                            .debug_selector(|| "diff_unsaved".to_string())
                            .flex_none()
                            .size(scale.px(7.))
                            .rounded_full()
                            .bg(theme.colors.accent.foreground)
                            .gitcomet_tooltip_keyed(
                                theme,
                                "Unsaved changes".into(),
                                vec![components::secondary_shortcut("S").into()],
                            ),
                    )
                },
            )
            .when_some(absolute, |row, path| {
                row.child(
                    components::inline_icon_button(
                        "diff_copy_path",
                        theme,
                        components::in_row_control_height(scale),
                        "icons/copy.svg",
                        scale.px(14.),
                        theme.colors.foreground.secondary,
                        true,
                    )
                    .debug_selector(|| "diff_copy_path".to_string())
                    .flex_none()
                    .tab_index(0)
                    .on_activate(
                        false,
                        controls::ControlActivation::Nested,
                        move |_, window, cx| copy_absolute_path(&path, window, cx),
                    )
                    .gitcomet_tooltip(theme, "Copy absolute path".into()),
                )
            })
    }

    pub(super) fn diff_panel_title(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let title = self.diff_file_title(theme, cx);
        match self.compared_merge() {
            Some(merge) => self.comparison_title(merge, title, theme, cx),
            None => title,
        }
    }

    fn diff_file_title(&self, theme: AppTheme, cx: &mut gpui::Context<Self>) -> AnyElement {
        let ui_scale = crate::ui_scale::UiScale::current(cx);
        let header_bg = if self.is_file_preview_active() && self.historical_browse_content_active()
        {
            crate::theme::historical_header_bg(theme, crate::theme::content_header_bg(theme))
        } else {
            crate::theme::content_header_bg(theme)
        };
        self.rendered_diff_target()
            .map(|target| {
                // The file lists' icon: the file's type, its change badged on
                // the corner. A whole comparison has no single file.
                let path = match target {
                    DiffTarget::WorkingTree { path, .. } | DiffTarget::Commit { path, .. } => {
                        Some(path)
                    }
                    DiffTarget::CommitRange { path, .. } => path.as_ref(),
                };
                let (icon, text): (AnyElement, SharedString) = match path {
                    Some(path) => {
                        let (kind, is_submodule) = self
                            .rendered_file_change()
                            .unwrap_or((FileStatusKind::Modified, false));
                        let (icon, color) =
                            crate::view::rows::file_change_icon(path, kind, is_submodule, &theme);
                        let badge = crate::view::rows::file_row_kind_badge(kind, &theme);
                        (
                            crate::view::rows::file_row_icon_slot(
                                icon,
                                color,
                                None,
                                badge,
                                crate::view::rows::FileRowBadgeDisc::still(header_bg),
                                14.0,
                                16.0,
                                ui_scale.percent(),
                            )
                            .h(ui_scale.px(20.0))
                            // Centre the visible glyph against the path text,
                            // which sits below the centre of its line box.
                            .pt(ui_scale.px(4.0))
                            .debug_selector(|| "diff_title_icon".to_string())
                            .into_any_element(),
                            self.cached_path_display(path),
                        )
                    }
                    None => (
                        div()
                            .w(ui_scale.px(16.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(svg_icon(
                                "icons/swap.svg",
                                theme.colors.accent.foreground,
                                ui_scale.px(14.0),
                            ))
                            .into_any_element(),
                        "Commit range".into(),
                    ),
                };
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .line_height(ui_scale.px(20.0))
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .child(icon)
                    .child(self.diff_title_path(target, text, theme, cx))
                    // These contents belong to another checkout, and the path
                    // alone gives no hint of that.
                    .children(self.foreign_worktree_diff_chip(theme, cx))
                    .children(self.unselected_commit_badge(theme, cx))
                    .into_any_element()
            })
            .unwrap_or_else(|| {
                div()
                    .text_size(theme.ui_text(14.0))
                    .font_weight(FontWeight::BOLD)
                    .child("Select a file to view diff")
                    .into_any_element()
            })
    }

    fn unselected_commit_badge(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        if self.store.binding.is_some() {
            return None;
        }
        let repo = self.active_repo()?;
        // Opened content shows the viewer's own badge. A commit's added or
        // deleted file also draws whole, and is still that commit's diff.
        if self.bound_diff_state(repo).content_preview {
            return None;
        }
        let commit_id = Self::unselected_shown_commit(repo, self.rendered_diff_target())?;
        let repo_id = repo.id;
        let commit = commit_id.clone();
        let chip = revision_chip(
            "diff_unselected_commit_badge",
            "icons/git_commit.svg",
            short_sha(commit_id),
            theme,
            crate::ui_scale::UiScale::current(cx),
        );
        Some(
            chip.on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                    this.commands.defer(
                        crate::view::panes::diff::services::DiffCommand::SelectShownCommit {
                            repo: repo_id,
                            commit: commit.clone(),
                        },
                        cx,
                    );
                }),
            )
            .gitcomet_tooltip(theme, "Select this commit".into())
            .into_any_element(),
        )
    }

    /// Revision controls in the bottom bar of the file content
    /// viewer: back/forward through the cross-file viewer history, plus a
    /// clickable commit-SHA badge that opens the file-history menu. Returns
    /// `None` outside the file content viewer (diff and merge views).
    pub(super) fn diff_viewer_nav_cluster(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        if !self.is_file_preview_active() {
            return None;
        }
        let repo = self.active_repo()?;
        let repo_id = repo.id;
        let can_back = repo.navigation.view_history.can_back();
        let can_forward = repo.navigation.view_history.can_forward();
        let scale = crate::ui_scale::UiScale::current(cx);
        let (badge_label, path): (SharedString, std::path::PathBuf) =
            match self.rendered_diff_target()? {
                DiffTarget::Commit {
                    commit_id, path, ..
                } => (short_sha(commit_id), path.clone()),
                DiffTarget::WorkingTree { path, .. } => ("Working tree".into(), path.clone()),
                // Range diffs are not file content views.
                _ => return None,
            };

        let badge = revision_chip(
            "viewer_revision_badge",
            "icons/history.svg",
            badge_label,
            theme,
            scale,
        )
        .on_activate(
            false,
            controls::ControlActivation::Action,
            cx.listener(move |this, _e: &ClickEvent, _window, cx| {
                this.commands.defer(
                    crate::view::panes::diff::services::DiffCommand::OpenFileHistory {
                        repo: repo_id,
                        path: path.clone(),
                    },
                    cx,
                );
            }),
        )
        .gitcomet_tooltip(theme, "Show file history".into());

        let back_btn = components::nav_arrow_button(
            "viewer_nav_back",
            "icons/arrow_left.svg",
            theme,
            scale,
            (!can_back).then_some("There is no previous file version in your navigation history."),
        )
        .tooltip("Back to previous file version")
        .on_click(theme, cx, move |this, _e, _w, cx| {
            this.store.dispatch(Msg::ViewerNavBack { repo_id });
            cx.notify();
        });

        let forward_btn = components::nav_arrow_button(
            "viewer_nav_forward",
            "icons/arrow_right.svg",
            theme,
            scale,
            (!can_forward).then_some("There is no next file version in your navigation history."),
        )
        .tooltip("Forward to next file version")
        .on_click(theme, cx, move |this, _e, _w, cx| {
            this.store.dispatch(Msg::ViewerNavForward { repo_id });
            cx.notify();
        });

        // Keep the revision badge and its history arrows together.
        Some(
            div()
                .flex()
                .items_center()
                .gap_1()
                .flex_none()
                .child(badge)
                .child(back_btn)
                .child(forward_btn)
                .into_any_element(),
        )
    }

    pub(in crate::view) fn collapsed_diff_total_file_stat(&self) -> Option<(usize, usize)> {
        let (added, removed) =
            self.diff_file_stats
                .iter()
                .fold((0usize, 0usize), |(added, removed), file| {
                    (
                        added.saturating_add(file.added),
                        removed.saturating_add(file.removed),
                    )
                });

        (added > 0 || removed > 0).then_some((added, removed))
    }
}

fn revision_chip(
    id: &'static str,
    icon: &'static str,
    label: SharedString,
    theme: AppTheme,
    scale: crate::ui_scale::UiScale,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .items_center()
        .gap_1()
        .px_1()
        .h(components::control_height(scale))
        .rounded(px(theme.radii.row))
        .control_interaction(
            controls::InteractionStyle::header(theme),
            controls::InteractionState::default(),
        )
        .child(svg_icon(
            icon,
            theme.colors.foreground.secondary,
            scale.px(12.0),
        ))
        .child(
            // Monospace label so the badge keeps a constant width as the SHA changes.
            div()
                .font_family(crate::font_preferences::EDITOR_MONOSPACE_FONT_FAMILY)
                .text_size(theme.ui_text(12.0))
                .whitespace_nowrap()
                .child(label),
        )
}

fn short_sha(commit_id: &CommitId) -> SharedString {
    commit_id
        .as_ref()
        .chars()
        .take(8)
        .collect::<String>()
        .into()
}
