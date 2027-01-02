use super::*;
use crate::kit::interaction as controls;
use gitcomet_state::model::CloneOptions;

/// An option that cannot be used as typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum UnusableOption {
    Depth,
    /// Git would make the remote, and no later command could name it.
    RemoteName,
}

impl UnusableOption {
    /// Why the dialog cannot be submitted.
    pub(super) fn reason(self) -> &'static str {
        match self {
            Self::Depth => "Enter the depth as a whole number above zero.",
            Self::RemoteName => "Enter a remote name that does not start with a dash.",
        }
    }

    /// What the option's field says beside its label.
    fn hint(self) -> &'static str {
        match self {
            Self::Depth => "Whole number above zero",
            Self::RemoteName => "Cannot start with a dash",
        }
    }
}

/// The Clone dialog's options section: closed and empty each time the dialog
/// opens.
pub(super) struct OptionsForm {
    expanded: bool,
    branch_input: Entity<components::TextInput>,
    depth_input: Entity<components::TextInput>,
    remote_name_input: Entity<components::TextInput>,
    single_branch: bool,
    no_tags: bool,
    update_submodules: bool,
    toggle_focus: FocusHandle,
    single_branch_focus: FocusHandle,
    no_tags_focus: FocusHandle,
    update_submodules_focus: FocusHandle,
    scroll: ScrollHandle,
    /// The field the body last scrolled to, so it follows focus as it moves
    /// and leaves the wheel alone otherwise.
    revealed: Option<usize>,
}

impl OptionsForm {
    pub(super) fn new(cx: &mut gpui::Context<PopoverHost>) -> Self {
        Self {
            expanded: false,
            branch_input: components::TextInput::single_line("The remote's default branch", cx),
            depth_input: components::TextInput::single_line("All commits", cx),
            remote_name_input: components::TextInput::single_line("origin", cx),
            single_branch: false,
            no_tags: false,
            update_submodules: false,
            toggle_focus: focus_order::field(cx),
            single_branch_focus: focus_order::field(cx),
            no_tags_focus: focus_order::field(cx),
            update_submodules_focus: focus_order::field(cx),
            scroll: ScrollHandle::new(),
            revealed: None,
        }
    }

    pub(super) fn inputs(&self) -> [&Entity<components::TextInput>; 3] {
        [
            &self.branch_input,
            &self.depth_input,
            &self.remote_name_input,
        ]
    }

    pub(super) fn reset(&mut self, cx: &mut gpui::Context<PopoverHost>) {
        self.expanded = false;
        self.single_branch = false;
        self.no_tags = false;
        self.update_submodules = false;
        self.scroll = ScrollHandle::new();
        self.revealed = None;
        for input in self.inputs() {
            input.update(cx, |input, cx| {
                input.clear_transient_key_presses();
                input.set_text("", cx);
                cx.notify();
            });
        }
    }

    #[cfg(test)]
    pub(super) fn show_for_test(&mut self, expanded: bool, checked: bool) {
        self.expanded = expanded;
        self.single_branch = checked;
        self.no_tags = checked;
        self.update_submodules = checked;
    }

    fn typed(input: &Entity<components::TextInput>, cx: &gpui::App) -> Option<String> {
        let text = input.read(cx).text().trim().to_owned();
        (!text.is_empty()).then_some(text)
    }

    fn depth(&self, cx: &gpui::App) -> Result<Option<std::num::NonZeroU32>, UnusableOption> {
        Self::typed(&self.depth_input, cx)
            .map(|depth| depth.parse().map_err(|_| UnusableOption::Depth))
            .transpose()
    }

    fn remote_name(&self, cx: &gpui::App) -> Result<Option<String>, UnusableOption> {
        match Self::typed(&self.remote_name_input, cx) {
            Some(name) if name.starts_with('-') => Err(UnusableOption::RemoteName),
            name => Ok(name),
        }
    }

    /// The options as typed, or the first that cannot be used.
    pub(super) fn read(&self, cx: &gpui::App) -> Result<CloneOptions, UnusableOption> {
        Ok(CloneOptions {
            branch: Self::typed(&self.branch_input, cx),
            single_branch: self.single_branch,
            depth: self.depth(cx)?,
            no_tags: self.no_tags,
            remote_name: self.remote_name(cx)?,
            update_submodules: self.update_submodules,
        })
    }

    /// Open or fold the section. It stays open while an option cannot be
    /// read, since the field that is wrong is inside it.
    fn toggle(&mut self, cx: &gpui::App) {
        self.expanded = !self.expanded || self.read(cx).is_err();
    }
}

/// Enter in any of the dialog's inputs submits it.
pub(super) fn enter_subscriptions(
    address: [&Entity<components::TextInput>; 2],
    options: &OptionsForm,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) -> Vec<gpui::Subscription> {
    address
        .into_iter()
        .chain(options.inputs())
        .map(|input| {
            PopoverHost::prompt_enter_subscription(
                input,
                window,
                cx,
                |this| matches!(this.popover, Some(PopoverKind::CloneRepo)),
                |this, _window, cx| this.submit_clone_repo(cx),
            )
        })
        .collect()
}

/// The dialog as it opens: the address and the folder it last held, the
/// options closed and empty, focus in the address.
pub(super) fn opened(
    this: &mut PopoverHost,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    for input in [
        &this.clone_repo_url_input,
        &this.clone_repo_parent_dir_input,
    ] {
        input.update(cx, |input, cx| {
            let text = input.text().to_string();
            input.clear_transient_key_presses();
            input.set_text(text, cx);
            cx.notify();
        });
    }
    this.clone_repo_options.reset(cx);
    let focus = this.clone_repo_url_input.read(cx).focus_handle();
    window.focus(&focus, cx);
}

/// What a folded options section still does to the clone, one part an
/// option, so options set and then folded away stay in sight.
fn summary(options: &CloneOptions) -> Vec<String> {
    [
        options
            .branch
            .as_ref()
            .map(|branch| format!("Branch {branch}")),
        options.single_branch.then(|| "One branch only".to_owned()),
        options.depth.map(|depth| format!("Depth {depth}")),
        options.no_tags.then(|| "No tags".to_owned()),
        options
            .remote_name
            .as_ref()
            .map(|name| format!("Remote {name}")),
        options
            .update_submodules
            .then(|| "With submodules".to_owned()),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn options_toggle(
    theme: AppTheme,
    expanded: bool,
    focus_handle: &FocusHandle,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Stateful<gpui::Div> {
    let scaled_px = super::popover_scaled_px_fn(cx);
    focusable_toggle_row(
        "clone_repo_options_toggle",
        "clone_repo_options_toggle",
        theme,
        focus_handle,
        cx,
    )
    .flex()
    .child(div().text_size(theme.ui_text(14.0)).child("Clone options"))
    .child(svg_icon(
        if expanded {
            "icons/chevron_up.svg"
        } else {
            "icons/chevron_down.svg"
        },
        theme.colors.foreground.secondary,
        scaled_px(12.0),
    ))
}

fn field(selector: &'static str, label: gpui::Div, control: impl IntoElement) -> AnyElement {
    div()
        .debug_selector(move || selector.to_string())
        .w_full()
        .min_w(px(0.0))
        .child(label)
        .child(div().px_2().pb_1().w_full().min_w(px(0.0)).child(control))
        .into_any_element()
}

/// An option's label, with what is wrong beside it: a line of its own under
/// the field would move everything below it as the option is typed.
fn option_label(
    theme: AppTheme,
    text: &'static str,
    error_selector: &'static str,
    wrong: Option<UnusableOption>,
) -> gpui::Div {
    input_label(theme, text)
        .flex()
        .justify_between()
        .gap_2()
        .when_some(wrong, |label, wrong| {
            label.child(
                div()
                    .debug_selector(move || error_selector.to_string())
                    .flex_none()
                    .text_color(theme.colors.status.danger.foreground)
                    .child(wrong.hint()),
            )
        })
}

/// Each part keeps the dot that follows it, with the same room on both sides
/// of the dot, so a line breaks only between options.
fn folded_summary(theme: AppTheme, parts: Vec<String>, beside_a_dot: Pixels) -> AnyElement {
    let last = parts.len().saturating_sub(1);
    div()
        .debug_selector(|| "clone_repo_options_summary".to_string())
        .px_2()
        .pb_1()
        .flex()
        .flex_wrap()
        .text_size(theme.ui_text(12.0))
        .text_color(theme.colors.foreground.secondary)
        .children(parts.into_iter().enumerate().map(|(ix, part)| {
            div()
                .flex()
                .flex_none()
                .whitespace_nowrap()
                .child(part)
                .when(ix != last, |part| {
                    part.child(div().px(beside_a_dot).child("\u{b7}"))
                })
        }))
        .into_any_element()
}

/// One row of the dialog's body with the focus handles inside it, so the
/// body can scroll to the row focus moves into.
type Row = (Vec<FocusHandle>, AnyElement);

fn destination_row(
    this: &PopoverHost,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> Row {
    let browse = components::Button::new("clone_repo_browse", "Browse")
        .focus_handle(this.clone_repo_browse_focus_handle.clone())
        .style(components::ButtonStyle::Outlined)
        .on_click(theme, cx, |this, _e, window, cx| {
            cx.stop_propagation();
            let view = cx.weak_entity();
            let directory = crate::view::path_prompt::existing_folder(
                this.clone_repo_parent_dir_input.read(cx).text(),
                None,
            );
            let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some("Clone into folder".into()),
                starting_directory: directory,
            });

            window
                .spawn(cx, async move |cx| {
                    let Ok(Ok(Some(paths))) = rx.await else {
                        return;
                    };
                    let Some(path) = paths.into_iter().next() else {
                        return;
                    };
                    let _ = view.update(cx, |this, cx| {
                        this.clone_repo_parent_dir_input.update(cx, |input, cx| {
                            input.set_text(path.display().to_string(), cx);
                        });
                        cx.notify();
                    });
                })
                .detach();
        });
    (
        vec![
            this.clone_repo_parent_dir_input.read(cx).focus_handle(),
            this.clone_repo_browse_focus_handle.clone(),
        ],
        field(
            "clone_repo_parent_field",
            input_label(theme, "Destination parent folder"),
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(this.clone_repo_parent_dir_input.clone()),
                )
                .child(browse),
        ),
    )
}

fn option_checkbox(
    id: &'static str,
    label: &'static str,
    checked: bool,
    focus: &FocusHandle,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
    option: fn(&mut OptionsForm) -> &mut bool,
) -> Row {
    (
        vec![focus.clone()],
        super::checkbox_row(id, id, label, checked, focus, theme, cx)
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                    let option = option(&mut this.clone_repo_options);
                    *option = !*option;
                    cx.notify();
                }),
            )
            .into_any_element(),
    )
}

fn option_rows(
    form: &OptionsForm,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> [Row; 6] {
    let [branch_focus, depth_focus, remote_name_focus] =
        form.inputs().map(|input| input.read(cx).focus_handle());
    [
        (
            vec![branch_focus],
            field(
                "clone_repo_branch_field",
                input_label(theme, "Branch (optional)"),
                form.branch_input.clone(),
            ),
        ),
        option_checkbox(
            "clone_repo_single_branch",
            "Fetch only this branch",
            form.single_branch,
            &form.single_branch_focus,
            theme,
            cx,
            |form| &mut form.single_branch,
        ),
        (
            vec![depth_focus],
            field(
                "clone_repo_depth_field",
                option_label(
                    theme,
                    "Depth in commits (optional)",
                    "clone_repo_depth_error",
                    form.depth(cx).err(),
                ),
                form.depth_input.clone(),
            ),
        ),
        option_checkbox(
            "clone_repo_no_tags",
            "Skip tags",
            form.no_tags,
            &form.no_tags_focus,
            theme,
            cx,
            |form| &mut form.no_tags,
        ),
        (
            vec![remote_name_focus],
            field(
                "clone_repo_remote_name_field",
                option_label(
                    theme,
                    "Remote name (optional)",
                    "clone_repo_remote_name_error",
                    form.remote_name(cx).err(),
                ),
                form.remote_name_input.clone(),
            ),
        ),
        option_checkbox(
            "clone_repo_update_submodules",
            "Update submodules once cloned",
            form.update_submodules,
            &form.update_submodules_focus,
            theme,
            cx,
            |form| &mut form.update_submodules,
        ),
    ]
}

fn rows(this: &PopoverHost, theme: AppTheme, cx: &mut gpui::Context<PopoverHost>) -> Vec<Row> {
    let scaled_px = super::popover_scaled_px_fn(cx);
    let form = &this.clone_repo_options;
    let mut rows = vec![
        (
            vec![this.clone_repo_url_input.read(cx).focus_handle()],
            field(
                "clone_repo_url_field",
                input_label(theme, "Repository URL / Path"),
                this.clone_repo_url_input.clone(),
            ),
        ),
        destination_row(this, theme, cx),
        (
            vec![form.toggle_focus.clone()],
            options_toggle(theme, form.expanded, &form.toggle_focus, cx)
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(|this, _e: &ClickEvent, _w, cx| {
                        this.clone_repo_options.toggle(cx);
                        cx.notify();
                    }),
                )
                .into_any_element(),
        ),
    ];
    if form.expanded {
        rows.extend(option_rows(form, theme, cx));
    } else if let Some(parts) = form
        .read(cx)
        .as_ref()
        .ok()
        .map(summary)
        .filter(|parts| !parts.is_empty())
    {
        rows.push((Vec::new(), folded_summary(theme, parts, scaled_px(4.0))));
    }
    rows
}

/// The rows in a body that scrolls to the one focus moved into.
fn scrolling_body(
    form: &mut OptionsForm,
    rows: Vec<Row>,
    theme: AppTheme,
    window: &Window,
) -> gpui::Div {
    let focused = rows
        .iter()
        .position(|(handles, _)| handles.iter().any(|handle| handle.is_focused(window)));
    if focused != form.revealed {
        if let Some(ix) = focused {
            form.scroll.scroll_to_item(ix);
        }
        form.revealed = focused;
    }
    let scroll = form.scroll.clone();
    let body = restrict_scroll_to_vertical_axis(
        div()
            .id("clone_repo_scroll")
            .debug_selector(|| "clone_repo_scroll".to_string())
            .w_full()
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .pr(components::Scrollbar::visible_gutter(
                &scroll,
                components::ScrollbarAxis::Vertical,
            ))
            .overflow_y_scroll()
            .track_scroll(&scroll),
    )
    .children(rows.into_iter().map(|(_, element)| element));
    div()
        .relative()
        .flex()
        .min_h(px(0.0))
        .child(body)
        .child(components::Scrollbar::new("clone_repo_scrollbar", scroll).render(theme))
}

pub(super) fn panel(
    this: &mut PopoverHost,
    window: &Window,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let disabled_reason = this.clone_repo_disabled_reason(cx);
    let scaled_px = super::popover_scaled_px_fn(cx);
    let rows = rows(this, theme, cx);

    div()
        .flex()
        .flex_col()
        .w(scaled_px(420.0))
        .child(popover_title(theme, "Clone repository"))
        .child(super::popover_rule(theme))
        .child(scrolling_body(
            &mut this.clone_repo_options,
            rows,
            theme,
            window,
        ))
        .child(super::popover_rule(theme))
        .child(
            super::prompt_footer_row()
                .child(
                    cancel_button("clone_repo_cancel", "clone_repo_cancel_hint", theme)
                        .focus_handle(this.clone_repo_focus.cancel.clone())
                        .on_click(theme, cx, |this, _e, window, cx| {
                            this.dismiss_prompt_popover(window, cx);
                        }),
                )
                .child(
                    components::Button::new("clone_repo_go", "Clone")
                        .focus_handle(this.clone_repo_focus.submit.clone())
                        .separated_end_slot(super::hotkey_hint(
                            theme,
                            "clone_repo_go_hint",
                            "Enter",
                        ))
                        .style(components::ButtonStyle::Filled)
                        .disabled_reason(disabled_reason)
                        .on_click(theme, cx, |this, _e, _w, cx| {
                            this.submit_clone_repo(cx);
                        }),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folded_sections_summary_names_each_option_that_is_set() {
        assert_eq!(summary(&CloneOptions::default()), [] as [String; 0]);
        assert_eq!(
            summary(&CloneOptions {
                single_branch: true,
                ..CloneOptions::default()
            }),
            ["One branch only"],
            "with no branch named, the summary does not point at one"
        );
        assert_eq!(
            summary(&CloneOptions {
                branch: Some("release".to_owned()),
                single_branch: true,
                depth: std::num::NonZeroU32::new(3),
                no_tags: true,
                remote_name: Some("upstream".to_owned()),
                update_submodules: true,
            }),
            [
                "Branch release",
                "One branch only",
                "Depth 3",
                "No tags",
                "Remote upstream",
                "With submodules"
            ]
        );
    }
}
