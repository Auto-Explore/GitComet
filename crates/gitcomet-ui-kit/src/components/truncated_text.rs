use crate::text_truncation::{
    TextTruncationProfile, TruncatedLineLayout, path_alignment_style_key,
    shape_truncated_line_cached_with_path_anchor, truncated_line_ellipsis_x,
};
use crate::tooltip_host::TooltipHost;
use gpui::prelude::*;
use gpui::{
    AbsoluteLength, App, AvailableSpace, Bounds, Context, Element, ElementId, FontWeight,
    GlobalElementId, HighlightStyle, InspectorElementId, IntoElement, LayoutId, Pixels, Rgba,
    SharedString, StrikethroughStyle, TextAlign, TextStyle, WeakEntity, Window, div, point, px,
    size,
};
use palette::IntoColor;
use rustc_hash::FxHasher;
use std::cell::{Cell, RefCell};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

#[cfg(test)]
use crate::text_truncation::{
    clear_truncated_layout_cache_for_test, path_alignment_visible_signature,
};

pub use crate::text_truncation::PathTruncationAlignmentGroup;

/// The font family each text was last shaped in, for tests: no painted
/// primitive names its typeface.
#[cfg(any(test, feature = "test-support"))]
pub mod shaped_families {
    use gpui::SharedString;
    use rustc_hash::FxHashMap;
    use std::cell::RefCell;

    thread_local! {
        static SHAPED: RefCell<FxHashMap<SharedString, SharedString>> = RefCell::default();
    }

    pub(super) fn record(text: &SharedString, family: &SharedString) {
        SHAPED.with_borrow_mut(|shaped| shaped.insert(text.clone(), family.clone()));
    }

    /// The family `text` was last shaped in on this thread.
    pub fn of(text: &str) -> Option<SharedString> {
        SHAPED.with_borrow(|shaped| shaped.get(text).cloned())
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TruncatedTextTooltipMode {
    #[default]
    None,
    FullTextIfTruncated,
}

/// How the clipping box [`TruncatedText::render`] wraps its element in behaves as
/// a flex item.
///
/// Callers laying several of these out on one line would otherwise have to nest
/// their own flex box around each one, doubling the element count of a line for
/// nothing.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TruncatedTextFlex {
    /// Leave the box's flex properties alone.
    #[default]
    Inherit,
    /// Takes the leftover space on the line (`flex_1`).
    Grow,
    /// Sized by its text, but gives way when the line is too narrow.
    Shrink,
    /// Sized by its text and never squeezed (`flex_shrink_0`).
    Fixed,
}

pub struct TruncatedText {
    text: SharedString,
    profile: TextTruncationProfile,
    highlights: Arc<[(Range<usize>, HighlightStyle)]>,
    focus_range: Option<Range<usize>>,
    tooltip_host: Option<WeakEntity<TooltipHost>>,
    path_alignment_group: Option<PathTruncationAlignmentGroup>,
    id: Option<ElementId>,
    text_color: Option<Rgba>,
    leaf_color: Option<Rgba>,
    text_size: AbsoluteLength,
    font_weight: Option<FontWeight>,
    font_family: Option<SharedString>,
    line_through: bool,
    flex: TruncatedTextFlex,
    truncated: Rc<Cell<bool>>,
}

impl TruncatedText {
    /// `text_size` is required, not inherited: the line is shaped in a deferred
    /// closure that never sees the wrapping div's text style.
    pub fn new(text: impl Into<SharedString>, text_size: impl Into<AbsoluteLength>) -> Self {
        Self {
            text: text.into(),
            profile: TextTruncationProfile::End,
            highlights: Arc::from([]),
            focus_range: None,
            tooltip_host: None,
            path_alignment_group: None,
            id: None,
            text_color: None,
            leaf_color: None,
            text_size: text_size.into(),
            font_weight: None,
            font_family: None,
            line_through: false,
            flex: TruncatedTextFlex::default(),
            truncated: Rc::default(),
        }
    }

    pub fn path(text: impl Into<SharedString>, text_size: impl Into<AbsoluteLength>) -> Self {
        Self::new(text, text_size).profile(TextTruncationProfile::Path)
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn profile(mut self, profile: TextTruncationProfile) -> Self {
        self.profile = profile;
        self
    }

    pub fn highlights(
        mut self,
        highlights: impl IntoIterator<Item = (Range<usize>, HighlightStyle)>,
    ) -> Self {
        self.highlights = Arc::from(highlights.into_iter().collect::<Vec<_>>());
        self
    }

    pub fn focus_range(mut self, focus_range: Option<Range<usize>>) -> Self {
        self.focus_range = focus_range;
        self
    }

    pub fn full_text_tooltip(mut self, tooltip_host: WeakEntity<TooltipHost>) -> Self {
        self.tooltip_host = Some(tooltip_host);
        self
    }

    /// Keeps `truncated` up to date with whether the text is cut, for a
    /// tooltip of the caller's own.
    pub fn report_truncation(mut self, truncated: Rc<Cell<bool>>) -> Self {
        self.truncated = truncated;
        self
    }

    pub fn text_color(mut self, text_color: Rgba) -> Self {
        self.text_color = Some(text_color);
        self
    }

    pub fn path_colors(self, theme: crate::theme::AppTheme) -> Self {
        self.text_color(theme.colors.foreground.secondary)
            .path_leaf_color(theme.colors.foreground.primary)
    }

    /// Draws the text's last path component, the file or folder it names, in
    /// `leaf_color` and leaves the folders before it, and any ellipsis
    /// standing in for them, in [`Self::text_color`], which callers set
    /// dimmer. [`Self::highlights`] keep their own style over the leaf.
    pub fn path_leaf_color(mut self, leaf_color: Rgba) -> Self {
        self.leaf_color = Some(leaf_color);
        self
    }

    pub fn font_family(mut self, font_family: impl Into<SharedString>) -> Self {
        self.font_family = Some(font_family.into());
        self
    }

    pub fn font_weight(mut self, font_weight: FontWeight) -> Self {
        self.font_weight = Some(font_weight);
        self
    }

    pub fn line_through(mut self, line_through: bool) -> Self {
        self.line_through = line_through;
        self
    }

    /// How this text behaves as a flex item on the line that holds it.
    pub fn flex(mut self, flex: TruncatedTextFlex) -> Self {
        self.flex = flex;
        self
    }

    pub fn path_alignment_group(
        mut self,
        path_alignment_group: PathTruncationAlignmentGroup,
    ) -> Self {
        self.path_alignment_group = Some(path_alignment_group);
        self
    }

    pub fn aligned_path(
        text: impl Into<SharedString>,
        text_size: impl Into<AbsoluteLength>,
        path_alignment_group: PathTruncationAlignmentGroup,
    ) -> Self {
        Self::path(text, text_size).path_alignment_group(path_alignment_group)
    }

    /// The highlights the line is drawn with: the caller's, with the path leaf
    /// under them when [`Self::path_leaf_color`] is set.
    fn display_highlights(&self) -> Arc<[(Range<usize>, HighlightStyle)]> {
        match self.leaf_color {
            Some(leaf_color) => Arc::from(crate::text_runs::path_leaf_highlights(
                &self.text,
                HighlightStyle {
                    color: Some(leaf_color.into_color()),
                    ..Default::default()
                },
                &self.highlights,
            )),
            None => Arc::clone(&self.highlights),
        }
    }

    pub fn render<V: 'static>(self, cx: &Context<V>) -> impl IntoElement {
        let highlights = self.display_highlights();
        let tooltip = self
            .tooltip_host
            .map(|host| (host, self.text.clone(), Rc::clone(&self.truncated)));
        let root_id = self.id.or_else(|| {
            tooltip
                .is_some()
                .then(|| fallback_tooltip_element_id(&self.text, self.profile, &self.focus_range))
        });
        let element = TruncatedTextElement {
            text: self.text,
            profile: self.profile,
            highlights,
            focus_range: self.focus_range,
            layout: TruncatedTextLayoutState::default(),
            truncated: self.truncated,
            path_alignment_group: self.path_alignment_group,
            text_color: self.text_color,
            text_size: self.text_size,
            font_weight: self.font_weight,
            font_family: self.font_family,
            line_through: self.line_through,
        };

        let mut root = div().min_w(px(0.0)).overflow_hidden().whitespace_nowrap();
        match self.flex {
            TruncatedTextFlex::Inherit => {}
            TruncatedTextFlex::Grow => root = root.flex_1(),
            TruncatedTextFlex::Shrink => root.style().flex_shrink = Some(1.0),
            TruncatedTextFlex::Fixed => root = root.flex_shrink_0(),
        }
        let root = root.child(element);

        match (root_id, tooltip) {
            (Some(root_id), Some((tooltip_host, tooltip_text, truncated))) => root
                .id(root_id)
                .on_hover(cx.listener(move |_this, hovering: &bool, _window, cx| {
                    if *hovering {
                        if truncated.get() {
                            let _ = tooltip_host.update(cx, |host, cx| {
                                host.set_tooltip_text_if_changed(Some(tooltip_text.clone()), cx);
                            });
                        }
                    } else {
                        let _ = tooltip_host.update(cx, |host, cx| {
                            host.clear_tooltip_if_matches(&tooltip_text, cx);
                        });
                    }
                }))
                .into_any_element(),
            (Some(root_id), None) => root.id(root_id).into_any_element(),
            _ => root.into_any_element(),
        }
    }
}

fn fallback_tooltip_element_id(
    text: &SharedString,
    profile: TextTruncationProfile,
    focus_range: &Option<Range<usize>>,
) -> ElementId {
    let mut hasher = FxHasher::default();
    text.hash(&mut hasher);
    profile.hash(&mut hasher);
    focus_range.hash(&mut hasher);
    ("truncated_text", hasher.finish()).into()
}

#[derive(Default, Clone)]
struct TruncatedTextLayoutState(Rc<RefCell<Option<TruncatedTextLayoutInner>>>);

struct TruncatedTextLayoutInner {
    /// Truncated on its own; a path in an alignment group may paint another.
    line: Arc<TruncatedLineLayout>,
    alignment: Option<PathAlignment>,
}

/// What a truncated path needs to shape itself again at the group's anchor.
struct PathAlignment {
    base_style: TextStyle,
    max_width: Option<Pixels>,
    style_key: u64,
    natural_ellipsis_x: Pixels,
}

struct TruncatedTextElement {
    text: SharedString,
    profile: TextTruncationProfile,
    highlights: Arc<[(Range<usize>, HighlightStyle)]>,
    focus_range: Option<Range<usize>>,
    layout: TruncatedTextLayoutState,
    truncated: Rc<Cell<bool>>,
    path_alignment_group: Option<PathTruncationAlignmentGroup>,
    text_color: Option<Rgba>,
    text_size: AbsoluteLength,
    font_weight: Option<FontWeight>,
    font_family: Option<SharedString>,
    line_through: bool,
}

impl TruncatedTextElement {
    /// The measured line, or the same path with its ellipsis moved left to the
    /// anchor its alignment group settled on for this frame.
    fn line_to_paint(
        &self,
        inner: &TruncatedTextLayoutInner,
        window: &mut Window,
        cx: &mut App,
    ) -> Arc<TruncatedLineLayout> {
        let (Some(alignment), Some(group)) = (&inner.alignment, &self.path_alignment_group) else {
            return Arc::clone(&inner.line);
        };
        let line = match group.anchor_for_paint(alignment.max_width, alignment.style_key) {
            Some(anchor) if anchor < alignment.natural_ellipsis_x => {
                shape_truncated_line_cached_with_path_anchor(
                    window,
                    cx,
                    &alignment.base_style,
                    &self.text,
                    alignment.max_width,
                    self.profile,
                    self.highlights.as_ref(),
                    self.focus_range.clone(),
                    Some(anchor),
                )
            }
            _ => Arc::clone(&inner.line),
        };
        #[cfg(any(test, feature = "test-support"))]
        if let Some(ellipsis_x) = truncated_line_ellipsis_x(&line) {
            group.record_painted_ellipsis(ellipsis_x);
        }
        line
    }
}

impl Element for TruncatedTextElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        _cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let layout_state = self.layout.clone();
        let text = self.text.clone();
        let profile = self.profile;
        let highlights = Arc::clone(&self.highlights);
        let focus_range = self.focus_range.clone();
        let truncated = self.truncated.clone();
        let path_alignment_group = self.path_alignment_group.clone();
        let text_color = self.text_color;
        let text_size = self.text_size;
        let font_weight = self.font_weight;
        let font_family = self.font_family.clone();
        // The typeface is the ancestors', read while their styles are in
        // force: a layout measured from the window's root runs after they
        // are gone, and would shape in the window's default face.
        let inherited = window.text_style();
        let line_through = self.line_through;

        let layout_id = window.request_measured_layout(
            Default::default(),
            move |known_dimensions, available_space, window, cx| {
                let max_width = known_dimensions.width.or(match available_space.width {
                    AvailableSpace::Definite(width) => Some(width),
                    _ => None,
                });
                let mut base_style = window.text_style();
                base_style.font_family = inherited.font_family.clone();
                base_style.font_features = inherited.font_features.clone();
                base_style.font_fallbacks = inherited.font_fallbacks.clone();
                base_style
                    .font_fallbacks
                    .get_or_insert_with(|| crate::font_preferences::current_fallbacks(cx));
                if let Some(text_color) = text_color {
                    base_style.color = text_color.into_color();
                }
                base_style.font_size = text_size;
                if let Some(font_weight) = font_weight {
                    base_style.font_weight = font_weight;
                }
                if let Some(font_family) = font_family.as_ref() {
                    base_style.font_family = font_family.clone();
                }
                #[cfg(any(test, feature = "test-support"))]
                shaped_families::record(&text, &base_style.font_family);
                if line_through {
                    base_style.strikethrough = Some(StrikethroughStyle {
                        thickness: px(1.0),
                        color: None,
                    });
                }
                let line = shape_truncated_line_cached_with_path_anchor(
                    window,
                    cx,
                    &base_style,
                    &text,
                    max_width,
                    profile,
                    highlights.as_ref(),
                    focus_range.clone(),
                    None,
                );
                // The group's anchor is known only once every row has
                // reported, so the aligned line is shaped at paint.
                let alignment = match path_alignment_group.as_ref() {
                    Some(group) if profile == TextTruncationProfile::Path => {
                        truncated_line_ellipsis_x(&line).map(|natural_ellipsis_x| {
                            let style_key =
                                path_alignment_style_key(&base_style, window.rem_size());
                            group.report_natural_ellipsis(max_width, style_key, natural_ellipsis_x);
                            PathAlignment {
                                base_style,
                                max_width,
                                style_key,
                                natural_ellipsis_x,
                            }
                        })
                    }
                    _ => None,
                };
                truncated.set(line.truncated);
                let width = max_width
                    .map(|width| width.max(px(0.0)))
                    .unwrap_or(line.shaped_line.width);
                let size = size(width, line.line_height);
                layout_state
                    .0
                    .replace(Some(TruncatedTextLayoutInner { line, alignment }));
                size
            },
        );

        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let binding = self.layout.0.borrow();
        let Some(inner) = binding.as_ref() else {
            return;
        };
        let line = self.line_to_paint(inner, window, cx);

        if line.has_background_runs {
            let _ = line.shaped_line.paint_background(
                point(bounds.left(), bounds.top()),
                line.line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }

        let _ = line.shaped_line.paint(
            point(bounds.left(), bounds.top()),
            line.line_height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }
}

impl IntoElement for TruncatedTextElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_leaf_color_colours_the_last_component_under_the_highlights() {
        let leaf = gpui::rgba(0x112233ff);
        let hit = HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            ..Default::default()
        };
        let text = TruncatedText::new("crates/kit/lib.rs", px(14.0))
            .highlights([(13..15, hit)])
            .path_leaf_color(leaf);
        let leaf = HighlightStyle {
            color: Some(leaf.into_color()),
            ..Default::default()
        };
        assert_eq!(
            text.display_highlights().as_ref(),
            [(11..13, leaf), (13..15, hit), (15..17, leaf)]
        );
        assert_eq!(
            TruncatedText::new("crates/kit/lib.rs", px(14.0))
                .highlights([(13..15, hit)])
                .display_highlights()
                .as_ref(),
            [(13..15, hit)],
            "without a leaf colour the highlights are the caller's"
        );
    }

    // Truncated on their own, the two keep prefixes of different lengths
    // (`aa` and `aa/b`), so their ellipses line up only through the group.
    const PATH_A: &str = "aa/bbbbbbbbbbbb/cc/dd/name_a.rs";
    const PATH_B: &str = "aa/b/cccccccccccccc/dd/name_b.rs";

    struct TruncatedTextPathAlignmentTestView {
        tooltip: gpui::Entity<TooltipHost>,
        group: PathTruncationAlignmentGroup,
        width: Pixels,
        font_size: Pixels,
        line_height: Pixels,
    }

    impl TruncatedTextPathAlignmentTestView {
        fn new(cx: &mut Context<Self>) -> Self {
            Self {
                tooltip: cx.new(|_| TooltipHost::default()),
                group: PathTruncationAlignmentGroup::default(),
                width: px(190.0),
                font_size: px(14.0),
                line_height: px(18.0),
            }
        }
    }

    impl Render for TruncatedTextPathAlignmentTestView {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let group = self
                .group
                .visible_rows(path_alignment_visible_signature(&(PATH_A, PATH_B)));

            div()
                .flex_col()
                .child(
                    div()
                        .debug_selector(|| "first_path".into())
                        .w(self.width)
                        .text_size(self.font_size)
                        .line_height(self.line_height)
                        .child(
                            TruncatedText::aligned_path(PATH_A, self.font_size, group.clone())
                                .full_text_tooltip(self.tooltip.downgrade())
                                .render(cx),
                        ),
                )
                .child(
                    div()
                        .w(self.width)
                        .text_size(self.font_size)
                        .line_height(self.line_height)
                        .child(
                            TruncatedText::aligned_path(PATH_B, self.font_size, group).render(cx),
                        ),
                )
        }
    }

    struct FamilyBlock;

    impl Render for FamilyBlock {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .font_family("Ancestor Family")
                .child(TruncatedText::path("inherits/the/face.rs", px(14.0)).render(cx))
                .child(
                    TruncatedText::new("names its own face", px(14.0))
                        .font_family("Own Family")
                        .render(cx),
                )
        }
    }

    /// A window's root measures after every ancestor's text style is popped,
    /// so the face has to be taken while the element is still inside them.
    #[gpui::test]
    fn the_ancestors_font_family_reaches_the_shaped_line(cx: &mut gpui::TestAppContext) {
        let (_view, cx) = cx.add_window_view(|_window, _cx| FamilyBlock);
        crate::test_support::redraw(cx);

        assert_eq!(
            shaped_families::of("inherits/the/face.rs").as_deref(),
            Some("Ancestor Family"),
            "a path beside ordinary text must share its typeface"
        );
        assert_eq!(
            shaped_families::of("names its own face").as_deref(),
            Some("Own Family"),
            "a family set on the text itself still wins"
        );
    }

    struct SizedTextBlock;

    impl Render for SizedTextBlock {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .flex_col()
                .text_size(px(28.0))
                .child(
                    div()
                        .debug_selector(|| "sized_small".to_string())
                        .child(TruncatedText::new("label", px(11.0)).render(cx)),
                )
                .child(
                    div()
                        .debug_selector(|| "sized_large".to_string())
                        .child(TruncatedText::new("label", px(22.0)).render(cx)),
                )
        }
    }

    /// Two labels under one ancestor: their boxes differ only if the
    /// constructed size reached the shaping.
    #[gpui::test]
    fn the_constructed_size_drives_the_line_box_not_the_ancestor(cx: &mut gpui::TestAppContext) {
        let (_view, cx) = cx.add_window_view(|_window, _cx| SizedTextBlock);
        crate::test_support::redraw(cx);

        let small = cx
            .debug_bounds("sized_small")
            .expect("expected the small label")
            .size
            .height;
        let large = cx
            .debug_bounds("sized_large")
            .expect("expected the large label")
            .size
            .height;

        assert!(
            small < large,
            "the constructed size must reach the shaped line; \
             two labels under one ancestor measured {small:?} and {large:?}"
        );
    }

    #[test]
    fn fallback_tooltip_element_id_is_stable() {
        let text: SharedString = "src/really/long/path.rs".into();
        let focus = Some(4..10);

        assert_eq!(
            fallback_tooltip_element_id(&text, TextTruncationProfile::Path, &focus),
            fallback_tooltip_element_id(&text, TextTruncationProfile::Path, &focus)
        );
    }

    fn draw_once(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, app| {
            window.refresh();
            let _ = window.draw(app);
        });
    }

    #[gpui::test]
    fn path_tooltip_tracks_truncation_and_clears_on_leave(cx: &mut gpui::TestAppContext) {
        let (view, cx) =
            cx.add_window_view(|_window, cx| TruncatedTextPathAlignmentTestView::new(cx));
        let current = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, app| view.read(app).tooltip.read(app).tooltip_text_for_test())
        };
        for (width, expected) in [(px(110.0), Some(PATH_A)), (px(600.0), None)] {
            cx.update(|_, app| {
                view.update(app, |view, cx| {
                    view.width = width;
                    cx.notify();
                })
            });
            draw_once(cx);
            let first = cx.debug_bounds("first_path").unwrap();
            cx.simulate_mouse_move(first.center(), None, gpui::Modifiers::default());
            assert_eq!(current(cx).as_deref(), expected);
            cx.simulate_mouse_move(point(px(30.0), px(120.0)), None, gpui::Modifiers::default());
            assert_eq!(current(cx), None);
        }
    }

    /// The rows line up in the frame that first draws them, and again in the
    /// first frame at a new width: the anchor used to arrive a frame late, so
    /// a resized list drew its paths unaligned and then shrank them.
    #[gpui::test]
    fn truncated_text_paths_align_in_the_frame_that_draws_them(cx: &mut gpui::TestAppContext) {
        clear_truncated_layout_cache_for_test();
        let (view, cx) =
            cx.add_window_view(|_window, cx| TruncatedTextPathAlignmentTestView::new(cx));

        for width in [px(190.0), px(230.0)] {
            cx.update(|_window, app| {
                view.update(app, |view, cx| {
                    view.width = width;
                    cx.notify();
                })
            });
            draw_once(cx);

            let (anchor, painted) = cx.update(|_window, app| {
                let group = &view.read(app).group;
                (
                    group.snapshot_for_test().anchor,
                    group.painted_ellipsis_for_test(),
                )
            });
            let anchor = anchor.expect("both paths are truncated at this width");
            assert_eq!(painted.len(), 2, "at {width:?}");
            assert!(
                painted.iter().all(|x| *x <= anchor) && painted[0] == painted[1],
                "one draw at {width:?} must align both ellipses on {anchor:?}, painted {painted:?}"
            );
        }
    }
}
