//! Test helpers for the kit and for crates that test against it
//! (`test-support` feature).

mod painted_quads;
mod scene_capture;
mod window_context;
pub use painted_quads::painted_quads;
pub use scene_capture::SceneCapture;
pub use window_context::{HasTestApp, TestWindows, VisualTestContext, draw_changed_windows};

use gpui_renderer_wgpu::CosmicTextSystem;

const FALLBACK_FAMILY: &str = "IBM Plex Sans";

/// Replace the default single-line test shaper before creating windows. Bundled
/// fonts keep wrapping and cluster tests independent of the machine font catalog.
pub fn use_real_text_backend(cx: &mut gpui::TestAppContext) {
    use_text_backend(cx, bundled_text_system());
}

/// Start the text system with the same single UI face as a new GitComet window.
pub fn use_real_text_backend_with_startup_font(cx: &mut gpui::TestAppContext) {
    use_text_backend(
        cx,
        CosmicTextSystem::new_without_system_fonts(FALLBACK_FAMILY),
    );
    cx.update(|app| crate::bundled_fonts::register_ui_face(None, app).unwrap());
}

/// Include the OS font catalog for regressions involving the backend's default
/// generic font (for example, synthetic direction markers without source runs).
pub fn use_real_text_backend_with_system_fonts(cx: &mut gpui::TestAppContext) {
    use_text_backend(
        cx,
        with_bundled_fonts(CosmicTextSystem::new(FALLBACK_FAMILY)),
    );
}

/// The text system Linux uses, with only the bundled fonts.
pub fn bundled_text_system() -> CosmicTextSystem {
    with_bundled_fonts(CosmicTextSystem::new_without_system_fonts(FALLBACK_FAMILY))
}

fn with_bundled_fonts(system: CosmicTextSystem) -> CosmicTextSystem {
    use gpui::PlatformTextSystem as _;
    system
        .add_fonts(vec![
            std::borrow::Cow::Borrowed(gitcomet_fonts::IBM_PLEX_SANS_REGULAR_BYTES),
            std::borrow::Cow::Borrowed(gitcomet_fonts::LILEX_REGULAR_BYTES),
        ])
        .expect("bundled test fonts");
    system
}

/// Replaces the test's app, whose text system is fixed when it starts.
fn use_text_backend(cx: &mut gpui::TestAppContext, system: CosmicTextSystem) {
    let app = cx
        .new_app_builder()
        .with_text_system(std::sync::Arc::new(system))
        .build();
    cx.quit();
    cx.run_until_parked();
    *cx = app;
}

/// Force layout and paint even when only a scroll handle or test fixture changed.
pub fn refresh_and_draw(cx: &mut VisualTestContext) {
    cx.update(|window, app| {
        window.refresh();
        let _ = window.draw(app);
    });
}

/// Draw one frame without forcing a refresh.
pub fn redraw(cx: &mut VisualTestContext) {
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
}

/// Soft-wrapped text-input lines this thread shaped since the last call.
pub fn take_wrapped_lines_shaped() -> usize {
    crate::text_input::take_wrapped_lines_shaped_for_tests()
}

/// Compare the real fill and border quad, rather than inspecting which style
/// methods the renderer called. Text and independently painted inset rings are
/// intentionally outside the background assertion.
pub fn painted_control_quads(
    cx: &mut VisualTestContext,
    selector: &'static str,
) -> Vec<(gpui::Background, gpui::Background)> {
    let bounds = cx.debug_bounds(selector).expect("control must be drawn");
    cx.update(|window, _| {
        let scale = window.scale_factor();
        painted_quads(window)
            .into_iter()
            .filter(|quad| {
                let rect = quad.bounds;
                (rect.origin.x.0 - f32::from(bounds.origin.x) * scale).abs() < 1.0
                    && (rect.origin.y.0 - f32::from(bounds.origin.y) * scale).abs() < 1.0
                    && (rect.size.width.0 - f32::from(bounds.size.width) * scale).abs() < 1.0
                    && (rect.size.height.0 - f32::from(bounds.size.height) * scale).abs() < 1.0
            })
            .map(|quad| (quad.background, quad.border_color.into()))
            .collect()
    })
}

/// Solid fills of the quads painted inside a control's bounds.
pub fn painted_fills_inside(cx: &mut VisualTestContext, selector: &'static str) -> Vec<gpui::Rgba> {
    let bounds = cx.debug_bounds(selector).expect("control must be drawn");
    cx.update(|window, _| {
        let scale = window.scale_factor();
        let inside = |value: f32, start: gpui::Pixels, length: gpui::Pixels| {
            value >= f32::from(start) * scale - 1.0
                && value <= f32::from(start + length) * scale + 1.0
        };
        painted_quads(window)
            .into_iter()
            .filter(|quad| {
                inside(quad.bounds.origin.x.0, bounds.origin.x, bounds.size.width)
                    && inside(quad.bounds.origin.y.0, bounds.origin.y, bounds.size.height)
            })
            .filter_map(|quad| solid_color(&quad.background))
            .collect()
    })
}

/// Colours compared within the Rgba→Hsla→Rgba round trip a style applies.
pub fn color_close(a: gpui::Rgba, b: gpui::Rgba) -> bool {
    [a.r - b.r, a.g - b.g, a.b - b.b, a.a - b.a]
        .iter()
        .all(|delta| delta.abs() < 1e-5)
}

pub fn assert_color_close(actual: Option<gpui::Rgba>, expected: Option<gpui::Rgba>) {
    match (actual, expected) {
        (Some(a), Some(e)) => assert!(color_close(a, e), "{actual:?} vs {expected:?}"),
        (a, e) => assert_eq!(a.is_some(), e.is_some(), "{actual:?} vs {expected:?}"),
    }
}

pub fn solid_color(background: &gpui::Background) -> Option<gpui::Rgba> {
    background.as_solid().map(|color| color.into())
}

pub fn solid_background(element: &mut impl gpui::Styled) -> Option<gpui::Rgba> {
    element
        .style()
        .background
        .as_ref()
        .and_then(|fill| fill.color())
        .and_then(|background| solid_color(&background))
}

/// Every `.rs` file below `dir`, for guards that scan a crate's own source.
pub fn rust_sources_under(dir: &std::path::Path, sources: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read source directory") {
        let path = entry.expect("read source entry").path();
        if path.is_dir() {
            rust_sources_under(&path, sources);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            sources.push(path);
        }
    }
}

/// Source scans shared by the kit and its hosts: each crate runs them over its
/// own `src` directory.
pub mod source_guards {
    use std::path::Path;

    /// `source` up to its inline test module. Any other `#[cfg(test)]` marks
    /// one item, such as a test-only helper or `mod tests;`, and production
    /// code continues after it.
    pub fn production_text(source: &str) -> &str {
        let mut offset = 0;
        let mut lines = source.split_inclusive('\n').peekable();
        while let Some(line) = lines.next() {
            let opens_test_module = line.starts_with("#[cfg(test)]")
                && lines
                    .peek()
                    .is_some_and(|next| next.starts_with("mod ") && next.trim_end().ends_with('{'));
            if opens_test_module {
                return &source[..offset];
            }
            offset += line.len();
        }
        source
    }

    /// Production sources below `src_dir` as `(relative path, text before the
    /// inline test module)`, skipping test files and directories.
    fn production_sources(src_dir: &Path) -> Vec<(String, String)> {
        let mut paths = Vec::new();
        super::rust_sources_under(src_dir, &mut paths);
        let mut out = Vec::new();
        for path in paths {
            let relative = path.strip_prefix(src_dir).expect("source below src");
            let relative_str = relative.to_string_lossy().replace('\\', "/");
            let is_test_source = relative.components().any(|component| {
                component.as_os_str() == "tests" || component.as_os_str() == "smoke_tests"
            }) || relative_str.ends_with("tests.rs")
                || relative_str.ends_with("test_support.rs");
            if is_test_source {
                continue;
            }
            let source = std::fs::read_to_string(&path).expect("read Rust source");
            out.push((relative_str, production_text(&source).to_string()));
        }
        out
    }

    pub const ELEMENT_OPACITY_HINT: &str = "an element opacity below 1.0 fades each quad and glyph inside on its own, so a fill shows what it covers; use with_alpha or AppTheme::disabled_color";

    /// Production files using element opacity, as `.opacity(` calls or `Some`
    /// writes to an `opacity` field, with their counts.
    pub fn opacity_uses(src_dir: &Path) -> Vec<(String, usize)> {
        let mut uses: Vec<(String, usize)> = production_sources(src_dir)
            .into_iter()
            .filter_map(|(path, source)| {
                let count = element_opacity_count(&source);
                (count > 0).then_some((path, count))
            })
            .collect();
        uses.sort();
        uses
    }

    /// Production files naming any of `identifiers` as a whole word, with
    /// their counts.
    pub fn identifier_uses(src_dir: &Path, identifiers: &[&str]) -> Vec<(String, usize)> {
        let mut uses: Vec<(String, usize)> = production_sources(src_dir)
            .into_iter()
            .filter_map(|(path, source)| {
                let count = identifiers
                    .iter()
                    .map(|identifier| whole_word_count(&source, identifier))
                    .sum::<usize>();
                (count > 0).then_some((path, count))
            })
            .collect();
        uses.sort();
        uses
    }

    fn whole_word_count(source: &str, word: &str) -> usize {
        let is_identifier = |c: char| c.is_alphanumeric() || c == '_';
        source
            .match_indices(word)
            .filter(|(at, _)| {
                !source[..*at].chars().next_back().is_some_and(is_identifier)
                    && !source[at + word.len()..]
                        .chars()
                        .next()
                        .is_some_and(is_identifier)
            })
            .count()
    }

    fn element_opacity_count(source: &str) -> usize {
        source
            .match_indices("opacity")
            .filter(|(at, word)| {
                let rest = &source[at + word.len()..];
                let write = rest.starts_with(" = Some(") || rest.starts_with(": Some(");
                match source[..*at].chars().next_back() {
                    Some('.') => rest.starts_with('(') || write,
                    Some(c) if c.is_alphanumeric() || c == '_' => false,
                    _ => write,
                }
            })
            .count()
    }

    /// The size argument of every `svg_icon(`/`svg_spinner(` call in `source`.
    pub fn icon_size_args(source: &str) -> Vec<(usize, String)> {
        let mut sizes = Vec::new();
        for call in ["svg_icon(", "svg_spinner("] {
            for (start, _) in source.match_indices(call) {
                let preceded_by_ident = source[..start]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_');
                if preceded_by_ident || source[..start].ends_with("fn ") {
                    continue;
                }
                let args_start = start + call.len();
                let (mut depth, mut arg_start, mut last_arg) = (0usize, args_start, "");
                for (offset, c) in source[args_start..].char_indices() {
                    let at = args_start + offset;
                    match c {
                        '(' | '[' | '{' => depth += 1,
                        ')' | ']' | '}' if depth > 0 => depth -= 1,
                        ',' | ')' if depth == 0 => {
                            // Skipping empty slots tolerates a trailing comma.
                            let arg = source[arg_start..at].trim();
                            if !arg.is_empty() {
                                last_arg = arg;
                            }
                            arg_start = at + 1;
                            if c == ')' {
                                let line = source[..start].lines().count();
                                sizes.push((line, last_arg.to_string()));
                                break;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        sizes
    }

    /// `svg_icon`/`svg_spinner` calls with a raw `px()` size, outside
    /// `fixed_scale` sources (window chrome that holds one size).
    pub fn unscaled_icon_sizes(src_dir: &Path, fixed_scale: &[&str]) -> Vec<String> {
        let mut unscaled = Vec::new();
        for (relative, production) in production_sources(src_dir) {
            if fixed_scale.contains(&relative.as_str()) {
                continue;
            }
            for (line, arg) in icon_size_args(&production) {
                if arg.starts_with("px(") {
                    unscaled.push(format!("{relative}:{line}: {arg}"));
                }
            }
        }
        unscaled
    }

    pub fn unresolved_menu_icons(src_dir: &Path) -> (usize, Vec<String>) {
        let mut unresolved = Vec::new();
        let mut seen = 0usize;
        for (relative, production) in production_sources(src_dir) {
            for marker in ["icon: Some(", "ContextMenuIconSlot::Icon("] {
                for (start, _) in production.match_indices(marker) {
                    // `leading_icon: Some(..)` and friends are not menu icons.
                    if production[..start]
                        .chars()
                        .next_back()
                        .is_some_and(|c| c.is_alphanumeric() || c == '_')
                    {
                        continue;
                    }
                    let rest = production[start + marker.len()..].trim_start();
                    let Some(literal) = rest
                        .strip_prefix("\"icons/")
                        .and_then(|rest| rest.split('"').next())
                        .map(|name| format!("icons/{name}"))
                    else {
                        continue;
                    };
                    seen += 1;
                    if crate::assets::KitAssets::load_static(&literal).is_none() {
                        unresolved.push(format!("{relative}: {literal}"));
                    }
                }
            }
        }
        (seen, unresolved)
    }

    /// Files that call GPUI's clipboard directly instead of the kit's
    /// clipboard module; `allowed` lists relative paths that may.
    pub fn direct_clipboard_access(src_dir: &Path, allowed: &[&str]) -> Vec<String> {
        let mut paths = Vec::new();
        super::rust_sources_under(src_dir, &mut paths);
        let mut offenders = Vec::new();
        for path in paths {
            let relative = path.strip_prefix(src_dir).expect("source below src");
            let relative_str = relative.to_string_lossy().replace('\\', "/");
            let is_test_source = relative.components().any(|component| {
                ["tests", "smoke_tests", "test_support"]
                    .iter()
                    .any(|dir| component.as_os_str() == *dir)
            }) || relative.file_name().is_some_and(|name| {
                name == "tests.rs" || name == "smoke_tests.rs" || name == "test_support.rs"
            });
            if allowed.contains(&relative_str.as_str()) || is_test_source {
                continue;
            }
            let source = std::fs::read_to_string(&path).expect("read Rust source");
            if [".write_clipboard(", ".read_clipboard("]
                .iter()
                .any(|forbidden| source.contains(forbidden))
            {
                offenders.push(relative_str);
            }
        }
        offenders
    }

    /// Files a crate deliberately exempts from [`discrete_control_violations`].
    pub struct DiscreteControlAllowlist<'a> {
        /// Custom hover/press styling (editing surfaces, the interaction kit).
        pub custom_styling: &'a [&'a str],
        /// Mouse-ups that end a continuous gesture rather than click.
        pub release_gestures: &'a [&'a str],
        /// Left presses that start gestures or manage focus/propagation.
        pub primary_press: &'a [&'a str],
        /// Context actions opened on press.
        pub context_press: &'a [&'a str],
    }

    /// Discrete controls must style and activate through the shared
    /// interaction APIs: no ad-hoc `.hover(|..`/`.active(|..`, raw
    /// `.on_click`, bare `.on_mouse_up`, or raw button presses.
    pub fn discrete_control_violations(
        src_dir: &Path,
        allow: &DiscreteControlAllowlist<'_>,
    ) -> Vec<String> {
        let pattern =
            regex::Regex::new(r"\.(?:hover|active)(?:_style)?\(\s*(?:move\s+)?\|").unwrap();
        let raw_click =
            regex::Regex::new(r"\.on_click\(\s*(?:cx\.listener|on_click\b|(?:move\s+)?\|)")
                .unwrap();
        let raw_release = regex::Regex::new(r"\.on_mouse_up\(").unwrap();
        let primary_press =
            regex::Regex::new(r"\.on_mouse_down\(\s*(?:gpui::)?MouseButton::Left").unwrap();
        let context_press =
            regex::Regex::new(r"\.on_mouse_down\(\s*(?:gpui::)?MouseButton::Right").unwrap();
        let listed = |relative: &Path, list: &[&str]| {
            list.iter().any(|allowed| relative == Path::new(allowed))
        };
        let mut pending = vec![src_dir.to_path_buf()];
        let mut violations = Vec::new();
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_string_lossy();
                if name == "tests"
                    || name == "benchmarks"
                    || name.contains("tests")
                    || name == "test_support.rs"
                {
                    continue;
                }
                if path.is_dir() {
                    pending.push(path);
                    continue;
                }
                if path.extension().is_none_or(|extension| extension != "rs") {
                    continue;
                }
                let relative = path.strip_prefix(src_dir).unwrap();
                if listed(relative, allow.custom_styling) {
                    continue;
                }
                let source = std::fs::read_to_string(&path).unwrap();
                if pattern.is_match(&source) {
                    violations.push(format!(
                        "{}: custom hover/press styling",
                        relative.display()
                    ));
                }
                if raw_click.is_match(&source) {
                    violations.push(format!("{}: raw click activation", relative.display()));
                }
                // Compare paths as paths so Windows separators match the lists.
                if raw_release.is_match(&source) && !listed(relative, allow.release_gestures) {
                    violations.push(format!(
                        "{}: release without the shared click gate",
                        relative.display()
                    ));
                }
                if context_press.is_match(&source) && !listed(relative, allow.context_press) {
                    violations.push(format!("{}: context action on press", relative.display()));
                }
                if primary_press.is_match(&source) && !listed(relative, allow.primary_press) {
                    violations.push(format!("{}: primary action on press", relative.display()));
                }
            }
        }
        // An entry must still be needed, so moved or cleaned-up code cannot
        // leave an exemption behind for whatever lands at that path next.
        for (list, rule) in [
            (allow.custom_styling, &pattern),
            (allow.release_gestures, &raw_release),
            (allow.primary_press, &primary_press),
            (allow.context_press, &context_press),
        ] {
            for entry in list {
                match std::fs::read_to_string(src_dir.join(entry)) {
                    Err(_) => violations.push(format!("{entry}: allowlisted but missing")),
                    Ok(source) if !rule.is_match(&source) => {
                        violations.push(format!("{entry}: allowlisted but no longer needed"))
                    }
                    Ok(_) => {}
                }
            }
        }
        violations
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn discrete_control_guard_covers_current_and_legacy_style_methods() {
            let sources = tempfile::tempdir().unwrap();
            let fixture = sources.path().join("control.rs");
            for method in ["hover", "active", "hover_style", "active_style"] {
                for closure in ["|style| style", "move |style| style"] {
                    std::fs::write(&fixture, format!("div().{method}({closure})")).unwrap();
                    let allow = super::DiscreteControlAllowlist {
                        custom_styling: &[],
                        release_gestures: &[],
                        primary_press: &[],
                        context_press: &[],
                    };
                    assert_eq!(
                        super::discrete_control_violations(sources.path(), &allow),
                        ["control.rs: custom hover/press styling"],
                        "{method}: {closure}"
                    );
                    assert!(
                        super::discrete_control_violations(
                            sources.path(),
                            &super::DiscreteControlAllowlist {
                                custom_styling: &["control.rs"],
                                ..allow
                            },
                        )
                        .is_empty(),
                        "{method}: allowlist remains necessary"
                    );
                }
            }
            std::fs::write(&fixture, "InteractionStyle::new().hover(feedback)").unwrap();
            assert!(
                super::discrete_control_violations(
                    sources.path(),
                    &super::DiscreteControlAllowlist {
                        custom_styling: &[],
                        release_gestures: &[],
                        primary_press: &[],
                        context_press: &[],
                    },
                )
                .is_empty(),
                "the shared interaction API remains allowed"
            );
        }

        #[test]
        fn allowlist_entries_that_are_missing_or_unneeded_are_violations() {
            let sources = tempfile::tempdir().unwrap();
            std::fs::write(sources.path().join("drag.rs"), ".on_mouse_up(\n").unwrap();
            std::fs::write(sources.path().join("plain.rs"), "div()\n").unwrap();
            let violations = super::discrete_control_violations(
                sources.path(),
                &super::DiscreteControlAllowlist {
                    custom_styling: &[],
                    release_gestures: &["drag.rs", "plain.rs", "moved.rs"],
                    primary_press: &[],
                    context_press: &[],
                },
            );
            assert_eq!(
                violations,
                [
                    "plain.rs: allowlisted but no longer needed",
                    "moved.rs: allowlisted but missing",
                ]
            );
        }

        #[test]
        fn opacity_uses_count_calls_and_writes_but_not_other_fields() {
            let sources = tempfile::tempdir().unwrap();
            std::fs::write(
                sources.path().join("fixture.rs"),
                "#[cfg(test)]\nmod tests;\nfn a(d: Div) -> Div { d.opacity(0.5) }\nfn b(s: &mut Style) { s.opacity = Some(0.5); }\nconst C: Style = Style { opacity: Some(0.5) };\nconst D: Theme = Theme { graph_fade_opacity: Some(0.1) };\nfn e(t: &mut Theme) { t.graph_fade_opacity = Some(0.1); }\n#[cfg(test)]\nmod checks {\n    fn f(d: Div) -> Div { d.opacity(0.5) }\n}\n",
            )
            .unwrap();
            assert_eq!(
                super::opacity_uses(sources.path()),
                [("fixture.rs".to_string(), 3)]
            );
        }

        #[test]
        fn production_text_ends_at_the_inline_test_module_only() {
            let source = "fn a() {}\n#[cfg(test)]\nmod tests;\nfn b() {}\n#[cfg(test)]\nfn helper() {}\nfn c() {}\n#[cfg(test)]\nmod checks {\n    fn t() {}\n}\n";
            assert_eq!(
                super::production_text(source),
                "fn a() {}\n#[cfg(test)]\nmod tests;\nfn b() {}\n#[cfg(test)]\nfn helper() {}\nfn c() {}\n"
            );
            assert_eq!(super::production_text("fn a() {}"), "fn a() {}");
        }

        #[test]
        fn source_scans_skip_smoke_modules_but_keep_similarly_named_sources() {
            let sources = tempfile::tempdir().unwrap();
            for directory in ["smoke_tests", "smoke_tests_extra", "production"] {
                let directory = sources.path().join(directory);
                std::fs::create_dir(&directory).unwrap();
                std::fs::write(
                    directory.join("fixture.rs"),
                    "cx.read_clipboard(ClipboardKind::Standard)\n",
                )
                .unwrap();
            }
            let expected = ["production/fixture.rs", "smoke_tests_extra/fixture.rs"];
            let mut production: Vec<_> = super::production_sources(sources.path())
                .into_iter()
                .map(|(path, _)| path)
                .collect();
            production.sort();
            assert_eq!(production, expected);

            let mut clipboard = super::direct_clipboard_access(sources.path(), &[]);
            clipboard.sort();
            assert_eq!(clipboard, expected);
        }
    }
}

pub fn hover_tooltip(
    cx: &mut VisualTestContext,
    selector: &'static str,
) -> Option<gpui::SharedString> {
    let bounds = cx.debug_bounds(selector).unwrap();
    cx.simulate_mouse_move(bounds.center(), None, gpui::Modifiers::default());
    crate::tooltip::clear_visible_tooltip_text_for_test();
    cx.run_until_parked();
    cx.advance_clock(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    redraw(cx);
    crate::tooltip::tooltip_text_for_test()
}
