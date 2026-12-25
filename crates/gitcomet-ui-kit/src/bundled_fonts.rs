use gpui::{App, Result};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};

use gitcomet_fonts::UI_FALLBACK_FONTS;
pub use gitcomet_fonts::{
    BUNDLED_FONT_BYTES, FIRA_CODE_FONT_FAMILY, IBM_PLEX_SANS_FONT_FAMILY, LILEX_FONT_FAMILY,
};

const FILTERED_FONT_ALIASES: &[&str] = &[
    "Fira Code SemiBold",
    "IBM Plex Sans SmBld",
    "IBM Plex Sans SemiBold",
    "Lilex Italic",
    "Lilex SemiBold",
    "Lilex SemiBold Italic",
];

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct FontGeneration(u64);
crate::observed_global_state!(FontGeneration);

thread_local! {
    static GENERATION: Cell<FontGeneration> = const { Cell::new(FontGeneration(0)) };
    static LAYOUT_CACHES: RefCell<Vec<fn()>> = const { RefCell::new(Vec::new()) };
}

impl FontGeneration {
    pub fn current() -> Self {
        GENERATION.get()
    }
}

/// Initialize a UI-thread cache and clear it when registration changes glyphs.
/// Registering the callback here leaves unused caches unallocated.
pub fn layout_cache<T>(initial: T, clear: fn()) -> RefCell<T> {
    LAYOUT_CACHES.with_borrow_mut(|caches| caches.push(clear));
    RefCell::new(initial)
}

fn add_fonts(faces: &[&'static [u8]], cx: &mut App) -> Result<()> {
    cx.text_system()
        .add_fonts(faces.iter().map(|face| Cow::Borrowed(*face)).collect())?;
    invalidate_font_layouts(cx);
    Ok(())
}

pub(crate) fn invalidate_font_layouts(cx: &mut App) {
    let next = FontGeneration(FontGeneration::current().0.wrapping_add(1));
    GENERATION.set(next);
    LAYOUT_CACHES.with_borrow(|caches| caches.iter().for_each(|clear| clear()));
    crate::globals::set(cx, next);
}

pub fn register(cx: &mut App) -> Result<()> {
    add_fonts(&ui_font_bytes().collect::<Vec<_>>(), cx)?;
    crate::globals::set(cx, DeferredFonts(Vec::new()));
    Ok(())
}

fn ui_font_bytes() -> impl Iterator<Item = &'static [u8]> {
    BUNDLED_FONT_BYTES
        .iter()
        .copied()
        .chain(UI_FALLBACK_FONTS.iter().map(|font| font.bytes))
}

struct DeferredFonts(Vec<&'static [u8]>);
crate::global_state!(DeferredFonts);

fn first_face(ui_family: Option<&str>) -> &'static [u8] {
    use gitcomet_fonts::{
        FIRA_CODE_REGULAR_BYTES, IBM_PLEX_SANS_REGULAR_BYTES, LILEX_REGULAR_BYTES,
        NOTO_EMOJI_BYTES, NOTO_EMOJI_FONT_FAMILY,
    };
    match ui_family {
        Some(FIRA_CODE_FONT_FAMILY) => FIRA_CODE_REGULAR_BYTES,
        Some(LILEX_FONT_FAMILY) => LILEX_REGULAR_BYTES,
        Some(NOTO_EMOJI_FONT_FAMILY) => NOTO_EMOJI_BYTES,
        Some(family) => UI_FALLBACK_FONTS
            .iter()
            .find(|font| font.families.contains(&family))
            .map(|font| font.bytes)
            .unwrap_or(IBM_PLEX_SANS_REGULAR_BYTES),
        None => IBM_PLEX_SANS_REGULAR_BYTES,
    }
}

pub fn register_ui_face(ui_family: Option<&str>, cx: &mut App) -> Result<()> {
    if cx.try_global::<DeferredFonts>().is_some() {
        return Ok(());
    }
    let first = first_face(ui_family);
    let result = add_fonts(&[first], cx);
    let remaining = ui_font_bytes()
        .filter(|face| result.is_err() || *face != first)
        .collect();
    crate::globals::set(cx, DeferredFonts(remaining));
    result
}

pub fn has_deferred_fonts(cx: &App) -> bool {
    cx.try_global::<DeferredFonts>()
        .is_some_and(|pending| !pending.0.is_empty())
}

pub fn register_after_first_frame(cx: &mut App) -> Result<()> {
    register_deferred(cx, add_fonts)
}

fn register_deferred(
    cx: &mut App,
    add_fonts: impl FnOnce(&[&'static [u8]], &mut App) -> Result<()>,
) -> Result<()> {
    let Some(pending) = cx.try_global::<DeferredFonts>() else {
        return Ok(());
    };
    if pending.0.is_empty() {
        return Ok(());
    }
    let _stage = gitcomet_base::startup_trace::span("register_deferred_fonts");
    let faces = pending.0.clone();
    add_fonts(&faces, cx)?;
    crate::globals::update::<DeferredFonts, _>(cx, |fonts| fonts.0.clear());
    cx.refresh_windows();
    Ok(())
}

pub fn load_into_fontdb(db: &mut fontdb::Database) {
    for bytes in BUNDLED_FONT_BYTES {
        db.load_font_source(fontdb::Source::Binary(std::sync::Arc::new(*bytes)));
    }
}

pub fn should_skip_font_option_alias(font_family: &str) -> bool {
    FILTERED_FONT_ALIASES.contains(&font_family)
}

/// The monospace family UI text uses (paths, hashes, shortcuts).
pub const UI_MONOSPACE_FONT_FAMILY: &str = LILEX_FONT_FAMILY;

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn bundled_weights_and_italics_resolve_to_distinct_fonts(cx: &mut gpui::TestAppContext) {
        use gpui::{FontStyle, FontWeight};

        crate::test_support::use_real_text_backend_with_startup_font(cx);
        cx.update(|app| {
            register_after_first_frame(app).unwrap();
            let mut resolved = std::collections::HashMap::new();
            // Fira Code has no italics, and GPUI does not slant the upright
            // face on Linux.
            let both = [FontStyle::Normal, FontStyle::Italic].as_slice();
            for (family, styles) in [
                (LILEX_FONT_FAMILY, both),
                (IBM_PLEX_SANS_FONT_FAMILY, both),
                (FIRA_CODE_FONT_FAMILY, &[FontStyle::Normal]),
            ] {
                for weight in [FontWeight::NORMAL, FontWeight::SEMIBOLD, FontWeight::BOLD] {
                    for &style in styles {
                        let font = gpui::Font {
                            weight,
                            style,
                            ..gpui::font(family)
                        };
                        let id = app.text_system().resolve_font(&font);
                        let requested = (family, weight, style);
                        if let Some(other) = resolved.insert(id, requested) {
                            panic!("{requested:?} resolved to the same font as {other:?}");
                        }
                    }
                }
            }
        });
    }

    #[gpui::test]
    fn the_first_window_defers_other_faces_and_later_windows_use_the_registered_fonts(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            register_ui_face(Some("Fira Code"), cx).unwrap();
            let pending = &cx
                .try_global::<DeferredFonts>()
                .expect("DeferredFonts global")
                .0;
            assert_eq!(pending.len(), ui_font_bytes().count() - 1);
            assert!(
                pending
                    .iter()
                    .all(|face| *face != first_face(Some("Fira Code")))
            );
            register_ui_face(Some("Lilex"), cx).unwrap();
            assert_eq!(
                cx.try_global::<DeferredFonts>()
                    .expect("DeferredFonts global")
                    .0
                    .len(),
                ui_font_bytes().count() - 1
            );
            register_after_first_frame(cx).unwrap();
            assert!(!has_deferred_fonts(cx));
            register_ui_face(None, cx).unwrap();
            assert!(!has_deferred_fonts(cx));
        });
    }

    #[gpui::test]
    fn failed_registration_retains_pending_faces_and_only_success_invalidates_layouts(
        cx: &mut gpui::TestAppContext,
    ) {
        crate::test_support::use_real_text_backend_with_startup_font(cx);
        cx.update(|cx| {
            let first = FontGeneration::current();
            let pending = [gitcomet_fonts::LILEX_REGULAR_BYTES];
            crate::globals::set(cx, DeferredFonts(pending.to_vec()));
            // Not every text system reports a font it cannot read.
            let refuse =
                |_: &[&[u8]], _: &mut App| Err(std::io::Error::other("unreadable font").into());
            register_deferred(cx, refuse).unwrap_err();
            assert_eq!(
                cx.try_global::<DeferredFonts>()
                    .expect("DeferredFonts global")
                    .0,
                pending
            );
            assert_eq!(FontGeneration::current(), first);
            register_after_first_frame(cx).unwrap();
            let registered = FontGeneration::current();
            assert_ne!(registered, first);
            assert!(!has_deferred_fonts(cx));
            register_after_first_frame(cx).unwrap();
            assert_eq!(FontGeneration::current(), registered);
        });
    }

    #[gpui::test]
    fn a_startup_workflow_registers_its_fonts_before_main_window_creation(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            register(cx).unwrap();
            register_ui_face(None, cx).unwrap();
            assert!(!has_deferred_fonts(cx));
        });
    }

    #[test]
    fn the_selected_regular_face_is_available_before_the_remaining_fonts() {
        use gitcomet_fonts::{
            FIRA_CODE_REGULAR_BYTES, IBM_PLEX_SANS_REGULAR_BYTES, LILEX_REGULAR_BYTES,
            NOTO_EMOJI_BYTES,
        };
        for (selection, expected) in [
            (None, IBM_PLEX_SANS_REGULAR_BYTES),
            (Some("IBM Plex Sans"), IBM_PLEX_SANS_REGULAR_BYTES),
            (Some("Fira Code"), FIRA_CODE_REGULAR_BYTES),
            (Some("Lilex"), LILEX_REGULAR_BYTES),
            (Some("Noto Emoji"), NOTO_EMOJI_BYTES),
            (Some("system font"), IBM_PLEX_SANS_REGULAR_BYTES),
        ] {
            let face = first_face(selection);
            assert!(face == expected);
            assert_eq!(
                BUNDLED_FONT_BYTES
                    .iter()
                    .filter(|bytes| **bytes == face)
                    .count(),
                1
            );
        }
    }
}
