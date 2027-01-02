use super::super::whitespace::take_painted_marks;
use super::*;
use crate::test_support::{refresh_and_draw, use_real_text_backend};

/// An editor of `text` that shows its whitespace, and wraps at so many pixels.
fn revealing<'a>(
    cx: &'a mut gpui::TestAppContext,
    text: &str,
    wrap_width: Option<f32>,
) -> (Entity<TextInput>, &'a mut gpui::VisualTestContext) {
    use_real_text_backend(cx);
    let (input, cx) = cx.add_window_view(|_, cx| {
        let options = TextInputOptions {
            multiline: true,
            soft_wrap: wrap_width.is_some(),
            ..Default::default()
        };
        let mut input = TextInput::new(options, cx);
        input.set_monospace_font(cx);
        input.set_text(text.to_string(), cx);
        input
    });
    cx.simulate_resize(size(px(wrap_width.unwrap_or(800.0)), px(400.0)));
    // It has shown the text without its whitespace before.
    refresh_and_draw(cx);
    cx.update(|_, app| input.update(app, |input, cx| input.set_reveal_whitespace(true, cx)));
    (input, cx)
}

/// The marks of a new frame, from the top to the bottom.
fn marks(cx: &mut gpui::VisualTestContext) -> Vec<(char, Point<Pixels>)> {
    take_painted_marks();
    refresh_and_draw(cx);
    take_painted_marks()
}

fn characters(marks: &[(char, Point<Pixels>)]) -> String {
    marks.iter().map(|(mark, _)| mark).collect()
}

/// Where a character is on the screen.
fn bounds(
    input: &Entity<TextInput>,
    cx: &mut gpui::VisualTestContext,
    character: Range<usize>,
) -> Bounds<Pixels> {
    cx.update(|_, app| input.read(app).hotspot_bounds(&character).unwrap())
}

#[gpui::test]
fn every_kind_of_whitespace_has_its_mark(cx: &mut gpui::TestAppContext) {
    let text = "a\tb c\u{A0}d \r\n\r\nlast one";
    for wrap_width in [None, Some(800.0)] {
        let (input, cx) = revealing(cx, text, wrap_width);
        let marks = marks(cx);
        assert_eq!(characters(&marks), "→·␠·␍↵␍↵·");
        for (mark, offset) in [(0, 1), (1, 3), (2, 5), (3, 8), (8, 17)] {
            let (character, at) = marks[mark];
            let len = text[offset..].chars().next().unwrap().len_utf8();
            let cell = bounds(&input, cx, offset..offset + len);
            assert_eq!(at.x, cell.left(), "{character}");
        }
        // The end of a line is right behind it.
        let last = bounds(&input, cx, 8..9);
        let (end, next) = (marks[4].1, marks[5].1);
        assert_eq!(end.x, last.right());
        assert!(next.x > end.x);
        let line_height = marks[6].1.y - marks[4].1.y;
        assert_eq!(
            line_height,
            bounds(&input, cx, 13..14).top() - last.top() - line_height
        );

        let before = bounds(&input, cx, 13..21);
        cx.update(|_, app| input.update(app, |input, cx| input.set_reveal_whitespace(false, cx)));
        assert!(self::marks(cx).is_empty());
        assert_eq!(bounds(&input, cx, 13..21), before, "the text stays");
        cx.update(|_, app| input.update(app, |input, cx| input.set_reveal_whitespace(true, cx)));
        assert_eq!(self::marks(cx), marks);
    }
}

#[gpui::test]
fn a_wrapped_line_has_its_marks_on_every_row(cx: &mut gpui::TestAppContext) {
    let text = "one two three four five six seven\n";
    let (input, cx) = revealing(cx, text, Some(120.0));
    let marks = marks(cx);
    assert_eq!(characters(&marks), "······↵");
    let spaces = text.match_indices(' ');
    let mut rows = 1;
    for ((at, _), (_, mark)) in spaces.zip(&marks) {
        let word = bounds(&input, cx, at - 1..at);
        assert_eq!(mark.x, word.right());
        let row = word.top();
        assert_eq!(mark.y - marks[0].1.y, row - bounds(&input, cx, 0..1).top());
        rows += usize::from(bounds(&input, cx, at + 1..at + 2).top() > row);
    }
    assert!(rows > 2, "the line wraps");
}

#[gpui::test]
fn only_marks_in_view_are_painted(cx: &mut gpui::TestAppContext) {
    let (_, cx) = revealing(cx, &"a ".repeat(1000), None);
    let marks = marks(cx);
    assert!((10..200).contains(&marks.len()), "{}", marks.len());
    let right = marks.iter().map(|(_, at)| at.x).max();
    assert!(right.is_some_and(|right| right < px(800.0)));
}

#[gpui::test]
fn the_marks_follow_the_text(cx: &mut gpui::TestAppContext) {
    let (input, cx) = revealing(cx, "a\tb", None);
    assert_eq!(characters(&marks(cx)), "→");
    cx.update(|_, app| input.update(app, |input, cx| input.replace_utf8_range(1..2, " \n", cx)));
    assert_eq!(characters(&marks(cx)), "·↵");
}

#[gpui::test]
fn a_placeholder_has_no_marks(cx: &mut gpui::TestAppContext) {
    let (input, cx) = revealing(cx, "", None);
    cx.update(|_, app| {
        input.update(app, |input, cx| input.set_placeholder("Say what it is", cx));
    });
    assert!(marks(cx).is_empty());
}
