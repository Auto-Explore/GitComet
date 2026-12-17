//! The base branch rows and the branch type table both dialogs edit.

use super::super::{PopoverHost, checkbox_row, input_label, popover_scaled_px_fn};
use super::form::{MERGE_METHODS, SettingsForm, merge_method_label};
use crate::kit::interaction::ControlActivation;
use crate::theme::AppTheme;
use crate::view::components::{self, ControlInteractionExt as _};
use crate::view::icons::svg_icon;
use gitcomet_core::git_flow::config::MergeStrategy;
use gpui::prelude::*;
use gpui::{ClickEvent, Pixels, anchored, deferred, div, px};

/// Column widths in design pixels; a type row fits the 900 px dialog.
const BASE_NAME_WIDTH: f32 = 180.0;
const AUTO_UPDATE_WIDTH: f32 = 260.0;
const TYPE_NAME_WIDTH: f32 = 100.0;
const PREFIX_WIDTH: f32 = 100.0;
const BRANCH_WIDTH: f32 = 100.0;
const MERGE_WIDTH: f32 = 84.0;
const TAG_WIDTH: f32 = 72.0;
const TAG_PREFIX_WIDTH: f32 = 64.0;
const WORKTREE_WIDTH: f32 = 104.0;

fn cell(width: Pixels, content: impl IntoElement) -> gpui::Div {
    div()
        .w(width)
        .flex_none()
        .min_w(px(0.0))
        .overflow_hidden()
        .child(content)
}

fn header_cell(theme: AppTheme, width: Pixels, label: &'static str) -> gpui::Div {
    div()
        .w(width)
        .flex_none()
        .text_size(theme.ui_text(12.0))
        .text_color(theme.colors.foreground.secondary)
        .child(label)
}

/// "Finish by": a button naming the method, with a list of the four below
/// it while open.
fn merge_picker(
    key: usize,
    method: MergeStrategy,
    open: bool,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let scaled_px = popover_scaled_px_fn(cx);
    let button = components::Button::new(
        format!("git_flow_type_merge_{key}"),
        merge_method_label(method),
    )
    .style(components::ButtonStyle::Outlined)
    .open(open)
    .end_slot(svg_icon(
        "icons/chevron_down.svg",
        theme.colors.foreground.secondary,
        scaled_px(12.0),
    ))
    .on_click(theme, cx, move |this, _e, _w, cx| {
        if let Some(form) = this.git_flow.settings.as_mut() {
            form.toggle_merge_menu(key);
        }
        cx.notify();
    });
    let picker = div().child(button);
    if !open {
        return picker;
    }
    let choices = MERGE_METHODS.iter().map(|&choice| {
        components::Button::new(
            format!("git_flow_type_merge_{key}_{}", choice.as_str()),
            merge_method_label(choice),
        )
        .style(components::ButtonStyle::Transparent)
        .selected(choice == method)
        .on_click(theme, cx, move |this, _e, _w, cx| {
            if let Some(form) = this.git_flow.settings.as_mut() {
                form.choose_merge_method(key, choice);
            }
            cx.notify();
        })
    });
    picker.child(deferred(
        anchored().child(
            div()
                .debug_selector(move || format!("git_flow_type_merge_{key}_list"))
                .mt_1()
                .p_1()
                .flex()
                .flex_col()
                .min_w(scaled_px(MERGE_WIDTH))
                .bg(theme.colors.surface.raised)
                .border_1()
                .border_color(theme.colors.stroke.control)
                .rounded(scaled_px(theme.radii.control))
                .shadow_md()
                .children(choices),
        ),
    ))
}

fn row() -> gpui::Div {
    div().px_2().flex().items_center().gap_2()
}

/// "Remove" at the row's right end, the same x in both tables.
fn remove_button(
    id: String,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
    remove: impl Fn(&mut SettingsForm, &mut gpui::App) + 'static,
) -> gpui::Div {
    let button =
        components::Button::new(id, "Remove").on_click(theme, cx, move |this, _e, _w, cx| {
            if let Some(form) = this.git_flow.settings.as_mut() {
                remove(form, cx);
            }
            cx.notify();
        });
    div().flex_1().flex().justify_end().child(button)
}

fn add_button(
    id: &'static str,
    label: &'static str,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
    add: fn(&mut SettingsForm, &mut gpui::Window, &mut gpui::Context<PopoverHost>),
) -> gpui::Div {
    let scaled_px = popover_scaled_px_fn(cx);
    row().child(
        components::Button::new(id, label)
            .start_slot(svg_icon(
                "icons/plus.svg",
                theme.colors.foreground.secondary,
                scaled_px(12.0),
            ))
            .borderless()
            .on_click(theme, cx, move |this, _e, window, cx| {
                if let Some(form) = this.git_flow.settings.as_mut() {
                    add(form, window, cx);
                }
                cx.notify();
            }),
    )
}

pub(super) fn bases(
    form: &SettingsForm,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let scaled_px = popover_scaled_px_fn(cx);
    let mut section = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(input_label(theme, "Base branches"))
        .child(
            row()
                .child(header_cell(theme, scaled_px(BASE_NAME_WIDTH), "Name"))
                .child(header_cell(theme, scaled_px(BASE_NAME_WIDTH), "Parent")),
        );
    for base in &form.bases {
        let key = base.key;
        // Only a branch with a parent takes updates from one.
        let has_parent = !base.parent.read(cx).text().trim().is_empty();
        let auto_update = has_parent.then(|| {
            checkbox_row(
                ("git_flow_base_auto_update", key),
                format!("git_flow_base_auto_update_{key}"),
                "Takes updates from its parent",
                base.auto_update,
                &base.auto_update_focus,
                theme,
                cx,
            )
            .on_activate(
                false,
                ControlActivation::Action,
                cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                    if let Some(form) = this.git_flow.settings.as_mut() {
                        form.toggle_auto_update(key);
                    }
                    cx.notify();
                }),
            )
        });
        section = section.child(
            row()
                .debug_selector(move || format!("git_flow_base_{key}"))
                .child(cell(scaled_px(BASE_NAME_WIDTH), base.name.clone()))
                .child(cell(scaled_px(BASE_NAME_WIDTH), base.parent.clone()))
                .child(
                    div()
                        .w(scaled_px(AUTO_UPDATE_WIDTH))
                        .flex_none()
                        .children(auto_update),
                )
                .child(remove_button(
                    format!("git_flow_base_remove_{key}"),
                    theme,
                    cx,
                    move |form, cx| form.remove_base(key, cx),
                )),
        );
    }
    section.child(add_button(
        "git_flow_add_base",
        "Add base branch",
        theme,
        cx,
        SettingsForm::add_base,
    ))
}

pub(super) fn topics(
    form: &SettingsForm,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let scaled_px = popover_scaled_px_fn(cx);
    let mut section = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(input_label(theme, "Branch types"))
        .child(
            row()
                .child(header_cell(theme, scaled_px(TYPE_NAME_WIDTH), "Type"))
                .child(header_cell(theme, scaled_px(PREFIX_WIDTH), "Prefix"))
                .child(header_cell(theme, scaled_px(BRANCH_WIDTH), "Finishes into"))
                .child(header_cell(theme, scaled_px(BRANCH_WIDTH), "Starts from"))
                .child(header_cell(theme, scaled_px(MERGE_WIDTH), "Finish by"))
                // Each tag box names itself, so its column has no header.
                .child(header_cell(theme, scaled_px(TAG_WIDTH), ""))
                .child(header_cell(
                    theme,
                    scaled_px(TAG_PREFIX_WIDTH),
                    "Tag prefix",
                )),
        );
    for topic in &form.topics {
        let key = topic.key;
        section = section.child(
            row()
                .debug_selector(move || format!("git_flow_type_{key}"))
                .child(cell(scaled_px(TYPE_NAME_WIDTH), topic.id.clone()))
                .child(cell(scaled_px(PREFIX_WIDTH), topic.prefix.clone()))
                .child(cell(scaled_px(BRANCH_WIDTH), topic.parent.clone()))
                .child(cell(scaled_px(BRANCH_WIDTH), topic.start_point.clone()))
                .child(cell(
                    scaled_px(MERGE_WIDTH),
                    merge_picker(key, topic.upstream, form.merge_menu == Some(key), theme, cx),
                ))
                .child(cell(
                    scaled_px(TAG_WIDTH),
                    checkbox_row(
                        ("git_flow_type_tag", key),
                        format!("git_flow_type_tag_{key}"),
                        "Tag",
                        topic.tag,
                        &topic.tag_focus,
                        theme,
                        cx,
                    )
                    .on_activate(
                        false,
                        ControlActivation::Action,
                        cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                            if let Some(form) = this.git_flow.settings.as_mut() {
                                form.toggle_tag(key);
                            }
                            cx.notify();
                        }),
                    ),
                ))
                .child(
                    div()
                        .w(scaled_px(TAG_PREFIX_WIDTH))
                        .flex_none()
                        .when(topic.tag, |slot| slot.child(topic.tag_prefix.clone())),
                )
                .child(cell(
                    scaled_px(WORKTREE_WIDTH),
                    checkbox_row(
                        ("git_flow_type_worktree", key),
                        format!("git_flow_type_worktree_{key}"),
                        "Worktree",
                        topic.worktree,
                        &topic.worktree_focus,
                        theme,
                        cx,
                    )
                    .on_activate(
                        false,
                        ControlActivation::Action,
                        cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                            if let Some(form) = this.git_flow.settings.as_mut() {
                                form.toggle_worktree(key);
                            }
                            cx.notify();
                        }),
                    ),
                ))
                .child(remove_button(
                    format!("git_flow_type_remove_{key}"),
                    theme,
                    cx,
                    move |form, cx| form.remove_topic(key, cx),
                )),
        );
    }
    section.child(add_button(
        "git_flow_add_type",
        "Add branch type",
        theme,
        cx,
        SettingsForm::add_topic,
    ))
}
