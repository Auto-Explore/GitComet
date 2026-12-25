//! The colours of the texts, and how they read on the changes.

use super::*;
use crate::theme::{bundled_theme_keys, composite_over, contrast_ratio};
use crate::view::conflict_resolver::document::MergeAction;
use gpui::Hsla;
use palette::IntoColor as _;

impl Merging<'_> {
    /// The colour of the text at `offset` in a pane.
    fn colour_at(&mut self, pane: Pane, offset: usize) -> Option<Hsla> {
        self.update(|view, cx| {
            let input = view.input(pane).clone();
            let runs = input.update(cx, |input, _| {
                input.debug_effective_highlights_for_range(0..input.text().len())
            });
            let run = runs.iter().find(|(range, _)| range.contains(&offset))?;
            run.1.color
        })
    }

    /// The colour of `word` where the text of a pane has it first.
    fn colour_of(&mut self, pane: Pane, word: &str) -> Option<Hsla> {
        let text = self.text(pane);
        let offset = text
            .find(word)
            .unwrap_or_else(|| panic!("no {word:?} in {text:?}"));
        self.colour_at(pane, offset)
    }

    fn theme(&mut self) -> AppTheme {
        self.read(|view, _| view.theme)
    }

    fn show_in(&mut self, theme: AppTheme) {
        self.show_as(|display| display.theme = theme);
    }

    fn type_at(&mut self, offset: usize, text: &str) {
        self.update(|view, cx| {
            view.input(Pane::Result).clone().update(cx, |input, cx| {
                input.replace_utf8_range(offset..offset, text, cx);
            });
        });
    }
}

fn hsla(color: gpui::Rgba) -> Option<Hsla> {
    Some(color.into_color())
}

#[gpui::test]
fn languages_inside_a_page_keep_their_colours_while_it_is_edited(cx: &mut TestAppContext) {
    let page = |name: &str| {
        format!(
            "@* Razor comment *@\n@{{ var title = \"server {name}\"; }}\n\
             <p class=\"card\">@title</p>\n<script>const label = \"client\";</script>\n"
        )
    };
    let document = merge(Some(&page("base")), &page("local"), &page("remote"));
    let mut merging = Merging::open_in(cx, document, DiffSyntaxLanguage::Razor);
    let syntax = merging.theme().syntax;
    for is_edited in [false, true] {
        if is_edited {
            let offset = merging.result().find("server").unwrap();
            merging.type_at(offset, "😀 ");
        }
        for pane in [Pane::Local, Pane::Result, Pane::Remote] {
            for (word, color) in [
                ("Razor comment", syntax.comment),
                ("var", syntax.keyword),
                ("server", syntax.string),
                ("p class", syntax.tag),
                ("class", syntax.attribute),
                ("const", syntax.keyword),
                ("client", syntax.string),
            ] {
                assert_eq!(
                    merging.colour_of(pane, word),
                    hsla(color),
                    "{word:?} in {pane:?}, edited: {is_edited}"
                );
            }
        }
    }
}

#[gpui::test]
fn a_comment_over_several_lines_is_coloured_as_it_is_typed(cx: &mut TestAppContext) {
    let mut merging = Merging::open(
        cx,
        "fn main() {\n    old();\n}\n",
        "fn main() {\n    left();\n}\n",
        "fn main() {\n    right();\n}\n",
    );
    let syntax = merging.theme().syntax;
    assert_eq!(merging.colour_of(Pane::Result, "fn"), hsla(syntax.keyword));
    merging.type_at(0, "/* so\nfn in a comment\n");
    assert_eq!(
        merging.colour_of(Pane::Result, "main"),
        hsla(syntax.comment)
    );
    merging.type_at("/* so\nfn in a comment\n".len(), "*/\n");
    assert_eq!(
        merging.colour_of(Pane::Result, "in a"),
        hsla(syntax.comment)
    );
    assert_ne!(
        merging.colour_of(Pane::Result, "main"),
        hsla(syntax.comment)
    );
    // Local is another text.
    assert_eq!(merging.colour_of(Pane::Local, "fn"), hsla(syntax.keyword));
}

/// A tree of a long text takes longer than a frame has. The text is on screen
/// at once, and its colours follow.
#[gpui::test]
fn a_long_text_is_coloured_in_the_background(cx: &mut TestAppContext) {
    let text = |name: &str| {
        let lines = (0..20_000).map(|at| format!("let line_{at}: usize = {at};\n"));
        let body: String = lines.collect();
        format!("/* a comment\nover lines */\nlet chosen = {name};\n{body}fn last() {{}}\n")
    };
    let document = merge(Some(&text("base")), &text("local"), &text("remote"));
    let mut merging = Merging::open_with_budget(cx, document);
    let syntax = merging.theme().syntax;
    let is_parsed = |merging: &mut Merging<'_>| {
        merging.read(|view, _| {
            [Pane::Local, Pane::Result, Pane::Remote]
                .iter()
                .all(|pane| {
                    let syntax = &view.panes[pane.index()].syntax;
                    syntax.document.is_some() && syntax.job.is_none()
                })
        })
    };
    assert!(is_parsed(&mut merging));
    for pane in [Pane::Local, Pane::Result, Pane::Remote] {
        // Only a tree knows that this line is in the comment before it.
        assert_eq!(merging.colour_of(pane, "over"), hsla(syntax.comment));
        assert_eq!(merging.colour_of(pane, "last"), hsla(syntax.function));
    }
    merging.type_at(0, "/*\n");
    assert!(is_parsed(&mut merging));
    assert_eq!(
        merging.colour_of(Pane::Result, "over"),
        hsla(syntax.comment)
    );
}

#[gpui::test]
fn another_theme_gives_every_pane_its_colours(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, "let a = 1;\n", "let a = 2;\n", "let a = 3;\n");
    let themes = [AppTheme::gitcomet_light(), AppTheme::gitcomet_dark()];
    for theme in themes {
        merging.show_in(theme);
        for pane in [Pane::Local, Pane::Result, Pane::Remote] {
            assert_eq!(
                merging.colour_of(pane, "let"),
                hsla(theme.syntax.keyword),
                "{pane:?}"
            );
        }
    }
    assert_ne!(themes[0].syntax.keyword, themes[1].syntax.keyword);
}

#[gpui::test]
fn the_base_has_its_colours_when_a_file_opens_with_its_pane(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, "let a = 1;\n", "let a = 2;\n", "let a = 3;\n");
    merging.reopen_as(|display| display.base_pane = true);
    let keyword = merging.theme().syntax.keyword;
    assert_eq!(merging.colour_of(Pane::Base, "let"), hsla(keyword));
}

#[gpui::test]
fn a_change_keeps_the_colours_of_its_text(cx: &mut TestAppContext) {
    let mut merging = Merging::open(cx, "let a = 1;\n", "let a = \"x\";\n", "let b = 1;\n");
    let syntax = merging.theme().syntax;
    let colours = |merging: &mut Merging<'_>| {
        (
            merging.colour_of(Pane::Local, "\"x\""),
            merging.colour_of(Pane::Result, "let"),
        )
    };
    let expected = (hsla(syntax.string), hsla(syntax.keyword));
    assert_eq!(colours(&mut merging), expected);
    merging.update(|view, cx| {
        view.decide(0, MergeAction::TakeOnly(LOCAL), cx);
    });
    assert_eq!(colours(&mut merging), expected);
    assert_eq!(
        merging.colour_of(Pane::Result, "\"x\""),
        hsla(syntax.string)
    );
}

#[test]
fn texts_are_readable_on_every_tint_of_every_theme() {
    for (key, _) in bundled_theme_keys() {
        let theme = AppTheme::from_key(&key).unwrap();
        let (editor, syntax) = (theme.colors.editor, theme.syntax);
        let grounds = [editor.background, paint::result_background(theme)];
        let tones = Tone::ALL.into_iter();
        for (tone, ground) in tones.flat_map(|tone| grounds.map(|ground| (tone, ground))) {
            let row = composite_over(ground, tone.row(theme));
            let word = composite_over(ground, tone.word(theme));
            let word_in_row = composite_over(row, tone.word(theme));
            for (name, below, tint) in [
                ("rows", ground, row),
                ("words", ground, word),
                ("words in rows", row, word_in_row),
            ] {
                let name = format!("{tone:?} {name} in {key}");
                let contrast = |color| {
                    let plain = contrast_ratio(color, editor.background);
                    (plain, contrast_ratio(color, tint))
                };
                let (plain, tinted) = contrast(editor.foreground);
                assert!(
                    tinted >= tones::least_contrast(plain),
                    "{name}: text has {tinted:.2} of {plain:.2}"
                );
                for color in [
                    syntax.comment,
                    syntax.string,
                    syntax.keyword,
                    syntax.number,
                    syntax.function,
                    syntax.type_name,
                ] {
                    let (plain, tinted) = contrast(color);
                    assert!(
                        tinted >= plain * 0.49,
                        "{name}: {color:?} has {tinted:.2} of {plain:.2}"
                    );
                }
                let seen = contrast_ratio(below, tint);
                assert!(seen >= 1.05, "{name}: the tint is lost with {seen:.3}");
            }
        }
    }
}
