use gpui::{AbsoluteLength, Font, Pixels, SharedString, TextRun, Window};

pub(in crate::view) fn single_line_text_width(
    text: SharedString,
    font: Font,
    size: impl Into<AbsoluteLength>,
    window: &Window,
) -> Pixels {
    let size = size.into().to_pixels(window.rem_size());
    let run = TextRun {
        len: text.len(),
        font,
        ..Default::default()
    };
    window
        .text_system()
        .shape_line(text, size, &[run], None)
        .width
}
