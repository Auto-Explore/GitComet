//! Which languages layout comparison reads, and how (#883).

use super::*;
use gitcomet_core::layout_diff::{
    LayoutOptions, LexState, LineBreaks, PROSE, SpanKind, StringRule, compare_block,
};
use gitcomet_core::lexical::SingleQuoteRole;
use gitcomet_core::services::CancellationToken;

/// The languages where a line break between tokens is only whitespace.
const FREE_FORM: [DiffSyntaxLanguage; 14] = [
    DiffSyntaxLanguage::Rust,
    DiffSyntaxLanguage::Cpp,
    DiffSyntaxLanguage::CSharp,
    DiffSyntaxLanguage::Java,
    DiffSyntaxLanguage::Sql,
    DiffSyntaxLanguage::C,
    DiffSyntaxLanguage::ObjectiveC,
    DiffSyntaxLanguage::Zig,
    DiffSyntaxLanguage::Css,
    DiffSyntaxLanguage::Json,
    DiffSyntaxLanguage::Xml,
    DiffSyntaxLanguage::Proto,
    DiffSyntaxLanguage::Solidity,
    DiffSyntaxLanguage::Apex,
];

#[test]
fn free_form_languages_read_their_comments_and_strings_like_the_highlighter() {
    for language in FREE_FORM {
        let rules = language.layout_rules();
        assert_eq!(rules.line_breaks, LineBreaks::Whitespace, "{language:?}");
        let comments = crate::heuristic::heuristic_comment_config(language);
        assert_eq!(rules.line_comment, comments.line_comment, "{language:?}");
        assert_eq!(rules.hash_comment, comments.hash_comment, "{language:?}");
        assert_eq!(
            rules.block_comment,
            comments.block_comment.map(|spec| (spec.start, spec.end)),
            "{language:?}"
        );
        assert!(
            !comments.visual_basic_line_comment && !comments.haskell_dashes_line_comment,
            "{language:?} has a comment form the layout rules cannot spell"
        );
    }
}

#[test]
fn python_joins_lines_in_any_bracket_and_after_a_backslash() {
    let rules = DiffSyntaxLanguage::Python.layout_rules();
    assert_eq!(
        rules.line_breaks,
        LineBreaks::EndStatement {
            joining: &[('(', ')'), ('[', ']'), ('{', '}')],
            continuation: Some('\\'),
        }
    );
    assert!(rules.strings.contains(&StringRule::Triple { quote: '\'' }));
}

/// A `{}` body ends statements in these, so only parentheses and brackets
/// join lines.
#[test]
fn javascript_and_its_kin_join_lines_in_parentheses_and_brackets() {
    for language in [
        DiffSyntaxLanguage::JavaScript,
        DiffSyntaxLanguage::TypeScript,
        DiffSyntaxLanguage::Tsx,
        DiffSyntaxLanguage::Go,
        DiffSyntaxLanguage::Kotlin,
        DiffSyntaxLanguage::Swift,
        DiffSyntaxLanguage::Scala,
        DiffSyntaxLanguage::Groovy,
        DiffSyntaxLanguage::R,
        DiffSyntaxLanguage::Julia,
        DiffSyntaxLanguage::Html,
        DiffSyntaxLanguage::Vue,
        DiffSyntaxLanguage::Svelte,
    ] {
        assert_eq!(
            language.layout_rules().line_breaks,
            LineBreaks::EndStatement {
                joining: &[('(', ')'), ('[', ']')],
                continuation: None,
            },
            "{language:?}"
        );
    }
}

#[test]
fn shells_and_ruby_join_lines_only_after_their_continuation_marker() {
    for (language, marker) in [
        (DiffSyntaxLanguage::Bash, '\\'),
        (DiffSyntaxLanguage::Ruby, '\\'),
        (DiffSyntaxLanguage::Makefile, '\\'),
        (DiffSyntaxLanguage::Dockerfile, '\\'),
        (DiffSyntaxLanguage::PowerShell, '`'),
    ] {
        assert_eq!(
            language.layout_rules().line_breaks,
            LineBreaks::EndStatement {
                joining: &[],
                continuation: Some(marker),
            },
            "{language:?}"
        );
    }
}

/// Neither free-form nor known to join lines: every break may end a
/// statement, so none is hidden on a guess.
#[test]
fn other_languages_read_every_break_as_ending_a_statement() {
    for language in [
        DiffSyntaxLanguage::Yaml,
        DiffSyntaxLanguage::Toml,
        DiffSyntaxLanguage::Haskell,
        DiffSyntaxLanguage::Lua,
        DiffSyntaxLanguage::Nix,
        DiffSyntaxLanguage::Php,
        DiffSyntaxLanguage::GoMod,
    ] {
        assert_eq!(
            language.layout_rules().line_breaks,
            LineBreaks::EndStatement {
                joining: &[],
                continuation: None,
            },
            "{language:?}"
        );
    }
}

#[test]
fn prose_languages_read_paragraphs() {
    for language in [
        DiffSyntaxLanguage::Markdown,
        DiffSyntaxLanguage::MarkdownInline,
        DiffSyntaxLanguage::GitCommit,
    ] {
        assert_eq!(language.layout_rules(), PROSE, "{language:?}");
    }
    let latex = DiffSyntaxLanguage::Latex.layout_rules();
    assert_eq!(latex.line_breaks, LineBreaks::Prose);
    assert_eq!(latex.line_comment, Some("%"));
}

#[test]
fn comment_forms_the_highlighter_spells_with_rules_of_its_own() {
    assert_eq!(
        DiffSyntaxLanguage::VisualBasic.layout_rules().line_comment,
        Some("'")
    );
    assert_eq!(
        DiffSyntaxLanguage::Haskell.layout_rules().line_comment,
        Some("--")
    );
}

/// Each line's moved text, per side, under a language's real rules.
fn moved(
    language: DiffSyntaxLanguage,
    old: &str,
    new: &str,
) -> (Vec<Vec<String>>, Vec<Vec<String>>) {
    let rules = language.layout_rules();
    let old_lines: Vec<&str> = old.split('\n').collect();
    let new_lines: Vec<&str> = new.split('\n').collect();
    let block = compare_block(
        &old_lines,
        &new_lines,
        [LexState::default(); 2],
        LayoutOptions {
            rules: &rules,
            ignore_case: false,
            ignore_whitespace: false,
        },
        &CancellationToken::new(),
    )
    .expect("not cancelled")
    .expect("judged");
    let texts = |lines: &[&str], marks: &[Vec<gitcomet_core::layout_diff::WordSpan>]| {
        lines
            .iter()
            .zip(marks)
            .map(|(line, spans)| {
                spans
                    .iter()
                    .filter(|span| span.kind == SpanKind::Moved)
                    .map(|span| line[span.range.clone()].to_string())
                    .collect()
            })
            .collect()
    };
    (texts(&old_lines, &block.old), texts(&new_lines, &block.new))
}

#[test]
fn a_split_block_body_moves_its_statement_in_go_and_a_vue_script() {
    for language in [DiffSyntaxLanguage::Go, DiffSyntaxLanguage::Vue] {
        assert_eq!(
            moved(
                language,
                "if ok { return value }",
                "if ok {\n  return value\n}"
            ),
            (
                vec![vec!["return value }".to_string()]],
                vec![
                    vec![],
                    vec!["return value".to_string()],
                    vec!["}".to_string()]
                ]
            ),
            "{language:?}"
        );
    }
}

#[test]
fn real_rules_flag_a_python_return_split_and_a_markdown_list_join() {
    assert_eq!(
        moved(DiffSyntaxLanguage::Python, "return x", "return\nx"),
        (
            vec![vec!["x".to_string()]],
            vec![vec![], vec!["x".to_string()]]
        )
    );
    assert_eq!(
        moved(DiffSyntaxLanguage::Markdown, "- a\n- b", "- a - b"),
        (
            vec![vec![], vec!["- b".to_string()]],
            vec![vec!["- b".to_string()]]
        )
    );
}

#[test]
fn rust_nests_block_comments_and_reads_lifetimes() {
    let rules = DiffSyntaxLanguage::Rust.layout_rules();
    assert!(rules.nested_block_comments);
    assert_eq!(rules.single_quote, SingleQuoteRole::CharOrLifetime);
    assert_eq!(rules.strings.first(), Some(&StringRule::RustRaw));
    assert_eq!(rules.line_directive, None);
}

#[test]
fn c_family_directives_end_at_the_line_end() {
    for language in [
        DiffSyntaxLanguage::C,
        DiffSyntaxLanguage::Cpp,
        DiffSyntaxLanguage::ObjectiveC,
        DiffSyntaxLanguage::CSharp,
    ] {
        assert_eq!(
            language.layout_rules().line_directive,
            Some("#"),
            "{language:?}"
        );
    }
    assert_eq!(DiffSyntaxLanguage::Java.layout_rules().line_directive, None);
}
