use super::*;
use crate::test_support::TestWindows as _;
use gpui::{Context, Render, TestAppContext, div, prelude::*};

// Heights 20, 60, 20, 40, 20, 100 in a 100px viewport; content is 260px.
const HEIGHTS: [f32; 6] = [20., 60., 20., 40., 20., 100.];

fn tops() -> Rc<[Pixels]> {
    let mut top = 0.;
    let mut tops = vec![px(0.)];
    for height in HEIGHTS {
        top += height;
        tops.push(px(top));
    }
    tops.into()
}

#[test]
fn visible_range_holds_every_row_overlapping_the_viewport() {
    let tops = tops();
    assert_eq!(visible_range(&tops, px(0.), px(100.)), 0..3);
    // Only the tall second row covers 25..75.
    assert_eq!(visible_range(&tops, px(25.), px(75.)), 1..2);
    assert_eq!(visible_range(&tops, px(79.), px(81.)), 1..3);
    assert_eq!(visible_range(&tops, px(170.), px(400.)), 5..6);
}

#[test]
fn an_empty_list_has_no_visible_rows() {
    assert_eq!(visible_range(&[px(0.)], px(0.), px(100.)), 0..0);
}

#[test]
#[should_panic(expected = "row tops end with the content height")]
fn the_tops_table_cannot_be_empty() {
    variable_height_list(
        "rows",
        Rc::from([]),
        &UniformListScrollHandle::new(),
        |_, _, _| Vec::<AnyElement>::new(),
    );
}

struct Rows {
    scroll_handle: UniformListScrollHandle,
    built: Range<usize>,
}

impl Render for Rows {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            variable_height_list(
                "rows",
                tops(),
                &self.scroll_handle,
                cx.processor(|this, range: Range<usize>, _, _| {
                    this.built = range.clone();
                    range.map(|ix| div().h(px(HEIGHTS[ix]))).collect()
                }),
            )
            .h(px(100.)),
        )
    }
}

#[gpui::test]
fn scrolls_place_rows_by_their_own_heights_and_build_only_visible_ones(cx: &mut TestAppContext) {
    let handle = UniformListScrollHandle::new();
    let (view, cx) = cx.open_view(|_, _| Rows {
        scroll_handle: handle.clone(),
        built: 0..0,
    });
    let mut scroll = |ix: usize, strategy: ScrollStrategy, strict: bool| {
        if strict {
            handle.scroll_to_item_strict(ix, strategy);
        } else {
            handle.scroll_to_item(ix, strategy);
        }
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        (
            -handle.0.borrow().base_handle.offset().y,
            view.read_with(cx, |view, _| view.built.clone()),
        )
    };

    assert_eq!(scroll(0, ScrollStrategy::Top, true), (px(0.), 0..3));
    assert_eq!(scroll(2, ScrollStrategy::Top, true), (px(80.), 2..6));
    // Row 3 spans 100..140: centred, then at the bottom.
    assert_eq!(scroll(3, ScrollStrategy::Center, true), (px(70.), 1..6));
    assert_eq!(scroll(3, ScrollStrategy::Bottom, true), (px(40.), 1..4));
    // Nearest leaves a visible row alone and brings a row above to the top.
    assert_eq!(scroll(2, ScrollStrategy::Nearest, false), (px(40.), 1..4));
    assert_eq!(scroll(0, ScrollStrategy::Nearest, false), (px(0.), 0..3));
    // The tall last row cannot reach the top: the scroll stops at the end,
    // and an index past the end scrolls there too.
    assert_eq!(scroll(5, ScrollStrategy::Top, true), (px(160.), 5..6));
    assert_eq!(scroll(0, ScrollStrategy::Top, true), (px(0.), 0..3));
    assert_eq!(
        scroll(usize::MAX, ScrollStrategy::Bottom, true),
        (px(160.), 5..6)
    );

    let size = handle.0.borrow().last_item_size.expect("a drawn list");
    assert_eq!(
        (size.item.height, size.contents.height),
        (px(100.), px(260.))
    );
}
