use crate::theme::{AppTheme, hsla_from_hue_fraction, with_alpha};
use crate::ui_scale::UiScale;
use gpui::prelude::*;
use gpui::{
    Bounds, Div, FontWeight, GlyphId, Hsla, Pixels, Rgba, ShapedLine, SharedString, Size,
    TextStyle, Window, div, point, size,
};
use palette::IntoColor;
use rustc_hash::FxHasher;
use unicode_segmentation::UnicodeSegmentation as _;

/// Deterministic identity color for an author name. Uses the same hue recipe
/// as the history graph lanes (hash-driven hue, fixed saturation,
/// theme-dependent lightness) so avatars read as part of the same palette.
pub fn author_color(theme: AppTheme, name: &str) -> Rgba {
    use std::hash::{Hash, Hasher};
    let mut hasher = FxHasher::default();
    name.hash(&mut hasher);
    let hue = (hasher.finish() % 360) as f32 / 360.0;
    let light = if theme.is_dark { 0.62 } else { 0.34 };
    hsla_from_hue_fraction(hue, 0.60, light, 1.0).into_color()
}

pub fn author_initials(name: &str) -> String {
    let mut words = name.split_whitespace().filter_map(|word| {
        let mut letters = word
            .graphemes(true)
            .filter(|grapheme| grapheme.chars().any(char::is_alphanumeric));
        Some((letters.next()?, letters))
    });
    let Some((first, mut first_word)) = words.next() else {
        return "?".to_owned();
    };
    let mut initials = first.to_uppercase();
    if let Some(second) = words
        .next_back()
        .map(|(initial, _)| initial)
        .or_else(|| first_word.next())
    {
        initials.push_str(&second.to_uppercase());
    }
    initials
}

pub fn blame_word_initials(name: &str) -> String {
    let mut initials = String::new();
    for word in name.split_whitespace().take(2) {
        if let Some(grapheme) = word.graphemes(true).next() {
            initials.push_str(&grapheme.to_uppercase());
        }
    }
    if initials.is_empty() {
        initials.push('?');
    }
    initials
}

pub const AVATAR_DIAMETER_PX: f32 = 16.0;
pub const AVATAR_FONT_PX: f32 = 7.5;
const INITIALS_FONT_SIZE_STEPS_PER_PIXEL: f32 = 16.0;

/// Y origin to hand `ShapedLine::paint` so capital-letter initials sit
/// visually centered in a circle. gpui places the baseline at
/// `origin_y + (line_height - ascent - descent) / 2 + ascent`, while the ink
/// of capitals spans `[baseline - cap_height, baseline]` — so the baseline
/// must land at `circle_center + cap_height / 2`, not at the line-box center.
pub fn initials_paint_origin_y(
    circle_top: Pixels,
    diameter: Pixels,
    line_height: Pixels,
    ascent: Pixels,
    descent: Pixels,
    cap_height: Pixels,
) -> Pixels {
    let baseline_in_line = (line_height - ascent - descent) * 0.5 + ascent;
    circle_top + diameter * 0.5 + cap_height * 0.5 - baseline_in_line
}

pub fn author_avatar(theme: AppTheme, scale: impl Into<UiScale>, name: &str) -> Div {
    author_avatar_sized(theme, scale.into().px(AVATAR_DIAMETER_PX), name)
}

/// [`author_avatar`] at `diameter`, its initials scaled with it.
pub fn author_avatar_sized(theme: AppTheme, diameter: Pixels, name: &str) -> Div {
    let color = author_color(theme, name);
    let font_size = diameter * (AVATAR_FONT_PX / AVATAR_DIAMETER_PX);
    let initials: SharedString = author_initials(name).into();
    div()
        .flex_none()
        .w(diameter)
        .h(diameter)
        .rounded(diameter * 0.5)
        .bg(with_alpha(color, 0.22))
        .child(
            gpui::canvas(
                |_bounds, _window, _cx| {},
                move |bounds, (), window, _cx| {
                    paint_author_initials(
                        &initials,
                        bounds,
                        font_size,
                        diameter,
                        color.into_color(),
                        window,
                    );
                },
            )
            .size_full(),
        )
}

pub fn paint_author_initials(
    initials: &SharedString,
    bounds: Bounds<Pixels>,
    font_size: Pixels,
    diameter: Pixels,
    color: Hsla,
    window: &mut Window,
) {
    let extent = diameter * std::f32::consts::FRAC_1_SQRT_2;
    paint_fitted_initials(
        initials,
        bounds,
        font_size,
        size(extent, extent),
        color,
        window,
    );
}

pub(super) fn paint_fitted_initials(
    initials: &SharedString,
    bounds: Bounds<Pixels>,
    font_size: Pixels,
    limit: Size<Pixels>,
    color: Hsla,
    window: &mut Window,
) {
    let mut style = window.text_style();
    style.font_weight = FontWeight::SEMIBOLD;
    let shaped = fit_author_initials(initials, font_size, limit, &style, window);
    let baseline_offset = if shaped.text.is_ascii() {
        shaped
            .paint_fragments
            .first()
            .map_or(font_size * 0.7, |fragment| {
                window
                    .text_system()
                    .cap_height(fragment.font_id, fragment.font_size)
            })
            * 0.5
    } else {
        (shaped.ascent - shaped.descent) * 0.5
    };
    let origin = point(
        bounds.center().x - shaped.width * 0.5,
        bounds.center().y + baseline_offset,
    );
    for fragment in &shaped.paint_fragments {
        for glyph in &*fragment.glyphs {
            let position = origin + glyph.position;
            let _ = if glyph.is_emoji {
                window.paint_emoji_with_color(
                    position,
                    fragment.font_id,
                    glyph.id,
                    fragment.font_size,
                    color,
                )
            } else {
                window.paint_glyph(
                    position,
                    fragment.font_id,
                    glyph.id,
                    fragment.font_size,
                    color,
                )
            };
        }
    }
}

pub fn fit_author_initials(
    initials: &SharedString,
    font_size: Pixels,
    limit: Size<Pixels>,
    style: &TextStyle,
    window: &Window,
) -> ShapedLine {
    let shape = |text: SharedString, size, style: &TextStyle| {
        let run = style.to_run(text.len());
        window.text_system().shape_line(text, size, &[run])
    };
    let mut style = style.clone();
    let mut shaped = shape(initials.clone(), font_size, &style);
    if shaped.paint_fragments.is_empty()
        || shaped
            .paint_fragments
            .iter()
            .flat_map(|run| run.glyphs.iter())
            .any(|glyph| glyph.id == GlyphId(0))
    {
        style.font_family = crate::font_preferences::DEFAULT_UI_FONT_FAMILY.into();
        shaped = shape("?".into(), font_size, &style);
    }

    let scale = (limit.width / shaped.width).min(limit.height / (shaped.ascent + shaped.descent));
    if scale < 1.0 {
        let steps = f32::from(font_size * scale) * INITIALS_FONT_SIZE_STEPS_PER_PIXEL;
        let size = gpui::px(steps.floor() / INITIALS_FONT_SIZE_STEPS_PER_PIXEL);
        shaped = shape(shaped.text, size, &style);
    }
    shaped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::AppTheme;
    use gpui::px;
    use palette::{Hsla, IntoColor};

    /// Distinct authors must land on distinct hues, not four shades of one.
    #[test]
    fn author_colors_spread_across_the_hue_wheel() {
        let theme = AppTheme::gitcomet_dark();
        let names = [
            "Ada Lovelace",
            "Grace Hopper",
            "Alan Turing",
            "Barbara Liskov",
        ];
        let mut hues = names.map(|name| {
            let color: Hsla = author_color(theme, name).into_color();
            color.hue.into_positive_degrees()
        });
        hues.sort_by(f32::total_cmp);

        // Under the bug this guards, every hue lands under one degree, so the
        // whole spread collapses and adjacent authors become indistinguishable.
        let spread = hues[hues.len() - 1] - hues[0];
        assert!(
            spread > 90.0,
            "author hues span only {spread}°, so they have collapsed onto one colour: {hues:?}"
        );
        for pair in hues.windows(2) {
            assert!(
                pair[1] - pair[0] > 1.0,
                "author hues {:?} and {:?} are within a degree of each other: {hues:?}",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn initials_take_first_and_last_word() {
        assert_eq!(author_initials("Sampo Kivistö"), "SK");
        assert_eq!(author_initials("Roope Von Airinen"), "RA");
    }

    #[test]
    fn initials_from_single_word_take_two_chars() {
        assert_eq!(author_initials("dependabot[bot]"), "DE");
        assert_eq!(author_initials("x"), "X");
    }

    #[test]
    fn initials_keep_combining_marks_and_uncased_scripts() {
        assert_eq!(author_initials("E\u{301}lodie Martin"), "E\u{301}M");
        assert_eq!(author_initials("مُحَمَّد بن يوسف"), "مُي");
        assert_eq!(author_initials("山田太郎"), "山田");
        assert_eq!(author_initials("张伟"), "张伟");
        assert_eq!(author_initials("𝑷𝒉𝒊𝒍𝒐𝒄𝒂𝒍𝒚𝒔𝒕"), "𝑷𝒉");
        assert_eq!(blame_word_initials("E\u{301}lodie de Martin"), "E\u{301}D");
    }

    #[gpui::test]
    fn avatar_initials_fit_the_circle_and_use_a_readable_missing_font_marker(
        cx: &mut gpui::TestAppContext,
    ) {
        crate::test_support::use_real_text_backend_with_startup_font(cx);
        cx.update(|app| crate::bundled_fonts::register_after_first_frame(app).unwrap());
        let (_, cx) = cx.add_window_view(|_, _| gpui::Empty);
        cx.update(|window, app| {
            let font = crate::font_preferences::current_ui_font(app);
            let style = gpui::TextStyle {
                font_family: font.family,
                font_fallbacks: font.fallbacks,
                font_weight: FontWeight::SEMIBOLD,
                ..Default::default()
            };
            let name = "𝑷𝒉".into();
            let limit = size(px(11.4), px(11.4));
            let fitted = fit_author_initials(&name, px(18.0), limit, &style, window);
            assert_eq!(fitted.text, name);
            assert!(
                fitted.width <= limit.width,
                "{:?} exceeds {:?}",
                fitted.width,
                limit.width
            );
            assert!(
                fitted.ascent + fitted.descent <= limit.height,
                "{:?} exceeds {:?}",
                fitted.ascent + fitted.descent,
                limit.height
            );
            let missing =
                fit_author_initials(&"\u{0378}\u{0379}".into(), px(7.5), limit, &style, window);
            assert_eq!(missing.text.as_ref(), "?");
            assert_ne!(missing.paint_fragments[0].glyphs[0].id, GlyphId(0));
        });
    }

    #[test]
    fn initials_fall_back_for_empty_or_symbolic_names() {
        assert_eq!(author_initials(""), "?");
        assert_eq!(author_initials("***"), "?");
    }

    #[test]
    fn author_color_is_deterministic_and_name_sensitive() {
        let theme = AppTheme::gitcomet_dark();
        assert_eq!(
            author_color(theme, "Sampo Kivistö"),
            author_color(theme, "Sampo Kivistö")
        );
        assert_ne!(
            author_color(theme, "Sampo Kivistö"),
            author_color(theme, "Roope Airinen")
        );
    }

    #[test]
    fn initials_origin_places_baseline_at_center_plus_half_cap_height() {
        // line box 16px, ascent 8, descent 2, cap height 6, circle top 0 / d 16.
        let origin_y =
            initials_paint_origin_y(px(0.0), px(16.0), px(16.0), px(8.0), px(2.0), px(6.0));
        // gpui paints the baseline at origin + (lh - ascent - descent)/2 + ascent.
        let baseline = origin_y + (px(16.0) - px(8.0) - px(2.0)) * 0.5 + px(8.0);
        // Circle center (8) + cap/2 (3): capital ink [5, 11] centers on 8.
        assert_eq!(baseline, px(11.0));
    }

    #[test]
    fn initials_origin_is_line_height_invariant() {
        // The same visual placement must come out regardless of the line box
        // the style happens to resolve (the term cancels out of the math).
        let a = initials_paint_origin_y(px(0.0), px(16.0), px(12.0), px(8.0), px(2.0), px(6.0))
            + (px(12.0) - px(8.0) - px(2.0)) * 0.5
            + px(8.0);
        let b = initials_paint_origin_y(px(0.0), px(16.0), px(20.0), px(8.0), px(2.0), px(6.0))
            + (px(20.0) - px(8.0) - px(2.0)) * 0.5
            + px(8.0);
        assert_eq!(a, b);
    }
}
