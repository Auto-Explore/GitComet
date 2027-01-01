use crate::preview::{caption, column, row, section};
use gitcomet_ui_kit::{components::*, theme::AppTheme, ui_scale::UiScale};
use gpui::prelude::*;
use gpui::{ClickEvent, Context, Div, Window, div, img, relative};

#[derive(Default)]
pub struct Feedback {
    stage: usize,
    choice: Option<&'static str>,
}

impl Feedback {
    fn loading(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        let color = theme.colors.accent.foreground;
        let mut state = div().flex().flex_col().gap_3();
        for fraction in [0., 0.6, 1.] {
            state = state.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(caption(theme, format!("{:.0}%", fraction * 100.)).w(scale.px(42.)))
                    .child(
                        div()
                            .flex_1()
                            .child(progress_bar(theme, scale, fraction, color)),
                    ),
            );
        }
        let switch = SegmentedControl::new("placeholders")
            .segment(Segment::new("loading", "Loading").selected(self.stage == 0))
            .segment(Segment::new("message", "Message").selected(self.stage == 1))
            .segment(Segment::new("empty", "Empty").selected(self.stage == 2))
            .render(theme, scale, cx, |this, index, _, cx| {
                this.stage = index;
                cx.notify();
            });
        let content = match self.stage {
            0 => div().flex().flex_col().gap_2().p_3().children(
                [0.75, 0.6, 0.9]
                    .map(|fraction| skeleton(theme).h(scale.px(14.)).w(relative(fraction))),
            ),
            1 => empty_state_message(theme, "No changes in this branch."),
            _ => empty_state(theme, "No changes", "Select another branch to compare."),
        };
        state.child(row().child(switch)).child(
            div()
                .bg(theme.colors.surface.canvas)
                .child(content_header_bar(theme, scale).child("Compare branches"))
                .child(split_columns_header(
                    theme,
                    scale.percent(),
                    "main",
                    "feature/gallery",
                ))
                .child(content),
        )
    }

    fn welcome(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        let mut actions = row().justify_center();
        for (id, label, icon, primary) in [
            ("open", "Open", "icons/folder.svg", true),
            ("create", "Create", "icons/plus.svg", false),
        ] {
            let action = interstitial_cta_button(id, label, icon, primary, theme, scale)
                .on_activate(
                    false,
                    ControlActivation::Action,
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.choice = Some(label);
                        cx.notify();
                    }),
                );
            actions = actions.child(action);
        }
        let card = div()
            .flex()
            .flex_col()
            .gap_3()
            .items_center()
            .child(img("brand/logo.svg").size(scale.px(48.)))
            .child(self.choice.map_or_else(
                || "Choose a repository".to_owned(),
                |label| format!("Selected · {label}"),
            ))
            .child(actions);
        let backdrop = div()
            .absolute()
            .inset_0()
            .flex()
            .justify_end()
            .opacity(0.15)
            .child(img("brand/mark.svg").size(scale.px(250.)))
            .into_any_element();
        div().flex().h(scale.px(270.)).child(interstitial(
            "welcome",
            theme.colors.surface.canvas.into(),
            backdrop,
            card,
            theme,
            scale,
        ))
    }
}

impl Render for Feedback {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let scale = UiScale::current(cx);
        let toasts = row().children(
            [
                (ToastKind::Success, "Changes committed."),
                (ToastKind::Warning, "Your branch is behind the remote."),
                (
                    ToastKind::Error,
                    "Fetch failed. Check your connection and try again.",
                ),
            ]
            .map(|(kind, text)| toast(theme, scale, kind, div().child(text)).max_w_full()),
        );
        let helper = panel(
            theme,
            "Repository",
            Some("Test helpers".into()),
            row()
                .child(pill(
                    theme,
                    "Local",
                    theme.colors.interaction.selected_background,
                ))
                .child(pill(theme, "Archived", theme.colors.surface.raised)),
        );
        column()
            .child(section(theme, "Toasts", "Success, warning and error cards reserve space for a close action supplied by the host.", toasts))
            .child(section(theme, "Progress and empty states", "Compare empty, partial and full progress. Switch between skeletons, an inline message and a titled empty state.", self.loading(theme, scale, cx)))
            .child(section(theme, "Interstitial", "Primary and secondary actions report the selection locally.", self.welcome(theme, scale, cx)))
            .child(section(theme, "Panel and pills", "These two helpers are available to tests through the kit’s test-support feature.", helper))
    }
}
