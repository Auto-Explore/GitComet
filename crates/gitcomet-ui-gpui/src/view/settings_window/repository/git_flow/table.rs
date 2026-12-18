use super::super::RepositoryWindow;
use super::form::{MERGE_METHODS, SettingsForm, merge_method_label};
use crate::kit::interaction::ControlActivation;
use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use crate::view::components::{self, ControlInteractionExt as _};
use crate::view::icons::svg_icon;
use gitcomet_core::git_flow::config::MergeStrategy;
use gpui::prelude::*;
use gpui::{ClickEvent, FontWeight, anchored, deferred, div, px};

/// "Finish by": a button naming the method, with a list of the four below
/// it while open.
fn merge_picker(
    key: usize,
    method: MergeStrategy,
    trigger: Option<gpui::Bounds<gpui::Pixels>>,
    scale: UiScale,
    theme: AppTheme,
    cx: &mut gpui::Context<RepositoryWindow>,
) -> gpui::Div {
    let button = components::Button::new(
        format!("git_flow_type_merge_{key}"),
        merge_method_label(method),
    )
    .style(components::ButtonStyle::Outlined)
    .open(trigger.is_some())
    .end_slot(svg_icon(
        "icons/chevron_down.svg",
        theme.colors.foreground.secondary,
        scale.px(12.0),
    ))
    .on_click_with_bounds(theme, cx, move |this, _e, bounds, _w, cx| {
        if let Some(form) = this.git_flow.form_mut() {
            form.merge_menu = trigger.is_none().then_some((key, bounds));
        }
        cx.notify();
    });
    let picker = div().child(button);
    let Some(bounds) = trigger else {
        return picker;
    };
    let choices = MERGE_METHODS.map(|choice| {
        components::Button::new(
            format!("git_flow_type_merge_{key}_{}", choice.as_str()),
            merge_method_label(choice),
        )
        .style(components::ButtonStyle::Transparent)
        .selected(choice == method)
        .on_click(theme, cx, move |this, _e, _w, cx| {
            if let Some(form) = this.git_flow.form_mut() {
                form.choose_merge_method(key, choice);
            }
            cx.notify();
        })
    });
    picker.child(deferred(
        anchored().snap_to_window_with_margin(scale.px(8.)).child(
            div()
                .id(("git_flow_finish_methods", key))
                .occlude()
                .on_mouse_down_out(
                    cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
                        if !bounds.contains(&event.position)
                            && let Some(form) = view.git_flow.form_mut()
                        {
                            form.merge_menu = None;
                            cx.notify();
                        }
                    }),
                )
                .debug_selector(move || format!("git_flow_type_merge_{key}_list"))
                .mt_1()
                .p_1()
                .flex()
                .flex_col()
                .min_w(scale.px(110.0))
                .bg(theme.colors.surface.raised)
                .border_1()
                .border_color(theme.colors.stroke.control)
                .rounded(scale.px(theme.radii.control))
                .shadow_md()
                .children(choices),
        ),
    ))
}

fn row() -> gpui::Div {
    div().flex().min_w(px(0.)).items_center().gap_2()
}

fn field(theme: AppTheme, label: &'static str, content: impl IntoElement) -> gpui::Div {
    div()
        .flex_1()
        .min_w(px(0.))
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_size(theme.ui_text(12.))
                .text_color(theme.colors.foreground.secondary)
                .child(label),
        )
        .child(content)
}

fn heading(
    title: &'static str,
    id: &'static str,
    action: &'static str,
    theme: AppTheme,
    scale: UiScale,
    cx: &mut gpui::Context<RepositoryWindow>,
    add: fn(&mut SettingsForm, &mut gpui::Window, &mut gpui::Context<RepositoryWindow>),
) -> gpui::Div {
    row()
        .justify_between()
        .flex_wrap()
        .child(
            div()
                .text_size(theme.ui_text(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(
            components::Button::new(id, action)
                .start_slot(svg_icon(
                    "icons/plus.svg",
                    theme.colors.foreground.secondary,
                    scale.px(12.),
                ))
                .borderless()
                .on_click(theme, cx, move |view, _, window, cx| {
                    if let Some(form) = view.git_flow.form_mut() {
                        add(form, window, cx);
                        cx.notify();
                    }
                }),
        )
}

fn remove_button(
    id: String,
    theme: AppTheme,
    cx: &mut gpui::Context<RepositoryWindow>,
    remove: impl Fn(&mut SettingsForm, &mut gpui::App) + 'static,
) -> gpui::Div {
    div().flex_none().child(
        components::Button::new(id, "Remove")
            .style(components::ButtonStyle::Transparent)
            .on_click(theme, cx, move |view, _, _, cx| {
                if let Some(form) = view.git_flow.form_mut() {
                    remove(form, cx);
                    cx.notify();
                }
            }),
    )
}

fn group(id: String, first: bool, theme: AppTheme) -> gpui::Div {
    div()
        .debug_selector(move || id.clone())
        .flex()
        .flex_col()
        .w_full()
        .min_w(px(0.))
        .gap_2()
        .p_2()
        .when(!first, |row| {
            row.border_t_1()
                .border_color(components::settings_row_separator_color(theme))
        })
}

fn section() -> gpui::Div {
    div().flex().flex_col().px_2().pt_2().gap_1().min_w(px(0.))
}

pub(super) fn branches(
    form: &SettingsForm,
    compact: bool,
    theme: AppTheme,
    scale: UiScale,
    cx: &mut gpui::Context<RepositoryWindow>,
) -> gpui::Div {
    let title = heading(
        "Base branches",
        "git_flow_add_base",
        "Add base branch",
        theme,
        scale,
        cx,
        SettingsForm::add_base,
    );
    let mut list = components::settings_detail_container("git_flow_bases", theme);
    for (index, base) in form.bases.iter().enumerate() {
        let key = base.key;
        let inputs = row()
            .flex_1()
            .w_full()
            .child(field(theme, "Name", base.name.clone()))
            .child(field(theme, "Parent", base.parent.clone()));
        let update = (!base.parent.read(cx).text().trim().is_empty()).then(|| {
            components::checkbox(
                format!("git_flow_base_auto_update_{key}"),
                Some("Update from parent".into()),
                base.auto_update.into(),
                false,
                theme,
                scale,
            )
            .track_focus(&base.auto_update_focus)
            .on_activate(
                false,
                ControlActivation::Action,
                cx.listener(move |view, _: &ClickEvent, _, cx| {
                    if let Some(form) = view.git_flow.form_mut() {
                        form.toggle_auto_update(key);
                        cx.notify();
                    }
                }),
            )
        });
        let remove = remove_button(
            format!("git_flow_base_remove_{key}"),
            theme,
            cx,
            move |form, cx| form.remove_base(key, cx),
        );
        let actions = row()
            .when(compact, |row| row.w_full())
            .when(!compact, |row| row.w(scale.px(320.)).pt_5())
            .child(div().flex_1().min_w(px(0.)).children(update))
            .child(remove);
        list = list.child(
            group(format!("git_flow_base_{key}"), index == 0, theme)
                .when(!compact, |row| row.flex_row().items_center())
                .child(inputs)
                .child(actions),
        );
    }
    section()
        .child(title)
        .when(!form.bases.is_empty(), |el| el.child(list))
}

pub(super) fn topics(
    form: &SettingsForm,
    compact: bool,
    theme: AppTheme,
    scale: UiScale,
    cx: &mut gpui::Context<RepositoryWindow>,
) -> gpui::Div {
    let title = heading(
        "Branch types",
        "git_flow_add_type",
        "Add branch type",
        theme,
        scale,
        cx,
        SettingsForm::add_topic,
    );
    let mut list = components::settings_detail_container("git_flow_types", theme);
    for (index, topic) in form.topics.iter().enumerate() {
        let key = topic.key;
        let name = row()
            .w_full()
            .when(!compact, |row| row.flex_1())
            .child(field(theme, "Type", topic.id.clone()))
            .child(field(theme, "Prefix", topic.prefix.clone()));
        let branches = row()
            .w_full()
            .when(!compact, |row| row.flex_1())
            .child(field(theme, "Starts from", topic.start_point.clone()))
            .child(field(theme, "Finishes into", topic.parent.clone()));
        let method = merge_picker(
            key,
            topic.upstream,
            form.merge_menu
                .filter(|(row, _)| *row == key)
                .map(|(_, bounds)| bounds),
            scale,
            theme,
            cx,
        );
        let finish = field(theme, "Finish by", method)
            .flex_none()
            .w(scale.px(116.));
        let never = topic.upstream == MergeStrategy::None;
        let tag = components::checkbox(
            format!("git_flow_type_tag_{key}"),
            Some("Create tag".into()),
            topic.tag.into(),
            never,
            theme,
            scale,
        )
        .track_focus(&topic.tag_focus)
        .on_activate(
            never,
            ControlActivation::Action,
            cx.listener(move |view, _: &ClickEvent, _, cx| {
                if let Some(form) = view.git_flow.form_mut() {
                    form.toggle_tag(key);
                    cx.notify();
                }
            }),
        );
        let worktree = components::checkbox(
            format!("git_flow_type_worktree_{key}"),
            Some("Worktree".into()),
            topic.worktree.into(),
            false,
            theme,
            scale,
        )
        .track_focus(&topic.worktree_focus)
        .on_activate(
            false,
            ControlActivation::Action,
            cx.listener(move |view, _: &ClickEvent, _, cx| {
                if let Some(form) = view.git_flow.form_mut() {
                    form.toggle_worktree(key);
                    cx.notify();
                }
            }),
        );
        let toggles = row()
            .w_full()
            .when(!compact, |row| row.flex_1())
            .child(div().flex_1().min_w(px(0.)).child(tag))
            .child(div().flex_1().min_w(px(0.)).child(worktree));
        let prefix = (topic.tag && !never).then(|| {
            field(theme, "Tag prefix", topic.tag_prefix.clone())
                .debug_selector(move || format!("git_flow_type_tag_prefix_{key}"))
        });
        let remove = remove_button(
            format!("git_flow_type_remove_{key}"),
            theme,
            cx,
            move |form, cx| form.remove_topic(key, cx),
        );
        let mut item = group(format!("git_flow_type_{key}"), index == 0, theme);
        if compact {
            item = item
                .child(name)
                .child(branches)
                .child(
                    row()
                        .child(finish)
                        .child(div().flex_1().min_w(px(0.)).children(prefix)),
                )
                .child(toggles)
                .child(row().justify_end().child(remove));
        } else {
            item = item
                .child(row().child(name).child(branches).child(finish))
                .child(
                    row()
                        .child(toggles)
                        .child(div().w(scale.px(195.)).children(prefix))
                        .child(remove),
                );
        }
        list = list.child(item);
    }
    section()
        .child(title)
        .when(!form.topics.is_empty(), |el| el.child(list))
}
