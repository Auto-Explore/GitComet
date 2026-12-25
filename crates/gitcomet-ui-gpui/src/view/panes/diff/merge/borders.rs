//! The borders between the panes, which people can move.

use super::buttons::Placed;
use super::layout::PaneRow;
use super::paint::Numbers;
use super::{MergeEvent, MergeView, Pane};
use crate::ui_scale::UiScale;
use crate::view::components::{ResizeGripAxis, content_header_height, resize_grip};
use crate::view::{DIFF_SPLIT_COL_MIN_PX, PANE_RESIZE_HANDLE_PX, ResizeDividerDrag as _};
use gpui::prelude::*;
use gpui::{
    Along as _, App, Axis, Bounds, Context, CursorStyle, DragMoveEvent, MouseButton,
    MouseDownEvent, Pixels, Point, SharedString, div, point, px, size,
};
use std::collections::BTreeMap;

/// The room that the parts of a split have together.
const WHOLE: u16 = 12_000;
/// The smallest part that is remembered.
const LEAST_PART: u16 = WHOLE / 100;
/// How many lines stay in view above and below a border.
const LEAST_LINES: f32 = 4.0;

/// Panes beside each other, or rows of them, with borders between them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Split {
    /// Local, Result and Remote.
    Texts,
    /// Local and Remote.
    Sides,
    /// Local, Base and Remote.
    Inputs,
    /// The base above the other texts.
    BaseAndTexts,
    /// The sides above the result.
    SidesAndResult,
}

impl Split {
    const ALL: [Self; 5] = [
        Self::Texts,
        Self::Sides,
        Self::Inputs,
        Self::BaseAndTexts,
        Self::SidesAndResult,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Texts => "texts",
            Self::Sides => "sides",
            Self::Inputs => "inputs",
            Self::BaseAndTexts => "base_and_texts",
            Self::SidesAndResult => "sides_and_result",
        }
    }

    /// Where the borders are until somebody moves them.
    fn usual(self) -> &'static [u16] {
        match self {
            Self::Texts | Self::Inputs => &[WHOLE / 3, WHOLE / 3 * 2],
            Self::Sides => &[WHOLE / 2],
            Self::BaseAndTexts => &[WHOLE / 100 * 35],
            Self::SidesAndResult => &[WHOLE / 100 * 40],
        }
    }

    /// Whether borders at these `places` leave something of every part.
    fn can_be_at(self, places: &[u16]) -> bool {
        let ends: Vec<u16> = [0].iter().chain(places).chain(&[WHOLE]).copied().collect();
        let has_room = |ends: &[u16]| ends[0].saturating_add(LEAST_PART) <= ends[1];
        places.len() == self.usual().len() && ends.windows(2).all(has_room)
    }

    /// The direction in which its borders move.
    fn axis(self) -> Axis {
        match self {
            Self::Texts | Self::Sides | Self::Inputs => Axis::Horizontal,
            Self::BaseAndTexts | Self::SidesAndResult => Axis::Vertical,
        }
    }
}

/// One of the borders of a split, counted from its start.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Border {
    split: Split,
    position: usize,
}

/// Where the borders of every split are: how much of the [`WHOLE`] is before
/// each of them. A split with only one border has the other at its end.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct Borders([[u16; 2]; Split::ALL.len()]);

impl Default for Borders {
    fn default() -> Self {
        Self::at(Split::usual)
    }
}

impl Borders {
    fn at<'a>(places: impl Fn(Split) -> &'a [u16]) -> Self {
        Self(Split::ALL.map(|split| {
            let places = places(split);
            std::array::from_fn(|position| places.get(position).copied().unwrap_or(WHOLE))
        }))
    }

    /// The borders at the `places` that were remembered. Those of a split
    /// where nobody can have moved them to are where they usually are.
    pub(in crate::view) fn remembered(places: &BTreeMap<String, Vec<u16>>) -> Self {
        Self::at(|split| {
            let places = places.get(split.key()).map(Vec::as_slice);
            let places = places.filter(|places| split.can_be_at(places));
            places.unwrap_or(split.usual())
        })
    }

    /// The places to remember, which are those that somebody chose.
    pub(in crate::view) fn chosen(&self) -> BTreeMap<String, Vec<u16>> {
        let places = |split: Split| &self.0[split as usize][..split.usual().len()];
        Split::ALL
            .into_iter()
            .filter(|&split| places(split) != split.usual())
            .map(|split| (split.key().to_string(), places(split).to_vec()))
            .collect()
    }

    /// How much of the room each part has. What is not split is one part.
    pub(super) fn parts(&self, split: Option<Split>) -> [f32; 3] {
        let [first, second] = split.map_or([WHOLE; 2], |split| self.0[split as usize]);
        [first, second - first, WHOLE - second].map(f32::from)
    }

    /// Move a border to `place`, as far as the parts beside it keep `least`.
    fn put(&mut self, border: Border, place: f32, least: f32) {
        let places = &mut self.0[border.split as usize];
        let before = border.position.checked_sub(1).map_or(0, |at| places[at]);
        let after = places.get(border.position + 1).map_or(WHOLE, |&at| at);
        let (first, last) = (f32::from(before) + least, f32::from(after) - least);
        if first <= last {
            places[border.position] = place.clamp(first, last).round() as u16;
        }
    }
}

/// A border that somebody pressed, and may drag.
#[derive(Clone, Copy, Debug)]
pub(super) struct Drag {
    border: Border,
    /// Where the pointer was then.
    from: Pixels,
    /// Where all of the borders were then.
    before: Borders,
    now: Borders,
}

impl MergeView {
    /// Where the borders are, also while one of them is dragged.
    pub(super) fn borders(&self) -> Borders {
        let dragged = self.dragged.map(|drag| drag.now);
        dragged
            .or(self.display.map(|display| display.borders))
            .unwrap_or_default()
    }

    /// The strips to move the borders by, on top of the panes beside them.
    pub(super) fn border_strips(&self, numbers: &Numbers, cx: &mut Context<Self>) -> Vec<Placed> {
        let thickness = px(PANE_RESIZE_HANDLE_PX);
        let header = content_header_height(UiScale::current(cx));
        let mut strips = Vec::new();
        for (position, row) in self.pane_rows().iter().enumerate() {
            let frame = self.row_frame(row, numbers);
            if let (Some(split), Some(position)) = (self.row_split(), position.checked_sub(1)) {
                let origin = point(frame.left(), frame.top() - header - thickness / 2.0);
                let strip = Bounds::new(origin, size(frame.size.width, thickness));
                strips.push(self.border_strip(Border { split, position }, strip, cx));
            }
            let Some(split) = row.split else {
                continue;
            };
            for (position, panes) in row.panes.windows(2).enumerate() {
                let bounds = |pane: Pane| self.panes[pane.index()].scroll.bounds();
                let mut left = bounds(panes[0]).right();
                let mut right = bounds(panes[1]).left() - numbers.margin(panes[1]);
                if !row.is_joined {
                    let middle = (left + right) / 2.0;
                    (left, right) = (middle - thickness / 2.0, middle + thickness / 2.0);
                }
                let strip =
                    Bounds::from_corners(point(left, frame.top()), point(right, frame.bottom()));
                strips.push(self.border_strip(Border { split, position }, strip, cx));
            }
        }
        strips
    }

    fn border_strip(
        &self,
        border: Border,
        bounds: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) -> Placed {
        let id = format!("merge_border_{}_{}", border.split.key(), border.position);
        let id = SharedString::from(id);
        let (cursor, grip) = match border.split.axis() {
            Axis::Horizontal => (CursorStyle::ResizeLeftRight, ResizeGripAxis::Vertical),
            Axis::Vertical => (CursorStyle::ResizeUpDown, ResizeGripAxis::Horizontal),
        };
        let is_dragged = self.dragged.is_some_and(|drag| drag.border == border);
        let scale = UiScale::current(cx);
        let strip = div()
            .id(id.clone())
            .debug_selector({
                let id = id.to_string();
                move || id
            })
            .group(id.clone())
            .relative()
            .w(bounds.size.width)
            .h(bounds.size.height)
            .cursor(cursor)
            .child(resize_grip(self.theme, scale, id, grip, is_dragged, None))
            .on_resize_drag(border)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event, window, cx| {
                    cx.stop_propagation();
                    crate::press_gesture::claim_press(cx);
                    this.keep_keyboard(window, cx);
                    this.press_border(border, event, cx);
                }),
            )
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Border>, _, cx| {
                this.drag_border(event.event.position, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.drop_border(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.drop_border(cx)),
            );
        (bounds.origin, strip.into_any_element())
    }

    /// Get hold of a border. Pressed twice it goes back to where it usually is.
    fn press_border(&mut self, border: Border, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let mut borders = self.borders();
        if event.click_count > 1 {
            let usual = border.split.usual()[border.position];
            borders.put(border, usual.into(), LEAST_PART.into());
        }
        self.dragged = Some(Drag {
            border,
            from: event.position.along(border.split.axis()),
            before: borders,
            now: borders,
        });
        cx.notify();
    }

    fn drag_border(&mut self, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(mut drag) = self.dragged else {
            return;
        };
        let split = drag.border.split;
        let (room, least) = self.room(split, cx);
        let part = |pixels: Pixels| pixels / room * f32::from(WHOLE);
        let before = drag.before.0[split as usize][drag.border.position];
        let moved = part(pointer.along(split.axis()) - drag.from);
        drag.now
            .put(drag.border, f32::from(before) + moved, part(least));
        if self.dragged.replace(drag).map(|drag| drag.now) != Some(drag.now) {
            cx.notify();
        }
    }

    /// Let go of the border. It stays where it is, in the next merge too.
    fn drop_border(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.dragged.take() else {
            return;
        };
        cx.notify();
        if let Some(display) = &mut self.display
            && std::mem::replace(&mut display.borders, drag.now) != drag.now
        {
            cx.emit(MergeEvent::BordersMoved(drag.now));
        }
    }

    /// The room that the parts of a split have together on screen, without the
    /// line numbers, and what every one of them needs.
    fn room(&self, split: Split, cx: &App) -> (Pixels, Pixels) {
        let bounds = |pane: Pane| self.panes[pane.index()].scroll.bounds().size;
        let rows = self.pane_rows();
        match split.axis() {
            Axis::Horizontal => {
                let row = rows.iter().find(|row| row.split == Some(split));
                let panes = row.map_or(&[][..], |row| row.panes);
                let room = panes.iter().map(|&pane| bounds(pane).width).sum();
                (room, px(DIFF_SPLIT_COL_MIN_PX))
            }
            Axis::Vertical => {
                let height = |row: &PaneRow| bounds(row.panes[0]).height + self.strip();
                let least = self.line_height(cx) * LEAST_LINES + self.strip();
                (rows.iter().map(height).sum(), least)
            }
        }
    }
}
