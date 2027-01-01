//! Adapters from the persisted `UiSession` to the kit's preference inputs.
//!
//! Appearance, UI scale, and fonts know nothing about how the host stores
//! them; this module is the one place that reads the session for them.

use crate::appearance::{self, Appearance, AppearancePreferences};
use crate::font_preferences::{self, AppFontPreferences, StoredFontPreferences};
use crate::kit::window_chrome::controls::{self as window_controls, AppWindowControls};
use crate::ui_scale::{self, AppUiScale};
use gitcomet_state::session::UiSession;
use gitcomet_ui_media::image_preview;
use gpui::{App, Window};

pub(crate) fn appearance_preferences(session: &UiSession) -> AppearancePreferences<'_> {
    AppearancePreferences {
        density: session.ui_density.as_deref(),
        ui_font_size_px: session.ui_font_size_px,
        editor_font_size_px: session.editor_font_size_px,
        markdown_preview_font_size_px: session.markdown_preview_font_size_px,
        italic_comments: session.italic_comments,
        diff_palette: session.diff_palette.as_deref(),
    }
}

pub(crate) fn appearance(session: &UiSession) -> Appearance {
    Appearance::from_preferences(appearance_preferences(session))
}

/// The saved image preview choices: sampling, compare mode and grid.
pub(crate) fn image_preferences(session: &UiSession) -> image_preview::Preferences {
    image_preview::Preferences {
        mode: image_preview::ImageSamplingMode::parse(session.image_sampling_mode.as_deref()),
        filter: image_preview::ImageSmoothFilter::parse(session.image_smooth_filter.as_deref()),
        compare: image_preview::CompareMode::parse(session.image_compare_mode.as_deref()),
        transparency_grid: session.image_transparency_grid.unwrap_or(false),
    }
}

pub(crate) fn initialize_view_preferences(session: &UiSession, cx: &mut App) {
    image_preferences(session).initialize(cx);
    appearance::initialize(appearance_preferences(session), cx);
    if cx.try_read_global::<ShowMarkerMap>().is_none() {
        gitcomet_ui_kit::globals::set(cx, ShowMarkerMap(session.show_marker_map.unwrap_or(true)));
    }
}

pub(crate) struct ShowMarkerMap(pub bool);

gitcomet_ui_kit::global_state!(ShowMarkerMap);

pub(crate) fn show_marker_map(cx: &App) -> bool {
    cx.try_read_global::<ShowMarkerMap>()
        .is_none_or(|setting| setting.0)
}

/// The default UI scale new windows open at, seeded from the session once.
pub(crate) fn ui_scale(session: &UiSession, cx: &mut App) -> AppUiScale {
    ui_scale::default_or_initialize(session.ui_scale_percent, cx)
}

pub(crate) fn window_controls(session: &UiSession, cx: &mut App) -> AppWindowControls {
    window_controls::current_or_initialize(session.window_controls_mode.as_deref(), cx)
}

pub(crate) fn font_preferences(
    window: &Window,
    session: &UiSession,
    cx: &mut App,
) -> AppFontPreferences {
    font_preferences::current_or_initialize(
        window,
        StoredFontPreferences {
            ui_font_family: session.ui_font_family.as_deref(),
            editor_font_family: session.editor_font_family.as_deref(),
            fallback_families: &session.font_fallback_families,
            use_font_ligatures: session.use_font_ligatures,
        },
        cx,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::{DiffPalette, UiDensity};

    #[gpui::test]
    fn new_windows_inherit_the_latest_marker_preference(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            assert!(show_marker_map(cx));
            initialize_view_preferences(
                &UiSession {
                    show_marker_map: Some(false),
                    ..Default::default()
                },
                cx,
            );
            assert!(!show_marker_map(cx));
            initialize_view_preferences(&UiSession::default(), cx);
            assert!(!show_marker_map(cx));
            gitcomet_ui_kit::globals::set(cx, ShowMarkerMap(true));
            initialize_view_preferences(
                &UiSession {
                    show_marker_map: Some(false),
                    ..Default::default()
                },
                cx,
            );
            assert!(show_marker_map(cx));
        })
    }

    #[test]
    fn a_session_maps_the_saved_image_preview_choices() {
        let saved = image_preferences(&UiSession {
            image_sampling_mode: Some("pixels".into()),
            image_compare_mode: Some("swipe".into()),
            image_transparency_grid: Some(true),
            ..Default::default()
        });
        assert_eq!(saved.mode, image_preview::ImageSamplingMode::Pixels);
        assert_eq!(saved.compare, image_preview::CompareMode::Swipe);
        assert!(saved.transparency_grid);
        let fresh = image_preferences(&UiSession::default());
        assert_eq!(fresh, image_preview::Preferences::default());
    }

    #[test]
    fn a_session_maps_every_stored_appearance_field() {
        let session = UiSession {
            ui_density: Some(UiDensity::Spacious.key().to_string()),
            ui_font_size_px: Some(20),
            editor_font_size_px: Some(200),
            markdown_preview_font_size_px: Some(13),
            diff_palette: Some(DiffPalette::OrangeBlue.key().to_string()),
            ..UiSession::default()
        };
        let appearance = appearance(&session);
        assert_eq!(appearance.density, UiDensity::Spacious);
        assert_eq!(appearance.diff_palette, DiffPalette::OrangeBlue);
        assert_eq!(
            (
                appearance.ui_font_size_px,
                appearance.editor_font_size_px,
                appearance.markdown_preview_font_size_px
            ),
            (20, 32, 13)
        );
        assert_eq!(
            super::appearance(&UiSession::default()),
            Appearance::from_preferences(AppearancePreferences::default())
        );
    }
}
