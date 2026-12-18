//! A short list of choices that opens below its trigger: a quiet cell naming
//! the current choice, for a table of settings, or a button, for a page's
//! title row.

use super::{
    Button, ButtonStyle, ContextMenuEntry, SettingsNoteTone, context_menu, context_menu_separator,
    popover_surface, settings_note,
};
use crate::icons::svg_icon;
use crate::interaction::{
    ControlActivation, ControlInteractionExt as _, InteractionState, InteractionStyle,
};
use crate::text_input::{TEXT_INPUT_FIELD_TEXT_INSET_PX, single_line_field_height};
use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use gpui::prelude::*;
use gpui::{Bounds, ClickEvent, Div, Pixels, SharedString, Window, anchored, deferred, div, px};
use std::cell::Cell;
use std::rc::Rc;

const CHEVRON_SIZE_PX: f32 = 12.0;
const LIST_MIN_WIDTH_PX: f32 = 110.0;
const LIST_WINDOW_MARGIN_PX: f32 = 8.0;
const LIST_NOTE_WIDTH_PX: f32 = 260.0;

enum Trigger {
    /// A quiet field showing the selected choice.
    Cell,
    /// A button with a label of its own.
    Button(SharedString),
}

pub struct SettingsChoice {
    id: SharedString,
    /// Each choice's selector suffix and label.
    choices: Vec<(SharedString, SharedString)>,
    selected: Option<usize>,
    trigger: Trigger,
    open: bool,
    row_group: Option<SharedString>,
    note: Option<SharedString>,
}

impl SettingsChoice {
    /// `id` is the trigger's debug selector; the open list is `{id}_list`
    /// and each choice `{id}_{suffix}`.
    pub fn new(
        id: impl Into<SharedString>,
        choices: Vec<(SharedString, SharedString)>,
        selected: usize,
    ) -> Self {
        assert!(selected < choices.len(), "the selected choice is listed");
        Self {
            id: id.into(),
            choices,
            selected: Some(selected),
            trigger: Trigger::Cell,
            open: false,
            row_group: None,
            note: None,
        }
    }

    /// A button labelled `label` that opens the list; none of the choices
    /// need be the current one.
    pub fn menu_button(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        choices: Vec<(SharedString, SharedString)>,
        selected: Option<usize>,
    ) -> Self {
        assert!(selected.is_none_or(|selected| selected < choices.len()));
        Self {
            id: id.into(),
            choices,
            selected,
            trigger: Trigger::Button(label.into()),
            open: false,
            row_group: None,
            note: None,
        }
    }

    /// A line under the choices saying what picking one does.
    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into());
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// The hover group of the row the cell sits in, which shows its fill.
    pub fn row_group(mut self, group: impl Into<SharedString>) -> Self {
        self.row_group = Some(group.into());
        self
    }

    /// `on_open` hears each request to open or close the list, and
    /// `on_choose` the index of a choice the user picked.
    pub fn render<V: 'static>(
        self,
        theme: AppTheme,
        scale: UiScale,
        cx: &mut gpui::Context<V>,
        on_open: impl Fn(&mut V, bool, &mut Window, &mut gpui::Context<V>) + 'static,
        on_choose: impl Fn(&mut V, usize, &mut Window, &mut gpui::Context<V>) + 'static,
    ) -> Div {
        let Self {
            id,
            choices,
            selected,
            trigger,
            open,
            row_group,
            note,
        } = self;
        let on_open = Rc::new(on_open);
        let on_choose = Rc::new(on_choose);
        let trigger_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::default();
        let row_group_cell = matches!(trigger, Trigger::Cell);
        let toggle = on_open.clone();
        let toggle =
            cx.listener(move |view, _: &ClickEvent, window, cx| toggle(view, !open, window, cx));
        let chevron = svg_icon(
            "icons/chevron_down.svg",
            theme.colors.foreground.secondary,
            scale.px(CHEVRON_SIZE_PX),
        );
        let trigger = match trigger {
            Trigger::Button(label) => Button::new(id.clone(), label)
                .style(ButtonStyle::Subtle)
                .open(open)
                .end_slot(chevron)
                .on_click_handler(theme, scale, toggle),
            Trigger::Cell => {
                let debug = id.to_string();
                let revealed = theme.hover_overlay();
                let label = selected.map(|selected| choices[selected].1.clone());
                div()
                    .id(id.clone())
                    .debug_selector(move || debug.clone())
                    .w_full()
                    .min_w(px(0.0))
                    .h(single_line_field_height(
                        scale.with_appearance(theme.metrics),
                    ))
                    .px(scale.px(TEXT_INPUT_FIELD_TEXT_INSET_PX))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .rounded(px(theme.radii.control))
                    .text_size(theme.ui_text(13.0))
                    .when_some(row_group.filter(|_| !open), |trigger, group| {
                        trigger.group_hover_style(group, move |style| style.bg(revealed))
                    })
                    .control_interaction(
                        InteractionStyle::new(theme),
                        InteractionState::default().open(open),
                    )
                    .child(div().min_w(px(0.0)).truncate().children(label))
                    .child(chevron)
                    .on_activate(false, ControlActivation::Action, toggle)
            }
        };
        let measured = trigger_bounds.clone();
        let cell = div()
            .min_w(px(0.0))
            .when(row_group_cell, |cell| cell.w_full())
            .on_children_prepainted(move |children, _, _| measured.set(children.first().copied()))
            .child(trigger);
        if !open {
            return cell;
        }
        let list_selector = format!("{id}_list");
        let entries = choices
            .into_iter()
            .enumerate()
            .map(|(index, (suffix, label))| {
                let selector = format!("{id}_{suffix}");
                let choose = on_choose.clone();
                ContextMenuEntry::new(SharedString::from(selector.clone()), label)
                    .selected(Some(index) == selected)
                    .on_select(theme, scale, cx, move |view, _, window, cx| {
                        choose(view, index, window, cx)
                    })
                    .debug_selector(move || selector.clone())
            })
            .collect::<Vec<_>>();
        cell.child(deferred(
            anchored()
                .snap_to_window_with_margin(scale.px(LIST_WINDOW_MARGIN_PX))
                .child(
                    popover_surface(theme)
                        .id(SharedString::from(list_selector.clone()))
                        .debug_selector(move || list_selector.clone())
                        .occlude()
                        .mt_1()
                        .p_1()
                        .min_w(scale.px(LIST_MIN_WIDTH_PX))
                        .on_mouse_down_out(cx.listener(
                            move |view, event: &gpui::MouseDownEvent, window, cx| {
                                let on_trigger = trigger_bounds
                                    .get()
                                    .is_some_and(|bounds| bounds.contains(&event.position));
                                if !on_trigger {
                                    on_open(view, false, window, cx);
                                }
                            },
                        ))
                        .child(context_menu(
                            theme,
                            div().flex().flex_col().children(entries),
                        ))
                        .children(note.map(|note| {
                            div()
                                .max_w(scale.px(LIST_NOTE_WIDTH_PX))
                                .flex()
                                .flex_col()
                                .child(context_menu_separator(theme, scale))
                                .child(
                                    settings_note(note, SettingsNoteTone::Secondary, theme)
                                        .px_2()
                                        .py_1(),
                                )
                        })),
                ),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::redraw;

    struct Picker {
        theme: AppTheme,
        selected: usize,
        open: bool,
    }

    impl gpui::Render for Picker {
        fn render(
            &mut self,
            _: &mut Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            let choices = vec![
                ("merge".into(), "Merge".into()),
                ("squash".into(), "Squash".into()),
            ];
            div().size_full().child(
                div().w(px(120.0)).child(
                    SettingsChoice::new("method", choices, self.selected)
                        .open(self.open)
                        .render(
                            self.theme,
                            UiScale::from_percent(100),
                            cx,
                            |view, open, _, cx| {
                                view.open = open;
                                cx.notify();
                            },
                            |view, index, _, cx| {
                                view.selected = index;
                                view.open = false;
                                cx.notify();
                            },
                        ),
                ),
            )
        }
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        let center = cx.debug_bounds(selector).unwrap().center();
        cx.simulate_click(center, gpui::Modifiers::default());
        cx.run_until_parked();
        redraw(cx);
    }

    #[gpui::test]
    fn the_trigger_toggles_the_list_and_a_choice_or_an_outside_press_closes_it(
        cx: &mut gpui::TestAppContext,
    ) {
        let theme = AppTheme::gitcomet_dark();
        let (view, cx) = cx.add_window_view(|_, _| Picker {
            theme,
            selected: 0,
            open: false,
        });
        redraw(cx);
        assert!(cx.debug_bounds("method_list").is_none());

        click(cx, "method");
        assert!(cx.debug_bounds("method_list").is_some());
        click(cx, "method");
        assert!(
            cx.debug_bounds("method_list").is_none(),
            "a press on the trigger closes the list once, without reopening it"
        );

        click(cx, "method");
        click(cx, "method_squash");
        assert!(cx.debug_bounds("method_list").is_none());
        assert_eq!(cx.update(|_, app| view.read(app).selected), 1);

        click(cx, "method");
        cx.simulate_click(
            gpui::point(px(300.0), px(300.0)),
            gpui::Modifiers::default(),
        );
        cx.run_until_parked();
        redraw(cx);
        assert!(cx.debug_bounds("method_list").is_none());
        assert_eq!(cx.update(|_, app| view.read(app).selected), 1);
    }

    struct Menu {
        theme: AppTheme,
        picked: Option<usize>,
        open: bool,
    }

    impl gpui::Render for Menu {
        fn render(
            &mut self,
            _: &mut Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            let choices = vec![
                ("classic".into(), "Classic".into()),
                ("custom".into(), "Custom".into()),
            ];
            div().size_full().flex().child(
                SettingsChoice::menu_button("presets", "Presets", choices, self.picked)
                    .open(self.open)
                    .note("Replaces the rows below.")
                    .render(
                        self.theme,
                        UiScale::from_percent(100),
                        cx,
                        |view, open, _, cx| {
                            view.open = open;
                            cx.notify();
                        },
                        |view, index, _, cx| {
                            view.picked = Some(index);
                            view.open = false;
                            cx.notify();
                        },
                    ),
            )
        }
    }

    #[gpui::test]
    fn a_menu_button_opens_its_list_with_no_choice_made_and_reports_the_pick(
        cx: &mut gpui::TestAppContext,
    ) {
        let theme = AppTheme::gitcomet_dark();
        let (view, cx) = cx.add_window_view(|_, _| Menu {
            theme,
            picked: None,
            open: false,
        });
        redraw(cx);
        assert!(cx.debug_bounds("presets_list").is_none());

        click(cx, "presets");
        let button = cx.debug_bounds("presets").unwrap();
        let list = cx.debug_bounds("presets_list").unwrap();
        assert!(
            list.top() >= button.bottom(),
            "the list opens below the button"
        );
        click(cx, "presets_custom");
        assert!(cx.debug_bounds("presets_list").is_none());
        assert_eq!(cx.update(|_, app| view.read(app).picked), Some(1));
    }
}
