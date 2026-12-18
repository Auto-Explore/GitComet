//! The popover host: construction, lifecycle, focus, and opening popovers.
//! Prompt submission and the settings it mirrors live in child modules.

use super::*;

mod branch_prompts;
mod ref_menus;
mod remote_prompts;
mod repository_prompts;
mod settings_sync;
#[cfg(test)]
pub(super) use remote_prompts::upstream_prompt_submission;

fn stale_stash_prompt(before: &AppState, after: &AppState, popover: Option<&PopoverKind>) -> bool {
    let Some(kind) = popover else {
        return false;
    };
    let repo_id = match kind {
        PopoverKind::StashMenu { repo_id, .. }
        | PopoverKind::StashPickerPrompt { repo_id, .. }
        | PopoverKind::StashDropConfirm { repo_id, .. }
        | PopoverKind::StashBranchPrompt { repo_id, .. } => *repo_id,
        _ => return false,
    };
    let Some(current) = after.repos.iter().find(|repo| repo.id == repo_id) else {
        return true;
    };
    let Some(previous) = before.repos.iter().find(|repo| repo.id == repo_id) else {
        return false;
    };
    if previous.stashes_rev == current.stashes_rev {
        return false;
    }
    match kind {
        // A picker cursor is an index into a filtered list. Once actionable
        // rows change, Enter must not inherit the new occupant of that index.
        PopoverKind::StashPickerPrompt { .. } => previous.stashes.ready().is_some_and(|rows| {
            !rows.is_empty() && !previous.stash_targets().eq(current.stash_targets())
        }),
        PopoverKind::StashBranchPrompt { stash, .. } => current
            .stashes
            .ready()
            .is_some_and(|_| current.resolve_stash(stash).is_none()),
        PopoverKind::StashMenu { stash, .. } | PopoverKind::StashDropConfirm { stash, .. } => {
            current
                .resolve_stash(stash)
                .is_none_or(|entry| entry.index != stash.index)
        }
        _ => false,
    }
}

/// Why an open checkout prompt can no longer be satisfied.
enum StaleCheckoutPrompt {
    /// The repository the prompt belongs to is gone from state, e.g. its tab
    /// was closed while the prompt was open.
    RepoClosed,
    BranchGone(String),
}

fn stale_checkout_remote_branch_prompt(
    state: &AppState,
    popover: Option<&PopoverKind>,
) -> Option<StaleCheckoutPrompt> {
    let Some(PopoverKind::CheckoutRemoteBranchPrompt {
        repo_id,
        remote,
        branch,
    }) = popover
    else {
        return None;
    };
    let Some(repo) = state.repos.iter().find(|repo| repo.id == *repo_id) else {
        return Some(StaleCheckoutPrompt::RepoClosed);
    };
    let Loadable::Ready(branches) = &repo.remote_branches else {
        return None;
    };
    (!branches
        .iter()
        .any(|candidate| candidate.remote == *remote && candidate.name == *branch))
    .then(|| StaleCheckoutPrompt::BranchGone(format!("{remote}/{branch}")))
}

impl PopoverHost {
    pub(in crate::view) fn diff_window_init(
        &self,
        tooltip_host: WeakEntity<TooltipHost>,
    ) -> PopoverHostInit {
        PopoverHostInit {
            root_view: self.root_view.clone(),
            root_view_mode: self.root_view_mode,
            tooltip_host,
            diff_renderer: self.primary_diff_renderer.clone(),
            main_pane: self.main_pane.clone(),
            details_pane: self.details_pane.clone(),
            reflog_pane: self.reflog_pane.clone(),
            sidebar_pane: self.sidebar_pane.clone(),
            pinned_branches_by_repo: self.pinned_branches_by_repo.clone(),
        }
    }

    pub(in crate::view) fn external_editor_available(&self) -> bool {
        self.extension_editor_available || crate::external_editor::configured_setting().is_some()
    }

    #[cfg(test)]
    pub(in crate::view) fn create_branch_input_focus_handle_for_test(
        &self,
        app: &App,
    ) -> FocusHandle {
        self.create_branch_input.read(app).focus_handle()
    }

    /// The history author filter's search box, once its popover has opened it.
    #[cfg(test)]
    pub(in crate::view) fn history_author_filter_search_input_for_test(
        &self,
    ) -> Option<&Entity<components::TextInput>> {
        self.history_author_filter_search_input.as_ref()
    }

    /// Scrolls the author dropdown to a displayed row exactly as its keyboard
    /// navigation does.
    #[cfg(test)]
    pub(in crate::view) fn scroll_history_author_filter_to_item_for_test(
        &mut self,
        ix: usize,
        cx: &mut gpui::Context<Self>,
    ) {
        self.scroll_history_author_filter_to_row(ix, cx);
    }

    pub(super) fn sync_titlebar_app_menu_state(&self, cx: &mut gpui::Context<Self>) {
        let root_view = self.root_view.clone();
        let window_id = self.window_id;
        let app_menu_open = matches!(self.popover, Some(PopoverKind::AppMenu));
        let repo_picker_open = matches!(self.popover, Some(PopoverKind::RepoPicker { .. }));
        cx.defer(move |cx| {
            if !root_view
                .read_with(cx, |root, _| root.window_handle.window_id() == window_id)
                .unwrap_or(false)
            {
                return;
            }
            root_view.request(
                RootRequest::SyncTitlebarMenus {
                    app_menu_open,
                    repo_picker_open,
                },
                None,
                cx,
            );
        });
    }

    fn publish_active_context_menu_invoker(&self, cx: &mut gpui::Context<Self>) {
        let host = cx.entity().downgrade();
        let root_view = self.root_view.clone();
        let window = self.window_id;
        cx.defer(move |cx| {
            let next = host
                .upgrade()
                .and_then(|host| host.read(cx).active_invoker.clone());
            let _ = root_view.request(
                RootRequest::SetActiveContextMenuInvoker { window, next },
                None,
                cx,
            );
        });
    }

    pub(super) fn clear_active_context_menu_invoker(&mut self, cx: &mut gpui::Context<Self>) {
        self.active_invoker = None;
        self.publish_active_context_menu_invoker(cx);
    }

    pub(super) fn history_refs_menu_active(&self) -> bool {
        self.active_invoker
            .as_ref()
            .is_some_and(|invoker| invoker.starts_with(HISTORY_REFS_HOVER_MENU_INVOKER_PREFIX))
    }

    /// Subscription that submits a prompt when Enter is pressed in one of its
    /// inputs. Escape is consumed here; prompt dismissal is handled by the
    /// PopoverPrompt key context.
    pub(super) fn prompt_enter_subscription(
        input: &Entity<components::TextInput>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
        is_active: fn(&Self) -> bool,
        submit: fn(&mut Self, &mut Window, &mut gpui::Context<Self>),
    ) -> gpui::Subscription {
        cx.observe_in(input, window, move |this, input, window, cx| {
            if !is_active(this) {
                return;
            }

            let enter_pressed = input.update(cx, |input, _| input.take_enter_pressed());
            let _ = input.update(cx, |input, _| input.take_escape_pressed());

            if enter_pressed {
                submit(this, window, cx);
                return;
            }

            cx.notify();
        })
    }

    fn prepare_repo_picker(
        &mut self,
        scope: RepoPickerScope,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let ui_session = session::load();
        self.repo_picker_sort = repo_picker::sort_from_session(&ui_session);
        self.cached_recent_repos = ui_session.recent_repos;
        self.cached_pinned_repos = ui_session.pinned_repos;
        self.repository_names = crate::view::repository_names::RepositoryNames::snapshot(cx);
        if matches!(scope, RepoPickerScope::All) {
            let open: rustc_hash::FxHashSet<_> = self
                .state
                .repos
                .iter()
                .filter(|repo| repo.shared_preferences.is_some())
                .map(|repo| &repo.spec.workdir)
                .collect();
            crate::view::repository_names::refresh_names(
                self.cached_pinned_repos
                    .iter()
                    .chain(&self.cached_recent_repos)
                    .filter(|path| !open.contains(*path)),
                cx,
            );
        }
        self.cached_collapsed_picker_sections = ui_session.repo_picker_collapsed_sections;
        self.repo_picker_sort_menu_open = false;
        let _ = self.ensure_repo_picker_search_input(window, cx);
    }

    fn on_ui_model_changed(&mut self, model: Entity<AppUiModel>, cx: &mut gpui::Context<Self>) {
        let hook_activity_repo_id = match self.popover.as_ref() {
            Some(PopoverKind::HookActivity { repo_id, .. }) => Some(*repo_id),
            _ => None,
        };
        let previous_hook_activity_rev = hook_activity_repo_id.and_then(|repo_id| {
            self.state
                .repos
                .iter()
                .find(|repo| repo.id == repo_id)
                .map(|repo| repo.feedback.hook_activity_rev)
        });
        let follow_hook_output = hook_activity_repo_id.is_some()
            && !self
                .hook_activity_text
                .is_interacting(hook_activity::TextSection::Output, cx)
            && scroll_is_near_bottom(&self.hook_activity_output_scroll, px(24.0));
        let follow_hook_list = hook_activity_repo_id.is_some()
            && !self
                .hook_activity_text
                .is_interacting(hook_activity::TextSection::Hooks, cx)
            && scroll_is_near_bottom(&self.hook_activity_hooks_scroll, px(24.0));

        let next_state = Arc::clone(&model.read(cx).state);
        // These prompts use the active repository for their action or
        // their list of refs. Don't carry a selection into another tab.
        let changed_repository = self.state.active_repo != next_state.active_repo
            && (self.inline_branch_picker_active()
                || matches!(
                    self.popover,
                    Some(PopoverKind::StashPrompt(_) | PopoverKind::StashSectionMenu { .. })
                ));
        if changed_repository
            || self.diff_menu_invalidated_by(&next_state)
            || ref_menus::target_changed(&self.state, &next_state, self.popover.as_ref())
        {
            self.close_popover(cx);
        }
        let shown_menu = self.open_menu_model(cx);
        let next_hook_activity_rev = hook_activity_repo_id.and_then(|repo_id| {
            next_state
                .repos
                .iter()
                .find(|repo| repo.id == repo_id)
                .map(|repo| repo.feedback.hook_activity_rev)
        });
        let stale_stash = stale_stash_prompt(&self.state, &next_state, self.popover.as_ref());
        let stale_row = ref_menus::target_changed(
            &self.state,
            &next_state,
            self.picker_row_ref_menu().as_ref(),
        );
        self.state = next_state;
        if stale_row {
            picker_row_menu::close(self, cx);
        }
        if stale_stash {
            self.close_popover(cx);
            self.push_toast(
                components::ToastKind::Warning,
                "The stash list changed. Select the stash again.".to_owned(),
                cx,
            );
        }
        self.git_activity_auto_open = model.read(cx).preferences.activity.auto_open;
        self.sync_bare_mode_confirmation(cx);
        self.close_working_tree_prompt_in_bare_mode(cx);
        self.follow_open_menu(shown_menu, cx);
        self.follow_ref_selection(cx);
        self.sync_tag_push_previews(cx);
        self.sync_stash_changes(cx);
        if matches!(
            self.popover,
            Some(PopoverKind::PushPicker | PopoverKind::PushSetUpstreamPrompt { .. })
        ) {
            cx.notify();
        }
        if follow_hook_output
            && previous_hook_activity_rev.is_some()
            && next_hook_activity_rev != previous_hook_activity_rev
        {
            self.hook_activity_output_scroll.scroll_to_bottom();
        }
        if follow_hook_list
            && previous_hook_activity_rev.is_some()
            && next_hook_activity_rev != previous_hook_activity_rev
        {
            self.hook_activity_hooks_scroll.scroll_to_bottom();
        }
        self.commit_prompt_message_drafts
            .retain(|repo_id, _| self.state.repos.iter().any(|repo| repo.id == *repo_id));
        self.advance_pending_commit_prompts(cx);

        // Closing clears `self.popover`, so the per-event work below still
        // runs and simply finds no popover to fingerprint.
        match stale_checkout_remote_branch_prompt(&self.state, self.popover.as_ref()) {
            Some(StaleCheckoutPrompt::BranchGone(branch)) => {
                self.close_popover(cx);
                self.push_toast(
                    components::ToastKind::Warning,
                    format!("Remote branch {branch} no longer exists."),
                    cx,
                );
            }
            Some(StaleCheckoutPrompt::RepoClosed) => self.close_popover(cx),
            None => {}
        }

        // Prefill the squash prompt from the message preview when it lands,
        // rather than in the render path, so the generated message never
        // clobbers text the user typed while it was loading.
        self.sync_squash_prompt_prefill(cx);

        // Any repo load can cancel the parent lookup an open confirmation
        // waits on; re-issue it instead of leaving the dialog disabled.
        self.request_confirm_dialog_parents();
        self.retry_unloaded_stashes();

        let Some(popover) = self.popover.as_ref() else {
            return;
        };

        if self
            .notify_fingerprint
            .record(&self.state, popover, self.store.binding)
        {
            cx.notify();
        }
    }

    pub(in crate::view) fn new(
        store: Arc<AppStore>,
        ui_model: Entity<AppUiModel>,
        init: PopoverHostInit,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let PopoverHostInit {
            root_view,
            root_view_mode,
            tooltip_host,
            diff_renderer,
            main_pane,
            details_pane,
            reflog_pane,
            sidebar_pane,
            pinned_branches_by_repo,
        } = init;
        cx.observe_global::<crate::view::repository_names::RepositoryNames>(
            repo_picker::names_changed,
        )
        .detach();
        let preferences = ui_model.read(cx).preferences.clone();
        let state = Arc::clone(&ui_model.read(cx).state);
        let subscription = cx.observe(&ui_model, Self::on_ui_model_changed);

        let clone_repo_url_input = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "https://example.com/org/repo.git".into(),
                    ..Default::default()
                },
                window,
                cx,
            )
        });

        let clone_repo_parent_dir_input = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "/path/to/parent/folder".into(),
                    ..Default::default()
                },
                window,
                cx,
            )
        });

        let create_tag_input = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "v1.0.0".into(),
                    ..Default::default()
                },
                window,
                cx,
            )
        });

        let create_tag_message_scroll = ScrollHandle::new();
        let create_tag_message_input = cx.new(|cx| {
            let mut input = components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "Annotation message (optional)".into(),
                    multiline: true,
                    soft_wrap: true,
                    min_lines: 3,
                    ..Default::default()
                },
                window,
                cx,
            );
            input.set_vertical_scroll_handle(Some(create_tag_message_scroll.clone()));
            input
        });

        let gitignore_patterns_scroll = ScrollHandle::new();
        let gitignore_patterns_input = cx.new(|cx| {
            let mut input = components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "/path/to/file".into(),
                    multiline: true,
                    soft_wrap: true,
                    min_lines: 3,
                    ..Default::default()
                },
                window,
                cx,
            );
            input.set_vertical_scroll_handle(Some(gitignore_patterns_scroll.clone()));
            input
        });

        let squash_message_input = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "Commit message".into(),
                    ..Default::default()
                },
                window,
                cx,
            )
        });

        let squash_description_scroll = ScrollHandle::new();
        let squash_description_input = cx.new(|cx| {
            let mut input = components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "Description (optional)".into(),
                    multiline: true,
                    soft_wrap: true,
                    min_lines: 4,
                    ..Default::default()
                },
                window,
                cx,
            );
            input.set_vertical_scroll_handle(Some(squash_description_scroll.clone()));
            input
        });

        let remote_name_input = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "origin".into(),
                    ..Default::default()
                },
                window,
                cx,
            )
        });

        let remote_url_input = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "https://example.com/org/repo.git".into(),
                    ..Default::default()
                },
                window,
                cx,
            )
        });

        let remote_url_edit_input = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "https://example.com/org/repo.git".into(),
                    ..Default::default()
                },
                window,
                cx,
            )
        });

        let create_branch_input = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "branch-name".into(),
                    ..Default::default()
                },
                window,
                cx,
            )
        });

        let stash_message_input = stash_prompt::name_input(window, cx);

        // The subject input re-renders the host on every keystroke so the
        // Squash button's disabled state (driven by whether the message is
        // empty) stays current, and submits on Enter.
        let squash_message_input_subscription =
            cx.observe(&squash_message_input, |this, input, cx| {
                let enter_pressed = input.update(cx, |input, _| input.take_enter_pressed());
                let _ = input.update(cx, |input, _| input.take_escape_pressed());

                if !matches!(this.popover, Some(PopoverKind::SquashPrompt { .. })) {
                    return;
                }

                if enter_pressed {
                    this.submit_squash(cx);
                    return;
                }

                cx.notify();
            });

        // The multiline description input only needs to re-render the host (it
        // does not affect the button state, and Enter inserts a newline).
        let squash_description_input_subscription =
            cx.observe(&squash_description_input, |this, _input, cx| {
                if !matches!(this.popover, Some(PopoverKind::SquashPrompt { .. })) {
                    return;
                }
                cx.notify();
            });

        let commit_prompt_message_scroll = ScrollHandle::new();
        let commit_prompt_message_input = cx.new(|cx| {
            let mut input = components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "Commit message".into(),
                    multiline: true,
                    soft_wrap: true,
                    ..Default::default()
                },
                window,
                cx,
            );
            input.set_scrollable(
                commit_prompt_message_scroll.clone(),
                crate::view::panels::COMMIT_MESSAGE_INPUT_MAX_HEIGHT_PX,
                cx,
            );
            input
        });

        let push_upstream_branch_input = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "branch-name".into(),
                    ..Default::default()
                },
                window,
                cx,
            )
        });

        let mut worktree_input = |placeholder: &'static str| {
            cx.new(|cx| {
                components::TextInput::new(
                    components::TextInputOptions {
                        placeholder: placeholder.into(),
                        ..Default::default()
                    },
                    window,
                    cx,
                )
            })
        };
        let worktree_path_input = worktree_input("/path/to/worktree");
        let worktree_ref_input = worktree_input("branch-or-commit");
        let worktree_new_branch_input = worktree_input("Enter a new branch name");

        let submodule_url_input = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "https://example.com/org/repo.git".into(),
                    ..Default::default()
                },
                window,
                cx,
            )
        });

        let submodule_path_input = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "path/in/repo".into(),
                    ..Default::default()
                },
                window,
                cx,
            )
        });

        let submodule_ref_input = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "branch-or-commit".into(),
                    ..Default::default()
                },
                window,
                cx,
            )
        });

        let submodule_name_input = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "submodule-logical-name".into(),
                    ..Default::default()
                },
                window,
                cx,
            )
        });

        let submodule_branch_input = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "feature".into(),
                    ..Default::default()
                },
                window,
                cx,
            )
        });

        let rebase_reword_input = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "Commit subject".into(),
                    ..Default::default()
                },
                window,
                cx,
            )
        });
        let rebase_reword_description_scroll = ScrollHandle::new();
        let rebase_reword_description_input = cx.new(|cx| {
            let mut input = components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "Description (optional)".into(),
                    multiline: true,
                    soft_wrap: true,
                    min_lines: 4,
                    ..Default::default()
                },
                window,
                cx,
            );
            input.set_vertical_scroll_handle(Some(rebase_reword_description_scroll.clone()));
            input
        });

        let mut prompt_input_subscriptions = Vec::new();
        prompt_input_subscriptions.push(cx.observe(
            &commit_prompt_message_input,
            |this, _input, cx| {
                if matches!(this.popover, Some(PopoverKind::CommitPrompt { .. })) {
                    cx.notify();
                }
            },
        ));
        for input in [&clone_repo_url_input, &clone_repo_parent_dir_input] {
            prompt_input_subscriptions.push(Self::prompt_enter_subscription(
                input,
                window,
                cx,
                |this| matches!(this.popover, Some(PopoverKind::CloneRepo)),
                |this, _window, cx| this.submit_clone_repo(cx),
            ));
        }
        prompt_input_subscriptions.push(Self::prompt_enter_subscription(
            &create_tag_input,
            window,
            cx,
            |this| matches!(this.popover, Some(PopoverKind::CreateTagPrompt { .. })),
            |this, _window, cx| this.submit_create_tag(cx),
        ));
        prompt_input_subscriptions.push(Self::prompt_enter_subscription(
            &create_branch_input,
            window,
            cx,
            |this| {
                matches!(
                    this.popover,
                    Some(PopoverKind::CreateBranchFromRefPrompt { .. })
                        | Some(PopoverKind::RenameBranchPrompt { .. })
                        | Some(PopoverKind::StashBranchPrompt { .. })
                        | Some(PopoverKind::CheckoutRemoteBranchPrompt { .. })
                )
            },
            |this, window, cx| {
                if matches!(
                    this.popover,
                    Some(PopoverKind::CreateBranchFromRefPrompt { .. })
                ) {
                    this.submit_create_branch(window, cx);
                } else if matches!(this.popover, Some(PopoverKind::RenameBranchPrompt { .. })) {
                    this.submit_rename_branch(window, cx);
                } else if matches!(this.popover, Some(PopoverKind::StashBranchPrompt { .. })) {
                    this.submit_stash_branch(window, cx);
                } else {
                    this.submit_checkout_remote_branch(cx);
                }
            },
        ));
        prompt_input_subscriptions.push(Self::prompt_enter_subscription(
            &stash_message_input,
            window,
            cx,
            |this| matches!(this.popover, Some(PopoverKind::StashPrompt(_))),
            |this, window, cx| this.submit_stash(window, cx),
        ));
        prompt_input_subscriptions.push(Self::prompt_enter_subscription(
            &submodule_ref_input,
            window,
            cx,
            |this| {
                matches!(
                    this.popover,
                    Some(PopoverKind::Repo {
                        kind: RepoPopoverKind::Submodule(
                            SubmodulePopoverKind::ChangePointerPrompt { .. }
                        ),
                        ..
                    })
                )
            },
            |this, window, cx| this.submit_submodule_change_pointer(window, cx),
        ));
        // The annex prompt reuses the single-line ref input.
        prompt_input_subscriptions.push(Self::prompt_enter_subscription(
            &submodule_ref_input,
            window,
            cx,
            |this| {
                matches!(
                    this.popover,
                    Some(PopoverKind::Repo {
                        kind: RepoPopoverKind::Annex(AnnexPopoverKind::Prompt(_)),
                        ..
                    })
                )
            },
            |this, window, cx| this.submit_annex_prompt(window, cx),
        ));
        for input in [&remote_name_input, &remote_url_input] {
            prompt_input_subscriptions.push(Self::prompt_enter_subscription(
                input,
                window,
                cx,
                |this| {
                    matches!(
                        this.popover,
                        Some(PopoverKind::Repo {
                            kind: RepoPopoverKind::Remote(RemotePopoverKind::AddPrompt),
                            ..
                        })
                    )
                },
                |this, _window, cx| this.submit_remote_add(cx),
            ));
        }
        prompt_input_subscriptions.push(Self::prompt_enter_subscription(
            &remote_url_edit_input,
            window,
            cx,
            |this| {
                matches!(
                    this.popover,
                    Some(PopoverKind::Repo {
                        kind: RepoPopoverKind::Remote(RemotePopoverKind::EditUrlPrompt { .. }),
                        ..
                    })
                )
            },
            |this, _window, cx| this.submit_remote_edit_url(cx),
        ));
        prompt_input_subscriptions.push(Self::prompt_enter_subscription(
            &push_upstream_branch_input,
            window,
            cx,
            |this| {
                matches!(
                    this.popover,
                    Some(PopoverKind::PushSetUpstreamPrompt { .. })
                )
            },
            |this, _window, cx| this.submit_push_set_upstream(cx),
        ));
        prompt_input_subscriptions.push(cx.subscribe(
            &worktree_new_branch_input,
            |this, _, _: &crate::kit::TextInputChanged, cx| {
                if let Some(PopoverKind::Repo {
                    repo_id,
                    kind: RepoPopoverKind::Worktree(WorktreePopoverKind::AddPrompt),
                }) = this.popover
                {
                    this.update_worktree_folder(repo_id, cx);
                    cx.notify();
                }
            },
        ));
        for input in [&worktree_path_input, &worktree_new_branch_input] {
            prompt_input_subscriptions.push(Self::prompt_enter_subscription(
                input,
                window,
                cx,
                |this| {
                    matches!(
                        this.popover,
                        Some(PopoverKind::Repo {
                            kind: RepoPopoverKind::Worktree(WorktreePopoverKind::AddPrompt),
                            ..
                        })
                    )
                },
                |this, _window, cx| this.submit_worktree_add(cx),
            ));
        }
        for input in [
            &submodule_url_input,
            &submodule_path_input,
            &submodule_branch_input,
            &submodule_name_input,
        ] {
            prompt_input_subscriptions.push(Self::prompt_enter_subscription(
                input,
                window,
                cx,
                |this| {
                    matches!(
                        this.popover,
                        Some(PopoverKind::Repo {
                            kind: RepoPopoverKind::Submodule(SubmodulePopoverKind::AddPrompt),
                            ..
                        })
                    )
                },
                |this, _window, cx| this.submit_submodule_add(cx),
            ));
        }

        // A menu's one Tab stop: Tab from outside the menu lands on its keys.
        let window_id = window.window_handle().window_id();
        cx.on_release(move |_, cx| tooltip::set_window_tooltips_suppressed(window_id, false, cx))
            .detach();
        let context_menu_focus_handle = focus_order::field(cx);
        let tab_scope = TabScope::modal(cx);
        let create_branch_from_ref_checkout_focus_handle = focus_order::field(cx);
        let create_branch_from_ref_focus = DialogFocus::new(cx);
        let checkout_remote_branch_focus = DialogFocus::new(cx);
        let stash_focus = DialogFocus::new(cx);
        let commit_prompt_focus = DialogFocus::new(cx);
        let clone_repo_browse_focus_handle = focus_order::field(cx);
        let squash_cancel_focus_handle = focus_order::field(cx);
        let squash_submit_focus_handle = focus_order::field(cx);
        let rebase_onto_submit_focus_handle = focus_order::field(cx);
        let clone_repo_focus = DialogFocus::new(cx);
        let create_tag_focus = DialogFocus::new(cx);
        let create_tag_annotated_focus_handle = focus_order::field(cx);
        let filesystem_conflict_apply_to_all_focus_handle = focus_order::field(cx);
        let worktree_remove_delete_branch_focus_handle = focus_order::field(cx);
        let worktree_add_create_branch_focus_handle = focus_order::field(cx);
        let remote_add_focus = DialogFocus::new(cx);
        let remote_edit_focus = DialogFocus::new(cx);
        let push_upstream_focus = DialogFocus::new(cx);
        let push_upstream_remote_focus_handle = focus_order::field(cx);
        let worktree_browse_focus_handle = focus_order::field(cx);
        let worktree_focus = DialogFocus::new(cx);
        let submodule_advanced_focus_handle = focus_order::field(cx);
        let submodule_force_focus_handle = focus_order::field(cx);
        let submodule_focus = DialogFocus::new(cx);

        Self {
            window_id,
            history_store: store.clone().into(),
            store: store.into(),
            primary_diff_renderer: diff_renderer.clone(),
            main_pane,
            extension_dialog: None,
            state,
            active_repo_index: ui_model.read(cx).active_repo_index.clone(),
            theme_mode: preferences.appearance.theme_mode,
            date_time_format: preferences.appearance.date_time_format,
            timezone: preferences.appearance.timezone,
            show_timezone: preferences.appearance.show_timezone,
            history_relative_dates: preferences.history.relative_dates,
            git_activity_auto_open: preferences.activity.auto_open,
            change_tracking_view: preferences.change_tracking.view,
            menu_generation: 0,
            diff_settings_subscription: None,
            _ui_model_subscription: subscription,
            _repo_picker_search_input_subscription: None,
            _branch_picker_search_input_subscription: None,
            _upstream_picker_search_input_subscription: None,
            _worktree_picker_search_input_subscription: None,
            _worktree_badge_picker_search_input_subscription: None,
            _submodule_picker_search_input_subscription: None,
            _history_author_filter_search_input_subscription: None,
            _stash_picker_search_input_subscription: None,
            _file_history_file_picker_search_input_subscription: None,
            _squash_message_input_subscription: squash_message_input_subscription,
            _squash_description_input_subscription: squash_description_input_subscription,
            _prompt_input_subscriptions: prompt_input_subscriptions,
            notify_fingerprint: fingerprint::NotifyFingerprint::default(),
            root_view,
            root_view_mode,
            extension_editor_available: false,
            tooltip_host,
            diff_renderer,
            details_pane,
            reflog_pane,
            sidebar_pane,
            pinned_branches_by_repo,
            branch_filter_query: String::new(),
            branch_search: crate::view::sidebar_search::SidebarSearch::new("", Default::default()),
            tag_push_preview_key: None,
            tag_push_cancellations: Vec::new(),
            push_upstream_tag_mode: None,
            popover: None,
            popover_anchor: None,
            hook_activity_selected: None,
            hook_activity_text: Default::default(),
            hook_activity_history_scroll: ScrollHandle::new(),
            hook_activity_hooks_scroll: ScrollHandle::new(),
            hook_activity_output_scroll: ScrollHandle::new(),
            error_details_selected: None,
            error_details_text: Default::default(),
            error_details_scroll: ScrollHandle::new(),
            error_details_rail_scroll: ScrollHandle::new(),
            keyboard_shortcuts: keyboard_shortcuts::State::new(),
            commit_mainline: None,
            force_push_lease: None,
            context_menu_focus_handle,
            menu_invoker_focus: None,
            focus_return: None,
            markdown_image_approval: None,
            extension_menu_items: Vec::new(),
            active_invoker: None,
            popover_opened_from_diff_panel: false,
            tab_scope,
            picker_search_inputs: Vec::new(),
            context_menu_selected_ix: None,
            submenus: Default::default(),
            copy_commit_cancellation: None,
            worktree_menu_location: None,
            worktree_menu_location_task: None,
            context_menu_scroll: ScrollHandle::new(),
            context_menu_placement: Default::default(),
            context_menu_arrows: Default::default(),
            pin_menu_entries: None,
            pin_menu_scroll: UniformListScrollHandle::default(),
            context_menu_row_extents: Default::default(),
            expanded_history_ref: None,
            repo_picker_selected_index: None,
            repo_picker_search_query: String::new(),
            cached_recent_repos: Vec::new(),
            repository_names: Default::default(),
            cached_pinned_repos: Vec::new(),
            cached_workspaces: Vec::new(),
            cached_workspace_id: None,
            extension_update_check: crate::view::extension_host::provides_update_check(cx),
            extension_app_menu: crate::view::extension_host::menu_entries(
                gitcomet_extension_api::MenuLocation::Application,
                cx,
            ),
            extension_repo_tab_menu: crate::view::extension_host::menu_entries(
                gitcomet_extension_api::MenuLocation::RepositoryTab,
                cx,
            ),
            extension_ref_menu: crate::view::extension_host::ref_menu_entries(cx),
            cached_collapsed_picker_sections: std::collections::BTreeSet::new(),
            repo_picker_sort: repo_picker::RepoPickerSort::default(),
            repo_picker_sort_menu_open: false,
            picker_row_menu: None,
            picker_row_menu_scroll: ScrollHandle::new(),
            picker_row_menu_placement: Default::default(),
            picker_row_menu_arrows: Default::default(),
            picker_row_menu_rows: Default::default(),
            picker_row_menu_revealed: Default::default(),
            branch_picker_selected_index: None,
            upstream_picker_selected_index: None,
            worktree_picker_selected_index: None,
            worktree_badge_picker_selected_index: None,
            pending_worktree_add_prefill: None,
            submodule_picker_selected_index: None,
            history_author_filter_selected_index: None,
            history_author_suggestions: None,
            branch_picker_rows_cache: rows_cache::RowsCache::default(),
            upstream_picker_rows_cache: rows_cache::RowsCache::default(),
            worktree_badge_picker_rows_cache: rows_cache::RowsCache::default(),
            repo_picker_rows_cache: rows_cache::RowsCache::default(),
            stash_picker_rows_cache: rows_cache::RowsCache::default(),
            file_history_file_picker_rows_cache: rows_cache::RowsCache::default(),
            submodule_picker_rows_cache: rows_cache::RowsCache::default(),
            worktree_picker_rows_cache: rows_cache::RowsCache::default(),
            branch_ref_rows_cache: rows_cache::RowsCache::default(),
            history_author_rows_cache: rows_cache::RowsCache::default(),
            repo_picker_search_input: None,
            branch_picker_search_input: None,
            remote_picker_search_input: None,
            history_author_filter_search_input: None,
            worktree_picker_search_input: None,
            worktree_badge_picker_search_input: None,
            submodule_picker_search_input: None,
            picker_prompt_scroll: ScrollHandle::new(),
            clone_repo_url_input,
            clone_repo_parent_dir_input,
            create_tag_input,
            create_tag_message_input,
            create_tag_message_scroll,
            gitignore_patterns_input,
            gitignore_patterns_scroll,
            gitignore_scope: gitcomet_core::gitignore::GitignoreScope::File,
            gitignore_suggestions: None,
            gitignore_explorer: false,
            gitignore_paths: Vec::new(),
            squash_message_input,
            squash_description_input,
            squash_description_scroll,
            squash_prompt_prefilled_range: None,
            remote_name_input,
            remote_url_input,
            remote_url_edit_input,
            create_branch_input,
            create_branch_checkout_enabled: true,
            create_branch_source_target: String::new(),
            worktree_ref_source_target: WorktreeSource::Revision(String::new()),
            suppress_worktree_submit_after_ref_enter: false,
            suppress_popover_close_after_action: false,
            create_branch_from_ref_checkout_focus_handle,
            create_branch_from_ref_focus,
            create_tag_annotated: false,
            create_tag_annotated_focus_handle,
            filesystem_conflict_apply_to_all: false,
            filesystem_conflict_apply_to_all_focus_handle,
            worktree_remove_delete_branch: false,
            worktree_remove_delete_branch_focus_handle,
            checkout_remote_branch_focus,
            stash_message_input,
            stash_prompt: None,
            stash_focus,
            stash_picker_prompt_selected_index: None,
            file_history_file_picker_selected_index: None,
            file_history_file_picker_query: String::new(),
            #[cfg(test)]
            file_browser_loads_for_tests: 0,
            file_history_file_picker_search_input: None,
            stash_picker_search_input: None,
            commit_prompt_message_drafts: FxHashMap::default(),
            pending_commit_prompts: FxHashMap::default(),
            commit_prompt_message_input,
            commit_prompt_message_scroll,
            commit_prompt_focus,
            clone_repo_browse_focus_handle,
            squash_cancel_focus_handle,
            squash_submit_focus_handle,
            rebase_onto_submit_focus_handle,
            clone_repo_focus,
            create_tag_focus,
            remote_add_focus,
            remote_edit_focus,
            push_upstream_focus,
            push_upstream_remote_focus_handle,
            push_upstream_remote_menu_open: false,
            push_upstream_remote_selected_index: None,
            worktree_browse_focus_handle,
            worktree_focus,
            submodule_advanced_focus_handle,
            submodule_force_focus_handle,
            submodule_focus,
            push_upstream_branch_input,
            worktree_path_input,
            worktree_suggested_path: None,
            worktree_ref_input,
            worktree_new_branch_input,
            worktree_add_create_branch: true,
            worktree_add_create_branch_focus_handle,
            worktree_add_open_after: false,
            submodule_url_input,
            submodule_path_input,
            submodule_ref_input,
            submodule_branch_input,
            submodule_name_input,
            submodule_add_advanced_expanded: false,
            submodule_force_enabled: false,
            rebase_reword_input,
            rebase_reword_description_input,
            rebase_reword_description_scroll,
        }
    }

    pub(in crate::view) fn is_kind_open(&self, kind: &PopoverKind) -> bool {
        self.popover.as_ref() == Some(kind)
    }

    pub(in crate::view) fn hook_activity_workflow_repo_id(&self) -> Option<RepoId> {
        match self.popover.as_ref() {
            Some(PopoverKind::HookActivity { repo_id, .. }) => Some(*repo_id),
            _ => None,
        }
    }

    pub(in crate::view) fn is_hook_activity_workflow_open(&self) -> bool {
        self.hook_activity_workflow_repo_id().is_some()
    }

    #[cfg(test)]
    pub(in crate::view) fn error_details_text_for_test(
        &self,
        key: &str,
    ) -> Option<Entity<components::TextInput>> {
        self.error_details_text.input_for_test(key)
    }

    #[cfg(test)]
    pub(in crate::view) fn hook_activity_text_for_test(
        &self,
        key: &str,
    ) -> Entity<components::TextInput> {
        self.hook_activity_text.input_for_test(key)
    }

    #[cfg(test)]
    pub(in crate::view) fn hook_activity_output_offset_for_test(&self) -> Point<Pixels> {
        self.hook_activity_output_scroll.offset()
    }

    #[cfg(test)]
    pub(in crate::view) fn hook_activity_output_is_near_bottom_for_test(&self) -> bool {
        scroll_is_near_bottom(&self.hook_activity_output_scroll, px(24.0))
    }

    #[cfg(test)]
    pub(in crate::view) fn hook_activity_hooks_are_near_bottom_for_test(&self) -> bool {
        scroll_is_near_bottom(&self.hook_activity_hooks_scroll, px(24.0))
    }

    #[cfg(test)]
    pub(in crate::view) fn scroll_hook_activity_hooks_to_top_for_test(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        self.hook_activity_hooks_scroll
            .set_offset(point(px(0.0), px(0.0)));
        cx.notify();
    }

    #[cfg(test)]
    pub(in crate::view) fn scroll_hook_activity_output_to_top_for_test(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        self.hook_activity_output_scroll
            .set_offset(point(px(0.0), px(0.0)));
        cx.notify();
    }

    #[cfg(test)]
    pub(in crate::view) fn scroll_hook_activity_output_to_bottom_for_test(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        self.hook_activity_output_scroll.scroll_to_bottom();
        cx.notify();
    }

    pub(in crate::view) fn minimize_hook_activity(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(PopoverKind::HookActivity { repo_id, .. }) = self.popover.as_ref() else {
            return;
        };
        let repo_id = *repo_id;
        let active_chains = self
            .state
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .into_iter()
            .flat_map(|repo| repo.feedback.hook_activity.iter())
            .filter(|operation| operation.is_reportable() && operation.status.is_active())
            .map(|operation| (repo_id, operation.id))
            .collect::<Vec<_>>();
        let _ = self.root_view.request(
            RootRequest::MinimizeHookActivity {
                repo_id,
                active_chains: active_chains.into_iter().collect(),
            },
            None,
            cx,
        );
        self.close_popover(cx);
    }

    pub(super) fn close_hook_activity(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(PopoverKind::HookActivity { repo_id, .. }) = self.popover.as_ref() else {
            return;
        };
        let repo_id = *repo_id;
        let _ = self
            .root_view
            .request(RootRequest::ResumeHookActivityAutoOpen(repo_id), None, cx);
        self.close_popover(cx);
    }

    pub(super) fn dismiss_hook_activity_workflow(
        &mut self,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        match self.popover.clone() {
            Some(PopoverKind::HookActivity { .. }) => {
                self.minimize_hook_activity(cx);
                true
            }
            _ => false,
        }
    }

    /// Asks for the open cherry-pick/revert confirmation's parent list when no
    /// answer is loaded and none is on its way.
    fn request_confirm_dialog_parents(&mut self) {
        let (repo_id, commit_id) = match self.popover.as_ref() {
            Some(
                PopoverKind::CherryPickCommitConfirm { repo_id, commit_id }
                | PopoverKind::RevertCommitConfirm { repo_id, commit_id },
            ) => (*repo_id, commit_id.clone()),
            _ => return,
        };
        let Some(repo) = self.state.repos.iter().find(|repo| repo.id == repo_id) else {
            return;
        };
        if matches!(
            &repo.history_state.commit_details,
            Loadable::Ready(details) if details.id == commit_id
        ) {
            return;
        }
        let lookup = &repo.history_state.mainline_lookup;
        if lookup.reference.as_ref() == Some(&commit_id)
            && !matches!(lookup.result, Loadable::NotLoaded)
        {
            return;
        }
        self.store.dispatch(Msg::ResolveCommitLookup {
            repo_id,
            reference: commit_id,
            purpose: gitcomet_state::model::CommitLookupPurpose::MainlineParents,
        });
    }

    #[cfg(test)]
    pub(in crate::view) fn file_browser_loads_for_tests(&self) -> usize {
        self.file_browser_loads_for_tests
    }

    #[cfg(test)]
    pub(in crate::view) fn file_history_picker_input_for_tests(
        &self,
    ) -> Option<Entity<components::TextInput>> {
        self.file_history_file_picker_search_input.clone()
    }

    #[cfg(test)]
    pub(in crate::view) fn file_history_picker_selected_for_tests(&self) -> Option<usize> {
        self.file_history_file_picker_selected_index
    }

    #[cfg(test)]
    pub(in crate::view) fn file_history_picker_rows_for_tests(
        &self,
        query: &str,
    ) -> Vec<std::path::PathBuf> {
        file_history_file_picker::nav_targets(self, query)
    }

    #[cfg(test)]
    pub(in crate::view) fn popover_kind_for_tests(&self) -> Option<PopoverKind> {
        self.popover.clone()
    }

    #[cfg(test)]
    pub(in crate::view) fn popover_point_for_tests(&self) -> Option<Point<Pixels>> {
        match self.popover_anchor {
            Some(PopoverAnchor::Point(at)) => Some(at),
            _ => None,
        }
    }

    /// The open menu's entry labels, extension entries included.
    #[cfg(test)]
    pub(in crate::view) fn open_menu_labels_for_test(
        &self,
        cx: &gpui::Context<Self>,
    ) -> Vec<String> {
        self.popover
            .as_ref()
            .and_then(|kind| self.context_menu_model(kind, cx))
            .map(|model| {
                model
                    .entry_labels()
                    .into_iter()
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub(in crate::view) fn popover_opened_from_diff_panel_for_tests(&self) -> bool {
        self.popover_opened_from_diff_panel
    }

    #[cfg(test)]
    pub(in crate::view) fn context_menu_focus_handle_for_tests(&self) -> FocusHandle {
        self.context_menu_focus_handle.clone()
    }

    #[cfg(test)]
    pub(in crate::view) fn context_menu_selected_ix_for_tests(&self) -> Option<usize> {
        self.context_menu_selected_ix
    }

    /// The box the open popover hangs off, when it was anchored to one.
    #[cfg(test)]
    pub(in crate::view) fn popover_anchor_bounds_for_tests(&self) -> Option<Bounds<Pixels>> {
        match self.popover_anchor {
            Some(PopoverAnchor::Bounds(bounds)) => Some(bounds),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(in crate::view) fn worktree_path_input_text_for_tests(&self, app: &gpui::App) -> String {
        self.worktree_path_input.read(app).text().to_string()
    }

    /// Whether the unsaved-edits confirmation is the popover on screen.
    ///
    /// Asked by the close/quit path instead of a mirrored bool: that dialog
    /// blocks every further close while it is up, and a mirror that missed a
    /// dismissal wedged the window shut for the rest of the session.
    pub(in crate::view) fn showing_unsaved_file_edits_prompt(&self) -> bool {
        matches!(self.popover, Some(PopoverKind::UnsavedFileEditsConfirm(_)))
    }

    pub(in crate::view) fn has_open_popover(&self) -> bool {
        self.popover.is_some()
    }

    /// The file-operation dialog on screen, if any.
    pub(in crate::view) fn open_filesystem_prompt_id(&self) -> Option<u64> {
        self.popover.as_ref().and_then(filesystem_prompt_id)
    }

    /// Like [`Self::showing_unsaved_file_edits_prompt`], for the close-guard
    /// confirmation.
    pub(in crate::view) fn close_guard_action(&self) -> Option<&TerminalShutdownAction> {
        match &self.popover {
            Some(PopoverKind::CloseGuardConfirm(prompt)) => Some(&prompt.action),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn activate_closed_repo_picker_entry_for_test(
        &mut self,
        path: std::path::PathBuf,
        cx: &mut gpui::Context<Self>,
    ) {
        repo_picker::activate(self, repo_picker::RepoPickerEntry::Closed(path), cx);
    }

    /// The toast host's errors changed: repaint the error details dialog, or
    /// close it once none is left.
    pub(in crate::view) fn error_notices_changed(
        &mut self,
        errors: usize,
        cx: &mut gpui::Context<Self>,
    ) {
        if !matches!(self.popover, Some(PopoverKind::ErrorDetails { .. })) {
            return;
        }
        if errors == 0 {
            self.close_popover(cx);
        } else {
            cx.notify();
        }
    }

    pub(in crate::view) fn bind_diff_pane(&mut self, pane: Entity<DiffRenderer>, cx: &App) {
        self.store = pane.read(cx).store.clone();
        if let Some(state) = self.store.snapshot() {
            self.state = state;
        }
        self.diff_renderer = pane;
    }

    pub(in crate::view) fn restore_history_binding(&mut self) {
        if self.diff_renderer.entity_id() != self.primary_diff_renderer.entity_id() {
            self.store = self.history_store.clone();
            self.diff_renderer = self.primary_diff_renderer.clone();
            if let Some(state) = self.store.snapshot() {
                self.state = state;
            }
        }
    }

    pub(super) fn diff_menu_invalidated_by(&self, next: &AppState) -> bool {
        if !matches!(
            self.popover,
            Some(
                PopoverKind::DiffHunkMenu { .. }
                    | PopoverKind::DiffEditorMenu { .. }
                    | PopoverKind::TextFormatMenu { .. }
                    | PopoverKind::ConflictResolverChunkMenu { .. }
                    | PopoverKind::ConflictResolverInputRowMenu { .. }
                    | PopoverKind::ConflictResolverOutputMenu { .. }
            )
        ) {
            return false;
        }
        let current = self.active_repo();
        let next = match self.store.binding {
            Some(binding) => binding.repository(next),
            None => self.active_repo_index.get(next),
        };
        let Some((current, next)) = current.zip(next) else {
            return current.is_some() || next.is_some();
        };
        if current.id != next.id || current.lifetime() != next.lifetime() {
            return true;
        }
        let Some((old, new)) = self
            .bound_diff_state(current)
            .zip(self.bound_diff_state(next))
        else {
            return true;
        };
        old.diff_target != new.diff_target
            || old.diff_target_rev != new.diff_target_rev
            || old.diff_rev != new.diff_rev
            || old.diff_file_rev != new.diff_file_rev
            || old.inline_submodule_diff_rev != new.inline_submodule_diff_rev
            || old.content_preview != new.content_preview
            || old.edit_mode != new.edit_mode
            || new.diff_reload_in_flight
    }

    fn open_menu_model(&self, cx: &gpui::Context<Self>) -> Option<ContextMenuModel> {
        self.popover
            .as_ref()
            .and_then(|kind| self.context_menu_model(kind, cx))
    }

    /// After new state: repaints the open menu when its model differs from
    /// `shown`, and keeps the keyboard selection on the same action.
    fn follow_open_menu(&mut self, shown: Option<ContextMenuModel>, cx: &mut gpui::Context<Self>) {
        let menu = self.open_menu_model(cx);
        if menu == shown {
            return;
        }
        cx.notify();
        let selected = shown.and_then(|shown| {
            self.context_menu_selected_ix
                .and_then(|ix| context_menu::selection_key(&shown, ix))
        });
        if let (Some(selected), Some(menu)) = (selected, menu) {
            self.context_menu_selected_ix = (0..menu.items.len())
                .find(|ix| context_menu::selection_key(&menu, *ix).as_ref() == Some(&selected))
                .or_else(|| menu.first_selectable());
        }
    }

    pub(in crate::view) fn close_popover(&mut self, cx: &mut gpui::Context<Self>) {
        self.close_popover_with_resolution(false, cx);
    }

    pub(in crate::view) fn close_resolved_popover(&mut self, cx: &mut gpui::Context<Self>) {
        self.close_popover_with_resolution(true, cx);
    }

    fn close_popover_with_resolution(&mut self, resolved: bool, cx: &mut gpui::Context<Self>) {
        self.stash_prompt = None;
        if !resolved {
            self.dismiss_open_force_prompt();
        }
        if let Some(PopoverKind::Repo {
            repo_id,
            kind: RepoPopoverKind::DisableBareModeConfirm,
        }) = self.popover.as_ref()
        {
            self.store
                .dispatch(Msg::ClearBareConversionPreview { repo_id: *repo_id });
        }
        self.prepare_worktree_menu_location(None, cx);
        let application_close = match self.popover.as_ref() {
            Some(PopoverKind::UnsavedFileEditsConfirm(prompt)) => {
                matches!(prompt.action, UnsavedFileEditsAction::QuitApp)
            }
            Some(PopoverKind::TerminalShutdownConfirm(prompt)) => {
                matches!(prompt.action, TerminalShutdownAction::QuitApp)
            }
            Some(PopoverKind::CloseGuardConfirm(prompt)) => {
                matches!(prompt.action, TerminalShutdownAction::QuitApp)
            }
            _ => false,
        };
        if !resolved && application_close {
            crate::app::cancel_pending_restart(cx);
        }
        let dismissing_unsaved_prompt = self.showing_unsaved_file_edits_prompt();
        let dismissed_filesystem_prompt = self.open_filesystem_prompt_id();
        let dismissing_hook_activity = self.is_hook_activity_workflow_open();
        if dismissing_hook_activity {
            self.hook_activity_text = Default::default();
        }
        self.error_details_selected = None;
        self.error_details_text = Default::default();
        self.extension_dialog = None;
        self.save_commit_prompt_draft(cx);
        self.sync_popover_overlays(None, cx);
        self.popover = None;
        self.repository_names = Default::default();
        self.popover_anchor = None;
        if self.diff_renderer.entity_id() != self.primary_diff_renderer.entity_id() {
            let pane = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = pane.update(cx, |this, _| {
                    if this.popover.is_none() {
                        this.restore_history_binding();
                    }
                });
            });
        }
        self.cancel_tag_push_previews();
        self.push_upstream_tag_mode = None;
        self.context_menu_scroll.set_offset(point(px(0.0), px(0.0)));
        self.context_menu_row_extents.borrow_mut().clear();
        self.context_menu_placement.borrow_mut().reset();
        self.context_menu_arrows.reset();
        self.pin_menu_entries = None;
        self.context_menu_selected_ix = None;
        self.expanded_history_ref = None;
        self.picker_row_menu = None;
        self.menu_invoker_focus = None;
        self.focus_return = None;
        self.markdown_image_approval = None;
        self.extension_menu_items.clear();
        self.notify_fingerprint.clear();
        self.sync_titlebar_app_menu_state(cx);
        self.clear_active_context_menu_invoker(cx);
        let root_view = self.root_view.clone();
        cx.defer(move |cx| {
            root_view.request(
                RootRequest::PopoverClosed {
                    dismissing_unsaved_prompt,
                    dismissing_hook_activity,
                    dismissed_filesystem_prompt,
                },
                None,
                cx,
            );
        });
        cx.notify();
    }

    pub(in crate::view) fn dismiss_context_menu(&mut self, cx: &mut gpui::Context<Self>) {
        if self.popover.as_ref().is_some_and(popover_is_context_menu) {
            self.close_popover(cx);
        }
    }

    pub(in crate::view) fn dismiss_stale_terminal_menu(&mut self, cx: &mut gpui::Context<Self>) {
        if let Some(PopoverKind::TerminalMenu {
            repo_id,
            session_seq,
            ..
        }) = self.popover
            && self.root_view.upgrade().is_none_or(|root| {
                root.read(cx)
                    .terminal_viewport_for_session(repo_id, session_seq)
                    .is_none()
            })
        {
            self.close_popover(cx);
        }
    }

    pub(in crate::view) fn close_popover_and_restore_focus(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let menu_invoker_focus = self.menu_invoker_focus.take();
        let focus_return = self.focus_return.take();
        let restore_diff_panel_focus = matches!(
            self.popover,
            Some(
                PopoverKind::ChangeTrackingSettings
                    | PopoverKind::DiffMenu(DiffMenu::ContentMode)
                    | PopoverKind::TextFormatMenu { .. }
                    | PopoverKind::WebLinkMenu { .. }
                    | PopoverKind::LocalFileLinkMenu { .. }
                    | PopoverKind::DiffMenu(DiffMenu::Actions)
                    | PopoverKind::MergetoolSettingsMenu
                    | PopoverKind::DiffHunkMenu { .. }
                    | PopoverKind::DiffEditorMenu { .. }
            ) // A web link menu can also be opened from a commit message in the
              // details pane, and handing that click's focus to the diff panel would
              // move the keyboard somewhere the user never was.
        ) && self.popover_opened_from_diff_panel;
        self.close_popover(cx);
        if let Some(focus) = focus_return {
            window.focus(&focus, cx);
        } else if restore_diff_panel_focus {
            let focus = self.diff_renderer.read(cx).diff_panel_focus_handle.clone();
            window.focus(&focus, cx);
        } else if let Some(focus) = menu_invoker_focus {
            window.focus(&focus, cx);
        }
    }

    pub(in crate::view) fn is_open(&self) -> bool {
        self.popover.is_some()
    }

    pub(in crate::view) fn has_anchored_overlay(&self) -> bool {
        self.is_open()
            && (self.picker_row_menu.is_some()
                || !matches!(self.popover_anchor, Some(PopoverAnchor::Centered)))
    }

    /// A form the user fills in. Escape dismisses it through
    /// `dismiss_prompt_popover`, and a picker's search field inside it is one
    /// of its fields rather than the list's navigator.
    pub(super) fn popover_is_prompt(&self) -> bool {
        matches!(
            self.popover,
            Some(PopoverKind::CreateBranchFromRefPrompt { .. })
                | Some(PopoverKind::RenameBranchPrompt { .. })
                | Some(PopoverKind::StashBranchPrompt { .. })
                | Some(PopoverKind::CheckoutRemoteBranchPrompt { .. })
                | Some(PopoverKind::StashPrompt(_))
                | Some(PopoverKind::CommitPrompt { .. })
                | Some(PopoverKind::CloneRepo)
                | Some(PopoverKind::CreateTagPrompt { .. })
                | Some(PopoverKind::SquashPrompt { .. })
                | Some(PopoverKind::PushSetUpstreamPrompt { .. })
                | Some(PopoverKind::Repo {
                    kind: RepoPopoverKind::Remote(RemotePopoverKind::AddPrompt),
                    ..
                })
                | Some(PopoverKind::Repo {
                    kind: RepoPopoverKind::Remote(RemotePopoverKind::EditUrlPrompt { .. }),
                    ..
                })
                | Some(PopoverKind::Repo {
                    kind: RepoPopoverKind::Worktree(WorktreePopoverKind::AddPrompt),
                    ..
                })
                | Some(PopoverKind::Repo {
                    kind: RepoPopoverKind::Submodule(SubmodulePopoverKind::AddPrompt),
                    ..
                })
                | Some(PopoverKind::Repo {
                    kind: RepoPopoverKind::Submodule(
                        SubmodulePopoverKind::ChangePointerPrompt { .. }
                    ),
                    ..
                })
        ) || self.popover.as_ref().is_some_and(popover_is_confirm_dialog)
    }

    /// A force prompt lives in shared state and must be dismissed there too,
    /// or the same refusal could not offer it again.
    fn dismiss_open_force_prompt(&self) {
        if let Some(PopoverKind::ForceRemoveWorktreeConfirm(prompt)) = self.popover.as_ref() {
            self.store.dispatch(Msg::DismissForceRemoveWorktreePrompt {
                prompt: prompt.clone(),
            });
        }
        if let Some(PopoverKind::ForceDeleteBranchConfirm(prompt)) = self.popover.as_ref() {
            self.store.dispatch(Msg::DismissForceDeleteBranchPrompt {
                prompt: prompt.clone(),
            });
        }
    }

    pub(in crate::view) fn dismiss_prompt_popover(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.stash_prompt.is_some() && self.picker_row_menu.is_some() {
            picker_row_menu::close(self, cx);
            return;
        }
        if self
            .stash_prompt
            .as_deref()
            .is_some_and(|state| state.submitting)
        {
            return;
        }
        if self.resolve_open_branch_exists_prompt(BranchExistsChoice::Cancel) {
            self.close_popover(cx);
            return;
        }
        if self.popover.as_ref().is_some_and(popover_is_confirm_dialog) {
            self.close_popover_and_restore_focus(window, cx);
            return;
        }
        match self.popover.as_ref() {
            Some(PopoverKind::CreateBranchFromRefPrompt { .. })
            | Some(PopoverKind::RenameBranchPrompt { .. })
            | Some(PopoverKind::StashBranchPrompt { .. })
            | Some(PopoverKind::StashPrompt(_))
            | Some(PopoverKind::CommitPrompt { .. })
            | Some(PopoverKind::StashPickerPrompt { .. })
            | Some(PopoverKind::FileHistoryFilePicker { .. })
            | Some(PopoverKind::Repo {
                kind: RepoPopoverKind::Submodule(SubmodulePopoverKind::ChangePointerPrompt { .. }),
                ..
            })
            | Some(PopoverKind::Repo {
                kind: RepoPopoverKind::Annex(AnnexPopoverKind::Prompt(_)),
                ..
            }) => self.dismiss_inline_popover(window, cx),
            Some(PopoverKind::CloneRepo)
            | Some(PopoverKind::CreateTagPrompt { .. })
            | Some(PopoverKind::SquashPrompt { .. })
            | Some(PopoverKind::CheckoutRemoteBranchPrompt { .. })
            | Some(PopoverKind::PushSetUpstreamPrompt { .. })
            | Some(PopoverKind::Repo {
                kind: RepoPopoverKind::Remote(RemotePopoverKind::AddPrompt),
                ..
            })
            | Some(PopoverKind::Repo {
                kind: RepoPopoverKind::Remote(RemotePopoverKind::EditUrlPrompt { .. }),
                ..
            })
            | Some(PopoverKind::Repo {
                kind: RepoPopoverKind::Worktree(WorktreePopoverKind::AddPrompt),
                ..
            })
            | Some(PopoverKind::Repo {
                kind: RepoPopoverKind::Submodule(SubmodulePopoverKind::AddPrompt),
                ..
            }) => self.close_popover(cx),
            _ => {}
        }
    }

    pub(super) fn dismiss_prompt(
        &mut self,
        _: &crate::view::PopoverPromptDismiss,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.dismiss_hook_activity_workflow(window, cx) || self.dismiss_stash_search(window, cx)
        {
            cx.stop_propagation();
            return;
        }
        if !self.popover_is_prompt() {
            return;
        }

        self.dismiss_prompt_popover(window, cx);
        cx.stop_propagation();
    }

    pub(super) fn dismiss_inline_popover(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.close_popover(cx);
        let focus = self.diff_renderer.read(cx).diff_panel_focus_handle.clone();
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(super) fn clear_truncated_tooltip(&self, cx: &mut gpui::Context<Self>) {
        let _ = self.tooltip_host.update(cx, |host, cx| {
            host.clear_tooltip(cx);
        });
    }

    fn sync_popover_overlays(&mut self, kind: Option<&PopoverKind>, cx: &mut gpui::Context<Self>) {
        self.menu_generation = self.menu_generation.wrapping_add(1);
        self.submenus.clear();
        self.clear_truncated_tooltip(cx);
        tooltip::set_window_tooltips_suppressed(self.window_id, kind.is_some(), cx);
        self.diff_settings_subscription = matches!(
            kind,
            Some(PopoverKind::DiffMenu(_) | PopoverKind::MergetoolSettingsMenu)
        )
        .then(|| cx.observe(&self.diff_renderer, |_, _, cx| cx.notify()));
    }

    pub(in crate::view) fn open_popover_at(
        &mut self,
        kind: impl Into<PopoverRequest>,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let kind: PopoverRequest = kind.into();
        self.open_popover(kind, PopoverAnchor::Point(anchor), window, cx);
    }

    pub(in crate::view) fn open_popover_centered(
        &mut self,
        kind: impl Into<PopoverRequest>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let kind: PopoverRequest = kind.into();
        self.open_popover(kind, PopoverAnchor::Centered, window, cx);
    }

    pub(in crate::view) fn open_popover_for_bounds(
        &mut self,
        kind: impl Into<PopoverRequest>,
        anchor_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let kind: PopoverRequest = kind.into();
        self.open_popover(kind, PopoverAnchor::Bounds(anchor_bounds), window, cx);
    }

    /// Repository opens and cancelled background reads can leave a picker
    /// or branch prompt with no list. A folded sidebar won't request one.
    fn retry_unloaded_stashes(&self) {
        let Some(
            PopoverKind::StashPickerPrompt { repo_id, .. }
            | PopoverKind::StashBranchPrompt { repo_id, .. },
        ) = &self.popover
        else {
            return;
        };
        if let Some(repo) = self.state.repos.iter().find(|repo| repo.id == *repo_id)
            && matches!(repo.open, Loadable::Ready(()))
            && matches!(repo.stashes, Loadable::NotLoaded)
        {
            self.store.dispatch(Msg::LoadStashes { repo_id: *repo_id });
        }
    }

    pub(super) fn request_lazy_popover_repo_data(&self, kind: &PopoverKind) {
        let repo_id = match kind {
            PopoverKind::CommitMenu { repo_id, .. } | PopoverKind::TagMenu { repo_id, .. } => {
                Some(*repo_id)
            }
            PopoverKind::PreviousCommitMessagesMenu { repo_id }
            | PopoverKind::StashPickerPrompt { repo_id, .. } => Some(*repo_id),
            PopoverKind::BranchPicker { .. } => self.state.active_repo,
            PopoverKind::UpstreamPicker { repo_id, .. } => Some(*repo_id),
            _ => None,
        };
        let Some(repo_id) = repo_id else {
            return;
        };
        let Some(repo) = self.state.repos.iter().find(|repo| repo.id == repo_id) else {
            return;
        };

        if matches!(
            kind,
            PopoverKind::BranchPicker { .. } | PopoverKind::UpstreamPicker { .. }
        ) {
            // Decorates the checkout and upstream pickers' shared branch rows;
            // load once, retry on error.
            if matches!(repo.ref_metadata, Loadable::NotLoaded | Loadable::Error(_)) {
                self.store.dispatch(Msg::LoadRefMetadata { repo_id });
            }
            // Remote branches arrive with the repo's normal refresh; the picker
            // just omits the Remote section until they do.
            return;
        }

        if matches!(kind, PopoverKind::StashPickerPrompt { .. }) {
            if matches!(repo.stashes, Loadable::NotLoaded | Loadable::Error(_))
                || repo.stashes.ready().is_some_and(|rows| rows.is_empty())
            {
                self.store.dispatch(Msg::LoadStashes { repo_id });
            }
            return;
        }

        if matches!(kind, PopoverKind::PreviousCommitMessagesMenu { .. }) {
            if matches!(
                repo.recent_commit_messages,
                Loadable::NotLoaded | Loadable::Error(_)
            ) {
                self.store
                    .dispatch(Msg::LoadRecentCommitMessages { repo_id, limit: 10 });
            }
            return;
        }

        if matches!(repo.tags, Loadable::NotLoaded | Loadable::Error(_)) {
            self.store.dispatch(Msg::LoadTags { repo_id });
        }
        if matches!(repo.remote_tags, Loadable::NotLoaded | Loadable::Error(_)) {
            self.store.dispatch(Msg::LoadRemoteTags { repo_id });
        }
    }

    pub(super) fn open_popover(
        &mut self,
        kind: impl Into<PopoverRequest>,
        anchor: PopoverAnchor,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let PopoverRequest {
            kind,
            invoker,
            focus_return,
            new_source,
            markdown_image_approval,
            extension_items,
        } = kind.into();
        if let Some(repo_id) = kind.working_tree_repository(self.active_repo_id())
            && self.repository_is_bare(repo_id)
        {
            self.explain_working_tree_required(cx);
            return;
        }
        self.focus_return = focus_return;
        self.markdown_image_approval = markdown_image_approval;
        self.extension_menu_items = extension_items;
        // Branch-collision prompts are also held in shared state. Replacing one
        // without resolving it leaves that state occupied, so the same
        // collision cannot emit a fresh prompt later.
        if self.popover.as_ref() != Some(&kind) {
            self.resolve_open_branch_exists_prompt(BranchExistsChoice::Cancel);
            self.dismiss_open_force_prompt();
            // An extension's dialog this popover does not show is gone, and
            // its extension is told.
            if self.extension_dialog.as_ref().is_some_and(
                |dialog| !matches!(kind, PopoverKind::Hosted { id, .. } if id == dialog.id),
            ) {
                self.extension_dialog = None;
            }
            // A displaced file-operation dialog comes back once this one closes.
            if let Some(prompt_id) = self.open_filesystem_prompt_id() {
                let root_view = self.root_view.clone();
                cx.defer(move |cx| {
                    let _ = root_view.request(
                        RootRequest::FilesystemDialogDisplaced(prompt_id),
                        None,
                        cx,
                    );
                });
            }
        }
        self.save_commit_prompt_draft(cx);
        self.sync_popover_overlays(Some(&kind), cx);
        self.request_lazy_popover_repo_data(&kind);
        if matches!(
            kind,
            PopoverKind::RepoPicker { .. } | PopoverKind::RepoTabMenu { .. }
        ) {
            self.cached_workspaces = crate::workspaces::workspaces(cx);
            // This method can run from a listener owned by the root view, so
            // reading that entity here would re-enter an in-progress update.
            // The group manager already owns the same window-to-group mapping.
            self.cached_workspace_id =
                crate::workspaces::workspace_for_window(cx, window.window_handle().window_id())
                    .map(|group| group.id);
        }
        if let PopoverKind::ForcePushConfirm { repo_id } = &kind {
            self.force_push_lease = self
                .state
                .repos
                .iter()
                .find(|repo| repo.id == *repo_id)
                .and_then(crate::view::force_push_lease);
        }
        if let PopoverKind::CherryPickCommitConfirm { repo_id, commit_id }
        | PopoverKind::RevertCommitConfirm { repo_id, commit_id } = &kind
        {
            self.commit_mainline = None;
            // History rows can omit a merge's parents; the dialogs wait for
            // the commit object's own list.
            self.store.dispatch(Msg::ResolveCommitLookup {
                repo_id: *repo_id,
                reference: commit_id.clone(),
                purpose: gitcomet_state::model::CommitLookupPurpose::MainlineParents,
            });
        }
        let is_context_menu = popover_is_context_menu(&kind);
        self.prepare_worktree_menu_location(Some(&kind), cx);
        self.menu_invoker_focus = if is_context_menu
            || matches!(
                &kind,
                PopoverKind::StageConflictMarkersConfirm { .. }
                    | PopoverKind::CherryPickCommitConfirm { .. }
                    | PopoverKind::InteractiveCherryPickConfirm { .. }
                    | PopoverKind::RevertCommitConfirm { .. }
                    | PopoverKind::ApplyFileChangeConfirm { .. }
            ) {
            window
                .focused(cx)
                .filter(|focus| *focus != self.context_menu_focus_handle)
                .or_else(|| {
                    (!new_source)
                        .then(|| self.menu_invoker_focus.clone())
                        .flatten()
                })
        } else {
            None
        };
        // The diff panel takes focus on any left press inside it, so its focus
        // state at open time is a faithful record of where the click landed.
        self.popover_opened_from_diff_panel = self
            .diff_renderer
            .read(cx)
            .diff_panel_focus_handle
            .is_focused(window);
        // The remote picker opens from a shortcut or menu, never from a row, so
        // a row lit by an earlier right-click must not stay lit behind it.
        let opened_from_row = !matches!(
            &kind,
            PopoverKind::Repo {
                kind: RepoPopoverKind::Remote(RemotePopoverKind::OpenInBrowserMenu),
                ..
            }
        );
        let keep_active_invoker = (is_context_menu && opened_from_row)
            || matches!(
                &kind,
                PopoverKind::CreateBranchFromRefPrompt { .. }
                    | PopoverKind::RenameBranchPrompt { .. }
                    | PopoverKind::StashBranchPrompt { .. }
                    | PopoverKind::StashPrompt(_)
                    | PopoverKind::CommitPrompt { .. }
                    | PopoverKind::StashPickerPrompt { .. }
                    | PopoverKind::FileHistoryFilePicker { .. }
                    // Opened from the AUTHOR column header, which stays
                    // highlighted while its dropdown is up.
                    | PopoverKind::HistoryAuthorFilter { .. }
                    // Action-bar badges stay lit while their picker is open.
                    // Scoped to Checkout: the Delete picker is opened from the
                    // sidebar context menu, whose invoker must still be cleared.
                    | PopoverKind::BranchPicker {
                        purpose: BranchPickerPurpose::Checkout,
                    }
                    | PopoverKind::UpstreamPicker { .. }
                    | PopoverKind::Repo {
                        kind: RepoPopoverKind::Worktree(WorktreePopoverKind::BadgePicker),
                        ..
                    }
            );
        if new_source {
            self.active_invoker = invoker;
        } else if !keep_active_invoker {
            self.active_invoker = None;
        }
        self.publish_active_context_menu_invoker(cx);

        self.stash_prompt = None;
        self.popover_anchor = Some(anchor);
        self.cancel_tag_push_previews();
        self.push_upstream_tag_mode = None;
        self.context_menu_scroll.set_offset(point(px(0.0), px(0.0)));
        self.context_menu_row_extents.borrow_mut().clear();
        self.context_menu_placement.borrow_mut().reset();
        self.context_menu_arrows.reset();
        self.pin_menu_entries = None;
        self.context_menu_selected_ix = None;
        // A ref picked from the row's ref list opens with its actions showing.
        self.expanded_history_ref = match &kind {
            PopoverKind::CommitMenu {
                refs: CommitMenuRefs::Only(target),
                ..
            } => Some(target.clone()),
            _ => None,
        };
        self.repo_picker_selected_index = None;
        self.repo_picker_search_query.clear();
        // Belongs with the reset above, not with the RepoPicker arm below: every
        // popover kind draws `row_menu_layer`, so a menu left over from a closed
        // picker would spread its occluding scrim over an unrelated popover.
        self.picker_row_menu = None;
        self.branch_picker_selected_index = None;
        self.upstream_picker_selected_index = None;
        self.worktree_picker_selected_index = None;
        self.worktree_badge_picker_selected_index = None;
        self.submodule_picker_selected_index = None;
        self.history_author_filter_selected_index = None;
        // Rows are keyed by the data they were built from, so a stale slot can
        // only be reused when that data is unchanged. Dropping them on open still
        // keeps the memory from outliving the picker that needed it.
        self.branch_picker_rows_cache.clear();
        self.upstream_picker_rows_cache.clear();
        self.worktree_badge_picker_rows_cache.clear();
        self.repo_picker_rows_cache.clear();
        self.stash_picker_rows_cache.clear();
        self.file_history_file_picker_rows_cache.clear();
        self.submodule_picker_rows_cache.clear();
        self.worktree_picker_rows_cache.clear();
        self.branch_ref_rows_cache.clear();
        self.history_author_rows_cache.clear();
        if is_context_menu {
            self.popover = Some(kind);
            self.context_menu_selected_ix = self
                .popover
                .as_ref()
                .and_then(|kind| self.context_menu_model(kind, cx))
                .and_then(|m| m.first_selectable());
            self.sync_tag_push_previews(cx);
            window.focus(&self.context_menu_focus_handle, cx);
        } else {
            match &kind {
                PopoverKind::KeyboardShortcuts => keyboard_shortcuts::open(self, window, cx),
                PopoverKind::ErrorDetails { toast_id } => {
                    self.error_details_selected = Some(*toast_id);
                    self.error_details_text = Default::default();
                    self.error_details_scroll = ScrollHandle::new();
                    self.error_details_rail_scroll = ScrollHandle::new();
                    window.focus(self.tab_scope.container(), cx);
                }
                PopoverKind::HookActivity {
                    repo_id,
                    operation_id,
                } => {
                    let operations = self
                        .state
                        .repos
                        .iter()
                        .find(|repo| repo.id == *repo_id)
                        .map(|repo| repo.feedback.hook_activity.as_slice())
                        .unwrap_or_default();
                    let selected = operation_id
                        .filter(|requested| {
                            operations.iter().any(|operation| {
                                operation.id == *requested && operation.has_activity_details()
                            })
                        })
                        .or_else(|| {
                            operations
                                .iter()
                                .rev()
                                .find(|operation| operation.has_activity_details())
                                .map(|operation| operation.id)
                        });
                    self.hook_activity_selected = selected;
                    self.hook_activity_text = Default::default();
                    self.hook_activity_history_scroll = ScrollHandle::new();
                    self.hook_activity_hooks_scroll = ScrollHandle::new();
                    self.hook_activity_hooks_scroll.scroll_to_bottom();
                    self.hook_activity_output_scroll = ScrollHandle::new();
                    self.hook_activity_output_scroll.scroll_to_bottom();
                }
                PopoverKind::RepoPicker { scope } => self.prepare_repo_picker(*scope, window, cx),
                PopoverKind::BranchPicker { .. } => {
                    let _ = self.ensure_branch_picker_search_input(window, cx);
                }
                PopoverKind::UpstreamPicker { repo_id, branch } => {
                    let _ = self.ensure_upstream_picker_search_input(window, cx);
                    self.upstream_picker_selected_index =
                        upstream_picker::initial_selected_index(self, *repo_id, branch);
                }
                PopoverKind::CreateBranchFromRefPrompt {
                    repo_id,
                    source_selectable,
                    target,
                    name_prefix,
                    ..
                } => {
                    self.create_branch_checkout_enabled = !self
                        .state
                        .repos
                        .iter()
                        .find(|repo| repo.id == *repo_id)
                        .is_some_and(RepoState::is_bare);
                    // The selectable field initially names the current branch.
                    self.create_branch_source_target =
                        if *source_selectable && !target.is_empty() && target != "HEAD" {
                            format!("refs/heads/{target}")
                        } else {
                            target.clone()
                        };
                    if *source_selectable {
                        let _ = self.ensure_branch_picker_search_input(window, cx);
                        if let Some(input) = &self.branch_picker_search_input {
                            input.update(cx, |input, cx| {
                                input.set_text(target.clone(), cx);
                            });
                        }
                    }
                    self.focus_branch_name(name_prefix, window, cx);
                }
                PopoverKind::StashBranchPrompt { .. } => {
                    self.focus_branch_name("", window, cx);
                }
                PopoverKind::RenameBranchPrompt { name, .. }
                | PopoverKind::CheckoutRemoteBranchPrompt { branch: name, .. } => {
                    self.focus_branch_name(name, window, cx);
                }
                PopoverKind::StashPrompt(seed) => self.open_stash_prompt(seed.clone(), window, cx),
                PopoverKind::CommitPrompt { repo_id } => {
                    let draft = self
                        .commit_prompt_message_drafts
                        .get(repo_id)
                        .cloned()
                        .unwrap_or_default();
                    self.commit_prompt_message_input.update(cx, |input, cx| {
                        input.clear_transient_key_presses();
                        input.set_text(draft.to_string(), cx);
                        cx.notify();
                    });
                    self.commit_prompt_message_scroll
                        .set_offset(point(px(0.0), px(0.0)));
                    let focus = self
                        .commit_prompt_message_input
                        .read_with(cx, |i, _| i.focus_handle());
                    window.focus(&focus, cx);
                }
                PopoverKind::StashPickerPrompt { .. } => {
                    let _ = self.ensure_stash_picker_search_input(window, cx);
                    self.stash_picker_prompt_selected_index = Some(0);
                }
                PopoverKind::FileHistoryFilePicker { repo_id } => {
                    let _ = self.ensure_file_history_file_picker_search_input(window, cx);
                    self.file_history_file_picker_selected_index = Some(0);
                    self.file_history_file_picker_query.clear();
                    // Load with the Files tab's current browse point; do not move it.
                    if let Some(repo) = self.active_repo()
                        && repo.file_browser.needs_load()
                    {
                        let source = repo.file_browser.source.clone();
                        self.store.dispatch(Msg::LoadFileBrowser {
                            repo_id: *repo_id,
                            source,
                        });
                        #[cfg(test)]
                        {
                            self.file_browser_loads_for_tests += 1;
                        }
                    }
                }
                PopoverKind::CloneRepo => {
                    let url_text = self
                        .clone_repo_url_input
                        .read_with(cx, |i, _| i.text().to_string());
                    let parent_text = self
                        .clone_repo_parent_dir_input
                        .read_with(cx, |i, _| i.text().to_string());
                    self.clone_repo_url_input.update(cx, |input, cx| {
                        input.clear_transient_key_presses();
                        input.set_text(url_text, cx);
                        cx.notify();
                    });
                    self.clone_repo_parent_dir_input.update(cx, |input, cx| {
                        input.clear_transient_key_presses();
                        input.set_text(parent_text, cx);
                        cx.notify();
                    });
                    let focus = self
                        .clone_repo_url_input
                        .read_with(cx, |i, _| i.focus_handle());
                    window.focus(&focus, cx);
                }
                PopoverKind::SquashPrompt { .. } => {
                    self.squash_prompt_prefilled_range = None;
                    self.squash_message_input.update(cx, |input, cx| {
                        input.clear_transient_key_presses();
                        input.set_text("", cx);
                        cx.notify();
                    });
                    self.squash_description_input.update(cx, |input, cx| {
                        input.clear_transient_key_presses();
                        input.set_text("", cx);
                        cx.notify();
                    });
                    // The preview may already be Ready (e.g. reopening the same
                    // range); prefill immediately rather than waiting for the
                    // next model update.
                    self.sync_squash_prompt_prefill(cx);
                    let focus = self
                        .squash_message_input
                        .read_with(cx, |i, _| i.focus_handle());
                    window.focus(&focus, cx);
                }
                PopoverKind::CreateTagPrompt { .. } => {
                    self.create_tag_annotated =
                        matches!(self.state.default_tag_type, DefaultTagType::Annotated);
                    self.create_tag_input.update(cx, |input, cx| {
                        input.clear_transient_key_presses();
                        input.set_text("", cx);
                        cx.notify();
                    });
                    self.create_tag_message_input.update(cx, |input, cx| {
                        input.set_text("", cx);
                        cx.notify();
                    });
                    let focus = self.create_tag_input.read_with(cx, |i, _| i.focus_handle());
                    window.focus(&focus, cx);
                }
                PopoverKind::Repo {
                    kind: RepoPopoverKind::Remote(RemotePopoverKind::AddPrompt),
                    ..
                } => {
                    self.remote_name_input.update(cx, |input, cx| {
                        input.set_text("", cx);
                        cx.notify();
                    });
                    self.remote_url_input.update(cx, |input, cx| {
                        input.set_text("", cx);
                        cx.notify();
                    });
                    let focus = self
                        .remote_name_input
                        .read_with(cx, |i, _| i.focus_handle());
                    window.focus(&focus, cx);
                }
                PopoverKind::Repo {
                    repo_id,
                    kind: RepoPopoverKind::Remote(RemotePopoverKind::EditUrlPrompt { name, .. }),
                } => {
                    let text = self
                        .state
                        .repos
                        .iter()
                        .find(|r| r.id == *repo_id)
                        .and_then(|r| match &r.remotes {
                            Loadable::Ready(remotes) => remotes
                                .iter()
                                .find(|remote| remote.name.as_str() == name.as_str())
                                .and_then(|remote| remote.url.clone()),
                            _ => None,
                        })
                        .unwrap_or_default();
                    self.remote_url_edit_input.update(cx, |input, cx| {
                        input.set_text(text, cx);
                        cx.notify();
                    });
                    let focus = self
                        .remote_url_edit_input
                        .read_with(cx, |i, _| i.focus_handle());
                    window.focus(&focus, cx);
                }
                PopoverKind::Repo {
                    repo_id,
                    kind: RepoPopoverKind::Worktree(WorktreePopoverKind::AddPrompt),
                } => {
                    let repo = self.state.repos.iter().find(|repo| repo.id == *repo_id);
                    let prefill = self.pending_worktree_add_prefill.take().unwrap_or_else(|| {
                        WorktreeAddPrefill {
                            source: repo
                                .map(worktree_add_prompt::default_worktree_source)
                                .unwrap_or_else(|| WorktreeSource::Revision(String::new())),
                            new_branch: String::new(),
                            open_after: false,
                        }
                    });
                    self.worktree_new_branch_input.update(cx, |input, cx| {
                        input.set_text(prefill.new_branch, cx);
                        cx.notify();
                    });
                    self.worktree_add_create_branch = true;
                    self.worktree_add_open_after = prefill.open_after;
                    self.worktree_ref_source_target = prefill.source;
                    self.worktree_suggested_path =
                        Some(self.worktree_path_input.read(cx).text_snapshot());
                    self.update_worktree_folder(*repo_id, cx);
                    self.suppress_worktree_submit_after_ref_enter = false;
                    let ref_input = self.ensure_branch_picker_search_input(window, cx);
                    // `ensure_*` blanks the input, so the prefilled ref has to be
                    // written back afterwards or the box would read empty while
                    // submit still used the reference.
                    ref_input.update(cx, |input, cx| {
                        input.set_text(self.worktree_ref_source_target.label(), cx);
                        cx.notify();
                    });
                    let focus = self
                        .worktree_new_branch_input
                        .read_with(cx, |i, _| i.focus_handle());
                    window.focus(&focus, cx);
                }
                PopoverKind::Repo {
                    repo_id,
                    kind:
                        RepoPopoverKind::Worktree(
                            WorktreePopoverKind::OpenPicker | WorktreePopoverKind::RemovePicker,
                        ),
                } => {
                    let _ = self.ensure_worktree_picker_search_input(window, cx);
                    self.store
                        .dispatch(Msg::LoadWorktrees { repo_id: *repo_id });
                }
                PopoverKind::Repo {
                    repo_id,
                    kind: RepoPopoverKind::Worktree(WorktreePopoverKind::BadgePicker),
                } => {
                    let _ = self.ensure_worktree_badge_picker_search_input(window, cx);
                    self.store
                        .dispatch(Msg::LoadWorktrees { repo_id: *repo_id });
                }
                PopoverKind::Repo {
                    kind: RepoPopoverKind::Submodule(SubmodulePopoverKind::AddPrompt),
                    ..
                } => {
                    self.submodule_add_advanced_expanded = false;
                    self.submodule_force_enabled = false;
                    self.submodule_url_input.update(cx, |input, cx| {
                        input.set_text("", cx);
                        cx.notify();
                    });
                    self.submodule_path_input.update(cx, |input, cx| {
                        input.set_text("", cx);
                        cx.notify();
                    });
                    self.submodule_branch_input.update(cx, |input, cx| {
                        input.set_text("", cx);
                        cx.notify();
                    });
                    self.submodule_name_input.update(cx, |input, cx| {
                        input.set_text("", cx);
                        cx.notify();
                    });
                    let focus = self
                        .submodule_url_input
                        .read_with(cx, |i, _| i.focus_handle());
                    window.focus(&focus, cx);
                }
                PopoverKind::Repo {
                    kind:
                        RepoPopoverKind::Submodule(SubmodulePopoverKind::ChangePointerPrompt { .. }),
                    ..
                } => {
                    self.submodule_ref_input.update(cx, |input, cx| {
                        input.set_text("", cx);
                        cx.notify();
                    });
                    let focus = self
                        .submodule_ref_input
                        .read_with(cx, |i, _| i.focus_handle());
                    window.focus(&focus, cx);
                }
                PopoverKind::Repo {
                    repo_id,
                    kind: RepoPopoverKind::Annex(AnnexPopoverKind::Prompt(prompt)),
                } => {
                    if matches!(prompt, AnnexPrompt::Unused) {
                        self.store
                            .dispatch(Msg::LoadAnnexUnused { repo_id: *repo_id });
                    }
                    let text = annex_prompt::initial_text(prompt);
                    self.submodule_ref_input.update(cx, |input, cx| {
                        input.set_text(text, cx);
                        cx.notify();
                    });
                    let focus = self
                        .submodule_ref_input
                        .read_with(cx, |i, _| i.focus_handle());
                    window.focus(&focus, cx);
                }
                PopoverKind::Repo {
                    kind: RepoPopoverKind::Submodule(SubmodulePopoverKind::TrustConfirm),
                    ..
                } => {}
                PopoverKind::Repo {
                    repo_id,
                    kind:
                        RepoPopoverKind::Submodule(
                            SubmodulePopoverKind::OpenPicker | SubmodulePopoverKind::RemovePicker,
                        ),
                } => {
                    let _ = self.ensure_submodule_picker_search_input(window, cx);
                    self.store
                        .dispatch(Msg::LoadSubmodules { repo_id: *repo_id });
                }
                PopoverKind::HistoryAuthorFilter { repo_id } => {
                    self.ensure_history_author_filter_search_input(window, cx);
                    self.store.dispatch(Msg::HistoryAuthors(
                        gitcomet_state::history_authors::HistoryAuthorsMsg::Ensure {
                            repo_id: *repo_id,
                            retry: true,
                        },
                    ));
                }
                PopoverKind::PushSetUpstreamPrompt {
                    repo_id,
                    configure_only_for,
                    ..
                } => {
                    self.push_upstream_remote_menu_open = false;
                    self.push_upstream_remote_selected_index = None;
                    let current_text = self
                        .push_upstream_branch_input
                        .read_with(cx, |i, _| i.text().to_string());
                    let text = configure_only_for.clone().unwrap_or_else(|| {
                        self.state
                            .repos
                            .iter()
                            .find(|r| r.id == *repo_id)
                            .and_then(|repo| match &repo.head_branch {
                                Loadable::Ready(head) if !head.is_empty() => Some(head.clone()),
                                _ => None,
                            })
                            .unwrap_or(current_text)
                    });
                    self.push_upstream_branch_input.update(cx, |input, cx| {
                        input.set_text(text, cx);
                        cx.notify();
                    });
                    let focus = self
                        .push_upstream_branch_input
                        .read_with(cx, |i, _| i.focus_handle());
                    window.focus(&focus, cx);
                }
                PopoverKind::RebaseReword {
                    ix: _,
                    original_action: _,
                    original_message,
                } => {
                    let (subject, body) = original_message
                        .split_once("\n\n")
                        .map(|(s, b)| (s.to_owned(), b.to_owned()))
                        .unwrap_or_else(|| (original_message.clone(), String::new()));
                    self.rebase_reword_input.update(cx, |input, cx| {
                        input.clear_transient_key_presses();
                        input.set_text(subject, cx);
                        cx.notify();
                    });
                    self.rebase_reword_description_input
                        .update(cx, |input, cx| {
                            input.clear_transient_key_presses();
                            input.set_text(body, cx);
                            cx.notify();
                        });
                    self.rebase_reword_description_scroll
                        .set_offset(point(px(0.0), px(0.0)));
                    let focus = self
                        .rebase_reword_input
                        .read_with(cx, |i, _| i.focus_handle());
                    window.focus(&focus, cx);
                }
                PopoverKind::RebaseOntoConfirm { .. } => {
                    // Focus the primary (Rebase) button so Enter confirms and
                    // Tab/Esc still reach Cancel.
                    window.focus(&self.rebase_onto_submit_focus_handle, cx);
                }
                PopoverKind::FilesystemConflict(_) => {
                    self.filesystem_conflict_apply_to_all = false;
                    window.focus(self.tab_scope.container(), cx);
                }
                PopoverKind::Repo {
                    kind: RepoPopoverKind::Worktree(WorktreePopoverKind::RemoveConfirm { .. }),
                    ..
                } => {
                    self.worktree_remove_delete_branch = false;
                    window.focus(self.tab_scope.container(), cx);
                }
                // Must sit above the generic confirm-dialog arm below, which
                // would otherwise swallow it and park focus on the tab scope's
                // container instead of the pattern field.
                PopoverKind::AddToGitignorePrompt {
                    repo_id,
                    area,
                    path,
                } => {
                    let (repo_id, area, path) = (*repo_id, *area, path.clone());
                    self.prepare_add_to_gitignore(repo_id, area, &path, window, cx);
                }
                k if popover_is_confirm_dialog(k) => {
                    window.focus(self.tab_scope.container(), cx);
                }
                _ => {}
            }
            self.popover = Some(kind);
        }
        if let Some(popover) = self.popover.as_ref() {
            self.notify_fingerprint
                .record(&self.state, popover, self.store.binding);
        }
        self.sync_titlebar_app_menu_state(cx);
        cx.notify();
    }

    pub(super) fn active_repo_id(&self) -> Option<RepoId> {
        self.active_repo().map(|repo| repo.id)
    }

    pub(super) fn active_repo(&self) -> Option<&RepoState> {
        if let Some(binding) = self.store.binding {
            return binding.repository(&self.state);
        }
        self.active_repo_index.get(&self.state)
    }

    pub(super) fn bound_diff_state<'a>(
        &self,
        repo: &'a RepoState,
    ) -> Option<&'a gitcomet_state::model::DiffState> {
        match self.store.binding {
            Some(binding) => binding.diff(repo),
            None => Some(&repo.diff_state),
        }
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    pub(super) fn install_linux_desktop_integration(&mut self, cx: &mut gpui::Context<Self>) {
        let _ = self
            .root_view
            .request(RootRequest::InstallLinuxDesktopIntegration, None, cx);
    }

    /// The search input of whichever picker is open, so a row menu floating over
    /// it can read the filter without knowing which picker it is over.
    pub(super) fn open_picker_search_input(&self) -> Option<&Entity<components::TextInput>> {
        match &self.popover {
            Some(PopoverKind::RepoPicker { .. }) => self.repo_picker_search_input.as_ref(),
            Some(PopoverKind::BranchPicker { .. }) => self.branch_picker_search_input.as_ref(),
            Some(PopoverKind::Repo {
                kind: RepoPopoverKind::Worktree(WorktreePopoverKind::BadgePicker),
                ..
            }) => self.worktree_badge_picker_search_input.as_ref(),
            _ => None,
        }
    }

    /// The selection index of whichever picker is open. A row menu parks it while
    /// it is up — the arrow keys walk the menu then — and restores it on the way
    /// out. **Every picker kind that can host a row menu has to be here**; a
    /// missing arm parks the wrong picker's selection with nothing on screen to
    /// say so.
    pub(super) fn open_picker_selected_index(&mut self) -> Option<&mut Option<usize>> {
        match &self.popover {
            Some(PopoverKind::StashPrompt(_)) => Some(&mut self.stash_prompt.as_mut()?.menu_index),
            Some(PopoverKind::RepoPicker { .. }) => Some(&mut self.repo_picker_selected_index),
            Some(PopoverKind::BranchPicker { .. }) => Some(&mut self.branch_picker_selected_index),
            Some(PopoverKind::Repo {
                kind: RepoPopoverKind::Worktree(WorktreePopoverKind::BadgePicker),
                ..
            }) => Some(&mut self.worktree_badge_picker_selected_index),
            _ => None,
        }
    }

    pub(super) fn open_picker_selected_index_value(&self) -> Option<usize> {
        match &self.popover {
            Some(PopoverKind::StashPrompt(_)) => self.stash_prompt.as_ref()?.menu_index,
            Some(PopoverKind::RepoPicker { .. }) => self.repo_picker_selected_index,
            Some(PopoverKind::BranchPicker { .. }) => self.branch_picker_selected_index,
            Some(PopoverKind::Repo {
                kind: RepoPopoverKind::Worktree(WorktreePopoverKind::BadgePicker),
                ..
            }) => self.worktree_badge_picker_selected_index,
            _ => None,
        }
    }

    pub(super) fn copy_text(
        &self,
        text: String,
        source: crate::clipboard::CopySource,
        subject: &str,
        cx: &mut gpui::App,
    ) {
        crate::clipboard::copy_text(self.window_id, text, source, subject, cx);
    }

    pub(super) fn push_toast(
        &mut self,
        kind: components::ToastKind,
        message: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let _ = self
            .root_view
            .request(RootRequest::Toast(kind, message), None, cx);
    }
}
