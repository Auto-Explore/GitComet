//! Panes extensions host: independently owned diff panes and file lists over
//! their own sessions. History keeps its own main pane.

use super::*;

pub(crate) mod diff_pane;
pub(in crate::view) mod environment;
pub(crate) mod file_list;
pub(crate) mod markdown;

pub(crate) mod raw_lines;

pub(in crate::view) fn choice_menu<const N: usize>(
    header: &'static str,
    options: [(&'static str, bool, impl Fn(&mut App) + 'static); N],
) -> Vec<gitcomet_extension_api::HostedMenuItem> {
    use gitcomet_extension_api::{HostedAction, HostedMenuItem};
    let mut items = vec![
        HostedMenuItem::Header(header.into()),
        HostedMenuItem::Separator,
    ];
    for (label, current, run) in options {
        let item = HostedMenuItem::action(HostedAction::new(label, run));
        items.push(if current {
            item.with_icon("icons/check.svg")
        } else {
            item
        });
    }
    items
}

/// An extension's row glyph in `color`: an icon `icon_size` square, or its
/// text at the parent's size. A glyph kind added later draws nothing until
/// it is handled here.
pub(in crate::view) fn row_glyph(
    glyph: &gitcomet_extension_api::RowGlyph,
    color: gpui::Hsla,
    icon_size: Pixels,
) -> AnyElement {
    match glyph {
        gitcomet_extension_api::RowGlyph::Icon(path) => svg_icon(path.clone(), color, icon_size)
            .flex_none()
            .into_any_element(),
        gitcomet_extension_api::RowGlyph::Text(text) => div()
            .text_color(color)
            .child(text.clone())
            .into_any_element(),
        _ => gpui::Empty.into_any_element(),
    }
}

/// A mark drawn whole: its glyph, then its label, in its colour.
pub(in crate::view) fn row_mark(
    mark: &gitcomet_extension_api::RowMark,
    ui_scale: crate::view::ui_scale::UiScale,
) -> gpui::Div {
    let color = mark.color;
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(ui_scale.px(4.0))
        .text_color(color)
        .children(
            mark.glyph
                .as_ref()
                .map(|glyph| row_glyph(glyph, color, ui_scale.px(12.0))),
        )
        .children(mark.label.clone())
}
