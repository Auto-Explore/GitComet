use super::*;

// ---- heuristic tokenizer tests ----

#[test]
fn heuristic_ruby_hash_comment() {
    let tokens = syntax_tokens_for_line_heuristic("x = 1 # comment", DiffSyntaxLanguage::Ruby);
    let comment = tokens.iter().find(|t| t.kind == SyntaxTokenKind::Comment);
    assert!(comment.is_some(), "Ruby '#' should be detected as comment");
    let c = comment.unwrap();
    assert!(c.range.start <= 6, "comment should start at or before '#'");
    assert_eq!(
        c.range.end,
        "x = 1 # comment".len(),
        "comment should extend to end of line"
    );
}

/// Rust writes a lifetime, and F# a type variable, with a single `'`. It
/// opened a string that ran to the end of the line and hid the real ones.
#[test]
fn a_lifetime_or_type_variable_tick_does_not_open_a_string() {
    use DiffSyntaxLanguage::{FSharp, Rust};
    for (line, language, strings) in [
        (r#"const NAME: &'static str = "x";"#, Rust, vec![r#""x""#]),
        ("fn longest<'a>(x: &'a str) -> &'a str {", Rust, vec![]),
        ("impl<'de> Deserialize<'de> for Value {}", Rust, vec![]),
        ("'outer: loop { break 'outer; }", Rust, vec![]),
        ("let id (x: 'a) : 'a = x", FSharp, vec![]),
        ("let c = 'x';", Rust, vec!["'x'"]),
        ("let b = b'x';", Rust, vec!["'x'"]),
        (r"let newline = b'\n';", Rust, vec![r"'\n'"]),
        (r"let quote = '\'';", Rust, vec![r"'\''"]),
        ("let accented = 'é';", Rust, vec!["'é'"]),
        ("let pair = ('a', 'b');", Rust, vec!["'a'", "'b'"]),
        ("let c = 'x'", FSharp, vec!["'x'"]),
    ] {
        assert_eq!(
            heuristic_string_spans(line, language),
            strings,
            "{language:?}: {line}"
        );
    }
    assert!(
        !heuristic_keywords("fn name() -> &'static str {", Rust).contains(&"static"),
        "`'static` is a lifetime, not the keyword"
    );
}

#[test]
fn heuristic_python_hash_comment() {
    let tokens = syntax_tokens_for_line_heuristic("x = 1 # note", DiffSyntaxLanguage::Python);
    assert!(tokens.iter().any(|t| t.kind == SyntaxTokenKind::Comment));
}

#[test]
fn heuristic_vb_rem_comment() {
    let tokens =
        syntax_tokens_for_line_heuristic("REM this is a comment", DiffSyntaxLanguage::VisualBasic);
    assert_eq!(tokens.len(), 1);
    assert_eq!(tokens[0].kind, SyntaxTokenKind::Comment);
    assert_eq!(tokens[0].range, 0..21);
}

#[test]
fn heuristic_vb_apostrophe_comment() {
    let tokens =
        syntax_tokens_for_line_heuristic("' this is a comment", DiffSyntaxLanguage::VisualBasic);
    assert_eq!(tokens.len(), 1);
    assert_eq!(tokens[0].kind, SyntaxTokenKind::Comment);
}

#[test]
fn heuristic_vb_keywords_are_case_insensitive() {
    let tokens =
        syntax_tokens_for_line_heuristic("dim value As Integer", DiffSyntaxLanguage::VisualBasic);
    assert!(
        tokens.iter().any(|t| t.kind == SyntaxTokenKind::Keyword),
        "Visual Basic keywords should be highlighted regardless of case"
    );
}

#[test]
fn heuristic_rust_line_comment_and_string() {
    let tokens =
        syntax_tokens_for_line_heuristic(r#"let s = "hello"; // done"#, DiffSyntaxLanguage::Rust);
    let kinds: Vec<_> = tokens.iter().map(|t| t.kind).collect();
    assert!(
        kinds.contains(&SyntaxTokenKind::Keyword),
        "should find 'let'"
    );
    assert!(
        kinds.contains(&SyntaxTokenKind::String),
        "should find string"
    );
    assert!(
        kinds.contains(&SyntaxTokenKind::Comment),
        "should find comment"
    );
}

#[test]
fn heuristic_rust_block_comment_continues_scanning() {
    let tokens =
        syntax_tokens_for_line_heuristic("/* note */ let value = 1", DiffSyntaxLanguage::Rust);
    assert!(
        tokens.iter().any(|t| t.kind == SyntaxTokenKind::Comment),
        "should find block comment"
    );
    assert!(
        tokens.iter().any(|t| t.kind == SyntaxTokenKind::Keyword),
        "should keep scanning after block comment"
    );
}

#[test]
fn heuristic_fsharp_block_comment_continues_scanning() {
    let tokens =
        syntax_tokens_for_line_heuristic("(* note *) let value = 1", DiffSyntaxLanguage::FSharp);
    assert!(
        tokens.iter().any(|t| t.kind == SyntaxTokenKind::Comment),
        "should find F# block comment"
    );
    assert!(
        tokens.iter().any(|t| t.kind == SyntaxTokenKind::Keyword),
        "should keep scanning after F# block comment"
    );
}

#[test]
fn heuristic_hcl_hash_comment() {
    let tokens = syntax_tokens_for_line_heuristic("value = 1 # note", DiffSyntaxLanguage::Hcl);
    assert!(
        tokens.iter().any(|t| t.kind == SyntaxTokenKind::Comment),
        "HCL '#' should be detected as comment"
    );
}

#[test]
fn heuristic_powershell_hash_comment() {
    let tokens =
        syntax_tokens_for_line_heuristic("$value = 1 # note", DiffSyntaxLanguage::PowerShell);
    assert!(
        tokens.iter().any(|t| t.kind == SyntaxTokenKind::Comment),
        "PowerShell '#' should be detected as comment"
    );
}

#[test]
fn heuristic_html_comment() {
    let tokens =
        syntax_tokens_for_line_heuristic("<!-- comment --> <div>", DiffSyntaxLanguage::Html);
    assert!(tokens.iter().any(|t| t.kind == SyntaxTokenKind::Comment));
}

#[test]
fn heuristic_lua_block_comment() {
    let tokens = syntax_tokens_for_line_heuristic("--[[ block ]] rest", DiffSyntaxLanguage::Lua);
    assert_eq!(tokens.len(), 1);
    assert_eq!(tokens[0].kind, SyntaxTokenKind::Comment);
    // Should cover "--[[" through "]]"
    assert_eq!(tokens[0].range.end, 13);
}

#[test]
fn heuristic_css_selector() {
    let tokens =
        syntax_tokens_for_line_heuristic(".my-class { color: red; }", DiffSyntaxLanguage::Css);
    assert!(
        tokens.iter().any(|t| t.kind == SyntaxTokenKind::Type),
        "CSS class selector should be Type"
    );
}

#[test]
fn heuristic_number_literal() {
    let tokens = syntax_tokens_for_line_heuristic("x = 42", DiffSyntaxLanguage::Python);
    assert!(tokens.iter().any(|t| t.kind == SyntaxTokenKind::Number));
}

/// Dhall comments like Haskell; its `//` merges two records.
#[test]
fn dhall_heuristic_comments_take_dashes_and_its_merge_stays_code() {
    let merge = heuristic_tokens(
        "let a = { x = 1 } // { y = \"s\" }",
        DiffSyntaxLanguage::Dhall,
    );
    assert!(
        merge
            .iter()
            .any(|token| token.kind == SyntaxTokenKind::String),
        "{merge:?}"
    );
    assert!(
        !merge
            .iter()
            .any(|token| token.kind == SyntaxTokenKind::Comment),
        "{merge:?}"
    );
    let comment = heuristic_tokens("-- note", DiffSyntaxLanguage::Dhall);
    assert_eq!(
        comment.iter().map(|token| token.kind).collect::<Vec<_>>(),
        [SyntaxTokenKind::Comment]
    );
}
