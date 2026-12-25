//! GitComet's GPUI foundations, reusable without the GitComet application:
//! the runtime policy, appearance and UI scale, themes, fonts, interaction
//! primitives, text inputs, tooltips, icons, and components.
//!
//! The kit knows nothing about repositories, sessions, or the application
//! window. Hosts pass stored preferences in, install a [`ui_runtime`] policy
//! at launch, and supply any product artwork.

// Every type a public signature exposes must be nameable by a consumer.
#![warn(unnameable_types)]

/// Text foundations shared with syntax highlighting; kept at the kit's paths.
pub use gitcomet_text::{rope, text_model};

/// The GPUI this kit is built against; use it instead of a separate `gpui`
/// dependency so versions cannot drift.
pub use gpui;

/// The exact GPUI revision used by this kit and its host. It lives in its own
/// file so editing the workspace manifest does not rebuild the kit.
pub const GPUI_REVISION: &str = include_str!("../gpui-revision").trim_ascii();

pub mod appearance;
pub mod assets;
pub mod bundled_fonts;
pub mod click;
pub mod clipboard;
pub mod components;
pub mod drag_autoscroll;
pub mod file_icons;
pub mod flow_uniform_list;
pub mod focus_order;
pub mod font_preferences;
pub mod globals;
pub mod hold;
pub mod icons;
pub mod interaction;
pub mod interaction_paint;
pub mod linux_gui_env;
pub mod menu;
pub mod menu_placement;
mod minimap;
pub mod paint_hook;
pub mod press_gesture;
mod scrollbar;
pub mod search_keys;
pub mod syntax_style;
mod text_input;
pub mod text_layout;
pub mod text_runs;
pub mod text_selection;
pub mod text_selection_owner;
pub mod text_truncation;
pub mod theme;
mod thread_cpu;
pub mod tooltip;
pub mod tooltip_host;
pub mod ui_probe;
pub mod ui_runtime;
pub mod ui_scale;
pub mod variable_height_list;
pub mod window_chrome;
pub mod window_focus;
pub mod zoom_wheel;

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

pub use minimap::{MINIMAP_COLUMN_WIDTH_PX, MinimapBandColor, MinimapColumn};
pub use scrollbar::{
    MinimapEvent, SCROLLBAR_GUTTER_PX, Scrollbar, ScrollbarAxis, ScrollbarDriver, ScrollbarMarker,
    ScrollbarMarkerKind, ScrollbarMinimap,
};
#[cfg(feature = "benchmarks")]
pub use scrollbar::{ThumbMetrics, compute_click_offset, thumb_metrics};
pub use text_input::utf8_edit_delta_between_texts;
pub use text_input::{
    Backspace, Copy, Cut, Delete, DeleteToLineEnd, DeleteToLineStart, DeleteWordLeft,
    DeleteWordRight, DocumentEnd, DocumentHome, Down, End, Enter, HighlightProvider,
    HighlightProviderResult, Home, Left, LineGeometry, PageDown, PageUp, Paste, PreparedText, Redo,
    Right, RowGap, SelectAll, SelectDown, SelectEnd, SelectHome, SelectLeft, SelectPageDown,
    SelectPageUp, SelectRight, SelectUp, SelectWordLeft, SelectWordRight, ShiftEnter, TextInput,
    TextInputChanged, TextInputChrome, TextInputFont, TextInputOptions, TextInputTab, Undo,
    UndoCompanion, Up, WordLeft, WordRight, WrapProjection,
};
#[cfg(feature = "benchmarks")]
pub use text_input::{
    benchmark_text_input_runs_legacy_visible_window,
    benchmark_text_input_runs_streamed_visible_window, benchmark_text_input_shaping_slice,
    benchmark_text_input_wrap_rows_for_line,
};
pub use text_input::{past_within_line, scrolled_since};

#[cfg(target_os = "macos")]
pub use text_input::ShowCharacterPalette;

/// Keeps a scroll container from scrolling sideways.
pub fn restrict_scroll_to_vertical_axis<E: gpui::Styled>(mut element: E) -> E {
    element.style().restrict_scroll_to_axis = Some(true);
    element
}

#[cfg(test)]
mod paint_listener_tests;

#[cfg(test)]
mod version_contract {
    #[test]
    fn workspace_gpui_dependencies_share_revision() {
        let manifest = include_str!("../../../Cargo.toml");
        let revision = |dependency: &str| {
            let prefix = format!("{dependency} = ");
            let pin = manifest
                .lines()
                .find(|line| line.starts_with(&prefix))
                .unwrap_or_else(|| panic!("missing workspace dependency {dependency}"));
            pin.split_once("rev = \"")
                .and_then(|(_, revision)| revision.split_once('"'))
                .map(|(revision, _)| revision)
                .filter(|revision| !revision.is_empty())
                .unwrap_or_else(|| panic!("missing revision for {dependency}"))
        };

        let gpui_revision = revision("gpui");
        assert_eq!(
            gpui_revision,
            super::GPUI_REVISION,
            "update crates/gitcomet-ui-kit/gpui-revision with the workspace gpui pin"
        );
        for dependency in [
            "gpui_platform",
            "gpui_wgpu",
            "gpui_parley",
            "gpui_render",
            "gpui_shared_string",
            "gpui_sum_tree",
        ] {
            assert_eq!(
                revision(dependency),
                gpui_revision,
                "{dependency} must use the same revision as gpui"
            );
        }
    }

    const FORK: &str = "https://github.com/Havunen/gpui-ce.git";

    /// GPUI patches, and GPUI packages the lock resolves (by name or source)
    /// from anything other than the pinned fork revision.
    fn unpinned_gpui(manifest: &str, lock: &str, revision: &str) -> Vec<String> {
        let pinned = format!("git+{FORK}?rev={revision}#{revision}");
        let mut problems: Vec<String> = manifest
            .lines()
            .filter(|line| line.starts_with("[patch") && line.contains("gpui-ce"))
            .map(str::to_owned)
            .collect();
        let mut resolved = 0;
        for package in lock.split("[[package]]").skip(1) {
            let field = |key: &str| {
                package.lines().find_map(|line| {
                    line.strip_prefix(key)?
                        .strip_prefix(" = \"")?
                        .strip_suffix('"')
                })
            };
            let name = field("name").unwrap_or_default();
            let source = field("source");
            if name == "gpui-ce"
                || name == "gpui_xim"
                || name.starts_with("gpui_ce_")
                || source.is_some_and(|source| source.contains(FORK))
            {
                resolved += 1;
                if source != Some(pinned.as_str()) {
                    problems.push(format!("{name} resolves from {source:?}"));
                }
            }
        }
        if resolved == 0 {
            problems.push("Cargo.lock lists no GPUI packages".to_owned());
        }
        problems
    }

    /// The lock decides what is built: a `[patch]` or a stale lock can
    /// resolve GPUI crates from a path or another revision behind the pins.
    #[test]
    fn resolved_gpui_packages_come_from_the_pinned_revision() {
        let manifest = include_str!("../../../Cargo.toml");
        let lock = include_str!("../../../Cargo.lock");
        let revision = super::GPUI_REVISION;
        assert_eq!(
            unpinned_gpui(manifest, lock, revision),
            Vec::<String>::new()
        );

        let stale = lock.replace(revision, &"0".repeat(revision.len()));
        assert!(unpinned_gpui(manifest, &stale, revision).len() > 1);
        let pinned_source = format!("source = \"git+{FORK}?rev={revision}#{revision}\"\n");
        let path_patched = lock.replacen(&pinned_source, "", 1);
        assert_eq!(unpinned_gpui(manifest, &path_patched, revision).len(), 1);
        let patched = format!("{manifest}\n[patch.\"{FORK}\"]\n");
        assert_eq!(unpinned_gpui(&patched, lock, revision).len(), 1);
    }
}
