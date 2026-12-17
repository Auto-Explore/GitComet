use crate::preview::{column, section};
use gitcomet_ui_kit::{
    ScrollbarDriver,
    components::*,
    flow_uniform_list::flow_uniform_list,
    theme::{AppTheme, with_alpha},
    ui_scale::UiScale,
    variable_height_list::variable_height_list,
};
use gpui::prelude::*;
use gpui::{
    ClickEvent, Context, Div, ListHorizontalSizingBehavior, ScrollHandle, UniformListScrollHandle,
    Window, div, px,
};
use std::rc::Rc;
use std::sync::Arc;

#[derive(Default)]
pub struct Lists {
    selected: usize,
    rows: ScrollHandle,
    lines: ScrollHandle,
    horizontal: UniformListScrollHandle,
    branches: UniformListScrollHandle,
}

const ROWS: usize = 180;

fn change(line: usize) -> Option<ScrollbarMarkerKind> {
    use ScrollbarMarkerKind::*;
    match line % 45 {
        2..=6 => Some(Add),
        14..=16 => Some(Remove),
        29..=31 => Some(Modify),
        _ => None,
    }
}

fn color(theme: AppTheme, kind: Option<ScrollbarMarkerKind>) -> Option<gpui::Rgba> {
    use ScrollbarMarkerKind::*;
    let diff = theme.colors.diff;
    Some(match kind? {
        Add => diff.added.foreground,
        Remove => diff.removed.foreground,
        Modify => diff.modified.foreground,
    })
}

impl Lists {
    fn rows(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> impl IntoElement {
        let surface = theme.colors.surface.panel;
        let normal = InteractiveRowStyle::new(theme, surface);
        let tint = with_alpha(theme.colors.diff.added.foreground, 0.14);
        let styles = [
            ("Rounded", normal, false),
            (
                "Sidebar",
                InteractiveRowStyle::sidebar(theme, surface),
                false,
            ),
            ("Flat", normal.flat(), false),
            ("Without hover", normal.without_hover(), false),
            ("Tinted", normal.tinted(Some(tint)), false),
            ("Disabled", normal, true),
        ];
        let rows = styles
            .into_iter()
            .enumerate()
            .map(|(index, (label, style, disabled))| {
                let selected = index == self.selected;
                let fill = style.selection_fill(theme.colors.interaction.selected_background);
                let state = InteractiveRowState::default()
                    .selected(selected, fill)
                    .disabled(disabled);
                div()
                    .id(label)
                    .px_3()
                    .flex()
                    .items_center()
                    .h(scale.row_height(24., 32.))
                    .interactive_row(style, state)
                    .when(selected, |row| {
                        row.row_accent(theme.colors.accent.foreground)
                    })
                    .child(label)
                    .on_activate(
                        disabled,
                        ControlActivation::Action,
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.selected = index;
                            cx.notify();
                        }),
                    )
            });
        ScrollContainer::vertical("rows", "row-scrollbar", self.rows.clone(), scale.px(212.))
            .render(theme, div().flex().flex_col().gap_1().children(rows))
    }

    fn diff(&self, theme: AppTheme, scale: UiScale) -> Div {
        let pitch = scale.row_height(19., 24.);
        let height = pitch * 7.;
        let bands: Arc<[_]> = (0..ROWS).map(change).collect();
        let markers = bands
            .iter()
            .enumerate()
            .filter_map(|(i, &kind)| {
                Some(ScrollbarMarker {
                    start: i as f32 / ROWS as f32,
                    end: (i + 1) as f32 / ROWS as f32,
                    kind: kind?,
                })
            })
            .collect();
        let handle = self.lines.clone();
        let minimap = MinimapColumn::new("minimap", bands, color)
            .width(scale.px(MINIMAP_COLUMN_WIDTH_PX))
            .driver(handle.clone())
            .on_jump(move |fraction, window, _| {
                let max = handle.max_offset().y;
                let top = ((max + height) * fraction - height * 0.5).clamp(px(0.), max);
                handle.set_axis_offset(ScrollbarAxis::Vertical, -top);
                window.refresh();
            });
        let lines = flow_uniform_list("source", ROWS, pitch, &self.horizontal,
            move |range, _, _| range.map(|index| {
                div().flex().items_center().h(pitch).px_2().whitespace_nowrap()
                    .when_some(color(theme, change(index)), |d, c| d.bg(with_alpha(c, 0.14)).text_color(c))
                    .child(format!("{:03}     crates/desktop/src/components/scrollbar.rs       Paint the visible lines and align the viewport with the change markers on the right edge of the editor.", index + 1))
            }).collect()).with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained);
        let vertical = Scrollbar::new("vertical", self.lines.clone())
            .markers(markers)
            .always_visible();
        let horizontal =
            Scrollbar::horizontal("horizontal", self.horizontal.clone()).always_visible();
        let body = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                div()
                    .id("flow")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.lines)
                    .pr(Scrollbar::gutter(ScrollbarAxis::Vertical))
                    .child(lines),
            )
            .child(vertical.render(theme));
        div()
            .relative()
            .w_full()
            .min_w_0()
            .pb(Scrollbar::gutter(ScrollbarAxis::Horizontal))
            .child(
                div()
                    .flex()
                    .h(height)
                    .child(body)
                    .child(minimap.render(theme)),
            )
            .child(horizontal.render(theme))
    }

    fn branches(&self, theme: AppTheme, scale: UiScale) -> Div {
        let line = scale.row_height(24., 30.);
        let mut tops = vec![px(0.)];
        for i in 0..80 {
            tops.push(tops[i] + if i % 4 == 0 { line * 2. } else { line });
        }
        let list = variable_height_list(
            "branches",
            Rc::from(tops),
            &self.branches,
            move |range, _, _| {
                range
                    .map(|i| {
                        let first = i % 4 == 0;
                        div()
                            .px_3()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .h(if first { line * 2. } else { line })
                            .child(format!("feature/branch-{}", i + 1))
                            .when(first, |d| {
                                d.bg(theme.colors.surface.chrome)
                                    .child(crate::preview::caption(
                                        theme,
                                        "Tracking origin · 2 commits ahead",
                                    ))
                            })
                    })
                    .collect()
            },
        )
        .h_full();
        let scrollbar = Scrollbar::new("branches-scrollbar", self.branches.clone());
        div()
            .relative()
            .h(line * 5.)
            .pr(Scrollbar::gutter(ScrollbarAxis::Vertical))
            .child(list)
            .child(scrollbar.render(theme))
    }
}

impl Render for Lists {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let scale = UiScale::current(cx);
        column()
            .child(section(theme, "Interactive rows", "Select a row to compare the accent stripe, tint, hover and selection fill. The list has a maximum height.", self.rows(theme, scale, cx)))
            .child(section(theme, "Scrollbars and minimap", "Scroll through 180 lines. Drag the minimap to jump to a change. The inner list handles horizontal scrolling.", self.diff(theme, scale)))
            .child(section(theme, "Variable-height list", "Every fourth branch has a second line. Try dragging the scrollbar across rows of different heights.", self.branches(theme, scale)))
    }
}
