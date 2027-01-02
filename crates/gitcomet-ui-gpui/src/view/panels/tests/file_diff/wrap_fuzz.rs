use super::*;
use crate::font_preferences as fonts;
use unicode_segmentation::UnicodeSegmentation as _;

const FAMILIES: &[&str] = &[
    "Lilex",
    "Fira Code",
    "IBM Plex Sans",
    "IBM Plex Sans Arabic",
    "Noto Sans CJK JP",
    "Noto Sans CJK SC",
];

const WORDS: &[&[&str]] = &[
    &[
        "更新しました",
        "「比較」",
        "、",
        "かな",
        "カタカナ",
        "ﾊﾝｶｸ",
        "か\u{3099}",
        "。",
    ],
    &[
        "مرحبا",
        "بالعالم",
        "التغييرات",
        "مُرَاجَعَة",
        "لا",
        "ش",
        "١٢٣",
        "، ",
    ],
    &[
        "修复",
        "“自动换行”",
        "标点符号",
        "输入法",
        "，",
        "。",
        "（测试）",
        "資料夾",
    ],
    &[
        "release ",
        "notes",
        "iiii",
        "WWW",
        "fi",
        "e\u{301}",
        "mm",
        "README.md",
    ],
    &[
        " ",
        "\t",
        "==>",
        "a_b",
        "★",
        "👍🏽",
        "👩‍💻",
        "🇯🇵",
        "…",
        "✅",
        "∑",
        "\u{200b}",
    ],
];

struct Generator(u64);

impl Generator {
    fn index(&mut self, len: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % len as u64) as usize
    }

    fn line(&mut self, group: usize) -> String {
        let mut line = String::new();
        for _ in 0..8 + self.index(28) {
            let language = if self.index(4) == 0 {
                self.index(WORDS.len())
            } else {
                group
            };
            let words = WORDS[language];
            line.push_str(words[self.index(words.len())]);
        }
        line
    }
}

fn corpus(rng: &mut Generator, rounds: usize) -> Vec<String> {
    let mut lines = vec![
        "# Changelog".into(),
        "i".repeat(45),
        "W".repeat(125),
        "ش".repeat(80),
        "“你好”‘中文’".repeat(10),
        "漢字かな交じり文。".repeat(10),
        "★ ★★★★★ for the new design and ★★★★★ for its usability. ".repeat(2),
        "👨‍👩‍👧‍👦🙂🇨🇳".repeat(13),
        "- تحسين الالتفاف في السطر الطويل مع English و日本語 وتشكيل الحروف".into(),
    ];
    for _ in 0..rounds {
        lines.extend((0..WORDS.len()).map(|group| rng.line(group)));
    }
    lines
}

#[derive(Default)]
struct Results {
    rows: usize,
    failures: usize,
    examples: Vec<String>,
}

impl Results {
    fn problem(&mut self, message: impl FnOnce() -> String) {
        self.failures += 1;
        if self.examples.len() < 6 {
            self.examples.push(message());
        }
    }

    fn check(
        &mut self,
        pane: &DiffRenderer,
        lines: &[String],
        case: &str,
        wrapper: &mut rows::DiffTextWrapper,
    ) {
        let region = match pane.diff_view {
            DiffViewMode::Inline => DiffTextRegion::Inline,
            DiffViewMode::Split => DiffTextRegion::SplitRight,
        };
        let mut painted = vec![String::new(); lines.len()];
        let mut breaks = vec![Vec::new(); lines.len()];
        let mut narrow_width = px(0.0);
        for (ix, row) in pane.diff_wrap_visible_rows.iter().enumerate() {
            let hit = &pane.diff_text_hitboxes[&(ix, region)];
            let layout = &pane.diff_text_layout_cache[&hit.layout_key].layout;
            let available = hit.bounds.size.width;
            let source = row.source_visible_ix;
            self.rows += 1;
            if layout.width > available + px(0.01) {
                self.problem(|| {
                    format!(
                        "{case}, line {source}: {:?} exceeds {available:?} for {:?}",
                        layout.width, hit.painted_text
                    )
                });
            }
            if source == 1 && !pane.reveal_whitespace_chars {
                narrow_width += layout.width;
                if row.wrap_ix > 0
                    && narrow_width + px(1.0) < available
                    && hit.painted_text.len() + painted[source].len() == lines[source].len()
                {
                    self.problem(|| {
                        format!("{case}: wrapped {narrow_width:?} of i's in {available:?}")
                    });
                }
            }
            painted[source].push_str(&hit.painted_text);
            breaks[source].push(painted[source].len());
        }
        for (source, (raw, actual)) in lines.iter().zip(painted).enumerate() {
            let expected = if pane.reveal_whitespace_chars {
                rows::whitespace_visible_line_text(raw).to_string()
            } else {
                crate::view::tab_width::expand_tabs(pane.display_tab_width, raw).into_owned()
            };
            assert_eq!(actual, expected, "{case} line {source}");
            let measured = wrapper
                .measured_ranges(&expected)
                .map(|range| range.end)
                .collect::<Vec<_>>();
            if breaks[source] != measured {
                self.problem(|| format!(
                    "{case} line {source}: painted {:?}, measured {measured:?} for {expected:?}",
                    breaks[source]
                ));
            }
            let mut boundaries = expected
                .grapheme_indices(true)
                .map(|(i, _)| i)
                .chain([expected.len()]);
            for &end in &breaks[source] {
                assert!(
                    boundaries.any(|i| i == end),
                    "{case} line {source} splits a grapheme at {end}: {expected:?}"
                );
            }
        }
    }
}

fn open_diff<'a>(
    cx: &'a mut gpui::TestAppContext,
    lines: &[String],
) -> (
    gpui::Entity<super::super::super::GitCometView>,
    &'a mut VisualTestContext,
) {
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let (view, cx) = super::super::super::GitCometView::open_test_window(cx, store, events);
    let mut patch = format!(
        "--- a/CHANGELOG.md\n+++ b/CHANGELOG.md\n@@ -1 +1,{} @@\n # Changelog\n",
        lines.len()
    );
    for line in &lines[1..] {
        patch.push_str(&format!("+{line}\n"));
    }
    push_regular_diff_content_mode_state(
        cx,
        &view,
        gitcomet_state::model::RepoId(82405),
        "wrap_fuzz",
        "CHANGELOG.md".into(),
        patch,
        "# Changelog\n".into(),
        format!("{}\n", lines.join("\n")),
    );
    cx.update(|_, app| {
        view.update(app, |this, cx| {
            this.set_diff_content_mode(DiffContentMode::Collapsed, cx);
            this.set_diff_view_mode(DiffViewMode::Inline, cx);
            this.set_diff_word_wrap(true, cx);
        })
    });
    wait_for_main_pane_condition(
        cx,
        &view,
        "wrapped fuzz fixture",
        |pane| pane.is_collapsed_diff_projection_active() && pane.diff_wrap_projection_active(),
        |pane| pane.diff_wrap_visible_cache_key,
    );
    (view, cx)
}

fn exercise(cx: &mut gpui::TestAppContext, seed: u64, extended: bool) {
    if extended {
        crate::kit::test_support::use_real_text_backend_with_system_fonts(cx);
        cx.update(|app| crate::bundled_fonts::register(app).unwrap());
    } else {
        crate::kit::test_support::use_real_text_backend_with_startup_font(cx);
        cx.update(|app| crate::bundled_fonts::register_after_first_frame(app).unwrap());
    }
    assert_ne!(seed, 0, "xorshift requires a nonzero seed");
    let mut rng = Generator(seed);
    let lines = corpus(&mut rng, if extended { 6 } else { 1 });
    let (view, cx) = open_diff(cx, &lines);
    let renderer = crate::view::test_support::diff_renderer(cx, &view);
    let mut families = FAMILIES.to_vec();
    if extended {
        let options = cx.update(|window, _| fonts::editor_font_options(window));
        families.extend(
            [
                "Adwaita Mono",
                "DejaVu Sans Mono",
                "Liberation Mono",
                "Noto Sans",
                "DejaVu Sans",
            ]
            .into_iter()
            .filter(|name| options.iter().any(|f| f == name)),
        );
    }
    let sizes: &[u32] = if extended {
        &[8, 11, 13, 14, 17, 22, 26, 32]
    } else {
        &[14, 23]
    };
    eprintln!("seed {seed:#x}, families {families:?}, sizes {sizes:?}");
    let mut result = Results::default();
    for family in families {
        for &size in sizes {
            for mode in [DiffViewMode::Inline, DiffViewMode::Split] {
                let width = if size == 14 {
                    1350
                } else {
                    1450 + rng.index(430)
                };
                let reveal = if extended {
                    rng.index(5) == 0
                } else {
                    size == 23 && mode == DiffViewMode::Split
                };
                let ligatures = rng.index(2) == 1;
                cx.simulate_resize(gpui::size(px(width as f32), px(32000.0)));
                cx.update(|_, app| {
                    let pref = fonts::set_current(
                        app,
                        fonts::DEFAULT_UI_FONT_FAMILY.into(),
                        family.into(),
                        ligatures,
                    );
                    assert_eq!(pref.editor_font_family, family);
                    let mut appearance = crate::appearance::current(app);
                    appearance.editor_font_size_px = size;
                    gitcomet_ui_kit::globals::set(app, appearance);
                    view.update(app, |this, cx| {
                        this.notify_font_preferences_changed(cx);
                        this.set_diff_view_mode(mode, cx);
                        this.set_diff_reveal_whitespace_chars(reveal, cx);
                    });
                });
                draw_and_drain_test_window(cx);
                let case = format!(
                    "{family} {size}px {mode:?} width={width} reveal={reveal} ligatures={ligatures}"
                );
                cx.update(|window, app| {
                    let mut run = window.text_style().to_run(0);
                    run.font = fonts::current_ui_font(app);
                    run.font.family = family.into();
                    let pane = renderer.read(app);
                    let key = pane.diff_wrap_visible_cache_key.unwrap();
                    let mut wrapper = rows::DiffTextWrapper::new(
                        key.metrics,
                        key.text_width,
                        app.text_system(),
                        run,
                    );
                    result.check(pane, &lines, &case, &mut wrapper);
                });
            }
        }
    }
    eprintln!(
        "seed {seed:#x}, {} rows, {} failures",
        result.rows, result.failures
    );
    assert_eq!(result.failures, 0, "{}", result.examples.join("\n"));
}

#[gpui::test]
fn diff_wrap_fuzz_bundled_fonts(cx: &mut gpui::TestAppContext) {
    exercise(cx, 0x1997_8b01, false);
}

#[gpui::test]
#[ignore = "extended sweep with system fonts, replay with GITCOMET_WRAP_SEED"]
fn diff_wrap_fuzz_system_fonts(cx: &mut gpui::TestAppContext) {
    let seed = std::env::var("GITCOMET_WRAP_SEED").map_or(0x6308_5e41, |v| v.parse().unwrap());
    exercise(cx, seed, true);
}

#[gpui::test]
fn diff_wrap_fuzz_ranges_preserve_graphemes_and_bytes(cx: &mut gpui::TestAppContext) {
    crate::kit::test_support::use_real_text_backend_with_startup_font(cx);
    cx.update(|app| crate::bundled_fonts::register_after_first_frame(app).unwrap());
    let mut rng = Generator(0x9256_9341);
    cx.add_empty_window().update(|window, app| {
        for i in 0..500 {
            let family = FAMILIES[rng.index(FAMILIES.len())];
            let size = 8 + i % 25;
            let tab_width = 1 + rng.index(8);
            let (metrics, mut run) = rows::diff_text_wrap_metrics(window, family, size, tab_width);
            let group = rng.index(WORDS.len());
            let raw = rng.line(group);
            let line = crate::view::tab_width::expand_tabs(tab_width, &raw);
            let width = px(if i % 40 == 0 {
                0.0
            } else {
                rng.index(3000) as f32 / 4.0
            });
            let mut wrapper =
                rows::DiffTextWrapper::new(metrics, width, app.text_system(), run.clone());
            let mut start = 0;
            let mut boundaries = line
                .grapheme_indices(true)
                .map(|(i, _)| i)
                .chain([line.len()]);
            for range in wrapper.ranges(&line) {
                assert_eq!(range.start, start);
                assert!(!range.is_empty());
                assert!(boundaries.any(|i| i == range.end), "{line:?} at {width:?}");
                start = range.end;
                let part = &line[range];
                run.len = part.len();
                let actual = window
                    .text_system()
                    .layout_line(part, metrics.font_size, std::slice::from_ref(&run), None)
                    .width;
                assert!(
                    actual <= width + px(0.01) || part.graphemes(true).count() == 1,
                    "{family} {size}px case {i}: {part:?} measures {actual:?} in {width:?}"
                );
            }
            assert_eq!(start, line.len());
        }
    });
}

#[gpui::test]
fn diff_wrap_cached_breaks_match_fresh_layout_after_resize(cx: &mut gpui::TestAppContext) {
    crate::kit::test_support::use_real_text_backend_with_startup_font(cx);
    cx.update(|app| crate::bundled_fonts::register_after_first_frame(app).unwrap());
    let mut rng = Generator(0x1291_8b03);
    let generated = corpus(&mut rng, 2);
    let long_line = "a文 かな كلمة ★🌳".repeat(22);
    let sample = "界界界界";
    let mut lines = vec![
        "界界界界界界界界",
        "fiか\u{3099}更新しましたلا。fiか\u{3099}「比較」مرحبا",
        "مرحبا بالتغييرات مُرَاجَعَة، العربية と日本語 123",
        "中英文混合，升级 `README.md` 标点。界界界界界界",
        "  abcde👨‍👩‍👧‍👦★ e\u{301} ＡＢＣ かな、カタカナ",
        "office official iff iiii www WWW ffi === ->",
        "abcdefg\u{301}hi 🚀 abc\u{200b}def xyz    ↵",
        "initial - 日本語 中文",
        "a b c d - 日本語 中文",
        &long_line,
        "",
    ];
    lines.extend(
        generated
            .iter()
            .filter(|s| !s.contains('\t'))
            .map(String::as_str),
    );
    cx.add_empty_window().update(|window, app| {
        for family in FAMILIES {
            let (metrics, mut run) = rows::diff_text_wrap_metrics(window, *family, 14, 4);
            run.len = sample.len();
            let exact = f32::from(
                window
                    .text_system()
                    .layout_line(sample, metrics.font_size, std::slice::from_ref(&run), None)
                    .width,
            );
            let project = |width, fresh: bool| {
                let mut wrapper =
                    rows::DiffTextWrapper::new(metrics, width, app.text_system(), run.clone());
                lines
                    .iter()
                    .map(|line| {
                        if fresh {
                            wrapper.measured_ranges(line).collect::<Vec<_>>()
                        } else {
                            wrapper.ranges(line).collect::<Vec<_>>()
                        }
                    })
                    .collect::<Vec<_>>()
            };
            for width in [
                191.0,
                192.0,
                185.5,
                120.0,
                125.0,
                125.25,
                300.0,
                240.0,
                235.0,
                230.0,
                225.0,
                37.0,
                exact - 0.01,
                exact,
                exact + 0.01,
                exact,
                5.0,
                0.0,
                1.0,
                2000.0,
            ] {
                let reused = project(px(width), false);
                let measured = project(px(width), true);
                rows::DiffTextWrapper::clear_width_cache();
                let fresh = project(px(width), false);
                for (i, text) in lines.iter().enumerate() {
                    assert_eq!(
                        reused[i], fresh[i],
                        "reused {family} at {width}px for {text}"
                    );
                    assert_eq!(
                        measured[i], fresh[i],
                        "measured {family} at {width}px for {text}"
                    );
                }
            }
        }
    });
}

#[gpui::test]
#[ignore = "timing probe for diff reflow, select corpus with GITCOMET_WRAP_BENCH"]
fn diff_wrap_reflow_benchmark(cx: &mut gpui::TestAppContext) {
    use std::time::Instant;
    crate::kit::test_support::use_real_text_backend_with_startup_font(cx);
    cx.update(|app| crate::bundled_fonts::register_after_first_frame(app).unwrap());
    let corpus = std::env::var("GITCOMET_WRAP_BENCH").unwrap_or_else(|_| "ascii".into());
    let mut lines = vec!["# Changelog".into()];
    let mut rng = Generator(0x6308_5e41);
    for i in 0..2000 {
        let text = match corpus.as_str() {
            "ascii" => "review changes in src/main.rs with a long variable_name ".repeat(3),
            "chinese" => "中英文混合的更新日志，文件名称为 README.md。".repeat(4),
            "mixed" => "English 日本語 中文 شكرًا ★★★★★ 👩‍💻 ".repeat(4),
            "random" => rng.line(i % WORDS.len()),
            _ => panic!("expected ascii, chinese, mixed or random"),
        };
        lines.push(format!("- {i} {text}"));
    }
    let (view, cx) = open_diff(cx, &lines);
    cx.simulate_resize(gpui::size(px(1400.0), px(600.0)));
    draw_and_drain_test_window(cx);
    let renderer = crate::view::test_support::diff_renderer(cx, &view);
    cx.update(|window, app| {
        renderer.update(app, |pane, cx| {
            assert!(pane.diff_wrap_visible_rows.len() > lines.len());
            let mut cold = Vec::new();
            let mut resize = Vec::new();
            let mut measurements = Vec::new();
            let width = pane.main_pane_content_width();
            for step in 0..5 {
                rows::DiffTextWrapper::clear_width_cache();
                pane.diff_wrap_visible_cache_key = None;
                pane.measured_content_width = Some(width);
                let before = rows::DiffTextWrapper::width_cache_misses();
                let start = Instant::now();
                pane.ensure_diff_wrap_visible_rows(window, cx);
                cold.push(start.elapsed());
                let after = rows::DiffTextWrapper::width_cache_misses();
                pane.measured_content_width = Some(width + px(step as f32 + 1.0));
                let start = Instant::now();
                pane.ensure_diff_wrap_visible_rows(window, cx);
                resize.push(start.elapsed());
                measurements.push((
                    after - before,
                    rows::DiffTextWrapper::width_cache_misses() - after,
                ));
            }
            measurements.sort();
            eprintln!(
                "pane {width:?}, cold and resize shapes {:?}",
                measurements[2]
            );
            cold.sort();
            resize.sort();
            let start = Instant::now();
            for _ in 0..1000 {
                pane.ensure_diff_wrap_visible_rows(window, cx);
            }
            eprintln!(
                "{corpus}, {} rows, cold median {:?}, resize {:?}, cached {:?}",
                pane.diff_wrap_visible_rows.len(),
                cold[2],
                resize[2],
                start.elapsed() / 1000
            );
        })
    });
}
