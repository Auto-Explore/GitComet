use super::*;
use crate::test_support::{assert_color_close, painted_control_quads, redraw, solid_color};

const ROW_GROUP: &str = "chrome_row";

struct Cells {
    quiet: Entity<TextInput>,
    field: Entity<TextInput>,
}

impl Render for Cells {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let cell = |selector: &'static str, input: &Entity<TextInput>| {
            div()
                .debug_selector(move || selector.to_owned())
                .w(px(120.0))
                .child(input.clone())
        };
        div().size_full().child(
            div()
                .id("row")
                .group(ROW_GROUP)
                .debug_selector(|| "row".to_owned())
                .w(px(400.0))
                .flex()
                .gap_2()
                .child(cell("quiet_cell", &self.quiet))
                .child(cell("field_cell", &self.field)),
        )
    }
}

fn cells(cx: &mut gpui::TestAppContext) -> (Entity<Cells>, &mut gpui::VisualTestContext) {
    let (view, cx) = cx.add_window_view(|window, cx| {
        window.activate();
        let mut input = |chrome| {
            cx.new(|cx| {
                TextInput::new(
                    TextInputOptions {
                        chrome,
                        ..Default::default()
                    },
                    window,
                    cx,
                )
            })
        };
        Cells {
            quiet: input(TextInputChrome::Quiet {
                group: Some(ROW_GROUP.into()),
            }),
            field: input(TextInputChrome::Field),
        }
    });
    redraw(cx);
    move_pointer(cx, gpui::point(px(10.0), px(300.0)));
    (view, cx)
}

/// The visible fill and border of the field drawn in `selector`.
fn chrome(
    cx: &mut gpui::VisualTestContext,
    selector: &'static str,
) -> (Option<gpui::Rgba>, Option<gpui::Rgba>) {
    let visible = |paint: &gpui::Background| solid_color(paint).filter(|color| color.alpha > 0.0);
    let quads = painted_control_quads(cx, selector);
    (
        quads.iter().find_map(|(fill, _)| visible(fill)),
        quads.iter().find_map(|(_, border)| visible(border)),
    )
}

fn move_pointer(cx: &mut gpui::VisualTestContext, position: gpui::Point<Pixels>) {
    cx.simulate_mouse_move(position, None, gpui::Modifiers::default());
    redraw(cx);
}

#[gpui::test]
fn a_quiet_field_rests_bare_and_shows_its_fill_while_its_row_is_hovered(
    cx: &mut gpui::TestAppContext,
) {
    let (view, cx) = cells(cx);
    let style = cx.update(|_, app| view.read(app).quiet.read(app).style);

    assert_eq!(chrome(cx, "quiet_cell"), (None, None));
    let (fill, border) = chrome(cx, "field_cell");
    assert_color_close(fill, Some(style.background));
    assert_color_close(border, Some(style.border));

    let field = cx.debug_bounds("field_cell").unwrap();
    move_pointer(cx, field.center());
    let (fill, border) = chrome(cx, "quiet_cell");
    assert_color_close(fill, Some(style.menu_theme.hover_overlay()));
    assert_eq!(border, None, "only the hovered field itself gains a border");

    let quiet = cx.debug_bounds("quiet_cell").unwrap();
    move_pointer(cx, quiet.center());
    let (_, border) = chrome(cx, "quiet_cell");
    assert_color_close(border, Some(style.hover_border));
}

#[gpui::test]
fn a_quiet_field_shows_focus_and_an_invalid_value_as_a_field_does(cx: &mut gpui::TestAppContext) {
    let (view, cx) = cells(cx);
    let (quiet, style) = cx.update(|_, app| {
        let quiet = view.read(app).quiet.clone();
        let style = quiet.read(app).style;
        (quiet, style)
    });

    cx.update(|_, app| quiet.update(app, |input, cx| input.set_invalid(true, cx)));
    redraw(cx);
    let (fill, border) = chrome(cx, "quiet_cell");
    assert_eq!(fill, None);
    assert_color_close(border, Some(style.invalid_marks().border));

    cx.update(|window, app| {
        quiet.update(app, |input, cx| input.set_invalid(false, cx));
        let focus = quiet.read(app).focus_handle.clone();
        window.focus(&focus, app);
    });
    redraw(cx);
    let (fill, border) = chrome(cx, "quiet_cell");
    assert_color_close(fill, Some(style.background));
    assert_color_close(border, Some(style.focus_border));
}
