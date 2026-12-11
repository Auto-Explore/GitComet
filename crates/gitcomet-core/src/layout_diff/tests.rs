use super::*;
use crate::lexical::SingleQuoteRole;

const C_LIKE: LayoutRules = LayoutRules {
    line_comment: Some("//"),
    hash_comment: false,
    block_comment: Some(("/*", "*/")),
    nested_block_comments: false,
    strings: &[StringRule::Quoted { quote: '"' }],
    single_quote: SingleQuoteRole::String,
    backtick_strings: false,
    line_directive: Some("#"),
};

const RUST: LayoutRules = LayoutRules {
    line_comment: Some("//"),
    hash_comment: false,
    block_comment: Some(("/*", "*/")),
    nested_block_comments: true,
    strings: &[StringRule::RustRaw, StringRule::Quoted { quote: '"' }],
    single_quote: SingleQuoteRole::CharOrLifetime,
    backtick_strings: false,
    line_directive: None,
};

const JAVA: LayoutRules = LayoutRules {
    line_comment: Some("//"),
    hash_comment: false,
    block_comment: Some(("/*", "*/")),
    nested_block_comments: false,
    strings: &[
        StringRule::Triple { quote: '"' },
        StringRule::Quoted { quote: '"' },
    ],
    single_quote: SingleQuoteRole::String,
    backtick_strings: false,
    line_directive: None,
};

const SQL: LayoutRules = LayoutRules {
    line_comment: Some("--"),
    hash_comment: false,
    block_comment: Some(("/*", "*/")),
    nested_block_comments: false,
    strings: &[StringRule::Quoted { quote: '"' }],
    single_quote: SingleQuoteRole::String,
    backtick_strings: true,
    line_directive: None,
};

const PERL_LIKE: LayoutRules = LayoutRules {
    line_comment: None,
    hash_comment: true,
    block_comment: None,
    nested_block_comments: false,
    strings: &[StringRule::Quoted { quote: '"' }],
    single_quote: SingleQuoteRole::String,
    backtick_strings: false,
    line_directive: None,
};

/// Each line's changed text, per side; `None` when the block can't be judged.
type Marked = (Vec<Vec<String>>, Vec<Vec<String>>);

fn marked_with(
    old: &str,
    new: &str,
    rules: &LayoutRules,
    ignore_case: bool,
    ignore_whitespace: bool,
) -> Option<Marked> {
    let old_lines: Vec<&str> = old.split('\n').collect();
    let new_lines: Vec<&str> = new.split('\n').collect();
    let options = LayoutOptions {
        rules,
        ignore_case,
        ignore_whitespace,
    };
    let block = compare_block(
        &old_lines,
        &new_lines,
        [LexState::default(); 2],
        options,
        &CancellationToken::new(),
    )
    .expect("not cancelled")?;
    let texts = |lines: &[&str], marks: &[Vec<Range<usize>>]| {
        lines
            .iter()
            .zip(marks)
            .map(|(line, ranges)| {
                ranges
                    .iter()
                    .map(|range| line[range.clone()].to_string())
                    .collect()
            })
            .collect()
    };
    Some((texts(&old_lines, &block.old), texts(&new_lines, &block.new)))
}

fn marked(old: &str, new: &str, rules: &LayoutRules) -> Option<Marked> {
    marked_with(old, new, rules, false, false)
}

fn lines(marks: &[&[&str]]) -> Vec<Vec<String>> {
    marks
        .iter()
        .map(|line| line.iter().map(|text| text.to_string()).collect())
        .collect()
}

#[test]
fn the_reporters_rewrap_marks_only_the_renamed_column() {
    assert_eq!(
        marked(
            "SELECT Id, Status FROM Messages;",
            "SELECT Id, State\nFROM Messages;",
            &SQL
        ),
        Some((lines(&[&["Status"]]), lines(&[&["State"], &[]])))
    );
}

#[test]
fn a_pure_rewrap_and_blank_lines_change_nothing() {
    assert_eq!(
        marked(
            "fn f(a: u32, b: u32) -> u32 { a + b }",
            "fn f(\n    a: u32,\n\n    b: u32\n) -> u32 {\n    a + b\n}",
            &RUST
        ),
        Some((lines(&[&[]]), lines(&[&[], &[], &[], &[], &[], &[], &[]])))
    );
}

#[test]
fn joined_words_are_a_change() {
    assert_eq!(
        marked("let foo bar = 1;", "let foobar = 1;", &RUST),
        Some((lines(&[&["foo bar"]]), lines(&[&["foobar"]])))
    );
}

#[test]
fn method_chains_and_nested_lists_rewrap_on_equal_atoms() {
    assert_eq!(
        marked("x = foo().bar();", "x = foo()\n    .bar();", &C_LIKE),
        Some((lines(&[&[]]), lines(&[&[], &[]])))
    );
    assert_eq!(
        marked(
            "v = [[1, 2],[3, 4]];",
            "v = [[1, 2],\n     [3, 4]];",
            &C_LIKE
        ),
        Some((lines(&[&[]]), lines(&[&[], &[]])))
    );
}

#[test]
fn shown_whitespace_still_counts_where_lines_stay_broken() {
    // Re-indentation, trailing spaces and a CR before the break are whitespace
    // changes on lines that break on both sides.
    let old = "if a {\n  b();\n}";
    let new = "if a {\n    b();  \r\n}";
    assert_eq!(
        marked(old, new, &C_LIKE),
        Some((
            lines(&[&[], &["  "], &[]]),
            lines(&[&[], &["    ", "  \r"], &[]])
        ))
    );
    assert_eq!(
        marked_with(old, new, &C_LIKE, false, true),
        Some((lines(&[&[], &[], &[]]), lines(&[&[], &[], &[]]))),
        "ignored when whitespace is ignored"
    );
}

#[test]
fn shown_whitespace_counts_between_words_on_a_line() {
    assert_eq!(
        marked("a = b + c;", "a = b  + c;", &C_LIKE),
        Some((lines(&[&[" "]]), lines(&[&["  "]])))
    );
    assert_eq!(
        marked_with("a = b + c;", "a = b  + c;", &C_LIKE, false, true),
        Some((lines(&[&[]]), lines(&[&[]])))
    );
}

#[test]
fn ignore_case_combines_with_the_rewrap() {
    assert_eq!(
        marked_with(
            "SELECT Id, Status FROM Messages;",
            "select id, status\nfrom messages;",
            &SQL,
            true,
            false
        ),
        Some((lines(&[&[]]), lines(&[&[], &[]])))
    );
}

#[test]
fn whitespace_inside_a_string_counts_when_shown() {
    assert_eq!(
        marked(
            "s = call(\"a b\", x);",
            "s = call(\n    \"a  b\",\n    x);",
            &C_LIKE
        ),
        Some((lines(&[&[" "]]), lines(&[&[], &["  "], &[]])))
    );
}

#[test]
fn a_string_left_open_at_a_line_end_is_not_judged() {
    assert_eq!(
        marked("s = \"a b\";", "s = \"a\nb\";", &C_LIKE),
        None,
        "a break inside a string changes its value"
    );
    assert_eq!(
        marked(
            "String s = text();",
            "String s = \"\"\"\n    text\n    \"\"\";",
            &JAVA
        ),
        None,
        "a Java text block"
    );
    assert_eq!(
        marked("let s = r#\"a b\"#;", "let s = r#\"a\nb\"#;", &RUST),
        None,
        "a Rust raw string"
    );
}

#[test]
fn a_block_starting_inside_a_string_is_not_judged() {
    let options = LayoutOptions {
        rules: &JAVA,
        ignore_case: false,
        ignore_whitespace: false,
    };
    let mut lexer = LayoutLexer::new(&JAVA);
    lexer.advance_line("String s = \"\"\"");
    let start = lexer.state();
    assert_eq!(
        compare_block(
            &["    a b"],
            &["    a", "    b"],
            [start; 2],
            options,
            &CancellationToken::new()
        )
        .expect("not cancelled"),
        None
    );
}

#[test]
fn a_block_starting_inside_a_block_comment_compares_the_comment() {
    let mut lexer = LayoutLexer::new(&C_LIKE);
    lexer.advance_line("/**");
    let options = LayoutOptions {
        rules: &C_LIKE,
        ignore_case: false,
        ignore_whitespace: false,
    };
    let block = compare_block(
        &[" * Returns the sum of a and b."],
        &[" * Returns the sum", " * of a and b."],
        [lexer.state(); 2],
        options,
        &CancellationToken::new(),
    )
    .expect("not cancelled")
    .expect("a comment rewrap is judged");
    let unmarked = |lines: usize| vec![Vec::<Range<usize>>::new(); lines];
    assert_eq!(block.old, unmarked(1));
    assert_eq!(block.new, unmarked(2));
}

#[test]
fn line_comments_rewrap_across_their_markers() {
    assert_eq!(
        marked(
            "/// Returns the sum of a and b.",
            "/// Returns the sum\n/// of a and b.",
            &RUST
        ),
        Some((lines(&[&[]]), lines(&[&[], &[]])))
    );
    assert_eq!(
        marked(
            "# keep the old value",
            "# keep the\n# old value",
            &PERL_LIKE
        ),
        Some((lines(&[&[]]), lines(&[&[], &[]])))
    );
}

#[test]
fn a_break_that_moves_text_out_of_a_comment_is_not_judged() {
    assert_eq!(marked("x(); // y z", "x(); // y\nz", &C_LIKE), None);
    assert_eq!(marked("x # y z", "x # y\nz", &PERL_LIKE), None);
}

#[test]
fn a_lifetime_does_not_open_a_string() {
    assert_eq!(
        marked(
            "fn f(s: &'static str, c: char) -> bool { c == 'x' }",
            "fn f(\n    s: &'static str,\n    c: char\n) -> bool {\n    c == 'x'\n}",
            &RUST
        ),
        Some((lines(&[&[]]), lines(&[&[], &[], &[], &[], &[], &[]])))
    );
}

#[test]
fn a_directive_split_without_a_continuation_is_not_judged() {
    assert_eq!(
        marked("#define M(a) foo(a)", "#define M(a)\nfoo(a)", &C_LIKE),
        None
    );
    assert_eq!(
        marked(
            "#define M(a) foo(a)",
            "#define M(a) \\\n    foo(a)",
            &C_LIKE
        ),
        Some((lines(&[&[]]), lines(&[&["\\"], &[]]))),
        "a continued directive keeps its atoms; the added backslash is marked"
    );
}

#[test]
fn a_rewrap_with_a_repeated_rename_stays_within_the_work_bound() {
    let old = (0..200)
        .map(|i| format!("Status{i} = Status + {i};"))
        .collect::<Vec<_>>()
        .join(" ");
    let new = old.replace(" = Status + ", " = State +\n    ");
    let (old_marks, new_marks) = marked(&old, &new, &C_LIKE).expect("judged");
    assert_eq!(
        old_marks[0].iter().filter(|text| *text == "Status").count(),
        200
    );
    assert_eq!(
        new_marks
            .iter()
            .flatten()
            .filter(|text| *text == "State")
            .count(),
        200
    );
}

/// 1200 edits among 3000 atoms: within the work bound, past the edit depth.
#[test]
fn a_block_past_the_edit_depth_is_not_judged() {
    let atoms: Vec<String> = (0..1500).map(|i| format!("a{i}")).collect();
    let old = atoms.join(" ");
    let new = atoms
        .iter()
        .enumerate()
        .map(|(i, atom)| {
            if i % 5 < 2 {
                format!("b{i}")
            } else {
                atom.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(marked(&old, &new, &C_LIKE), None);
}

/// About 600 scattered edits among 8000 atoms: within the edit depth, past
/// the work bound.
#[test]
fn a_large_block_with_scattered_edits_past_the_work_bound_is_not_judged() {
    let atoms: Vec<String> = (0..4000).map(|i| format!("a{i}")).collect();
    let old = atoms.join(" ");
    let new = atoms
        .iter()
        .enumerate()
        .map(|(i, atom)| {
            if i % 13 == 6 {
                format!("b{i}")
            } else {
                atom.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(marked(&old, &new, &C_LIKE), None);
}

#[test]
fn a_cancelled_comparison_stops() {
    let cancel = CancellationToken::new();
    cancel.cancel();
    let old = (0..400)
        .map(|i| format!("a{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let new = (0..400)
        .map(|i| format!("b{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let options = LayoutOptions {
        rules: &C_LIKE,
        ignore_case: false,
        ignore_whitespace: false,
    };
    assert!(
        compare_block(
            &[old.as_str()],
            &[new.as_str()],
            [LexState::default(); 2],
            options,
            &cancel
        )
        .is_err()
    );
}

#[test]
fn an_inserted_line_of_code_is_marked_and_blank_lines_are_not() {
    assert_eq!(
        marked("a();\nb();", "a();\n\nlog();\nb();", &C_LIKE),
        Some((lines(&[&[], &[]]), lines(&[&[], &[], &["log();"], &[]])))
    );
}
