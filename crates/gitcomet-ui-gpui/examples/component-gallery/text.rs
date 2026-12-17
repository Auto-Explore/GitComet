use crate::preview::{caption, column, section};
use gitcomet_ui_kit::{
    components::*, icons::svg_icon, theme::AppTheme, tooltip_host::TooltipHost, ui_scale::UiScale,
};
use gpui::prelude::*;
use gpui::{
    Context, CursorStyle, DispatchPhase, Div, Entity, MouseButton, MouseDownEvent, Pixels, Window,
    deferred, div,
};
use std::cell::Cell;
use std::rc::Rc;

const PATH: &str = "crates/desktop-ui-kit/src/components/truncated_text.rs";

pub struct Text {
    width: f32,
    sizing: TruncatedTextFlex,
    visible_width: Rc<Cell<f32>>,
    height: f32,
    drag: Option<(ResizeGripAxis, Pixels, f32)>,
    tooltip: Entity<TooltipHost>,
}

impl Text {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            width: 398.,
            sizing: TruncatedTextFlex::Grow,
            visible_width: Default::default(),
            height: 100.,
            drag: None,
            tooltip: cx.new(|_| TooltipHost::default()),
        }
    }

    fn grip(
        &self,
        theme: AppTheme,
        scale: UiScale,
        axis: ResizeGripAxis,
        cx: &mut Context<Self>,
    ) -> Div {
        let vertical = axis == ResizeGripAxis::Vertical;
        let group = if vertical { "column-grip" } else { "row-grip" };
        let dragging = self.drag.is_some_and(|(active, _, _)| active == axis);
        let hit = if vertical {
            div().w(scale.px(16.)).cursor(CursorStyle::ResizeLeftRight)
        } else {
            div().h(scale.px(16.)).cursor(CursorStyle::ResizeUpDown)
        };
        hit.flex_none()
            .relative()
            .group(group)
            .debug_selector(move || group.to_owned())
            .child(resize_grip(
                theme,
                scale,
                group,
                axis,
                dragging,
                Some(theme.colors.stroke.default),
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let (position, value) = if vertical {
                        (event.position.x, this.visible_width.get())
                    } else {
                        (event.position.y, this.height)
                    };
                    this.drag = Some((axis, position, value));
                    cx.notify();
                }),
            )
    }

    fn sizing(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        use TruncatedTextFlex::*;
        let modes = [
            ("Grow", Grow),
            ("Shrink", Shrink),
            ("Fixed", Fixed),
            ("Inherit", Inherit),
        ];
        let mut control = SegmentedControl::new("sizing");
        for (label, mode) in modes {
            control = control.segment(Segment::new(label, label).selected(mode == self.sizing));
        }
        div()
            .flex()
            .child(control.render(theme, scale, cx, move |this, index, _, cx| {
                this.sizing = modes[index].1;
                cx.notify();
            }))
    }

    fn samples(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        use TextTruncationProfile::*;
        let modes = [
            ("End", End),
            ("Middle", Middle),
            ("MiddleOrEnd", MiddleOrEnd { min_ends: 6 }),
            ("Path", Path),
            ("RefLeaf", RefLeaf),
        ];
        let mut lines = div()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .w(scale.px(self.width));
        for (name, profile) in modes {
            let text = TruncatedText::new(PATH, theme.ui_text(14.))
                .id(name)
                .profile(profile)
                .flex(self.sizing)
                .text_color(theme.colors.foreground.primary)
                .full_text_tooltip(self.tooltip.downgrade());
            lines = lines.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .overflow_hidden()
                    .child(caption(theme, name).flex_none().w(scale.px(96.)))
                    .child(text.render(cx))
                    .child(
                        div()
                            .debug_selector(move || format!("end-{name}"))
                            .flex_none()
                            .size(scale.px(4.))
                            .rounded_full()
                            .bg(theme.colors.accent.foreground),
                    ),
            );
        }
        let bg = theme.colors.surface.panel;
        let hover = theme.colors.surface.chrome;
        let fade = FadingText::new(div().child(PATH), bg)
            .hover_bg("fade", hover)
            .render(scale);
        lines = lines.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .group("fade")
                .hover_style(|s| s.bg(hover))
                .child(caption(theme, "Fade").flex_none().w(scale.px(96.)))
                .child(fade.flex_1()),
        );
        let group = PathTruncationAlignmentGroup::default();
        for path in [
            PATH,
            "crates/desktop-ui-kit/src/components/segmented_control.rs",
            "crates/desktop-client/src/view/panels/layout/file_lists.rs",
        ] {
            let text = TruncatedText::aligned_path(path, theme.ui_text(14.), group.clone())
                .text_color(theme.colors.foreground.secondary)
                .path_leaf_color(theme.colors.foreground.primary)
                .full_text_tooltip(self.tooltip.downgrade());
            lines = lines.child(text.render(cx));
        }
        let visible_width = Rc::clone(&self.visible_width);
        div()
            .flex()
            .on_children_prepainted(move |children, _, _| {
                if let Some(lines) = children.first() {
                    visible_width.set(scale.design_units_from_pixels(lines.size.width));
                }
            })
            .child(lines)
            .child(self.grip(theme, scale, ResizeGripAxis::Vertical, cx))
    }

    fn fold(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        let place = FoldPlace::default();
        let icon = || {
            svg_icon(
                "icons/git_worktree.svg",
                theme.colors.accent.foreground,
                scale.px(16.),
            )
        };
        let height = scale.px(28.);
        let width = scale.px(22.);
        let full = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .h(height)
            .ml(-width)
            .child(icon())
            .child("Linked worktree · gallery");
        let short = div().flex().items_center().h_full().child(icon());
        let line = div()
            .flex()
            .flex_wrap()
            .overflow_hidden()
            .h(height)
            .flex_none()
            .child(
                div()
                    .flex_none()
                    .h_full()
                    .flex()
                    .items_center()
                    .pr_2()
                    .child("feature/gallery"),
            )
            .child(place.mark(div().flex_none().w(width).h_full()))
            .child(place.fold(full, short));
        let min_width = scale.px(290.);
        let min_height = scale.px(88.);
        let info = div()
            .flex()
            .flex_col()
            .w(scale.px(self.width))
            .max_w_full()
            .h(scale.px(self.height))
            .overflow_hidden()
            .child(line)
            .child(painted_when_at_least(
                min_width,
                caption(theme, "This note needs 290 units of width.").w_full(),
            ))
            .child(painted_when_bounds(
                move |b| b.size.height > min_height - height * 2.,
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(caption(theme, "This line needs extra height.")),
            ));
        let moving = self.drag.is_some();
        let overlay = painted_when(
            move || moving,
            caption(theme, "Resizing").text_color(theme.colors.accent.foreground),
        );
        div()
            .flex()
            .flex_col()
            .child(info)
            .child(self.grip(theme, scale, ResizeGripAxis::Horizontal, cx))
            .child(overlay)
    }
}

impl Render for Text {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let scale = UiScale::current(cx);
        let view = cx.weak_entity();
        let tooltip = self.tooltip.clone();
        let drag = self.drag;
        column()
            .child(section(
                theme,
                "Truncation and fading",
                "Drag the divider. Each dot marks the end of a label. Fixed width can push it outside the column.",
                div().flex().flex_col().gap_3()
                    .child(self.sizing(theme, scale, cx))
                    .child(self.samples(theme, scale, cx)),
            ))
            .child(section(
                theme,
                "Folding and conditional painting",
                "The worktree label folds to an icon. Drag the bottom divider to change the height.",
                self.fold(theme, scale, cx),
            ))
            .child(deferred(self.tooltip.clone()).priority(2))
            .on_mouse_move_all(move |event, phase, _, _, cx| {
                if phase != DispatchPhase::Capture { return; }
                tooltip.update(cx, |host, cx| host.on_mouse_moved(event.position, cx));
                if let Some((axis, start, initial)) = drag {
                    let _ = view.update(cx, |this, cx| {
                        if event.pressed_button != Some(MouseButton::Left) {
                            this.drag = None;
                        } else {
                            let size = |position| initial + scale.design_units_from_pixels(position - start);
                            match axis {
                                ResizeGripAxis::Vertical => this.width = size(event.position.x).clamp(150., 600.),
                                ResizeGripAxis::Horizontal => this.height = size(event.position.y).clamp(30., 175.),
                            }
                        }
                        cx.notify();
                    });
                }
            })
            .when(drag.is_some(), |d| {
                let view = cx.weak_entity();
                d.on_mouse_up_all(move |event, phase, _, _, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        let _ = view.update(cx, |this, cx| {
                            this.drag = None;
                            cx.notify();
                        });
                    }
                })
            })
    }
}
