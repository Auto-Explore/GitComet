use crate::preview::{caption, column, labeled, popup, row, section};
use gitcomet_ui_kit::{components::*, icons::svg_icon, theme::AppTheme, ui_scale::UiScale};
use gpui::prelude::*;
use gpui::{Bounds, ClickEvent, Context, Div, KeyDownEvent, Pixels, Window, div};

#[derive(Default)]
pub struct Actions {
    file: usize,
    menu: Option<(SplitButtonStyle, Bounds<Pixels>)>,
    pending: bool,
    last_action: Option<&'static str>,
}

const FILES: [&str; 3] = ["Cargo.toml", "src/lib.rs", "README.md"];

impl Actions {
    fn record(&mut self, label: &'static str, cx: &mut Context<Self>) {
        self.menu = None;
        self.last_action = Some(label);
        cx.notify();
    }

    fn split(
        &self,
        style: SplitButtonStyle,
        theme: AppTheme,
        scale: UiScale,
        cx: &mut Context<Self>,
    ) -> Div {
        let label = match style {
            SplitButtonStyle::Borderless => "Pull",
            SplitButtonStyle::Filled => "Commit",
        };
        let open = self.menu.is_some_and(|(active, _)| active == style);
        let menu = Button::new(format!("{label}-menu"), "")
            .open(open)
            .start_slot(svg_icon(
                "icons/chevron_down.svg",
                theme.colors.foreground.primary,
                scale.px(13.),
            ));
        let main = Button::new(label, label).start_slot(svg_icon(
            if style == SplitButtonStyle::Filled {
                "icons/git_commit.svg"
            } else {
                "icons/arrow_down.svg"
            },
            theme.colors.accent.foreground,
            scale.px(14.),
        ));
        let split = SplitButton::action_menu(
            main,
            menu,
            theme,
            cx,
            move |this, _, _, cx| this.record(label, cx),
            move |this, _, anchor, _, cx| {
                this.menu = (!open).then_some((style, anchor));
                cx.notify();
            },
        )
        .style(style)
        .render(theme, scale);
        div().flex_none().child(split)
    }

    fn bar(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        let prev = nav_arrow_button(
            "previous",
            "icons/arrow_left.svg",
            theme,
            scale,
            self.file > 0,
        )
        .on_click(theme, cx, |this, _, _, cx| {
            this.file -= 1;
            this.record("Previous file", cx);
        });
        let next = nav_arrow_button(
            "next",
            "icons/arrow_right.svg",
            theme,
            scale,
            self.file + 1 < FILES.len(),
        )
        .on_click(theme, cx, |this, _, _, cx| {
            this.file += 1;
            this.record("Next file", cx);
        });
        let save = BarButton::new("bar-save", "Save")
            .primary(true)
            .icon("icons/disk.svg")
            .shortcut(secondary_shortcut("S"))
            .into_button(theme, scale)
            .on_click(theme, cx, |this, _, _, cx| this.record("Save", cx));
        bottom_bar(theme, scale)
            .flex_wrap()
            .child(prev)
            .child(next)
            .child(div().flex_1().child(FILES[self.file]))
            .child(save)
    }

    fn commands(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        let command = |id, label| {
            let view = cx.weak_entity();
            ActionButton::new(id, label, move |_: bool, cx| {
                let _ = view.update(cx, |this, cx| this.record(label, cx));
            })
        };
        let actions = [
            command("undo", "Undo")
                .with_icon("icons/undo.svg")
                .with_shortcut("secondary-z"),
            command("stage", "Stage")
                .with_icon("icons/plus.svg")
                .primary(),
            command("save", "Save")
                .with_icon("icons/disk.svg")
                .with_shortcut("secondary-s")
                .framed(),
        ];
        let actions = row().children(actions.into_iter().map(|action| {
            let id = action.id.clone();
            action
                .enabled_when(|pending| !pending)
                .render(id, self.pending, theme, scale)
        }));
        let toggle = settings_toggle_row(
            "simulate-pending",
            "Operation pending",
            self.pending,
            theme,
            scale,
        )
        .on_activate(
            false,
            ControlActivation::Action,
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.pending = !this.pending;
                cx.notify();
            }),
        );
        div().flex().flex_col().gap_3().child(actions).child(toggle)
    }
}

impl Render for Actions {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let scale = UiScale::current(cx);
        let split = row()
            .gap_5()
            .child(labeled(
                theme,
                scale,
                "Borderless",
                self.split(SplitButtonStyle::Borderless, theme, scale, cx),
            ))
            .child(labeled(
                theme,
                scale,
                "Filled",
                self.split(SplitButtonStyle::Filled, theme, scale, cx),
            ));
        let shortcut = secondary_shortcut("Shift+P");
        let keys = row()
            .gap_5()
            .child(labeled(
                theme,
                scale,
                "Menu",
                shortcut_keys(&shortcut, theme, scale),
            ))
            .child(labeled(
                theme,
                scale,
                "Compact",
                shortcut_keys_compact(&shortcut, theme.colors.foreground.primary, scale),
            ));
        let mut content = column()
            .child(section(theme, "ActionButton", "Default, primary and framed actions share one availability check. Toggle it to see disabled icons and keycaps.", self.commands(theme, scale, cx)))
            .child(section(theme, "SplitButton", "Pull uses the borderless toolbar style. The main action and the menu have separate click targets.", split))
            .child(caption(theme, self.last_action.map_or_else(|| "No action taken".into(), |action| format!("Last action · {action}"))))
            .child(section(theme, "Bottom bar", "Move through the three files to test the first and last arrow states. Save uses a primary BarButton.", self.bar(theme, scale, cx)))
            .child(section(theme, "Shortcut keys", "The primary modifier follows the platform. These are display samples.", keys));
        if let Some((style, anchor)) = self.menu {
            let entries = match style {
                SplitButtonStyle::Borderless => ["Pull with merge", "Pull with rebase"],
                SplitButtonStyle::Filled => ["Commit and push", "Amend commit"],
            };
            let options = div().flex().flex_col().children(entries.map(|label| {
                ContextMenuEntry::new(label, label).on_select(
                    theme,
                    scale,
                    cx,
                    move |this, _, _, cx| this.record(label, cx),
                )
            }));
            content = content.child(popup(
                theme,
                scale,
                anchor,
                cx,
                |this, cx| {
                    this.menu = None;
                    cx.notify();
                },
                options,
            ));
        }
        content.capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
            if event.keystroke.key == "escape" && this.menu.take().is_some() {
                cx.notify();
                cx.stop_propagation();
            }
        }))
    }
}
