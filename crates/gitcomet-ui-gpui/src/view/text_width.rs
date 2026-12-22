use gpui::{Font, Pixels, SharedString, TextRun, Window};

pub(in crate::view) fn single_line_text_width(
    text: SharedString,
    font: Font,
    size: Pixels,
    window: &Window,
) -> Pixels {
    let run = TextRun {
        len: text.len(),
        font,
        ..Default::default()
    };
    window.text_system().shape_line(text, size, &[run]).width
}
