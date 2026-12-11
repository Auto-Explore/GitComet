//! Which languages layout comparison reads, and how (#883).

use super::*;
use gitcomet_core::layout_diff::StringRule;
use gitcomet_core::lexical::SingleQuoteRole;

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
        let rules = language
            .layout_rules()
            .unwrap_or_else(|| panic!("{language:?} is free-form"));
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
fn line_sensitive_languages_keep_the_ordinary_comparison() {
    for language in [
        DiffSyntaxLanguage::Python,
        DiffSyntaxLanguage::JavaScript,
        DiffSyntaxLanguage::Go,
        DiffSyntaxLanguage::Ruby,
        DiffSyntaxLanguage::Bash,
        DiffSyntaxLanguage::Yaml,
        DiffSyntaxLanguage::Markdown,
        DiffSyntaxLanguage::GitCommit,
        DiffSyntaxLanguage::Haskell,
    ] {
        assert_eq!(language.layout_rules(), None, "{language:?}");
    }
}

#[test]
fn rust_nests_block_comments_and_reads_lifetimes() {
    let rules = DiffSyntaxLanguage::Rust.layout_rules().unwrap();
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
            language.layout_rules().unwrap().line_directive,
            Some("#"),
            "{language:?}"
        );
    }
    assert_eq!(
        DiffSyntaxLanguage::Java
            .layout_rules()
            .unwrap()
            .line_directive,
        None
    );
}
