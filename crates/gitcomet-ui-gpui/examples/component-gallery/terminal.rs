use crate::preview::{column, section};
use alacritty_terminal::vte::ansi::Processor;
use gitcomet_ui_kit::{components::*, theme::AppTheme, ui_scale::UiScale};
use gitcomet_ui_terminal::{
    TerminalDims, TerminalViewportView, new_term, terminal_config, terminal_default_background,
};
use gpui::prelude::*;
use gpui::{Context, Entity, Window, div};

pub struct Terminal {
    viewport: Entity<TerminalViewportView>,
    colors: bool,
}

impl Terminal {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            viewport: Self::sample(false, cx),
            colors: false,
        }
    }

    fn sample(colors: bool, cx: &mut Context<Self>) -> Entity<TerminalViewportView> {
        let dims = TerminalDims {
            columns: 92,
            screen_lines: 10,
            total_lines: 10,
        };
        let term = new_term(&terminal_config(0), &dims, smol::channel::unbounded().0);
        let mut parser: Processor = Processor::new();
        let sample = if colors {
            let mut text = String::new();
            for color in 30..38 {
                text.push_str(&format!(
                    "\x1b[{color}mRegular   \x1b[{}mBright   \x1b[0;{}m  Background  \x1b[0m\r\n",
                    color + 60,
                    color + 10
                ));
            }
            text
        } else {
            [
                "\x1b[1;36m$ git status --short\x1b[0m",
                " \x1b[31mM\x1b[0m src/app.rs",
                "\x1b[32mA\x1b[0m  examples/component-gallery/main.rs",
                "\x1b[1;36m$ git diff\x1b[0m",
                "\x1b[1mdiff --git a/src/app.rs b/src/app.rs\x1b[0m",
                "\x1b[36m@@ -1 +1 @@\x1b[0m",
                "\x1b[31m-let theme = default_theme();\x1b[0m",
                "\x1b[32m+let theme = AppTheme::current(cx);\x1b[0m",
                "$ ",
            ]
            .join("\r\n")
        };
        parser.advance(&mut *term.lock(), sample.as_bytes());
        cx.new(|cx| TerminalViewportView::with_backend(cx.focus_handle(), Some(term), None, cx))
    }
}

impl Render for Terminal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let scale = UiScale::current(cx);
        let style = SegmentedControl::new("examples")
            .segment(Segment::new("output", "Git output").selected(!self.colors))
            .segment(Segment::new("colors", "ANSI colors").selected(self.colors))
            .render(theme, scale, cx, |this, index, _, cx| {
                this.colors = index == 1;
                this.viewport = Self::sample(this.colors, cx);
                cx.notify();
            });
        let viewport = div()
            .relative()
            .w_full()
            .h(scale.px(238.))
            .overflow_hidden()
            .bg(terminal_default_background(theme))
            .child(self.viewport.clone());
        column().child(section(theme, "Terminal viewport", "Drag to select sample output. The terminal reads a fixed buffer and has no shell attached.", div().flex().flex_col().gap_3()
            .child(div().flex().child(style)).child(viewport)))
    }
}
