use super::super::RepositoryWindow;
use super::form::{MERGE_METHODS, SettingsForm, base_group, merge_method_label, topic_group};
use crate::kit::interaction::ControlActivation;
use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use crate::view::components::{
    self, ControlInteractionExt as _, SettingsTable, SettingsTableColumn, SettingsTableLayout,
};
use crate::view::icons::svg_icon;
use gitcomet_core::git_flow::config::MergeStrategy;
use gpui::prelude::*;
use gpui::{AnyElement, ClickEvent, FocusHandle, SharedString, anchored, deferred, div, px};
use std::sync::Arc;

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

const BRANCH_FIELD_MIN_PX: f32 = 90.0;
const ARROW_COLUMN_PX: f32 = 16.0;
const SYNC_COLUMN_PX: f32 = 220.0;
const FINISH_COLUMN_PX: f32 = 116.0;
const TAG_COLUMN_PX: f32 = 150.0;
const WORKTREE_COLUMN_PX: f32 = 84.0;
const REMOVE_COLUMN_PX: f32 = 24.0;
/// Each section's inset from the card's edges, matching the card title's.
const SECTION_INSET_PX: f32 = 8.0;

const SYNC_HELP: &str = "Before a branch starts or finishes, bring new commits from the parent \
     into this branch.";
const TAG_HELP: &str = "Tag the commit a finished branch leaves, named with the prefix and the \
     branch's own name.";
const WORKTREE_HELP: &str = "Start each branch of this type in a worktree of its own, beside the \
     repository.";

fn checkbox(
    id: String,
    label: Option<SharedString>,
    checked: bool,
    disabled: bool,
    focus: &FocusHandle,
    theme: AppTheme,
    scale: UiScale,
    cx: &mut gpui::Context<RepositoryWindow>,
    toggle: impl Fn(&mut SettingsForm) + 'static,
) -> gpui::Stateful<gpui::Div> {
    components::checkbox(id, label, checked.into(), disabled, theme, scale)
        .track_focus(focus)
        .on_activate(
            disabled,
            ControlActivation::Action,
            cx.listener(move |view, _: &ClickEvent, _, cx| {
                if let Some(form) = view.git_flow.form_mut() {
                    toggle(form);
                    cx.notify();
                }
            }),
        )
}

fn remove_button(
    id_prefix: &'static str,
    key: usize,
    group: SharedString,
    layout: SettingsTableLayout,
    theme: AppTheme,
    scale: UiScale,
    cx: &mut gpui::Context<RepositoryWindow>,
    remove: fn(&mut SettingsForm, usize, &mut gpui::App),
) -> AnyElement {
    components::remove_row_button(
        id_prefix,
        theme,
        scale,
        key,
        group,
        layout == SettingsTableLayout::Stacked,
        None,
        None,
        Arc::new(
            move |view: &mut RepositoryWindow, key, _: &mut gpui::Window, cx| {
                if let Some(form) = view.git_flow.form_mut() {
                    remove(form, key, cx);
                    cx.notify();
                }
            },
        ),
        cx,
    )
    .into_any_element()
}

fn add_button(
    id: &'static str,
    label: &'static str,
    theme: AppTheme,
    scale: UiScale,
    cx: &mut gpui::Context<RepositoryWindow>,
    add: fn(&mut SettingsForm, &mut gpui::Window, &mut gpui::Context<RepositoryWindow>),
) -> impl IntoElement {
    components::settings_table_add_button(id, label, theme, scale).on_click(
        theme,
        cx,
        move |view, _, window, cx| {
            if let Some(form) = view.git_flow.form_mut() {
                add(form, window, cx);
                cx.notify();
            }
        },
    )
}

/// A table as wide as a section of a card `card_width` wide.
fn table(
    id: &'static str,
    columns: Vec<SettingsTableColumn>,
    card_width: gpui::Pixels,
    scale: UiScale,
) -> SettingsTable {
    let available = card_width - scale.px(SECTION_INSET_PX) * 2.0;
    SettingsTable::new(id, columns, available, scale)
}

fn section(
    id: &'static str,
    title: &'static str,
    hint: &'static str,
    table: SettingsTable,
    theme: AppTheme,
    scale: UiScale,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .min_w(px(0.))
        .child(components::settings_subsection_heading(
            id,
            title,
            Some(hint.into()),
            theme,
            scale,
        ))
        .child(
            div()
                .px(scale.px(SECTION_INSET_PX))
                .child(table.render(theme)),
        )
}

pub(super) fn branches(
    form: &SettingsForm,
    card_width: gpui::Pixels,
    theme: AppTheme,
    scale: UiScale,
    cx: &mut gpui::Context<RepositoryWindow>,
) -> gpui::Div {
    let columns = vec![
        SettingsTableColumn::field("Branch", BRANCH_FIELD_MIN_PX),
        SettingsTableColumn::separator(ARROW_COLUMN_PX),
        SettingsTableColumn::field("Parent", BRANCH_FIELD_MIN_PX),
        SettingsTableColumn::control("Keep in sync", SYNC_COLUMN_PX).help(SYNC_HELP),
        SettingsTableColumn::action(REMOVE_COLUMN_PX),
    ];
    let mut table = table("git_flow_bases", columns, card_width, scale);
    let layout = table.layout();
    for base in &form.bases {
        let key = base.key;
        let group = base_group(key);
        let parent = base.parent.read(cx).text().trim().to_owned();
        let arrow = if parent.is_empty() {
            div().into_any_element()
        } else {
            components::settings_table_mark("icons/arrow_left.svg", theme, scale).into_any_element()
        };
        let update = (!parent.is_empty()).then(|| {
            checkbox(
                format!("git_flow_base_auto_update_{key}"),
                Some(format!("Update from {parent}").into()),
                base.auto_update,
                false,
                &base.auto_update_focus,
                theme,
                scale,
                cx,
                move |form| form.toggle_auto_update(key),
            )
        });
        let remove = remove_button(
            "git_flow_base_remove",
            key,
            group.clone(),
            layout,
            theme,
            scale,
            cx,
            SettingsForm::remove_base,
        );
        table = table.row(
            group,
            vec![
                base.name.clone().into_any_element(),
                arrow,
                base.parent.clone().into_any_element(),
                div().min_w(px(0.)).children(update).into_any_element(),
                remove,
            ],
        );
    }
    let table = table.footer(add_button(
        "git_flow_add_base",
        "Add base branch",
        theme,
        scale,
        cx,
        SettingsForm::add_base,
    ));
    section(
        "git_flow_bases_heading",
        "Base branches",
        "Long-lived branches. Each one can follow its parent.",
        table,
        theme,
        scale,
    )
}

pub(super) fn topics(
    form: &SettingsForm,
    card_width: gpui::Pixels,
    theme: AppTheme,
    scale: UiScale,
    cx: &mut gpui::Context<RepositoryWindow>,
) -> gpui::Div {
    let columns = vec![
        SettingsTableColumn::field("Type", BRANCH_FIELD_MIN_PX),
        SettingsTableColumn::field("Prefix", BRANCH_FIELD_MIN_PX),
        SettingsTableColumn::field("Starts from", BRANCH_FIELD_MIN_PX),
        SettingsTableColumn::separator(ARROW_COLUMN_PX),
        SettingsTableColumn::field("Finishes into", BRANCH_FIELD_MIN_PX),
        SettingsTableColumn::fixed_field("Finish by", FINISH_COLUMN_PX),
        SettingsTableColumn::control("Create tag", TAG_COLUMN_PX).help(TAG_HELP),
        SettingsTableColumn::control("Worktree", WORKTREE_COLUMN_PX).help(WORKTREE_HELP),
        SettingsTableColumn::action(REMOVE_COLUMN_PX),
    ];
    let mut table = table("git_flow_types", columns, card_width, scale);
    let layout = table.layout();
    for topic in &form.topics {
        let key = topic.key;
        let group = topic_group(key);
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
        let never = topic.upstream == MergeStrategy::None;
        let tag = checkbox(
            format!("git_flow_type_tag_{key}"),
            None,
            topic.tag,
            never,
            &topic.tag_focus,
            theme,
            scale,
            cx,
            move |form| form.toggle_tag(key),
        );
        let tag_prefix = (topic.tag && !never).then(|| {
            div()
                .debug_selector(move || format!("git_flow_type_tag_prefix_{key}"))
                .flex_1()
                .min_w(px(0.))
                .child(topic.tag_prefix.clone())
        });
        let worktree = checkbox(
            format!("git_flow_type_worktree_{key}"),
            None,
            topic.worktree,
            false,
            &topic.worktree_focus,
            theme,
            scale,
            cx,
            move |form| form.toggle_worktree(key),
        );
        let remove = remove_button(
            "git_flow_type_remove",
            key,
            group.clone(),
            layout,
            theme,
            scale,
            cx,
            SettingsForm::remove_topic,
        );
        table = table.row(
            group,
            vec![
                topic.id.clone().into_any_element(),
                topic.prefix.clone().into_any_element(),
                topic.start_point.clone().into_any_element(),
                components::settings_table_mark("icons/arrow_right.svg", theme, scale)
                    .into_any_element(),
                topic.parent.clone().into_any_element(),
                method.into_any_element(),
                div()
                    .w_full()
                    .min_w(px(0.))
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(tag)
                    .children(tag_prefix)
                    .into_any_element(),
                worktree.into_any_element(),
                remove,
            ],
        );
    }
    let table = table.footer(add_button(
        "git_flow_add_type",
        "Add branch type",
        theme,
        scale,
        cx,
        SettingsForm::add_topic,
    ));
    section(
        "git_flow_types_heading",
        "Branch types",
        "Short-lived branches you start and finish.",
        table,
        theme,
        scale,
    )
}
