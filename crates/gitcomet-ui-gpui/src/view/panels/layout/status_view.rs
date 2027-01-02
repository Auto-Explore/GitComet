//! The details pane with nothing selected: the status sections with their
//! actions and resize handles, and the commit box.

use super::*;
use crate::kit::click::PointerClickExt as _;
use gitcomet_state::model::WatchDisabledReason;

/// One status section's numbers, as its header and body read them.
#[derive(Clone, Copy)]
struct StatusSectionState {
    count: usize,
    selected: usize,
    loading: bool,
    labels: StatusActionLabels,
}

/// What every piece of the status view reads, gathered once per render.
struct StatusViewInputs {
    theme: AppTheme,
    ui_scale: ui_scale::UiScale,
    ui_scale_percent: u32,
    repo_id: Option<RepoId>,
    watch_disabled: Option<WatchDisabledReason>,
    repo_key: u64,
    local_actions_in_flight: bool,
    split_change_tracking: bool,
    icon_muted: gpui::Rgba,
    unstaged: StatusSectionState,
    untracked: StatusSectionState,
    split_unstaged: StatusSectionState,
    staged: StatusSectionState,
}

impl StatusViewInputs {
    fn action_disabled_reason(&self) -> Option<&'static str> {
        self.local_actions_in_flight
            .then_some("Wait for the current Git operation to finish.")
    }

    fn stage_section_disabled_reason(
        &self,
        section: StatusSectionState,
        empty: &'static str,
    ) -> Option<&'static str> {
        self.action_disabled_reason().or_else(|| {
            (section.count == 0).then_some(if section.loading {
                "Wait for file status to load."
            } else {
                empty
            })
        })
    }

    fn state(&self, section: StatusSection) -> StatusSectionState {
        match section {
            StatusSection::CombinedUnstaged => self.unstaged,
            StatusSection::Untracked => self.untracked,
            StatusSection::Unstaged => self.split_unstaged,
            StatusSection::Staged => self.staged,
        }
    }
}

/// A split's (top, bottom) heights; `None` until the container is measured.
type SplitHeights = Option<(Pixels, Pixels)>;

/// The fixed ids and wording of one status section's pieces.
#[derive(Clone, Copy)]
struct StatusSectionNames {
    section: StatusSection,
    header_id: &'static str,
    controls_id_prefix: &'static str,
    spinner_id: &'static str,
    empty_icon: &'static str,
    empty_title: &'static str,
}

const COMBINED_UNSTAGED_NAMES: StatusSectionNames = StatusSectionNames {
    section: StatusSection::CombinedUnstaged,
    header_id: "unstaged_header",
    controls_id_prefix: "status_unstaged",
    spinner_id: "unstaged_actions_spinner",
    empty_icon: "icons/check.svg",
    empty_title: "No unstaged changes",
};

const UNTRACKED_NAMES: StatusSectionNames = StatusSectionNames {
    section: StatusSection::Untracked,
    header_id: "untracked_header",
    controls_id_prefix: "status_untracked",
    spinner_id: "untracked_actions_spinner",
    empty_icon: "icons/plus.svg",
    empty_title: "No untracked files",
};

const SPLIT_UNSTAGED_NAMES: StatusSectionNames = StatusSectionNames {
    section: StatusSection::Unstaged,
    header_id: "split_unstaged_header",
    controls_id_prefix: "status_split_unstaged",
    spinner_id: "split_unstaged_actions_spinner",
    empty_icon: "icons/check.svg",
    empty_title: "No unstaged changes",
};

const STAGED_NAMES: StatusSectionNames = StatusSectionNames {
    section: StatusSection::Staged,
    header_id: "staged_header",
    controls_id_prefix: "status_staged",
    spinner_id: "staged_actions_spinner",
    empty_icon: "icons/check.svg",
    empty_title: "No staged changes",
};

impl DetailsPaneView {
    pub(super) fn status_sections_view(&mut self, cx: &mut gpui::Context<Self>) -> AnyElement {
        if self.active_repo().is_some_and(RepoState::is_bare) {
            return components::empty_state(
                AppTheme::current(cx),
                "No working tree in bare mode",
                "Select a commit to browse its files and changes. Fetch and push remain available.",
            )
            .debug_selector(|| "bare_mode_status".to_owned())
            .into_any_element();
        }
        if !self.change_sections_are_default() {
            let sections = self.change_sections.clone();
            return self.render_change_sections(&sections, cx);
        }
        let v = self.status_view_inputs(cx);
        let status_sections = self.status_sections_column(&v, cx);

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .h_full()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.finish_status_section_resize(cx);
                }),
            )
            .child(if v.repo_id.is_some() {
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(status_sections)
                    .child(div().px_2().py_2().child(self.commit_box(cx)))
                    .into_any_element()
            } else {
                components::empty_state(v.theme, "Changes", "No repository selected.")
                    .into_any_element()
            })
            .into_any_element()
    }

    /// The paths a section lists, in its display order.
    fn status_section_paths(&self, section: StatusSection) -> Vec<std::path::PathBuf> {
        self.active_repo()
            .and_then(|repo| self.status_section_entries(repo, section))
            .map_or_else(Vec::new, |entries| entries.path_vec())
    }

    fn status_view_inputs(&self, cx: &mut gpui::Context<Self>) -> StatusViewInputs {
        let theme = AppTheme::current(cx);
        let ui_scale = self.ui_scale();
        let local_actions_in_flight = self
            .active_repo()
            .map(|r| r.local_actions_in_flight > 0)
            .unwrap_or(false);
        let (staged_count, unstaged_count, untracked_count, split_unstaged_count) = self
            .active_repo()
            .map(|repo| {
                (
                    self.status_section_entries(repo, StatusSection::Staged)
                        .map_or(0, |entries| entries.len()),
                    self.status_section_entries(repo, StatusSection::CombinedUnstaged)
                        .map_or(0, |entries| entries.len()),
                    self.status_section_entries(repo, StatusSection::Untracked)
                        .map_or(0, |entries| entries.len()),
                    self.status_section_entries(repo, StatusSection::Unstaged)
                        .map_or(0, |entries| entries.len()),
                )
            })
            .unwrap_or((0, 0, 0, 0));
        let (unstaged_loading, untracked_loading, split_unstaged_loading, staged_loading) = self
            .active_repo()
            .map(|repo| {
                (
                    status_section_is_loading(repo, StatusSection::CombinedUnstaged),
                    status_section_is_loading(repo, StatusSection::Untracked),
                    status_section_is_loading(repo, StatusSection::Unstaged),
                    status_section_is_loading(repo, StatusSection::Staged),
                )
            })
            .unwrap_or((false, false, false, false));

        let repo_id = self.active_repo_id();
        let selected_combined_unstaged = repo_id
            .map(|rid| self.status_section_action_count(rid, StatusSection::CombinedUnstaged))
            .unwrap_or(0);
        let selected_untracked = repo_id
            .map(|rid| self.status_section_action_count(rid, StatusSection::Untracked))
            .unwrap_or(0);
        let selected_split_unstaged = repo_id
            .map(|rid| self.status_section_action_count(rid, StatusSection::Unstaged))
            .unwrap_or(0);
        let selected_staged = repo_id
            .map(|rid| self.status_section_action_count(rid, StatusSection::Staged))
            .unwrap_or(0);

        let repo_key = repo_id.map(|id| id.0).unwrap_or(0);
        let split_change_tracking = self.change_tracking_view == ChangeTrackingView::SplitUntracked;
        let icon_muted = with_alpha(
            theme.colors.accent.foreground,
            if theme.is_dark { 0.72 } else { 0.82 },
        );
        let ui_scale_percent = crate::ui_scale::current(cx).percent;

        // Measured last frame by the probe on the sections container, whose
        // prepaint callback notifies this pane when it changes. Unmeasured on
        // the very first frame, which reads as "plenty of room" and settles on
        // the next one.
        let header_width = self
            .current_status_sections_bounds()
            .map(|bounds| bounds.size.width)
            .unwrap_or(Pixels::MAX);
        let watch_disabled = self
            .active_repo()
            .and_then(RepoState::disabled_worktree_watch_reason);
        let labels_for = |section: StatusSection, selected: usize| {
            let width = if watch_controls_for(section, watch_disabled).is_some() {
                (header_width - watch_controls_width(ui_scale)).max(px(1.0))
            } else {
                header_width
            };
            let (title_chars, action_label_chars) = status_action_label_chars(section, selected);
            status_action_labels_for_width(
                width,
                title_chars,
                section != StatusSection::Staged,
                &action_label_chars,
                local_actions_in_flight,
                ui_scale_percent,
                theme.metrics,
            )
        };

        StatusViewInputs {
            theme,
            ui_scale,
            ui_scale_percent,
            repo_id,
            watch_disabled,
            repo_key,
            local_actions_in_flight,
            split_change_tracking,
            icon_muted,
            unstaged: StatusSectionState {
                count: unstaged_count,
                selected: selected_combined_unstaged,
                loading: unstaged_loading,
                labels: labels_for(StatusSection::CombinedUnstaged, selected_combined_unstaged),
            },
            untracked: StatusSectionState {
                count: untracked_count,
                selected: selected_untracked,
                loading: untracked_loading,
                labels: labels_for(StatusSection::Untracked, selected_untracked),
            },
            split_unstaged: StatusSectionState {
                count: split_unstaged_count,
                selected: selected_split_unstaged,
                loading: split_unstaged_loading,
                labels: labels_for(StatusSection::Unstaged, selected_split_unstaged),
            },
            staged: StatusSectionState {
                count: staged_count,
                selected: selected_staged,
                loading: staged_loading,
                labels: labels_for(StatusSection::Staged, selected_staged),
            },
        }
    }

    /// The combined view's "Unstaged" section: tracked and untracked changes.
    fn combined_unstaged_status_section(
        &mut self,
        v: &StatusViewInputs,
        cx: &mut gpui::Context<Self>,
    ) -> Div {
        let names = COMBINED_UNSTAGED_NAMES;
        let stage_all = Self::stage_all_button(v, cx);
        let stage_selected = Self::stage_selected_button(
            v,
            "stage_selected",
            Some("stage_selected_button"),
            names.section,
            cx,
        );
        let discard_selected =
            Self::discard_selected_button(v, "discard_selected", names.section, cx);
        let actions = self.status_section_actions(
            v,
            names,
            [stage_selected, discard_selected],
            stage_all,
            cx,
        );
        let body = self.status_section_body(v, names, cx);
        let title = self.change_tracking_header_title(
            v,
            "change_tracking_unstaged_header",
            "change_tracking_unstaged_header",
            "Unstaged",
            cx,
        );
        self.status_section_frame(v, names, title, actions, body, cx)
    }

    /// The split view's "Untracked" section.
    fn untracked_status_section(
        &mut self,
        v: &StatusViewInputs,
        cx: &mut gpui::Context<Self>,
    ) -> Div {
        let names = UNTRACKED_NAMES;
        let stage_all = Self::stage_all_untracked_button(v, cx);
        let stage_selected =
            Self::stage_selected_button(v, "stage_selected_untracked", None, names.section, cx);
        let discard_selected =
            Self::discard_selected_button(v, "discard_selected_untracked", names.section, cx);
        let actions = self.status_section_actions(
            v,
            names,
            [stage_selected, discard_selected],
            stage_all,
            cx,
        );
        let body = self.status_section_body(v, names, cx);
        let title = self.change_tracking_header_title(
            v,
            "change_tracking_untracked_header",
            "change_tracking_untracked_header",
            "Untracked",
            cx,
        );
        self.status_section_frame(v, names, title, actions, body, cx)
    }

    /// The split view's "Unstaged" section: tracked changes only.
    fn split_unstaged_status_section(
        &mut self,
        v: &StatusViewInputs,
        cx: &mut gpui::Context<Self>,
    ) -> Div {
        let names = SPLIT_UNSTAGED_NAMES;
        let stage_all = Self::stage_all_split_unstaged_button(v, cx);
        let stage_selected = Self::stage_selected_button(
            v,
            "stage_selected_split_unstaged",
            None,
            names.section,
            cx,
        );
        let discard_selected =
            Self::discard_selected_button(v, "discard_selected_split_unstaged", names.section, cx);
        let actions = self.status_section_actions(
            v,
            names,
            [stage_selected, discard_selected],
            stage_all,
            cx,
        );
        let body = self.status_section_body(v, names, cx);
        let title = self.change_tracking_header_title(
            v,
            "change_tracking_unstaged_header",
            "change_tracking_unstaged_header",
            "Unstaged",
            cx,
        );
        self.status_section_frame(v, names, title, actions, body, cx)
    }

    fn staged_status_section(&mut self, v: &StatusViewInputs, cx: &mut gpui::Context<Self>) -> Div {
        let names = STAGED_NAMES;
        let unstage_all = Self::unstage_all_button(v, cx);
        let unstage_selected = Self::unstage_selected_button(v, cx);
        let actions = self.status_section_actions(v, names, [unstage_selected], unstage_all, cx);
        let body = self.status_section_body(v, names, cx);
        let title = status_section_title(v.theme, "Staged");
        self.status_section_frame(v, names, title, actions, body, cx)
    }

    /// A header's action group: list controls, the busy spinner, the buttons
    /// for the current selection (only while there is one), then the
    /// section-wide button.
    fn status_section_actions<const N: usize>(
        &mut self,
        v: &StatusViewInputs,
        names: StatusSectionNames,
        selection_buttons: [Stateful<Div>; N],
        all_button: Stateful<Div>,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let controls = v.repo_id.map(|repo_id| {
            self.file_list_controls(
                crate::view::rows::FileListId::Status(names.section),
                repo_id,
                names.controls_id_prefix,
                None,
                cx,
            )
        });
        let mut actions = div().flex().items_center().gap_2().when(
            watch_controls_for(names.section, v.watch_disabled).is_some(),
            |row| row.max_w_full().flex_wrap().justify_end().ml_auto(),
        );
        if let Some(controls) = controls {
            actions = actions.child(controls);
        }
        if v.local_actions_in_flight {
            actions = actions.child(
                svg_spinner(
                    (names.spinner_id, v.repo_key),
                    with_alpha(
                        v.theme.colors.accent.foreground,
                        if v.theme.is_dark { 0.72 } else { 0.82 },
                    ),
                    v.ui_scale.px(14.0),
                )
                .into_any_element(),
            );
        }
        if v.state(names.section).selected > 0 {
            for button in selection_buttons {
                actions = actions.child(button);
            }
        }
        actions.child(all_button).into_any_element()
    }

    /// The dashed card an empty section shows.
    fn status_empty_card(
        theme: AppTheme,
        ui_scale: crate::ui_scale::UiScale,
        names: StatusSectionNames,
    ) -> Div {
        div().w_full().px_2().py_2().child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .border_1()
                .border_dashed()
                .border_color(theme.colors.stroke.default)
                .rounded(px(6.0))
                .text_size(theme.ui_text(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.colors.foreground.primary)
                .child(svg_icon(
                    names.empty_icon,
                    theme.colors.foreground.secondary,
                    ui_scale.px(14.0),
                ))
                .child(names.empty_title),
        )
    }

    /// A section's file list, or its loading or empty message.
    fn status_section_body(
        &mut self,
        v: &StatusViewInputs,
        names: StatusSectionNames,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let state = v.state(names.section);
        if state.loading {
            components::empty_state_message(v.theme, "Loading…").into_any_element()
        } else if state.count == 0 {
            Self::status_empty_card(v.theme, v.ui_scale, names).into_any_element()
        } else {
            self.status_list(cx, names.section, state.count)
        }
    }

    /// The section's focusable container: header on top, list filling the rest.
    fn status_section_frame(
        &self,
        v: &StatusViewInputs,
        names: StatusSectionNames,
        title: AnyElement,
        actions: AnyElement,
        body: AnyElement,
        cx: &mut gpui::Context<Self>,
    ) -> Div {
        let header = status_section_header(
            components::content_header_height(
                ui_scale::UiScale::from_percent(v.ui_scale_percent)
                    .with_appearance(v.theme.metrics),
            ),
            names.header_id,
            title,
            watch_controls_for(names.section, v.watch_disabled)
                .map(|reason| Self::watch_controls(v, reason, cx)),
            (v.state(names.section).count > 0).then_some(actions),
        );
        let header = self.dock_movable_header(names.section, names.header_id, header, cx);
        self.status_section_container(names.section, header, cx)
            .flex()
            .flex_col()
            .min_h(px(STATUS_SECTION_MIN_HEIGHT_PX))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_hidden()
                    .child(body),
            )
    }

    fn watch_controls(
        v: &StatusViewInputs,
        reason: WatchDisabledReason,
        cx: &mut gpui::Context<Self>,
    ) -> Div {
        let product = crate::view::product_name();
        let explanation = SharedString::from(match reason {
            WatchDisabledReason::WslShare => format!(
                "Windows can’t receive file change notifications from this WSL share. Refocus {product} or select Refresh to check for changes."
            ),
            WatchDisabledReason::NativeUnavailable => format!(
                "{product} couldn’t watch this working tree and will retry automatically. You can refresh now."
            ),
        });
        let toast = explanation.clone();
        let theme = v.theme;
        let icon = |id, path| {
            components::Button::new(id, "")
                .style(components::ButtonStyle::Transparent)
                .start_slot(svg_icon(
                    path,
                    theme.colors.foreground.secondary,
                    v.ui_scale.px(WATCH_ICON_PX),
                ))
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .child(
                icon("watcher_off_indicator", "icons/eye_off.svg")
                    .on_click(theme, cx, move |this, _, _, cx| {
                        this.push_toast(components::ToastKind::Warning, &toast, cx);
                    })
                    .role(gpui::Role::Button)
                    .aria_label("File watcher disabled")
                    .aria_description(explanation.clone())
                    .gitcomet_tooltip(theme, explanation),
            )
            .child(
                icon("refresh_repository_changes", "icons/refresh.svg")
                    .on_click(theme, cx, |this, _, _, cx| this.refresh_active_repo(cx))
                    .role(gpui::Role::Button)
                    .aria_label("Refresh repository")
                    .gitcomet_tooltip(theme, "Refresh repository".into()),
            )
    }

    /// The "Unstaged" / "Untracked" title chip that opens the change-tracking
    /// settings.
    fn change_tracking_header_title(
        &self,
        v: &StatusViewInputs,
        id: &'static str,
        invoker_key: &'static str,
        label: &'static str,
        cx: &gpui::Context<Self>,
    ) -> AnyElement {
        let theme = v.theme;
        let ui_scale = v.ui_scale;
        let change_tracking_invoker: SharedString = invoker_key.into();
        let change_tracking_active =
            self.active_context_menu_invoker.as_ref() == Some(&change_tracking_invoker);
        let change_tracking_invoker = change_tracking_invoker.clone();
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .items_center()
            .gap_1()
            .px_1()
            .h(ui_scale.row_height(
                CHANGE_TRACKING_HEADER_CHIP_HEIGHT_PX,
                CHANGE_TRACKING_HEADER_CHIP_COMFORTABLE_HEIGHT_PX,
            ))
            .rounded(px(theme.radii.row))
            .tab_index(0)
            .control_interaction(
                InteractionStyle::header(theme),
                InteractionState::default().open(change_tracking_active),
            )
            .child(
                div()
                    .text_size(theme.ui_text(14.0))
                    .font_weight(FontWeight::BOLD)
                    .line_clamp(1)
                    .whitespace_nowrap()
                    .child(label),
            )
            .child(
                svg_icon("icons/chevron_down.svg", v.icon_muted, ui_scale.px(12.0))
                    .debug_selector(move || format!("{id}_chevron")),
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(move |this, e: &ClickEvent, window, cx| {
                    this.open_popover_at(
                        PopoverKind::ChangeTrackingSettings
                            .invoked_by(change_tracking_invoker.clone()),
                        e.position(),
                        window,
                        cx,
                    );
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    // Action buttons. Every one is built each frame, shown or not.

    fn stage_all_button(v: &StatusViewInputs, cx: &mut gpui::Context<Self>) -> Stateful<Div> {
        let theme = v.theme;
        components::Button::new(
            "stage_all",
            status_action_all_label(v.unstaged.labels, "Stage all changes"),
        )
        .disabled_reason(v.action_disabled_reason())
        .tooltip("Stage all changes")
        .on_click(theme, cx, |this, _e, _w, cx| {
            let Some(repo_id) = this.active_repo_id() else {
                return;
            };
            // Empty paths: this button stages every change there is.
            this.stage_all_with_conflict_confirmation(repo_id, Vec::new(), _w, cx);
        })
        .debug_selector(|| "stage_all_button".to_string())
    }

    /// Stages the section's selection; shared by the three unstaged sections.
    fn stage_selected_button(
        v: &StatusViewInputs,
        id: &'static str,
        debug_selector: Option<&'static str>,
        section: StatusSection,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<Div> {
        let theme = v.theme;
        let state = v.state(section);
        let selected = state.selected;
        let button = components::Button::new(
            id,
            status_action_count_label(state.labels, "Stage", selected),
        )
        .disabled_reason(v.action_disabled_reason())
        .tooltip(format!(
            "Stage {selected} selected {}",
            status_action_file_count(selected)
        ))
        .on_click(theme, cx, move |this, _e, _w, cx| {
            let Some(repo_id) = this.active_repo_id() else {
                return;
            };
            // Read without consuming: the confirmation below can still be
            // cancelled, and that must leave the selection as the user built it.
            let selection = this.status_section_action_selection(repo_id, section);
            let paths = selection.paths;
            if paths.is_empty() {
                return;
            }
            let anchor = crate::view::conflict_markers::centered_dialog_anchor(_w);
            this.stage_status_paths(
                repo_id,
                paths,
                selection.from_explicit_selection,
                anchor,
                _w,
                cx,
            );
        });
        match debug_selector {
            Some(selector) => button.debug_selector(move || selector.to_string()),
            None => button,
        }
    }

    /// Asks to discard the section's selection; shared by the three unstaged
    /// sections.
    fn discard_selected_button(
        v: &StatusViewInputs,
        id: &'static str,
        section: StatusSection,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<Div> {
        let theme = v.theme;
        let state = v.state(section);
        let selected = state.selected;
        components::Button::new(
            id,
            status_action_count_label(state.labels, "Discard", selected),
        )
        .disabled_reason(v.action_disabled_reason())
        .tooltip(format!(
            "Discard changes in {selected} selected {}",
            status_action_file_count(selected)
        ))
        .on_click(theme, cx, move |this, e, window, cx| {
            let Some(repo_id) = this.active_repo_id() else {
                return;
            };
            let selection = this.status_section_action_selection(repo_id, section);
            if selection.paths.is_empty() {
                return;
            }
            this.open_popover_at(
                PopoverKind::DiscardChangesConfirm {
                    repo_id,
                    area: DiffArea::Unstaged,
                    path: selection.popover_path(),
                },
                e.position(),
                window,
                cx,
            );
            cx.notify();
        })
    }

    fn stage_all_untracked_button(
        v: &StatusViewInputs,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<Div> {
        let theme = v.theme;
        components::Button::new(
            "stage_all_untracked",
            status_action_all_label(v.untracked.labels, "Stage all"),
        )
        .disabled_reason(
            v.stage_section_disabled_reason(v.untracked, "There are no untracked files to stage."),
        )
        .tooltip("Stage all untracked files")
        .on_click(theme, cx, move |this, _e, _w, cx| {
            let Some(repo_id) = this.active_repo_id() else {
                return;
            };
            // Collected on click: copying the section's paths on every render
            // cost one allocation per file.
            let paths = this.status_section_paths(StatusSection::Untracked);
            if paths.is_empty() {
                return;
            }
            this.status_multi_selection.remove(&repo_id);
            crate::view::status_actions::stage_or_unstage_paths(
                &this.store,
                repo_id,
                DiffArea::Unstaged,
                gitcomet_state::msg::RepoPathList::from(paths),
            );
            cx.notify();
        })
        .debug_selector(|| "stage_all_untracked_button".to_string())
    }

    fn stage_all_split_unstaged_button(
        v: &StatusViewInputs,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<Div> {
        let theme = v.theme;
        components::Button::new(
            "stage_all_split_unstaged",
            status_action_all_label(v.split_unstaged.labels, "Stage all"),
        )
        .disabled_reason(v.stage_section_disabled_reason(
            v.split_unstaged,
            "There are no unstaged changes to stage.",
        ))
        .tooltip("Stage all unstaged changes")
        .on_click(theme, cx, move |this, _e, _w, cx| {
            let Some(repo_id) = this.active_repo_id() else {
                return;
            };
            let split_unstaged_paths_for_stage_all =
                this.status_section_paths(StatusSection::Unstaged);
            if split_unstaged_paths_for_stage_all.is_empty() {
                return;
            }
            // Named paths: this button stages the tracked-changes section only —
            // conflicted files among them, so it needs the same confirmation the
            // combined view's button gets.
            this.stage_all_with_conflict_confirmation(
                repo_id,
                split_unstaged_paths_for_stage_all,
                _w,
                cx,
            );
        })
        .debug_selector(|| "stage_all_split_unstaged_button".to_string())
    }

    fn unstage_all_button(v: &StatusViewInputs, cx: &mut gpui::Context<Self>) -> Stateful<Div> {
        let theme = v.theme;
        components::Button::new(
            "unstage_all",
            status_action_all_label(v.staged.labels, "Unstage all changes"),
        )
        .disabled_reason(v.action_disabled_reason())
        .tooltip("Unstage all changes")
        .on_click(theme, cx, |this, _e, _w, cx| {
            let Some(repo_id) = this.active_repo_id() else {
                return;
            };
            this.status_multi_selection.remove(&repo_id);
            crate::view::status_actions::stage_or_unstage_paths(
                &this.store,
                repo_id,
                DiffArea::Staged,
                gitcomet_state::msg::RepoPathList::default(),
            );
            cx.notify();
        })
        .debug_selector(|| "unstage_all_button".to_string())
    }

    fn unstage_selected_button(
        v: &StatusViewInputs,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<Div> {
        let theme = v.theme;
        let selected_staged = v.staged.selected;
        components::Button::new(
            "unstage_selected",
            status_action_count_label(v.staged.labels, "Unstage", selected_staged),
        )
        .disabled_reason(v.action_disabled_reason())
        .tooltip(format!(
            "Unstage {selected_staged} selected {}",
            status_action_file_count(selected_staged)
        ))
        .on_click(theme, cx, |this, _e, _w, cx| {
            let Some(repo_id) = this.active_repo_id() else {
                return;
            };
            let paths = this
                .take_status_section_action_selection(repo_id, StatusSection::Staged)
                .paths;
            if paths.is_empty() {
                return;
            }
            crate::view::status_actions::stage_or_unstage_paths(
                &this.store,
                repo_id,
                DiffArea::Staged,
                paths,
            );
            cx.notify();
        })
        .debug_selector(|| "unstage_selected_button".to_string())
    }

    // Layout: split heights, resize handles, and the sections column.

    /// The (change tracking, staged) and (untracked, split unstaged) splits,
    /// from last frame's measurements.
    fn status_section_split_heights(
        &self,
        split_change_tracking: bool,
    ) -> (SplitHeights, SplitHeights) {
        let section_min_h = px(STATUS_SECTION_MIN_HEIGHT_PX);
        let resize_handle_h = px(PANE_RESIZE_HANDLE_PX);
        let change_tracking_total_height =
            self.measured_status_sections_total_height(resize_handle_h);
        let change_tracking_heights = change_tracking_total_height.map(|total_height| {
            let top_height = resolved_vertical_split_height(
                self.change_tracking_height,
                total_height,
                min_change_tracking_stack_height(split_change_tracking, resize_handle_h),
                section_min_h,
            );
            (top_height, (total_height - top_height).max(section_min_h))
        });

        let untracked_total_height =
            self.resolved_measured_change_tracking_stack_total_height(resize_handle_h);
        let untracked_heights = untracked_total_height.map(|total_height| {
            let top_height = resolved_vertical_split_height(
                self.untracked_height,
                total_height,
                section_min_h,
                section_min_h,
            );
            (top_height, (total_height - top_height).max(section_min_h))
        });
        (change_tracking_heights, untracked_heights)
    }

    fn status_resize_handle(
        &self,
        v: &StatusViewInputs,
        id: &'static str,
        handle: StatusSectionResizeHandle,
        cx: &gpui::Context<Self>,
    ) -> Stateful<Div> {
        let theme = v.theme;
        let dragging = self
            .status_section_resize
            .is_some_and(|state| state.handle == handle);
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .group(id)
            .w_full()
            .h(px(PANE_RESIZE_HANDLE_PX))
            .flex_none()
            .cursor(CursorStyle::ResizeUpDown)
            .child(components::resize_grip(
                theme,
                v.ui_scale,
                id,
                components::ResizeGripAxis::Horizontal,
                dragging,
                Some(theme.colors.stroke.subtle),
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    crate::press_gesture::claim_press(cx);
                    crate::text_selection_owner::preserve(cx);
                    this.start_status_section_resize(handle, e.position.y, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _e, _window, cx| {
                    if this
                        .status_section_resize
                        .is_some_and(|state| state.handle == handle)
                    {
                        this.finish_status_section_resize(cx);
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |this, _e, _window, cx| {
                    if this
                        .status_section_resize
                        .is_some_and(|state| state.handle == handle)
                    {
                        this.finish_status_section_resize(cx);
                    }
                }),
            )
    }

    /// The split view's change-tracking stack: untracked over tracked, with
    /// its own resize handle and bounds probe.
    fn split_change_tracking_stack(
        &self,
        v: &StatusViewInputs,
        untracked_section: Div,
        split_unstaged_section: Div,
        untracked_heights: SplitHeights,
        cx: &gpui::Context<Self>,
    ) -> Div {
        let section_min_h = px(STATUS_SECTION_MIN_HEIGHT_PX);
        let resize_handle_h = px(PANE_RESIZE_HANDLE_PX);
        let change_tracking_stack_bounds_for_prepaint =
            std::rc::Rc::clone(&self.change_tracking_stack_bounds_ref);
        let pane = cx.weak_entity();
        let stack_container = div()
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .min_w_full()
            .max_w_full()
            .h_full()
            .min_h(min_change_tracking_stack_height(
                v.split_change_tracking,
                resize_handle_h,
            ))
            .overflow_hidden()
            .on_children_prepainted(move |children_bounds, _window, app| {
                let next_bounds = children_bounds.first().copied();
                let mut measured = change_tracking_stack_bounds_for_prepaint.borrow_mut();
                if *measured != next_bounds {
                    *measured = next_bounds;
                    // Cached panes must be notified after prepaint: this
                    // frame was drawn with the old bounds.
                    let pane = pane.clone();
                    app.defer(move |app| {
                        let _ = pane.update(app, |_pane, cx| cx.notify());
                    });
                }
            });
        let untracked_top_height = untracked_heights.map(|(top_height, _)| top_height);
        let split_unstaged_height = untracked_heights.map(|(_, bottom_height)| bottom_height);
        let (untracked_grow, split_unstaged_grow) = untracked_heights
            .map(|(top_height, bottom_height)| (px_to_grow(top_height), px_to_grow(bottom_height)))
            .unwrap_or((1.0, 1.0));
        stack_container
            .child(visible_bounds_probe())
            .child(
                with_split_sizing(
                    untracked_section,
                    untracked_top_height,
                    untracked_grow,
                    section_min_h,
                )
                .debug_selector(|| "status_untracked_wrapper".to_string()),
            )
            .child(self.status_resize_handle(
                v,
                "status_resize_untracked_unstaged",
                StatusSectionResizeHandle::UntrackedAndUnstaged,
                cx,
            ))
            .child(
                with_split_sizing(
                    split_unstaged_section,
                    split_unstaged_height,
                    split_unstaged_grow,
                    section_min_h,
                )
                .debug_selector(|| "status_split_unstaged_wrapper".to_string()),
            )
    }

    /// Change tracking over staged, split by a resize handle. The container's
    /// probe measures it for next frame's split heights and header wording.
    fn status_sections_column(
        &mut self,
        v: &StatusViewInputs,
        cx: &mut gpui::Context<Self>,
    ) -> Div {
        let staged_section = self.staged_status_section(v, cx);
        let section_min_h = px(STATUS_SECTION_MIN_HEIGHT_PX);
        let resize_handle_h = px(PANE_RESIZE_HANDLE_PX);
        let (change_tracking_heights, untracked_heights) =
            self.status_section_split_heights(v.split_change_tracking);
        let change_tracking_section = if v.split_change_tracking {
            let untracked_section = self.untracked_status_section(v, cx);
            let split_unstaged_section = self.split_unstaged_status_section(v, cx);
            self.split_change_tracking_stack(
                v,
                untracked_section,
                split_unstaged_section,
                untracked_heights,
                cx,
            )
        } else {
            self.combined_unstaged_status_section(v, cx)
        };
        let (change_tracking_grow, staged_grow) = change_tracking_heights
            .map(|(top_height, bottom_height)| (px_to_grow(top_height), px_to_grow(bottom_height)))
            .unwrap_or((1.0, 1.0));
        let change_tracking_section = with_split_sizing(
            change_tracking_section,
            change_tracking_heights.map(|(top_height, _)| top_height),
            change_tracking_grow,
            min_change_tracking_stack_height(v.split_change_tracking, resize_handle_h),
        );
        let staged_section = with_split_sizing(
            staged_section,
            change_tracking_heights.map(|(_, bottom_height)| bottom_height),
            staged_grow,
            section_min_h,
        );
        let change_tracking_section =
            change_tracking_section.debug_selector(|| "status_change_tracking_wrapper".to_string());
        let staged_section = staged_section.debug_selector(|| "status_staged_wrapper".to_string());
        let status_sections_bounds_for_prepaint =
            std::rc::Rc::clone(&self.status_sections_bounds_ref);
        let pane = cx.weak_entity();
        let status_sections_container = div()
            .relative()
            .w_full()
            .min_w_full()
            .max_w_full()
            .flex_1()
            .h_full()
            .min_h(px(0.0))
            .overflow_hidden()
            .on_children_prepainted(move |children_bounds, _window, app| {
                let next_bounds = children_bounds.first().copied();
                let mut measured = status_sections_bounds_for_prepaint.borrow_mut();
                if *measured != next_bounds {
                    *measured = next_bounds;
                    // Cached panes must be notified after prepaint: this
                    // frame was drawn with the old bounds.
                    let pane = pane.clone();
                    app.defer(move |app| {
                        let _ = pane.update(app, |_pane, cx| cx.notify());
                    });
                }
            });
        status_sections_container
            .child(visible_bounds_probe())
            .flex()
            .flex_col()
            .child(change_tracking_section)
            .child(self.status_resize_handle(
                v,
                "status_resize_change_tracking_staged",
                StatusSectionResizeHandle::ChangeTrackingAndStaged,
                cx,
            ))
            .child(staged_section)
    }
}

impl DetailsPaneView {
    /// Whether this pane draws today's change sections in today's order, so
    /// the resizable two-way split above applies.
    fn change_sections_are_default(&self) -> bool {
        self.change_sections.as_slice() == gitcomet_state::session::DEFAULT_CHANGES_SECTIONS
    }

    /// The change sections the dock layout lists, top to bottom, as a stack
    /// of equal shares. Used by this pane when its sections were rearranged
    /// and by panels a change section was moved into.
    pub(in crate::view) fn render_change_sections(
        &mut self,
        sections: &[&'static str],
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        use gitcomet_state::session::section_ids;
        if self.active_repo().is_some_and(RepoState::is_bare) {
            return components::empty_state(
                AppTheme::current(cx),
                "No working tree in bare mode",
                "Staging needs a working tree.",
            )
            .into_any_element();
        }
        let v = self.status_view_inputs(cx);
        if v.repo_id.is_none() {
            return components::empty_state(v.theme, "Changes", "No repository selected.")
                .into_any_element();
        }
        let mut column = div()
            .flex()
            .flex_col()
            .flex_1()
            .size_full()
            .min_h(px(0.0))
            .overflow_hidden();
        let mut lists = 0usize;
        for section in sections {
            let list = match *section {
                section_ids::UNSTAGED if v.split_change_tracking => {
                    Some(self.split_unstaged_status_section(&v, cx))
                }
                section_ids::UNSTAGED => Some(self.combined_unstaged_status_section(&v, cx)),
                // Combined tracking lists untracked files under Unstaged.
                section_ids::UNTRACKED if v.split_change_tracking => {
                    Some(self.untracked_status_section(&v, cx))
                }
                section_ids::STAGED => Some(self.staged_status_section(&v, cx)),
                section_ids::COMMIT_MESSAGE => {
                    column =
                        column.child(div().flex_none().px_2().py_2().child(self.commit_box(cx)));
                    None
                }
                _ => None,
            };
            if let Some(list) = list {
                let mut list = list.min_h(px(STATUS_SECTION_MIN_HEIGHT_PX));
                list.style().flex_grow = Some(1.0);
                list.style().flex_shrink = Some(1.0);
                list.style().flex_basis = Some(relative(0.0).into());
                if lists > 0 {
                    list = list.border_t_1().border_color(v.theme.colors.stroke.subtle);
                }
                lists += 1;
                column = column.child(list);
            }
        }
        if lists == 0 && !sections.contains(&section_ids::COMMIT_MESSAGE) {
            return components::empty_state(
                v.theme,
                "Changes",
                "Its sections are shown elsewhere. Use Restore Changes Panel to bring them back.",
            )
            .into_any_element();
        }
        if lists == 0 {
            column = column.justify_end();
        }
        column.into_any_element()
    }
}

impl DetailsPaneView {
    /// A change section's header: drag it to another panel, or right-click
    /// it for its layout menu.
    fn dock_movable_header(
        &self,
        section: StatusSection,
        header_id: &'static str,
        header: AnyElement,
        cx: &gpui::Context<Self>,
    ) -> AnyElement {
        use gitcomet_state::session::{SectionId, section_ids};
        let section = SectionId::from(match section {
            StatusSection::CombinedUnstaged | StatusSection::Unstaged => section_ids::UNSTAGED,
            StatusSection::Untracked => section_ids::UNTRACKED,
            StatusSection::Staged => section_ids::STAGED,
        });
        let drag = crate::view::dock::DockSectionDrag {
            title: section.title().to_owned().into(),
            section: section.clone(),
        };
        div()
            .id(SharedString::from(format!("dock_change_{header_id}")))
            .w_full()
            .child(header)
            .on_drag(drag, |drag, _offset, _window, cx| {
                cx.new(|_| crate::view::dock::DockDragPreview {
                    title: drag.title.clone(),
                })
            })
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let root = this.root_view.clone();
                    let handle = window.window_handle();
                    let target = crate::view::dock::DockMenuTarget::Section(section.clone());
                    let position = e.position;
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| {
                            crate::view::gitcomet_view_requests::RootRequests::request(
                                &root,
                                crate::view::gitcomet_view_requests::RootRequest::OpenDockMenu {
                                    target,
                                    position,
                                },
                                Some(window),
                                cx,
                            )
                        });
                    });
                }),
            )
            .into_any_element()
    }
}

/// A section header: the title takes the slack and clips, the actions keep
/// their width. With watch controls, the actions wrap below the title instead.
pub(in crate::view::panels) fn status_section_header(
    height: Pixels,
    id: impl Into<SharedString>,
    title: AnyElement,
    watch_controls: Option<Div>,
    action: Option<AnyElement>,
) -> AnyElement {
    let id = id.into();
    let header = div()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .flex()
        .items_center()
        .justify_between()
        .gap_x_2()
        .px_2()
        .overflow_hidden();
    if let Some(controls) = watch_controls {
        return header
            .flex_none()
            .flex_wrap()
            .min_h(height)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_h(height)
                    .child(title)
                    .child(controls),
            )
            .children(action)
            .into_any_element();
    }
    header
        .h(height)
        // The labels shrink before this matters, but a UI zoom or a font
        // wider than the budget assumes can still overrun the header —
        // and then the title, not the actions, is what gives way.
        .child(
            div()
                .flex()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .child(title),
        )
        .when_some(action, |d, action| d.child(div().flex_none().child(action)))
        .into_any_element()
}

fn watch_controls_for(
    section: StatusSection,
    watch_disabled: Option<WatchDisabledReason>,
) -> Option<WatchDisabledReason> {
    watch_disabled.filter(|_| {
        matches!(
            section,
            StatusSection::CombinedUnstaged | StatusSection::Untracked
        )
    })
}

const WATCH_ICON_PX: f32 = 14.0;

/// What `watch_controls` takes: two icon buttons with a 1px border each side,
/// the `gap_1` between them and the `gap_2` before them.
fn watch_controls_width(ui_scale: ui_scale::UiScale) -> Pixels {
    let button = components::control_height(ui_scale)
        .max(ui_scale.px(WATCH_ICON_PX + 2.0) + components::icon_pad_x(ui_scale) * 2.0);
    button * 2.0 + ui_scale.px(4.0 + 8.0)
}

/// A section title's width in characters, and those of the action buttons its
/// header can show for `selected` files.
fn status_action_label_chars(section: StatusSection, selected: usize) -> (usize, Vec<usize>) {
    let (title, verbs, all): (&str, &[&str], &str) = match section {
        StatusSection::CombinedUnstaged => ("Unstaged", &["Stage", "Discard"], "Stage all changes"),
        StatusSection::Untracked => ("Untracked", &["Stage", "Discard"], "Stage all"),
        StatusSection::Unstaged => ("Unstaged", &["Stage", "Discard"], "Stage all"),
        StatusSection::Staged => ("Staged", &["Unstage"], "Unstage all changes"),
    };
    // "Stage (3)": the verb, " (", the count and ")".
    let counted = |verb: &&str| verb.chars().count() + 3 + selected.to_string().len();
    let selection = verbs.iter().filter(|_| selected > 0).map(counted);
    (title.len(), selection.chain([all.len()]).collect())
}

/// A plain bold section title (the staged section's).
pub(in crate::view::panels) fn status_section_title(
    theme: AppTheme,
    label: &'static str,
) -> AnyElement {
    div()
        .text_size(theme.ui_text(14.0))
        .font_weight(FontWeight::BOLD)
        .line_clamp(1)
        .whitespace_nowrap()
        .child(label)
        .into_any_element()
}

/// Pins a section to `exact_height` once measured; until then it grows by
/// `fallback_grow` against its sibling.
fn with_split_sizing(
    mut section: Div,
    exact_height: Option<Pixels>,
    fallback_grow: f32,
    min_h: Pixels,
) -> Div {
    section = section.min_h(min_h);
    if let Some(exact_height) = exact_height {
        let exact_height = exact_height.max(min_h);
        section = section.h(exact_height).max_h(exact_height);
        section.style().flex_grow = Some(0.0);
        section.style().flex_shrink = Some(0.0);
        section.style().flex_basis = Some(exact_height.into());
    } else {
        section.style().flex_grow = Some(fallback_grow.max(1.0));
        section.style().flex_shrink = Some(1.0);
        section.style().flex_basis = Some(relative(0.0).into());
    }
    section
}

fn px_to_grow(value: Pixels) -> f32 {
    let px_value: f32 = value.into();
    px_value.max(1.0)
}
