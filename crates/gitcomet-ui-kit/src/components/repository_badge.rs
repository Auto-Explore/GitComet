use crate::theme::{AppTheme, composite_over, readable_chip_foreground, with_alpha};
use crate::ui_scale::UiScale;
use gpui::prelude::*;
use gpui::{Div, FontWeight, Pixels, SharedString, TextRun, Window, div, point, px};
use palette::IntoColor;

pub const REPOSITORY_BADGE_SIZE_PX: f32 = 18.0;
const REPOSITORY_BADGE_FONT_SIZE_PX: f32 = 8.5;
const REPOSITORY_BADGE_RADIUS_PX: f32 = 4.0;
const CUBE_FACE_LEFT: f32 = 1.0;
const CUBE_FACE_TOP: f32 = 4.5;
const CUBE_FACE_SIZE: f32 = 12.5;
const CUBE_TEXT_SIZE: f32 = 11.0;
const REPOSITORY_BEHIND_PADDING_X_PX: f32 = 3.0;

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
            Self::Submodule(initials) => submodule_cube(scale, initials, colors),
            Self::Repository(initials) => repository_mark_box(
                scale,
                initials,
                colors.initials,
                colors.fill,
                scale.px(REPOSITORY_BADGE_SIZE_PX),
            ),
        }
    }
}

fn submodule_cube(scale: UiScale, initials: SharedString, colors: BadgeColors) -> Div {
    let size = scale.px(REPOSITORY_BADGE_SIZE_PX);
    let label = initials.clone();
    div()
        .relative()
        .flex_none()
        .size(size)
        .child(
            div()
                .absolute()
                .left(scale.px(CUBE_FACE_LEFT))
                .top(scale.px(CUBE_FACE_TOP))
                .size(scale.px(CUBE_FACE_SIZE))
                .bg(colors.fill)
                .child(
                    gpui::canvas(
                        |_, _, _| {},
                        move |bounds, (), window, _| {
                            super::avatar::paint_fitted_initials(
                                &initials,
                                bounds,
                                scale.px(REPOSITORY_BADGE_FONT_SIZE_PX),
                                scale.size(CUBE_TEXT_SIZE, CUBE_TEXT_SIZE),
                                colors.initials.into_color(),
                                window,
                            )
                        },
                    )
                    .size_full(),
                ),
        )
        .child(
            crate::icons::svg_icon(crate::icons::SUBMODULE_ICON_PATH, colors.outline, size)
                .debug_selector(move || format!("submodule_cube_{label}")),
        )
}

/// Width of [`repository_behind_box`] for `text`: the mark's square, widened
/// only when the count needs more room.
pub fn repository_behind_box_width(
    text: &SharedString,
    scale: impl Into<UiScale>,
    window: &mut Window,
) -> Pixels {
    let scale = scale.into();
    let run = mark_text_run(window, text.len(), gpui::Hsla::default());
    let text_width = window
        .text_system()
        .shape_line(
            text.clone(),
            scale.px(REPOSITORY_BADGE_FONT_SIZE_PX),
            &[run],
        )
        .width
        .ceil();
    (text_width + scale.px(REPOSITORY_BEHIND_PADDING_X_PX) * 2.0)
        .max(scale.px(REPOSITORY_BADGE_SIZE_PX))
}

/// Incoming-commit count drawn in the repository mark's place. Stale counts
/// fall back to the neutral mark palette so only current counts warn.
pub fn repository_behind_box(
    theme: AppTheme,
    scale: impl Into<UiScale>,
    text: SharedString,
    width: Pixels,
    stale: bool,
) -> Div {
    let (foreground, background) = if stale {
        let ink = theme.colors.foreground.primary;
        (
            with_alpha(ink, if theme.is_dark { 0.72 } else { 0.62 }),
            with_alpha(ink, if theme.is_dark { 0.16 } else { 0.11 }),
        )
    } else {
        let warning = theme.colors.status.warning.foreground;
        (
            warning,
            with_alpha(warning, if theme.is_dark { 0.18 } else { 0.12 }),
        )
    };
    repository_mark_box(scale.into(), text, foreground, background, width)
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
        letter_spacing: None,
    }
}

fn repository_mark_box(
    scale: UiScale,
    text: SharedString,
    foreground: gpui::Rgba,
    background: gpui::Rgba,
    width: Pixels,
) -> Div {
    let font_size = scale.px(REPOSITORY_BADGE_FONT_SIZE_PX);

    div()
        .flex_none()
        .w(width)
        .h(scale.px(REPOSITORY_BADGE_SIZE_PX))
        .rounded(scale.px(REPOSITORY_BADGE_RADIUS_PX))
        .bg(background)
        .child(
            gpui::canvas(
                |_bounds, _window, _cx| {},
                move |bounds, (), window, cx| {
                    let run = mark_text_run(window, text.len(), foreground.into_color());
                    let shaped = window
                        .text_system()
                        .shape_line(text.clone(), font_size, &[run]);
                    let cap_height = shaped
                        .paint_fragments
                        .first()
                        .map(|run| window.text_system().cap_height(run.font_id, font_size))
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
            .size_full(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::contrast_ratio;

    #[test]
    fn active_cube_initials_stay_readable_without_recoloring_the_lane() {
        let cube = RepositoryBadge::for_name("Wide-Widgets", true);
        let square = RepositoryBadge::for_name("Wide-Widgets", false);
        for (key, _) in crate::theme::bundled_theme_keys() {
            let theme = AppTheme::from_key(&key).expect("bundled theme");
            assert_eq!(
                cube.colors(theme, true, None).initials,
                theme.colors.accent.foreground
            );
            for &lane in theme.graph_lane_palette.as_slice() {
                let colors = cube.colors(theme, true, Some(lane));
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
                assert_eq!(cube.colors(theme, false, Some(lane)).initials, lane);
                assert_eq!(square.colors(theme, true, Some(lane)).initials, lane);
            }
        }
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
