//! The details pane body: a worktree, comparison, multi-commit or single
//! commit view when one is selected, otherwise the status view.

use super::*;

impl DetailsPaneView {
    pub(in crate::view) fn commit_details_view(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let active_repo_id = self.active_repo_id();
        let selected_id = self
            .active_repo()
            .and_then(|repo| repo.history_state.selected_commit.clone());

        if self.review_details_dismissed {
            return self.status_sections_view(cx);
        }

        // A selected worktree row owns the pane outright: its files belong to a
        // different checkout, so none of the commit-detail views below apply.
        //
        // Only while its scan entry is actually there, though. The reducer drops
        // the selection when the worktree goes clean, but a scan that is still in
        // flight (or that failed) leaves the selection pointing at nothing for a
        // frame or two, and this view has nothing to render without it.
        let has_worktree_selection = self.selected_worktree_summary().is_some();
        if let (Some(repo_id), true) = (active_repo_id, has_worktree_selection) {
            self.retain_commit_reword_for(None, cx);
            return self.worktree_uncommitted_view(repo_id, cx);
        }

        // A comparison takes precedence over the single commit's details. A
        // two-point range shows the range's changed files.
        let comparison = self
            .active_repo()
            .filter(|repo| Self::shows_comparison(repo))
            .map(|repo| {
                (
                    repo.id,
                    repo.history_state.range_selection.is_some(),
                    repo.history_state.multi_selection.row_count(),
                )
            });
        if let Some((repo_id, range, count)) = comparison {
            self.retain_commit_reword_for(None, cx);
            return if range {
                self.range_comparison_view(repo_id, cx)
            } else {
                self.multi_commit_details_view(repo_id, count, cx)
            };
        }

        if let (Some(repo_id), Some(selected_id)) = (active_repo_id, selected_id) {
            self.retain_commit_reword_for(Some((repo_id, &selected_id)), cx);
            return self.single_commit_details_view(repo_id, selected_id, window, cx);
        }

        self.retain_commit_reword_for(None, cx);
        self.status_sections_view(cx)
    }

    /// One selected commit: its header, metadata, message, and files.
    fn single_commit_details_view(
        &mut self,
        repo_id: RepoId,
        selected_id: CommitId,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = AppTheme::current(cx);
        let ui_scale = self.ui_scale();
        let show_delayed_loading = self
            .commit_details_delay
            .as_ref()
            .is_some_and(|s| s.repo_id == repo_id && s.commit_id == selected_id && s.show_loading);

        let is_stash = self.commit_is_stash(&selected_id);
        let header_title: SharedString = if is_stash {
            "Stash details"
        } else {
            "Commit details"
        }
        .into();

        let step_button = |id: &'static str,
                           icon: &'static str,
                           direction: i8,
                           tooltip: &'static str,
                           command: crate::view::commands::Command,
                           cx: &mut gpui::Context<Self>| {
            components::Button::new(id, "")
                .start_slot(svg_icon(
                    icon,
                    theme.colors.foreground.secondary,
                    ui_scale.px(14.0),
                ))
                .style(components::ButtonStyle::Transparent)
                .on_click(theme, cx, move |this, _e, _window, cx| {
                    this.select_adjacent_commit(direction, cx);
                })
                .debug_selector(move || id.to_string())
                .gitcomet_tooltip_keyed(
                    theme,
                    tooltip.into(),
                    crate::view::command_palette::shortcut_label(command)
                        .into_iter()
                        .map(Into::into)
                        .collect(),
                )
        };

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .h(components::content_header_height(ui_scale))
            .px_2()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(theme.ui_text(14.0))
                    .font_weight(FontWeight::BOLD)
                    .line_clamp(1)
                    .debug_selector(|| "commit_details_heading".to_string())
                    .child(header_title),
            )
            .child(step_button(
                "commit_details_previous_commit",
                "icons/chevron_up.svg",
                -1,
                "Previous commit",
                crate::view::commands::Command::PreviousCommit,
                cx,
            ))
            .child(step_button(
                "commit_details_next_commit",
                "icons/chevron_down.svg",
                1,
                "Next commit",
                crate::view::commands::Command::NextCommit,
                cx,
            ))
            .child(
                components::Button::new("commit_details_close", "")
                    .start_slot(
                        svg_icon(
                            "icons/generic_close.svg",
                            theme.colors.foreground.secondary,
                            ui_scale.px(12.0),
                        )
                        .debug_selector(|| "commit_details_close_icon".to_string()),
                    )
                    .style(components::ButtonStyle::Transparent)
                    .on_click(theme, cx, |this, _e, window, cx| {
                        this.close_review_details(window, cx);
                    })
                    .gitcomet_tooltip(
                        theme,
                        if is_stash {
                            "Close stash details"
                        } else {
                            "Close commit details"
                        }
                        .into(),
                    ),
            );

        let active_commit_details = self.active_repo().map(|repo| {
            (
                repo.history_state.commit_details.clone(),
                repo.history_state.commit_details_rev,
            )
        });
        let commit_signatures = self
            .active_repo()
            .map(|repo| repo.history_state.commit_signatures.clone())
            .unwrap_or_default();
        let commit_details_rev = active_commit_details
            .as_ref()
            .map(|(_, revision)| *revision)
            .unwrap_or_default();
        let body: AnyElement = match active_commit_details.as_ref().map(|(details, _)| details) {
            None => components::empty_state(theme, "Commit", "No repository.").into_any_element(),
            Some(Loadable::Loading) => {
                if show_delayed_loading {
                    components::empty_state(theme, "Commit", "Loading").into_any_element()
                } else {
                    div().into_any_element()
                }
            }
            Some(Loadable::Error(e)) => {
                components::empty_state(theme, "Commit", e.clone()).into_any_element()
            }
            Some(Loadable::NotLoaded) => {
                if show_delayed_loading {
                    components::empty_state(theme, "Commit", "Loading").into_any_element()
                } else {
                    div().into_any_element()
                }
            }
            Some(Loadable::Ready(details)) => {
                let current = details.id == selected_id;
                if !current && show_delayed_loading {
                    components::empty_state(theme, "Commit", "Loading").into_any_element()
                } else {
                    let find = self.commit_details_find_highlights(details);

                    if current {
                        self.sync_commit_details_message_input(
                            details.message.as_str(),
                            details.id.as_ref().len(),
                            theme,
                            repo_id,
                            &find.summary,
                            cx,
                        );
                    } else {
                        self.sync_retained_commit_details_message_input(
                            details.message.as_str(),
                            &find.summary,
                            cx,
                        );
                    }

                    let message = if current {
                        let availability = self
                            .active_repo()
                            .map(|repo| commit_reword_availability(repo, details));
                        self.commit_details_message_section(
                            theme,
                            repo_id,
                            details,
                            availability.as_ref(),
                            cx,
                        )
                    } else {
                        self.commit_details_message_view(theme, repo_id)
                    };
                    let card = self.commit_details_card(
                        details,
                        commit_signatures.get(&details.id),
                        &find.author,
                        find.sha,
                        repo_id,
                        current,
                        window,
                        cx,
                    );

                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .flex_1()
                        .h_full()
                        .min_h(px(0.0))
                        .child(card)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .w_full()
                                .min_w(px(0.0))
                                .pb_2()
                                .child(message),
                        )
                        .child(self.commit_files_section(repo_id, commit_details_rev, details, cx))
                        .into_any_element()
                }
            }
        };

        div()
            .id("commit_details_container")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .min_h(px(0.0))
            .child(header)
            .child(
                div()
                    .id("commit_details_body_container")
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .h_full()
                    .min_h(px(0.0))
                    .p_2()
                    .child(body),
            )
            .into_any_element()
    }
}
