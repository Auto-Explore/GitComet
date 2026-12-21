mod cjk;

use crate::bundled_fonts;
use gitcomet_fonts::{IBM_PLEX_MATH, IBM_PLEX_SANS_ARABIC, ui_fallback_families};
use gpui::{App, FontFallbacks, FontFeatures, TextSystem, Window};
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, LazyLock, OnceLock};

pub const UI_SYSTEM_FONT_FAMILY: &str = ".SystemUIFont";
pub const DEFAULT_UI_FONT_FAMILY: &str = bundled_fonts::IBM_PLEX_SANS_FONT_FAMILY;
pub const EDITOR_MONOSPACE_FONT_FAMILY: &str = bundled_fonts::LILEX_FONT_FAMILY;
pub const DEFAULT_USE_FONT_LIGATURES: bool = false;

const LEGACY_EDITOR_MONOSPACE_FONT_FAMILY: &str = "monospace";

static FONT_OPTION_CATALOG: OnceLock<FontOptionCatalog> = OnceLock::new();
static SYSTEM_FONT_CATALOG: OnceLock<SystemFontCatalog> = OnceLock::new();
static DEFAULT_FONT_FALLBACKS: LazyLock<FontFallbacks> = LazyLock::new(|| {
    FontFallbacks::from_fonts(
        [IBM_PLEX_SANS_ARABIC, IBM_PLEX_MATH, cjk::preferred_family()]
            .map(str::to_owned)
            .into(),
    )
});

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
const SYSTEM_UI_FONT_CANDIDATES: &[&str] = &[
    "Noto Sans",
    "Cantarell",
    "Ubuntu",
    "Droid Sans",
    "Liberation Sans",
    "DejaVu Sans",
    "Arial",
    "Helvetica",
    "Source Han Sans SC",
    "Source Han Sans CN",
    "Source Han Sans",
    "Source Han Sans TC",
    "Source Han Sans TW",
    "Source Han Sans J",
    "Source Han Sans JP",
    "Source Han Sans K",
    "Source Han Sans KR",
    "UnDotum",
    "FBaekmuk Gulim",
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppFontPreferences {
    pub ui_font_family: String,
    pub editor_font_family: String,
    pub use_font_ligatures: bool,
    custom_fallback_families: Arc<[String]>,
    effective_fallbacks: FontFallbacks,
    initialized: bool,
}
crate::global_state!(AppFontPreferences);

impl Default for AppFontPreferences {
    fn default() -> Self {
        Self {
            ui_font_family: DEFAULT_UI_FONT_FAMILY.to_string(),
            editor_font_family: EDITOR_MONOSPACE_FONT_FAMILY.to_string(),
            use_font_ligatures: DEFAULT_USE_FONT_LIGATURES,
            custom_fallback_families: Arc::from([]),
            effective_fallbacks: DEFAULT_FONT_FALLBACKS.clone(),
            initialized: false,
        }
    }
}

impl AppFontPreferences {
    pub fn fallback_families(&self) -> &[String] {
        &self.custom_fallback_families
    }

    fn with_fallback_families(mut self, names: &[String]) -> Self {
        let mut seen = HashSet::new();
        let custom = names
            .iter()
            .map(|name| name.trim())
            .filter(|name| !name.is_empty() && *name != UI_SYSTEM_FONT_FAMILY)
            .filter(|name| seen.insert(name.to_ascii_lowercase()))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        self.effective_fallbacks = if custom.is_empty() {
            DEFAULT_FONT_FALLBACKS.clone()
        } else {
            FontFallbacks::from_fonts(
                custom
                    .iter()
                    .cloned()
                    .chain(
                        DEFAULT_FONT_FALLBACKS
                            .fallback_list()
                            .iter()
                            .filter(|name| seen.insert(name.to_ascii_lowercase()))
                            .cloned(),
                    )
                    .collect(),
            )
        };
        self.custom_fallback_families = custom.into();
        self
    }
}

#[derive(Clone, Debug)]
struct FontOptionCatalog {
    ui_options: Arc<[String]>,
    editor_options: Arc<[String]>,
}

#[derive(Clone, Debug)]
struct SystemFontCatalog {
    all_families: Arc<[String]>,
    resolved_system_ui_family: String,
}

pub fn display_label(font_family: &str) -> String {
    match font_family {
        UI_SYSTEM_FONT_FAMILY => "System Default".to_string(),
        _ => font_family.to_string(),
    }
}

pub fn ui_font_options(window: &Window) -> Arc<[String]> {
    Arc::clone(&font_option_catalog(window).ui_options)
}

pub fn editor_font_options(window: &Window) -> Arc<[String]> {
    Arc::clone(&font_option_catalog(window).editor_options)
}

pub fn fallback_font_options(window: &Window) -> Arc<[String]> {
    Arc::clone(&system_font_catalog(window.text_system()).all_families)
}

pub fn current_fallbacks(cx: &App) -> FontFallbacks {
    cx.try_read_global::<AppFontPreferences>().map_or_else(
        || DEFAULT_FONT_FALLBACKS.clone(),
        |prefs| prefs.effective_fallbacks.clone(),
    )
}

pub fn applied_ui_font_family(selection: &str, cx: &App) -> String {
    applied_font_family(selection, || {
        &system_font_catalog(cx.text_system()).resolved_system_ui_family
    })
}

pub fn applied_editor_font_family(selection: &str, cx: &App) -> String {
    applied_font_family(selection, || {
        &system_font_catalog(cx.text_system()).resolved_system_ui_family
    })
}

fn applied_font_family(selection: &str, system_family: impl FnOnce() -> &'static str) -> String {
    // A concrete family needs no system-font discovery. In particular, the
    // default bundled fonts must not scan every installed font on the UI thread.
    if should_resolve_system_ui_font(selection) {
        resolve_applied_font_family(selection, system_family())
    } else {
        selection.to_string()
    }
}

fn normalize_ui_font_family(candidate: Option<&str>, options: &[String]) -> String {
    normalize_font_family(candidate, options).unwrap_or_else(|| DEFAULT_UI_FONT_FAMILY.to_string())
}

fn normalize_editor_font_family(candidate: Option<&str>, options: &[String]) -> String {
    normalize_font_family(
        candidate.filter(|candidate| *candidate != LEGACY_EDITOR_MONOSPACE_FONT_FAMILY),
        options,
    )
    .unwrap_or_else(|| EDITOR_MONOSPACE_FONT_FAMILY.to_string())
}

pub fn applied_font_features(use_font_ligatures: bool) -> FontFeatures {
    if use_font_ligatures {
        FontFeatures::default()
    } else {
        FontFeatures::disable_ligatures()
    }
}

pub fn current(cx: &App) -> AppFontPreferences {
    cx.try_read_global::<AppFontPreferences>()
        .cloned()
        .unwrap_or_default()
}

pub fn current_editor_font_family(cx: &mut App) -> String {
    let selection = current(cx).editor_font_family;
    applied_editor_font_family(&selection, cx)
}

/// The UI font as chosen now, for a control that measures its own labels.
pub fn current_ui_font(cx: &mut App) -> gpui::Font {
    let preferences = current(cx);
    gpui::Font {
        family: applied_ui_font_family(&preferences.ui_font_family, cx).into(),
        features: applied_font_features(preferences.use_font_ligatures),
        fallbacks: Some(preferences.effective_fallbacks),
        ..Default::default()
    }
}

/// Stored font choices, as a settings store keeps them.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct StoredFontPreferences<'a> {
    pub ui_font_family: Option<&'a str>,
    pub editor_font_family: Option<&'a str>,
    pub fallback_families: &'a [String],
    pub use_font_ligatures: Option<bool>,
}

/// The live fonts resolved for `window`, initialized once from `stored`.
pub fn current_or_initialize(
    window: &Window,
    stored: StoredFontPreferences<'_>,
    cx: &mut App,
) -> AppFontPreferences {
    let current = current(cx);
    let next = if current.initialized {
        let resolved = resolve_for_window(
            window,
            Some(current.ui_font_family.as_str()),
            Some(current.editor_font_family.as_str()),
            Some(current.use_font_ligatures),
        );
        AppFontPreferences {
            custom_fallback_families: current.custom_fallback_families,
            effective_fallbacks: current.effective_fallbacks,
            ..resolved
        }
    } else {
        resolve_for_window(
            window,
            stored.ui_font_family,
            stored.editor_font_family,
            stored.use_font_ligatures,
        )
        .with_fallback_families(stored.fallback_families)
    };
    crate::globals::set(cx, next.clone());
    next
}

pub fn set_current(
    cx: &mut App,
    ui_font_family: String,
    editor_font_family: String,
    use_font_ligatures: bool,
) -> AppFontPreferences {
    let (ui_font_family, editor_font_family) = if let Some(catalog) = FONT_OPTION_CATALOG.get() {
        (
            normalize_ui_font_family(Some(ui_font_family.as_str()), &catalog.ui_options),
            normalize_editor_font_family(
                Some(editor_font_family.as_str()),
                &catalog.editor_options,
            ),
        )
    } else {
        (ui_font_family, editor_font_family)
    };
    let next = AppFontPreferences {
        ui_font_family,
        editor_font_family,
        use_font_ligatures,
        initialized: true,
        ..current(cx)
    };
    crate::globals::set(cx, next.clone());
    next
}

pub fn set_fallback_families(cx: &mut App, families: &[String]) -> AppFontPreferences {
    let previous = current(cx);
    let next = previous.clone().with_fallback_families(families);
    if next != previous {
        crate::globals::set(cx, next.clone());
        if next.effective_fallbacks != previous.effective_fallbacks {
            bundled_fonts::invalidate_font_layouts(cx);
        }
        cx.refresh_windows();
    }
    next
}

fn build_font_options(window: &Window, specials: &[&str]) -> Vec<String> {
    build_font_options_from_names(
        system_font_catalog(window.text_system())
            .all_families
            .as_ref(),
        specials,
    )
}

fn system_font_catalog(text_system: &TextSystem) -> &'static SystemFontCatalog {
    SYSTEM_FONT_CATALOG.get_or_init(|| collect_system_font_catalog(text_system))
}

fn collect_system_font_catalog(text_system: &TextSystem) -> SystemFontCatalog {
    let _stage = gitcomet_base::startup_trace::span("system_font_catalog");
    use gitcomet_fonts::{
        FIRA_CODE_FONT_FAMILY, IBM_PLEX_SANS_FONT_FAMILY, LILEX_FONT_FAMILY, NOTO_EMOJI_FONT_FAMILY,
    };
    let bundled = [
        FIRA_CODE_FONT_FAMILY,
        IBM_PLEX_SANS_FONT_FAMILY,
        LILEX_FONT_FAMILY,
        NOTO_EMOJI_FONT_FAMILY,
    ];
    let all_families = normalize_font_names(
        text_system
            .all_font_names()
            .into_iter()
            .chain(bundled.map(str::to_owned))
            .chain(ui_fallback_families().map(str::to_owned)),
    );
    let resolved_system_ui_family = resolved_system_ui_font_family(&all_families);

    SystemFontCatalog {
        all_families: all_families.into(),
        resolved_system_ui_family,
    }
}

fn normalize_font_names(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut names_by_key = BTreeMap::new();
    for name in names {
        let trimmed = name.trim();
        if trimmed.is_empty() || is_special_font_family(trimmed) {
            continue;
        }
        if bundled_fonts::should_skip_font_option_alias(trimmed) {
            continue;
        }

        names_by_key
            .entry(trimmed.to_ascii_lowercase())
            .or_insert_with(|| trimmed.to_string());
    }

    names_by_key.into_values().collect()
}

fn build_font_options_from_names(names: &[String], specials: &[&str]) -> Vec<String> {
    let mut options = Vec::with_capacity(specials.len() + names.len());
    options.extend(specials.iter().map(|font| (*font).to_string()));
    options.extend(
        names
            .iter()
            .filter(|name| !specials.contains(&name.as_str()))
            .cloned(),
    );
    options
}

fn normalize_font_family(candidate: Option<&str>, options: &[String]) -> Option<String> {
    candidate
        .filter(|candidate| options.iter().any(|option| option == candidate))
        .map(ToOwned::to_owned)
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn first_matching_font_family(options: &[String], candidates: &[&str]) -> Option<String> {
    candidates.iter().find_map(|candidate| {
        options
            .iter()
            .find(|option| option.as_str() == *candidate)
            .cloned()
    })
}

fn resolve_applied_font_family(selection: &str, resolved_system_ui_family: &str) -> String {
    if should_resolve_system_ui_font(selection) {
        resolved_system_ui_family.to_string()
    } else {
        selection.to_string()
    }
}

fn resolved_system_ui_font_family(_options: &[String]) -> String {
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    {
        first_matching_font_family(_options, SYSTEM_UI_FONT_CANDIDATES)
            .or_else(|| first_installed_non_bundled_font_family(_options))
            .unwrap_or_else(|| DEFAULT_UI_FONT_FAMILY.to_string())
    }

    #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
    {
        UI_SYSTEM_FONT_FAMILY.to_string()
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn first_installed_non_bundled_font_family(options: &[String]) -> Option<String> {
    options
        .iter()
        .find(|option| !is_special_font_family(option) && !is_bundled_font_family(option))
        .cloned()
}

fn is_special_font_family(font_family: &str) -> bool {
    font_family == UI_SYSTEM_FONT_FAMILY
}

fn is_bundled_font_family(font_family: &str) -> bool {
    matches!(
        font_family,
        bundled_fonts::FIRA_CODE_FONT_FAMILY
            | bundled_fonts::IBM_PLEX_SANS_FONT_FAMILY
            | bundled_fonts::LILEX_FONT_FAMILY
    ) || ui_fallback_families().any(|family| family == font_family)
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn should_resolve_system_ui_font(selection: &str) -> bool {
    selection == UI_SYSTEM_FONT_FAMILY
}

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
fn should_resolve_system_ui_font(_selection: &str) -> bool {
    false
}

fn resolve_for_window(
    window: &Window,
    ui_font_family: Option<&str>,
    editor_font_family: Option<&str>,
    use_font_ligatures: Option<bool>,
) -> AppFontPreferences {
    resolve_with_catalog(
        ui_font_family,
        editor_font_family,
        use_font_ligatures,
        || font_option_catalog(window),
    )
}

fn resolve_with_catalog(
    ui_font_family: Option<&str>,
    editor_font_family: Option<&str>,
    use_font_ligatures: Option<bool>,
    catalog: impl FnOnce() -> &'static FontOptionCatalog,
) -> AppFontPreferences {
    // Bundled families are always available to select. Native system-font
    // aliases are also always valid and need no installed-font catalog. Linux
    // resolves that alias to a concrete installed family, so keeps its catalog.
    let ui = ui_font_family.unwrap_or(DEFAULT_UI_FONT_FAMILY);
    let editor = editor_font_family
        .filter(|family| *family != LEGACY_EDITOR_MONOSPACE_FONT_FAMILY)
        .unwrap_or(EDITOR_MONOSPACE_FONT_FAMILY);
    let known_family = |family: &str| {
        is_bundled_font_family(family)
            || (family == UI_SYSTEM_FONT_FAMILY && !should_resolve_system_ui_font(family))
    };
    if known_family(ui) && known_family(editor) {
        return AppFontPreferences {
            ui_font_family: ui.to_string(),
            editor_font_family: editor.to_string(),
            use_font_ligatures: use_font_ligatures.unwrap_or(DEFAULT_USE_FONT_LIGATURES),
            initialized: true,
            ..Default::default()
        };
    }
    let catalog = catalog();
    AppFontPreferences {
        ui_font_family: normalize_ui_font_family(ui_font_family, &catalog.ui_options),
        editor_font_family: normalize_editor_font_family(
            editor_font_family,
            &catalog.editor_options,
        ),
        use_font_ligatures: use_font_ligatures.unwrap_or(DEFAULT_USE_FONT_LIGATURES),
        initialized: true,
        ..Default::default()
    }
}

fn font_option_catalog(window: &Window) -> &'static FontOptionCatalog {
    FONT_OPTION_CATALOG.get_or_init(|| FontOptionCatalog {
        ui_options: build_font_options(window, &[UI_SYSTEM_FONT_FAMILY, DEFAULT_UI_FONT_FAMILY])
            .into(),
        editor_options: build_font_options(
            window,
            &[EDITOR_MONOSPACE_FONT_FAMILY, UI_SYSTEM_FONT_FAMILY],
        )
        .into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn custom_fallback_order_changes_painted_font_but_keeps_primary(cx: &mut gpui::TestAppContext) {
        crate::test_support::use_real_text_backend_with_startup_font(cx);
        cx.update(|app| bundled_fonts::register_after_first_frame(app).unwrap());
        let (_, cx) = cx.add_window_view(|_, _| gpui::Empty);
        cx.update(|window, app| {
            let missing = "Uninstalled Test Font".to_string();
            let systems = window.text_system();
            let plex = systems.resolve_font(&gpui::font("IBM Plex Sans"));
            for (first, second, text) in [
                ("Fira Code", "Lilex", "A\u{e0b0}"),
                ("Lilex", "Fira Code", "A\u{e0b0}"),
                ("Noto Sans CJK SC", "Noto Sans CJK JP", "A骨"),
                ("Noto Sans CJK JP", "Noto Sans CJK SC", "A骨"),
            ] {
                let expected = systems.resolve_font(&gpui::font(first));
                let before = bundled_fonts::FontGeneration::current();
                let prefs =
                    set_fallback_families(app, &[missing.clone(), first.into(), second.into()]);
                assert_eq!(prefs.fallback_families(), [missing.as_str(), first, second]);
                assert_ne!(before, bundled_fonts::FontGeneration::current());
                let run = gpui::TextRun {
                    len: text.len(),
                    font: current_ui_font(app),
                    ..Default::default()
                };
                let shaped = systems.shape_line(text.into(), gpui::px(14.), &[run]);
                let families: Vec<_> = shaped
                    .paint_fragments
                    .iter()
                    .map(|run| run.font_id)
                    .collect();
                assert_eq!(families, [plex, expected]);
                assert_ne!(shaped.paint_fragments[1].glyphs[0].id, gpui::GlyphId(0));
            }
        });
    }

    #[gpui::test]
    fn bundled_fallbacks_shape_a_mixed_author_name_without_system_fonts(
        cx: &mut gpui::TestAppContext,
    ) {
        crate::test_support::use_real_text_backend_with_startup_font(cx);
        cx.update(|app| bundled_fonts::register_after_first_frame(app).unwrap());
        let (_, cx) = cx.add_window_view(|_, _| gpui::Empty);
        cx.update(|window, app| {
            for weight in [gpui::FontWeight::NORMAL, gpui::FontWeight::SEMIBOLD] {
                let mut font = current_ui_font(app);
                font.weight = weight;
                let text = "Alex Ирина علي مُحَمَّد 𝑷𝒉𝒊𝒍𝒐𝒄𝒂𝒍𝒚𝒔𝒕";
                let run = gpui::TextRun {
                    len: text.len(),
                    font,
                    ..Default::default()
                };
                let shaped = window
                    .text_system()
                    .shape_line(text.into(), gpui::px(14.), &[run]);
                assert!(shaped.paint_fragments.len() >= 3);
                for glyph in shaped
                    .paint_fragments
                    .iter()
                    .flat_map(|run| run.glyphs.iter())
                {
                    assert_ne!(glyph.id, gpui::GlyphId(0), "missing glyph in {text}");
                }
            }
        });
    }

    #[gpui::test]
    fn bundled_fallbacks_render_cjk_names_diffs_and_avatar_without_system_fonts(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::components::{author_initials, fit_author_initials};
        use gpui::{FontWeight, GlyphId, TextStyle, px, size};

        crate::test_support::use_real_text_backend_with_startup_font(cx);
        cx.update(|app| bundled_fonts::register_after_first_frame(app).unwrap());
        let (_, cx) = cx.add_window_view(|_, _| gpui::Empty);
        cx.update(|window, app| {
            let style = TextStyle {
                font_family: DEFAULT_UI_FONT_FAMILY.into(),
                font_fallbacks: Some(current_fallbacks(app)),
                ..Default::default()
            };
            let check_glyphs = |style: &TextStyle, name: &'static str| {
                let shaped = window.text_system().shape_line(
                    name.into(),
                    px(14.0),
                    &[style.to_run(name.len())],
                );
                let glyphs: Vec<_> = shaped
                    .paint_fragments
                    .iter()
                    .flat_map(|run| run.glyphs.iter().map(|glyph| glyph.id))
                    .collect();
                assert_eq!(glyphs.len(), name.chars().count(), "glyph count for {name}");
                assert!(!glyphs.contains(&GlyphId(0)), "missing glyph in {name}");
            };
            for name in [
                "张小白",
                "陳曉琳",
                "山田さくら",
                "김민준",
                "中文说明.txt",
                "日本語の文章.txt",
            ] {
                check_glyphs(&style, name);
            }
            let editor = TextStyle {
                font_family: current_editor_font_family(app).into(),
                ..style.clone()
            };
            check_glyphs(&editor, "这是简体中文测试。日本語の変更です。");
            let initials = author_initials("张小白").into();
            let extent = px(16.0) * std::f32::consts::FRAC_1_SQRT_2;
            let avatar = fit_author_initials(
                &initials,
                px(7.5),
                size(extent, extent),
                &TextStyle {
                    font_weight: FontWeight::SEMIBOLD,
                    ..style
                },
                window,
            );
            assert_eq!(avatar.text.as_ref(), "张小");
        });
    }

    #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
    #[test]
    fn native_system_font_startup_does_not_enumerate_installed_fonts() {
        for (ui, editor) in [
            (Some(UI_SYSTEM_FONT_FAMILY), None),
            (None, Some(UI_SYSTEM_FONT_FAMILY)),
            (Some(UI_SYSTEM_FONT_FAMILY), Some(UI_SYSTEM_FONT_FAMILY)),
        ] {
            let resolved = resolve_with_catalog(ui, editor, Some(true), || {
                panic!("the native system alias is always an available selection")
            });
            assert_eq!(
                resolved.ui_font_family,
                ui.unwrap_or(DEFAULT_UI_FONT_FAMILY)
            );
            assert_eq!(
                resolved.editor_font_family,
                editor.unwrap_or(EDITOR_MONOSPACE_FONT_FAMILY)
            );
            assert!(resolved.use_font_ligatures);
            for family in [&resolved.ui_font_family, &resolved.editor_font_family] {
                assert_eq!(
                    applied_font_family(family, || panic!("native aliases need no catalog")),
                    *family
                );
            }
        }
    }

    #[test]
    fn bundled_font_startup_and_application_do_not_enumerate_system_fonts() {
        for (ui, editor) in [
            (None, None),
            (
                Some(DEFAULT_UI_FONT_FAMILY),
                Some(EDITOR_MONOSPACE_FONT_FAMILY),
            ),
            (None, Some(LEGACY_EDITOR_MONOSPACE_FONT_FAMILY)),
            (
                Some(bundled_fonts::FIRA_CODE_FONT_FAMILY),
                Some(bundled_fonts::IBM_PLEX_SANS_FONT_FAMILY),
            ),
        ] {
            let resolved = resolve_with_catalog(ui, editor, Some(true), || {
                panic!("bundled fonts must not enumerate installed fonts")
            });
            assert_eq!(
                resolved.ui_font_family,
                ui.unwrap_or(DEFAULT_UI_FONT_FAMILY)
            );
            assert_eq!(
                resolved.editor_font_family,
                editor
                    .filter(|font| *font != LEGACY_EDITOR_MONOSPACE_FONT_FAMILY)
                    .unwrap_or(EDITOR_MONOSPACE_FONT_FAMILY)
            );
            assert!(resolved.use_font_ligatures);
            for family in [&resolved.ui_font_family, &resolved.editor_font_family] {
                assert_eq!(
                    applied_font_family(family, || panic!("concrete family needs no catalog")),
                    *family
                );
            }
        }
    }

    #[test]
    fn display_label_maps_special_font_families() {
        assert_eq!(display_label(UI_SYSTEM_FONT_FAMILY), "System Default");
        assert_eq!(
            display_label(DEFAULT_UI_FONT_FAMILY),
            DEFAULT_UI_FONT_FAMILY
        );
        assert_eq!(
            display_label(EDITOR_MONOSPACE_FONT_FAMILY),
            EDITOR_MONOSPACE_FONT_FAMILY
        );
        assert_eq!(display_label("JetBrains Mono"), "JetBrains Mono");
    }

    #[test]
    fn normalize_ui_font_family_keeps_listed_choices_else_the_bundled_default() {
        let options = vec![
            UI_SYSTEM_FONT_FAMILY.to_string(),
            DEFAULT_UI_FONT_FAMILY.to_string(),
            "JetBrains Mono".to_string(),
        ];

        assert_eq!(
            normalize_ui_font_family(Some("JetBrains Mono"), &options),
            "JetBrains Mono".to_string()
        );
        assert_eq!(
            normalize_ui_font_family(Some("Missing Font"), &options),
            DEFAULT_UI_FONT_FAMILY.to_string()
        );
        assert_eq!(
            normalize_ui_font_family(None, &options),
            DEFAULT_UI_FONT_FAMILY.to_string()
        );
        assert_eq!(
            normalize_ui_font_family(Some(UI_SYSTEM_FONT_FAMILY), &options),
            UI_SYSTEM_FONT_FAMILY.to_string()
        );
    }

    #[test]
    fn normalize_editor_font_family_migrates_legacy_monospace_alias_to_real_font() {
        let options = vec![
            UI_SYSTEM_FONT_FAMILY.to_string(),
            EDITOR_MONOSPACE_FONT_FAMILY.to_string(),
            "JetBrains Mono".to_string(),
        ];

        assert_eq!(
            normalize_editor_font_family(Some(LEGACY_EDITOR_MONOSPACE_FONT_FAMILY), &options),
            EDITOR_MONOSPACE_FONT_FAMILY.to_string()
        );
    }

    #[test]
    fn normalize_editor_font_family_preserves_explicit_selection() {
        let options = vec![
            UI_SYSTEM_FONT_FAMILY.to_string(),
            EDITOR_MONOSPACE_FONT_FAMILY.to_string(),
            "JetBrains Mono".to_string(),
        ];

        assert_eq!(
            normalize_editor_font_family(Some("JetBrains Mono"), &options),
            "JetBrains Mono".to_string()
        );
        assert_eq!(
            normalize_editor_font_family(Some(UI_SYSTEM_FONT_FAMILY), &options),
            UI_SYSTEM_FONT_FAMILY.to_string()
        );
        assert_eq!(
            normalize_editor_font_family(Some("Missing Font"), &options),
            EDITOR_MONOSPACE_FONT_FAMILY.to_string()
        );
        assert_eq!(
            normalize_editor_font_family(None, &options),
            EDITOR_MONOSPACE_FONT_FAMILY.to_string()
        );
    }

    #[test]
    fn normalize_font_names_keeps_only_unique_non_empty_system_families() {
        let names = normalize_font_names([
            "  ".to_string(),
            "Fira Code SemiBold".to_string(),
            "Fira Code".to_string(),
            "IBM Plex Sans SmBld".to_string(),
            "IBM Plex Sans".to_string(),
            "JetBrains Mono".to_string(),
            "jetbrains mono".to_string(),
            "Lilex SemiBold".to_string(),
            "Lilex Italic".to_string(),
            "Lilex".to_string(),
            " Inter ".to_string(),
            "Inter".to_string(),
        ]);

        assert_eq!(
            names,
            vec![
                "Fira Code".to_string(),
                "IBM Plex Sans".to_string(),
                "Inter".to_string(),
                "JetBrains Mono".to_string(),
                "Lilex".to_string(),
            ]
        );
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    #[test]
    fn resolved_system_ui_font_family_prefers_real_linux_ui_fonts() {
        let options = vec![
            bundled_fonts::IBM_PLEX_SANS_FONT_FAMILY.to_string(),
            "Noto Sans".to_string(),
            bundled_fonts::LILEX_FONT_FAMILY.to_string(),
        ];

        assert_eq!(
            resolved_system_ui_font_family(&options),
            "Noto Sans".to_string()
        );
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    #[test]
    fn resolved_system_ui_font_family_skips_bundled_fonts_when_falling_back() {
        let options = vec![
            bundled_fonts::FIRA_CODE_FONT_FAMILY.to_string(),
            bundled_fonts::IBM_PLEX_SANS_FONT_FAMILY.to_string(),
            bundled_fonts::LILEX_FONT_FAMILY.to_string(),
            "Inter".to_string(),
        ];

        assert_eq!(
            resolved_system_ui_font_family(&options),
            "Inter".to_string()
        );
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    #[test]
    fn applied_ui_font_family_maps_system_token_to_resolved_linux_font() {
        assert_eq!(
            resolve_applied_font_family(UI_SYSTEM_FONT_FAMILY, "Noto Sans"),
            "Noto Sans".to_string()
        );
        assert_eq!(
            resolve_applied_font_family("IBM Plex Sans", "Noto Sans"),
            "IBM Plex Sans".to_string()
        );
    }

    #[test]
    fn applied_font_features_disables_ligatures_by_default() {
        assert_eq!(
            applied_font_features(DEFAULT_USE_FONT_LIGATURES),
            FontFeatures::disable_ligatures()
        );
        assert_eq!(applied_font_features(true), FontFeatures::default());
    }
}
