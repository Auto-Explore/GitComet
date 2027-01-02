use crate::theme::{
    AppTheme, composite_over, contrast_ratio, mix_colors, readable_chip_foreground, with_alpha,
};
use crate::ui_scale::UiScale;
use gpui::prelude::*;
use gpui::{Bounds, Div, FontWeight, Pixels, SharedString, TextRun, Window, div, point, px, size};

pub const REPOSITORY_BADGE_SIZE_PX: f32 = 18.0;
const REPOSITORY_BADGE_FONT_SIZE_PX: f32 = 8.5;
const REPOSITORY_BADGE_RADIUS_PX: f32 = 4.0;
const SUBMODULE_FILL_DIAMETER_PX: f32 = 14.0;
const SUBMODULE_TEXT_SIZE_PX: f32 = 11.0;
const TRACKING_PADDING_X_PX: f32 = 3.0;
const TRACKING_GAP_PX: f32 = 2.0;
const TRACKING_ARROW_WIDTH_PX: f32 = 5.0;
const TRACKING_ARROW_HEIGHT_PX: f32 = 8.0;
const TRACKING_ARROW_STROKE_PX: f32 = 1.0;
const TRACKING_MAX_SHOWN: usize = 99;

/// Prefer word/camel-case boundaries (`GitComet`, `git-comet` -> `GC`), then
/// fill from the remaining letters so a single-word name still gets two
/// characters (`repository` -> `RE`).
pub fn repository_initials(name: &str) -> String {
    let mut preferred = [(0, '\0'); 2];
    let mut preferred_len = 0;
    let mut previous = None;
    for (ix, character) in name.char_indices() {
        if !character.is_alphanumeric() {
            previous = Some(character);
            continue;
        }
        if previous.is_none_or(|previous| !previous.is_alphanumeric())
            || previous.is_some_and(|previous| previous.is_lowercase() && character.is_uppercase())
        {
            preferred[preferred_len] = (ix, character);
            preferred_len += 1;
            if preferred_len == preferred.len() {
                break;
            }
        }
        previous = Some(character);
    }

    if preferred_len < preferred.len() {
        for (ix, character) in name.char_indices() {
            let already_selected = preferred[..preferred_len]
                .iter()
                .any(|&(selected_ix, _)| selected_ix == ix);
            if character.is_alphanumeric() && !already_selected {
                preferred[preferred_len] = (ix, character);
                preferred_len += 1;
                if preferred_len == preferred.len() {
                    break;
                }
            }
        }
    }

    let mut initials = String::new();
    let mut initials_len = 0;
    for &(_, character) in &preferred[..preferred_len] {
        for uppercase in character.to_uppercase() {
            initials.push(uppercase);
            initials_len += 1;
            if initials_len == 2 {
                return initials;
            }
        }
    }
    if initials.is_empty() {
        initials.push('?');
    }
    initials
}

/// Shared repository mark used by tabs and repository-picker rows. Capital
/// ink is centered by cap height, and a slight radius keeps the silhouette a
/// compact box rather than an avatar-like circle.
pub fn repository_initials_box(
    theme: AppTheme,
    scale: impl Into<UiScale>,
    initials: SharedString,
    active: bool,
) -> Div {
    repository_initials_box_with_color(theme, scale, initials, active, None)
}

pub fn repository_initials_box_with_color(
    theme: AppTheme,
    scale: impl Into<UiScale>,
    initials: SharedString,
    active: bool,
    color: Option<gpui::Rgba>,
) -> Div {
    RepositoryBadge::Repository(initials).render(theme, scale, active, color)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RepositoryBadge {
    Repository(SharedString),
    Submodule(SharedString),
}

struct BadgeColors {
    outline: gpui::Rgba,
    fill: gpui::Rgba,
    initials: gpui::Rgba,
}

impl RepositoryBadge {
    pub fn for_name(name: &str, submodule: bool) -> Self {
        let initials = repository_initials(name).into();
        if submodule {
            Self::Submodule(initials)
        } else {
            Self::Repository(initials)
        }
    }

    fn colors(&self, theme: AppTheme, active: bool, color: Option<gpui::Rgba>) -> BadgeColors {
        let foreground = color.unwrap_or_else(|| {
            if active {
                theme.colors.accent.foreground
            } else {
                with_alpha(
                    theme.colors.foreground.primary,
                    if theme.is_dark { 0.72 } else { 0.62 },
                )
            }
        });
        let opacity = match (active, theme.is_dark) {
            (true, true) => 0.28,
            (true, false) => 0.18,
            (false, true) => 0.16,
            (false, false) => 0.11,
        };
        let fill = with_alpha(foreground, opacity);
        let initials = if active && color.is_some() && matches!(self, Self::Submodule(_)) {
            let face = composite_over(theme.colors.surface.chrome, fill);
            readable_chip_foreground(theme, face, composite_over(face, foreground))
        } else {
            foreground
        };
        BadgeColors {
            outline: foreground,
            fill,
            initials,
        }
    }

    pub fn render(
        self,
        theme: AppTheme,
        scale: impl Into<UiScale>,
        active: bool,
        color: Option<gpui::Rgba>,
    ) -> Div {
        let scale = scale.into();
        let colors = self.colors(theme, active, color);
        match self {
            Self::Submodule(initials) => submodule_hexagon(scale, initials, colors),
            Self::Repository(initials) => {
                repository_mark_box(scale, colors.fill, scale.px(REPOSITORY_BADGE_SIZE_PX))
                    .child(mark_text(scale, initials, colors.initials))
            }
        }
    }
}

fn submodule_hexagon(scale: UiScale, initials: SharedString, colors: BadgeColors) -> Div {
    let size = scale.px(REPOSITORY_BADGE_SIZE_PX);
    let label = initials.clone();
    div()
        .relative()
        .flex_none()
        .size(size)
        .flex()
        .items_center()
        .justify_center()
        .child(
            gpui::canvas(
                |_, _, _| {},
                move |bounds, (), window, _| {
                    super::avatar::paint_fitted_initials(
                        &initials,
                        bounds,
                        scale.px(REPOSITORY_BADGE_FONT_SIZE_PX),
                        scale.size(SUBMODULE_TEXT_SIZE_PX, SUBMODULE_TEXT_SIZE_PX),
                        colors.initials.into(),
                        window,
                    )
                },
            )
            .size(scale.px(SUBMODULE_FILL_DIAMETER_PX))
            .rounded_full()
            .bg(colors.fill),
        )
        .child(
            crate::icons::svg_icon(crate::icons::SUBMODULE_ICON_PATH, colors.outline, size)
                .absolute()
                .inset_0()
                .debug_selector(move || format!("submodule_badge_{label}")),
        )
}

/// What a repository's branch owes its upstream, drawn in the mark's place.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RepositoryTracking {
    Behind(usize),
    Ahead(usize),
    /// Commits wait on both sides; the arrows alone keep the mark compact.
    Diverged,
}

enum TrackingArrow {
    Down,
    Up,
}

struct TrackingColors {
    arrow: gpui::Rgba,
    trailing: gpui::Rgba,
    fill: gpui::Rgba,
}

impl RepositoryTracking {
    pub fn of(ahead: usize, behind: usize) -> Option<Self> {
        match (ahead, behind) {
            (0, 0) => None,
            (0, behind) => Some(Self::Behind(behind)),
            (ahead, 0) => Some(Self::Ahead(ahead)),
            _ => Some(Self::Diverged),
        }
    }

    pub fn label(self) -> SharedString {
        match self.counted_arrow() {
            Some((TrackingArrow::Down, count)) => format!("↓{count}").into(),
            Some((TrackingArrow::Up, count)) => format!("↑{count}").into(),
            None => "↓↑".into(),
        }
    }

    fn counted_arrow(self) -> Option<(TrackingArrow, SharedString)> {
        let (arrow, count) = match self {
            Self::Behind(count) => (TrackingArrow::Down, count),
            Self::Ahead(count) => (TrackingArrow::Up, count),
            Self::Diverged => return None,
        };
        let text = if count > TRACKING_MAX_SHOWN {
            format!("{TRACKING_MAX_SHOWN}+")
        } else {
            count.to_string()
        };
        Some((arrow, text.into()))
    }

    /// Pull is amber and push green, as on the action bar. Stale counts fall
    /// back to the neutral mark palette so only current counts draw the eye.
    fn colors(self, theme: AppTheme, stale: bool, surface: gpui::Rgba) -> TrackingColors {
        if stale {
            let ink = theme.colors.foreground.primary;
            let arrow = with_alpha(ink, if theme.is_dark { 0.72 } else { 0.62 });
            return TrackingColors {
                arrow,
                trailing: arrow,
                fill: with_alpha(ink, if theme.is_dark { 0.16 } else { 0.11 }),
            };
        }
        let push = theme.colors.status.success.foreground;
        let status = match self {
            Self::Ahead(_) => push,
            Self::Behind(_) | Self::Diverged => theme.colors.status.warning.foreground,
        };
        let fill = with_alpha(status, if theme.is_dark { 0.18 } else { 0.12 });
        let arrow = readable_mark_ink(theme, status, fill, surface);
        let trailing = if self == Self::Diverged {
            readable_mark_ink(theme, push, fill, surface)
        } else {
            arrow
        };
        TrackingColors {
            arrow,
            trailing,
            fill,
        }
    }
}

/// The status colour where it reads as text on its fill, otherwise blended
/// toward the theme's readable foreground until it does: the hue survives in
/// themes whose status colours are too light or too dark for 8.5px text.
fn readable_mark_ink(
    theme: AppTheme,
    ink: gpui::Rgba,
    fill: gpui::Rgba,
    surface: gpui::Rgba,
) -> gpui::Rgba {
    const MIN_TEXT_CONTRAST: f32 = 4.5;
    const BLEND_STEPS: u8 = 10;
    let face = composite_over(surface, fill);
    let readable = readable_chip_foreground(theme, face, theme.colors.foreground.primary);
    (0..BLEND_STEPS)
        .map(|step| mix_colors(ink, readable, f32::from(step) / f32::from(BLEND_STEPS)))
        .find(|candidate| contrast_ratio(*candidate, face) >= MIN_TEXT_CONTRAST)
        .unwrap_or(readable)
}

/// Width of [`repository_tracking_box`]: the mark's square, widened only
/// when the count needs more room.
pub fn repository_tracking_box_width(
    tracking: RepositoryTracking,
    scale: impl Into<UiScale>,
    window: &mut Window,
) -> Pixels {
    let scale = scale.into();
    let Some((_, text)) = tracking.counted_arrow() else {
        return scale.px(REPOSITORY_BADGE_SIZE_PX);
    };
    let run = mark_text_run(window, text.len(), gpui::Hsla::default());
    let text_width = window
        .text_system()
        .shape_line(text, scale.px(REPOSITORY_BADGE_FONT_SIZE_PX), &[run], None)
        .width
        .ceil();
    let extra = TRACKING_ARROW_WIDTH_PX + TRACKING_GAP_PX + TRACKING_PADDING_X_PX * 2.0;
    (text_width + scale.px(extra)).max(scale.px(REPOSITORY_BADGE_SIZE_PX))
}

/// Incoming and unpushed commits drawn in the repository mark's place, on
/// `surface`: the mark's inks keep text contrast on the fill it shows there.
pub fn repository_tracking_box(
    theme: AppTheme,
    scale: impl Into<UiScale>,
    tracking: RepositoryTracking,
    width: Pixels,
    stale: bool,
    surface: gpui::Rgba,
) -> Div {
    let scale = scale.into();
    let colors = tracking.colors(theme, stale, surface);
    let mark = repository_mark_box(scale, colors.fill, width).gap(scale.px(TRACKING_GAP_PX));
    match tracking.counted_arrow() {
        Some((direction, count)) => mark
            .px(scale.px(TRACKING_PADDING_X_PX))
            .child(tracking_arrow(scale, direction, colors.arrow))
            .child(mark_text(scale, count, colors.trailing)),
        None => mark
            .child(tracking_arrow(scale, TrackingArrow::Down, colors.arrow))
            .child(tracking_arrow(scale, TrackingArrow::Up, colors.trailing)),
    }
}

fn tracking_arrow(scale: UiScale, direction: TrackingArrow, ink: gpui::Rgba) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            // At the badge's font size a glyph's stem can straddle two pixels.
            // Snap both the position and thickness to whole device pixels.
            let factor = window.scale_factor();
            let whole_pixels =
                |value| px((scale.scale_f32(value) * factor).round().max(1.0) / factor);
            let stroke = whole_pixels(TRACKING_ARROW_STROKE_PX);
            let left = window.pixel_snap(bounds.center().x - stroke * 0.5);
            let right = left + stroke;
            let shaft = Bounds::new(point(left, bounds.top()), size(stroke, bounds.size.height));
            window.paint_quad(gpui::fill(shaft, ink));

            let (tip, sign) = match direction {
                TrackingArrow::Up => (window.pixel_snap(bounds.top()), 1.0),
                TrackingArrow::Down => (window.pixel_snap(bounds.bottom()), -1.0),
            };
            // The 45° wings stop at the stem so translucent stale marks never
            // paint the same pixel twice.
            let wing = whole_pixels((TRACKING_ARROW_WIDTH_PX - TRACKING_ARROW_STROKE_PX) * 0.5);
            let end = tip + wing * sign;
            let depth = scale.px(TRACKING_ARROW_STROKE_PX) * std::f32::consts::SQRT_2 * sign;
            let mut head = gpui::PathBuilder::fill();
            for (stem, outer) in [(left, left - wing), (right, right + wing)] {
                head.add_polygon(
                    &[
                        point(stem, tip),
                        point(outer, end),
                        point(outer, end + depth),
                        point(stem, tip + depth),
                    ],
                    true,
                );
            }
            if let Ok(head) = head.build() {
                window.paint_path(head, ink);
            }
        },
    )
    .flex_none()
    .w(scale.px(TRACKING_ARROW_WIDTH_PX))
    .h(scale.px(TRACKING_ARROW_HEIGHT_PX))
}

fn mark_text_run(window: &Window, len: usize, color: gpui::Hsla) -> TextRun {
    let mut font = window.text_style().font();
    font.weight = FontWeight::SEMIBOLD;
    TextRun {
        len,
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

fn repository_mark_box(scale: UiScale, background: gpui::Rgba, width: Pixels) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(width)
        .h(scale.px(REPOSITORY_BADGE_SIZE_PX))
        .rounded(scale.px(REPOSITORY_BADGE_RADIUS_PX))
        .bg(background)
}

fn mark_text(scale: UiScale, text: SharedString, ink: gpui::Rgba) -> impl IntoElement {
    let font_size = scale.px(REPOSITORY_BADGE_FONT_SIZE_PX);
    gpui::canvas(
        |_bounds, _window, _cx| {},
        move |bounds, (), window, cx| {
            let run = mark_text_run(window, text.len(), ink.into());
            let shaped = window
                .text_system()
                .shape_line(text, font_size, &[run], None);
            let cap_height = shaped
                .runs
                .first()
                .map(|run| {
                    crate::text_layout::cap_height(window.text_system(), run.font_id, font_size)
                })
                .unwrap_or(font_size * 0.7);
            let origin = point(
                bounds.left() + (bounds.size.width - shaped.width).max(px(0.0)) * 0.5,
                super::initials_paint_origin_y(
                    bounds.top(),
                    bounds.size.height,
                    bounds.size.height,
                    shaped.ascent,
                    shaped.descent,
                    cap_height,
                ),
            );
            let _ = shaped.paint(
                origin,
                bounds.size.height,
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            );
        },
    )
    .flex_1()
    .h_full()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestWindows as _;

    #[gpui::test]
    fn tracking_arrows_have_solid_stems_at_each_display_scale(cx: &mut gpui::TestAppContext) {
        struct Marks;
        impl gpui::Render for Marks {
            fn render(
                &mut self,
                window: &mut Window,
                _: &mut gpui::Context<Self>,
            ) -> impl IntoElement {
                let theme = AppTheme::gitcomet_dark();
                let surface = theme.colors.surface.chrome;
                let marks = [
                    RepositoryTracking::Behind(1),
                    RepositoryTracking::Ahead(1),
                    RepositoryTracking::Diverged,
                ];
                div().flex().children(marks.map(|tracking| {
                    let width = repository_tracking_box_width(tracking, 100, window);
                    repository_tracking_box(theme, 100, tracking, width, false, surface)
                }))
            }
        }

        let (_, cx) = cx.open_view(|_, _| Marks);
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let stems = cx.update(|window, app| {
                window.set_scale_factor(scale);
                let _ = window.draw(app);
                crate::test_support::painted_quads(window)
                    .into_iter()
                    .map(|quad| quad.bounds)
                    .filter(|bounds| bounds.size.height > bounds.size.width)
                    .collect::<Vec<_>>()
            });
            assert_eq!(stems.len(), 4, "{scale}x: {stems:?}");
            for stem in &stems {
                assert_eq!(stem.size.width.0, scale.round());
                assert_eq!(stem.size.height.0, 8.0 * scale);
            }
            assert!(
                stems
                    .windows(2)
                    .all(|pair| pair[0].right() < pair[1].left())
            );
        }
    }

    #[test]
    fn active_submodule_initials_stay_readable_without_recoloring_the_lane() {
        let badge = RepositoryBadge::for_name("Wide-Widgets", true);
        let square = RepositoryBadge::for_name("Wide-Widgets", false);
        for (key, _) in crate::theme::bundled_theme_keys() {
            let theme = AppTheme::from_key(&key).expect("bundled theme");
            assert_eq!(
                badge.colors(theme, true, None).initials,
                theme.colors.accent.foreground
            );
            for &lane in theme.graph_lane_palette.as_slice() {
                let colors = badge.colors(theme, true, Some(lane));
                let face = composite_over(theme.colors.surface.chrome, colors.fill);
                let ink = composite_over(face, colors.initials);
                assert_eq!(colors.outline, lane);
                assert_eq!(
                    colors.fill,
                    with_alpha(lane, if theme.is_dark { 0.28 } else { 0.18 })
                );
                assert!(
                    contrast_ratio(ink, face) >= 4.5,
                    "{key}: ink {ink:?}, face {face:?}"
                );
                let lane_ink = composite_over(face, lane);
                if contrast_ratio(lane_ink, face) >= 4.5 {
                    assert_eq!(ink, lane_ink);
                }
                assert_eq!(badge.colors(theme, false, Some(lane)).initials, lane);
                assert_eq!(square.colors(theme, true, Some(lane)).initials, lane);
            }
        }
    }

    #[test]
    fn pull_and_push_marks_read_as_text_on_every_tab_surface_of_every_bundled_theme() {
        for (key, _) in crate::theme::bundled_theme_keys() {
            let theme = AppTheme::from_key(&key).expect("bundled theme");
            let panel = theme.colors.surface.panel;
            let lifted = mix_colors(
                panel,
                gpui::rgba(0xffffffff),
                if theme.is_dark { 0.06 } else { 0.03 },
            );
            for surface in [theme.colors.surface.chrome, panel, lifted] {
                for tracking in [
                    RepositoryTracking::Behind(3),
                    RepositoryTracking::Ahead(3),
                    RepositoryTracking::Diverged,
                ] {
                    let colors = tracking.colors(theme, false, surface);
                    let face = composite_over(surface, colors.fill);
                    for ink in [colors.arrow, colors.trailing] {
                        assert!(
                            contrast_ratio(ink, face) >= 4.5,
                            "{key} {tracking:?} on {surface:?}: ink {ink:?} on {face:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_mark_keeps_its_status_colour_where_that_reads_and_blends_it_where_it_does_not() {
        let theme = AppTheme::from_key("gitcomet_dark").expect("bundled theme");
        let pull = theme.colors.status.warning.foreground;
        let push = theme.colors.status.success.foreground;
        let chrome = theme.colors.surface.chrome;
        let behind = RepositoryTracking::Behind(3).colors(theme, false, chrome);
        let ahead = RepositoryTracking::Ahead(3).colors(theme, false, chrome);
        assert_eq!(behind.arrow, pull);
        assert_eq!(ahead.arrow, push);

        // The same green on a surface close to its own luminance cannot stay.
        let ahead = RepositoryTracking::Ahead(3).colors(theme, false, push);
        assert_ne!(ahead.arrow, push);
        assert!(contrast_ratio(ahead.arrow, composite_over(push, ahead.fill)) >= 4.5);
    }

    #[test]
    fn repository_initials_use_name_boundaries_then_fill_from_the_name() {
        assert_eq!(repository_initials("GitComet"), "GC");
        assert_eq!(repository_initials("git-comet"), "GC");
        assert_eq!(repository_initials("repository"), "RE");
        assert_eq!(repository_initials("x"), "X");
        assert_eq!(repository_initials("***"), "?");
    }
}
