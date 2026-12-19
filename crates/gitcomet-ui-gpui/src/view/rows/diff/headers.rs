//! File labels and hunk separators for all diff sources and layouts.
use super::super::diff_canvas;
use super::super::diff_text::selectable_cached_diff_text;
use super::DiffRenderer;
use crate::kit::click::PointerClickExt as _;
use crate::kit::interaction as controls;
use crate::kit::interaction::ControlInteractionExt as _;
use crate::theme::AppTheme;
use crate::ui_scale;
use crate::view::panes::diff::helpers::state::CollapsedDiffExpansionKind;
use crate::view::{
    CachedDiffStyledText, DiffClickKind, DiffContentMode, DiffTextRegion, GitCometTooltipExt as _,
    components, with_alpha,
};
use gpui::{
    AnyElement, ClickEvent, FontWeight, MouseButton, MouseDownEvent, Pixels, SharedString, Window,
    div, prelude::*, px,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CollapsedHunkRevealAction {
    Up,
    Down,
    DownBefore,
    Short,
}

pub(super) fn collapsed_hunk_header_row_height(theme: AppTheme, ui_scale_percent: u32) -> Pixels {
    theme.editor_row_height(ui_scale_percent)
}

fn pinned_header_width(handle: &gpui::UniformListScrollHandle, fallback_width: Pixels) -> Pixels {
    let width = handle
        .0
        .borrow()
        .base_handle
        .bounds()
        .size
        .width
        .max(px(0.0));
    if width > px(0.0) {
        width
    } else {
        fallback_width.max(px(0.0))
    }
}

pub(super) fn focused_diff_neutral_row_bg(theme: AppTheme) -> gpui::Rgba {
    with_alpha(
        theme.colors.foreground.secondary,
        if theme.is_dark { 0.26 } else { 0.16 },
    )
}

/// Collapsed hunk separators stay quiet: no fill and placeholder text, so they
/// never read as a changed row. Keyboard focus paints the accent wash, and
/// placeholder text is too faint on it, so focus also restores secondary text.
pub(super) fn collapsed_hunk_header_colors(
    theme: AppTheme,
    selected: bool,
) -> (Option<gpui::Rgba>, gpui::Rgba) {
    if !selected {
        return (None, theme.colors.foreground.placeholder);
    }
    let focus_wash = with_alpha(
        theme.colors.accent.foreground,
        if theme.is_dark { 0.22 } else { 0.16 },
    );
    (Some(focus_wash), theme.colors.foreground.secondary)
}

/// Reveal chevrons and the plus marker take the theme's accent so they stand
/// out from the quiet separator; dimmed when nothing is left to reveal.
fn collapsed_hunk_reveal_button_color(theme: AppTheme, hidden_rows: usize) -> gpui::Rgba {
    let accent = theme.colors.accent.foreground;
    if hidden_rows > 0 {
        accent
    } else {
        with_alpha(accent, 0.45)
    }
}

/// Hit box for a collapsed-hunk reveal chevron. An editor row, not a chrome
/// row: follows the editor line height, not the density, and caps out.
pub(super) fn collapsed_hunk_reveal_button_size(theme: AppTheme, ui_scale_percent: u32) -> Pixels {
    const ROW_FRACTION: f32 = 0.9;
    const MAX_PX: f32 = 24.0;
    let row: f32 = theme.editor_row_height(ui_scale_percent).into();
    px(row * ROW_FRACTION).min(crate::ui_scale::design_px_from_percent(
        MAX_PX,
        ui_scale_percent,
    ))
}

fn reveal_button(
    prefix: &'static str,
    theme: AppTheme,
    src_ix: usize,
    hidden_rows: usize,
    action: CollapsedHunkRevealAction,
    cx: &mut gpui::Context<DiffRenderer>,
) -> AnyElement {
    let (name, icon, tooltip) = match action {
        CollapsedHunkRevealAction::Up => ("up", "icons/arrow_up.svg", "Show hidden lines above"),
        CollapsedHunkRevealAction::Down | CollapsedHunkRevealAction::DownBefore => {
            ("down", "icons/arrow_down.svg", "Show hidden lines below")
        }
        CollapsedHunkRevealAction::Short => ("short", "icons/plus.svg", "Show hidden lines"),
    };
    let enabled = hidden_rows > 0;
    let icon_color = collapsed_hunk_reveal_button_color(theme, hidden_rows);
    let ui_scale_percent = crate::ui_scale::current(cx).percent;
    let size = collapsed_hunk_reveal_button_size(theme, ui_scale_percent);
    let button = components::inline_icon_button(
        name,
        theme,
        size,
        icon,
        crate::ui_scale::design_px_from_percent(10.0, ui_scale_percent),
        icon_color,
        enabled,
    )
    .debug_selector(move || format!("{prefix}_{name}"))
    .on_activate(
        !enabled,
        controls::ControlActivation::Nested,
        cx.listener(move |this, _e: &ClickEvent, _w, cx| match action {
            CollapsedHunkRevealAction::Up => {
                this.collapsed_diff_reveal_hunk_up(src_ix, cx);
            }
            CollapsedHunkRevealAction::Down => {
                this.collapsed_diff_reveal_hunk_down(src_ix, cx);
            }
            CollapsedHunkRevealAction::DownBefore => {
                this.collapsed_diff_reveal_hunk_down_before(src_ix, cx);
            }
            CollapsedHunkRevealAction::Short => {
                this.collapsed_diff_reveal_hunk_short(src_ix, cx);
            }
        }),
    );

    button
        .gitcomet_control_tooltip(
            theme,
            (!enabled).then(|| "There are no hidden lines to show.".into()),
            Some((tooltip.into(), Vec::new())),
        )
        .into_any_element()
}

struct PinnedHeader {
    child: AnyElement,
    scroll_handle: gpui::UniformListScrollHandle,
}

impl gpui::IntoElement for PinnedHeader {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for PinnedHeader {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> Self::PrepaintState {
        // The child's layout already includes any gutter. Cancel only
        // horizontal scrolling, leaving the row's position in the list intact.
        let scroll_x = -self.scroll_handle.0.borrow().base_handle.offset().x;
        window.with_element_offset(gpui::point(scroll_x, px(0.)), |window| {
            self.child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint_state: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        self.child.paint(window, cx);
    }
}

#[derive(Default)]
pub(super) struct CollapsedHunkHeader {
    pub(super) display: SharedString,
    context_menu_active: bool,
    case_changes: Option<bool>,
}

impl CollapsedHunkHeader {
    pub(super) fn for_row(pane: &DiffRenderer, display_src_ix: Option<usize>) -> Self {
        let Some(src_ix) = display_src_ix else {
            return Self::default();
        };
        let context_menu_active = pane.active_repo_id().is_some_and(|repo_id| {
            let invoker: SharedString = format!("diff_hunk_menu_{}_{}", repo_id.0, src_ix).into();
            pane.active_context_menu_invoker.as_ref() == Some(&invoker)
        });
        Self {
            display: pane
                .collapsed_diff_hunk_header_display(src_ix)
                .unwrap_or_default(),
            context_menu_active,
            case_changes: pane.collapsed_case_hunk_shown(src_ix),
        }
    }
}

fn case_hunk_controls(
    theme: AppTheme,
    src_ix: usize,
    region: DiffTextRegion,
    shown: bool,
    cx: &mut gpui::Context<DiffRenderer>,
) -> impl IntoElement {
    let (id, label) = if shown {
        ("hide", "Hide changes")
    } else {
        ("show", "Show changes")
    };
    div()
        .flex()
        .items_center()
        .gap_2()
        .pr_2()
        .font(crate::font_preferences::current_ui_font(cx))
        .text_size(theme.ui_text(13.0))
        .text_color(theme.colors.foreground.secondary)
        .whitespace_nowrap()
        .when(region != DiffTextRegion::SplitLeft, |row| {
            row.child(DiffRenderer::ONLY_CASE_MESSAGE)
        })
        .when(region != DiffTextRegion::SplitRight, |row| {
            row.child(
                div()
                    .id(("diff_case_toggle", src_ix))
                    .debug_selector(move || format!("diff_case_{id}_{src_ix}"))
                    .text_color(theme.colors.accent.foreground)
                    .tab_index(0)
                    .control_interaction(
                        controls::InteractionStyle::link(theme)
                            .hover(gpui::StyleRefinement::default().underline()),
                        controls::InteractionState::default(),
                    )
                    .child(label)
                    .on_activate(
                        false,
                        controls::ControlActivation::Nested,
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.toggle_case_hunk(src_ix, cx)
                        }),
                    ),
            )
        })
}

/// The viewport and scroll handle belong to the column. Headers use the
/// same coordinates for a file comparison and for a patch with no sources.
pub(super) struct DiffHeaders {
    theme: AppTheme,
    ui_scale_percent: u32,
    pub(super) region: DiffTextRegion,
    content_mode: DiffContentMode,
    min_width: Pixels,
    width: Pixels,
    scroll: gpui::UniformListScrollHandle,
}

impl DiffHeaders {
    pub(super) fn new(
        pane: &DiffRenderer,
        region: DiffTextRegion,
        min_width: Pixels,
        ui_scale_percent: u32,
    ) -> Self {
        let scroll = match region {
            DiffTextRegion::Inline | DiffTextRegion::SplitLeft => &pane.diff_scroll,
            DiffTextRegion::SplitRight => &pane.diff_split_right_scroll,
        };
        let scale =
            ui_scale::UiScale::from_percent(ui_scale_percent).with_appearance(pane.theme.metrics);
        let width =
            (pinned_header_width(scroll, min_width) - pane.hosted_gutter_width(scale)).max(px(0.));
        Self {
            theme: pane.theme,
            ui_scale_percent,
            region,
            content_mode: pane.effective_diff_content_mode(),
            min_width,
            width,
            scroll: scroll.clone(),
        }
    }

    // Cover the preceding line's one-pixel overdraw across the document.
    fn row(&self) -> gpui::Div {
        div()
            .h(self.theme.editor_row_height(self.ui_scale_percent))
            .min_w(self.min_width)
            .bg(self.theme.colors.surface.canvas)
    }

    fn pinned_row(&self, child: impl IntoElement + Styled) -> AnyElement {
        self.row()
            .child(PinnedHeader {
                child: child.w(self.width).min_w(px(0.)).into_any_element(),
                scroll_handle: self.scroll.clone(),
            })
            .into_any_element()
    }

    pub(super) fn file(
        &self,
        visible_ix: usize,
        selected: bool,
        file_stat: Option<(usize, usize)>,
        display: SharedString,
        styled: Option<&CachedDiffStyledText>,
        cx: &mut gpui::Context<DiffRenderer>,
    ) -> AnyElement {
        let theme = self.theme;
        let ui_scale_percent = self.ui_scale_percent;
        let region = self.region;
        let height = theme.editor_row_height(ui_scale_percent);
        let header_bg = if selected {
            focused_diff_neutral_row_bg(theme)
        } else {
            crate::theme::content_header_bg(theme)
        };
        let inner = div()
            .id(("diff_file_hdr", visible_ix))
            .h(height)
            .bg(header_bg)
            .border_b_1()
            .border_color(theme.colors.stroke.subtle)
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_between()
            .px_2()
            .text_size(theme.ui_text(14.0))
            .font_weight(FontWeight::BOLD)
            .child(selectable_cached_diff_text(
                visible_ix,
                region,
                DiffClickKind::FileHeader,
                theme.colors.foreground.primary,
                styled,
                display,
                cx,
            ))
            .when_some(file_stat.filter(|&(a, r)| a > 0 || r > 0), |row, (a, r)| {
                row.child(components::diff_stat(theme, ui_scale_percent, a, r))
            })
            .on_activate(
                false,
                controls::ControlActivation::Composite,
                cx.listener(move |pane, e: &ClickEvent, _, cx| {
                    if !pane.consume_suppress_click_after_drag() {
                        pane.handle_patch_row_click(
                            visible_ix,
                            DiffClickKind::FileHeader,
                            e.modifiers().shift,
                        );
                    }
                    cx.notify();
                }),
            );

        self.pinned_row(inner)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn hunk(
        &self,
        visible_ix: usize,
        selected: bool,
        header: CollapsedHunkHeader,
        styled: Option<&CachedDiffStyledText>,
        src_ix: usize,
        expansion_kind: CollapsedDiffExpansionKind,
        hidden_rows: usize,
        cx: &mut gpui::Context<DiffRenderer>,
    ) -> AnyElement {
        let CollapsedHunkHeader {
            display,
            context_menu_active,
            case_changes,
        } = header;
        let theme = self.theme;
        let ui_scale_percent = self.ui_scale_percent;
        let region = self.region;
        let prefix = match region {
            DiffTextRegion::Inline => "collapsed_diff_inline_hunk",
            DiffTextRegion::SplitLeft => "collapsed_diff_split_left_hunk",
            DiffTextRegion::SplitRight => "collapsed_diff_split_right_hunk",
        };
        let scale =
            ui_scale::UiScale::from_percent(ui_scale_percent).with_appearance(theme.metrics);
        let gutter_w = match region {
            DiffTextRegion::Inline => diff_canvas::diff_inline_text_start(scale),
            DiffTextRegion::SplitLeft | DiffTextRegion::SplitRight => {
                diff_canvas::diff_single_column_text_start(scale)
            }
        };
        let trailing_pad = diff_canvas::diff_row_horizontal_padding(ui_scale_percent);
        let (row_bg, text_color) = collapsed_hunk_header_colors(theme, selected);
        let on_right_click = cx.listener(move |this, e: &MouseDownEvent, window, cx| {
            this.open_diff_hunk_menu_at(src_ix, e.position, window, cx);
        });
        use CollapsedHunkRevealAction as Reveal;
        let actions: &[Reveal] = match expansion_kind {
            CollapsedDiffExpansionKind::Up => &[Reveal::Up],
            CollapsedDiffExpansionKind::Down => &[Reveal::Down],
            CollapsedDiffExpansionKind::Both => &[Reveal::DownBefore, Reveal::Up],
            CollapsedDiffExpansionKind::Short => &[Reveal::Short],
            CollapsedDiffExpansionKind::None => &[],
        };
        let controls = div().flex().items_center().gap_0p5().children(
            actions
                .iter()
                .map(|&action| reveal_button(prefix, theme, src_ix, hidden_rows, action, cx)),
        );
        let mut row = div()
            .id((prefix, visible_ix))
            .debug_selector(move || format!("{prefix}_shell"))
            .h(collapsed_hunk_header_row_height(theme, ui_scale_percent))
            .relative()
            .overflow_hidden()
            .flex()
            .items_center()
            .when_some(row_bg, |this, bg| this.bg(bg))
            .text_size(theme.editor_font_size(ui_scale_percent))
            .text_color(text_color)
            .child(
                div()
                    .debug_selector(move || format!("{prefix}_gutter"))
                    .w(gutter_w)
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(controls),
            )
            .when_some(case_changes, |row, shown| {
                row.child(case_hunk_controls(theme, src_ix, region, shown, cx))
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .pr(trailing_pad)
                    .overflow_hidden()
                    .child(selectable_cached_diff_text(
                        visible_ix,
                        region,
                        DiffClickKind::HunkHeader,
                        text_color,
                        styled,
                        display,
                        cx,
                    )),
            )
            .on_pointer_click(MouseButton::Right, on_right_click);

        if context_menu_active {
            row = row.bg(theme.colors.interaction.pressed_background);
        }

        match self.content_mode {
            DiffContentMode::Collapsed => {
                self.row().w_full().child(row.w_full()).into_any_element()
            }
            DiffContentMode::Full => self.pinned_row(row),
        }
    }
}
