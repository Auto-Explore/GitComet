use crate::preview::{column, input, row, section};
use gitcomet_ui_kit::{components::*, icons::svg_icon, theme::AppTheme, ui_scale::UiScale};
use gpui::prelude::*;
use gpui::{ClickEvent, Context, Entity, ScrollHandle, Window, div};

pub struct Inputs {
    branch: Entity<TextInput>,
    secret: Entity<TextInput>,
    visible: bool,
    path: Entity<TextInput>,
    message: Entity<TextInput>,
    editor: Entity<TextInput>,
}

impl Inputs {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let branch = input(
            TextInputOptions {
                placeholder: "Create a branch".into(),
                leading_icon: Some("icons/git_branch.svg"),
                ..Default::default()
            },
            "",
            cx,
        );
        let secret = TextInput::single_line("Enter a token", cx);
        secret.update(cx, |input, cx| input.set_text("sample value", cx));
        secret.update(cx, |input, cx| input.set_masked(true, cx));
        let path = input(
            TextInputOptions::selectable(),
            "src/text_input/configuration.rs",
            cx,
        );
        path.update(cx, |input, cx| {
            input.set_display_truncation(Some(TextTruncationProfile::Path), cx)
        });
        let message = input(
            TextInputOptions {
                multiline: true,
                min_lines: 3,
                soft_wrap: true,
                placeholder: "Commit message".into(),
                ..Default::default()
            },
            "Update the sidebar\n\nKeep the current selection visible when a long branch name wraps.",
            cx,
        );
        message.update(cx, |input, cx| {
            input.set_scrollable(ScrollHandle::new(), 120., cx)
        });
        let editor = input(
            TextInputOptions {
                multiline: true,
                min_lines: 3,
                tab: TextInputTab::Insert,
                ..Default::default()
            },
            "fn main() {\n    println!(\"Hello, world!\");\n}",
            cx,
        );
        editor.update(cx, |input, cx| {
            input.set_editor_font(cx);
            input.set_scrollable(ScrollHandle::new(), 132., cx);
        });
        Self {
            branch,
            secret,
            visible: false,
            path,
            message,
            editor,
        }
    }
}

impl Render for Inputs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let scale = UiScale::current(cx);
        let reveal = Button::new("reveal", if self.visible { "Hide" } else { "Show" })
            .style(ButtonStyle::Outlined)
            .start_slot(svg_icon(
                if self.visible {
                    "icons/eye_off.svg"
                } else {
                    "icons/eye.svg"
                },
                theme.colors.foreground.primary,
                scale.px(14.),
            ))
            .on_click(theme, cx, |this, _, _, cx| {
                this.visible = !this.visible;
                this.secret
                    .update(cx, |input, cx| input.set_masked(!this.visible, cx));
                cx.notify();
            });
        let fields = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.branch.clone())
            .child(
                row()
                    .child(div().min_w_0().flex_1().child(self.secret.clone()))
                    .child(reveal),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_size(theme.ui_text(14.0))
                    .child(
                        div()
                            .text_color(theme.colors.foreground.secondary)
                            .child("Source file"),
                    )
                    .child(div().w_full().min_w_0().child(self.path.clone())),
            );
        let read_only = self.editor.read(cx).is_read_only();
        let lock = settings_toggle_row("read-only", "Read only", read_only, theme, scale)
            .on_activate(
                false,
                ControlActivation::Action,
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.editor
                        .update(cx, |editor, cx| editor.set_read_only(!read_only, cx));
                    cx.notify();
                }),
            );
        column()
            .child(section(theme, "Single-line fields", "The three TextInput variants show a leading icon, a masked value and a selectable path without a border.", fields))
            .child(section(theme, "Commit message", "Soft wrap with a minimum of three lines. Extra lines scroll inside the field.", self.message.clone()))
            .child(section(theme, "Editor", "Tab indents while editing. Shift+Tab leaves the editor, and read-only mode returns Tab to the form.", div().flex().flex_col().gap_2().child(self.editor.clone()).child(lock)))
    }
}
