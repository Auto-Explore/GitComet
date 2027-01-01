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
    line_breaks: LineBreaks::Whitespace,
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
    line_breaks: LineBreaks::Whitespace,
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
    line_breaks: LineBreaks::Whitespace,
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
    line_breaks: LineBreaks::Whitespace,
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
    line_breaks: LineBreaks::EndStatement {
        joining: &[],
        continuation: None,
    },
};

const PYTHON: LayoutRules = LayoutRules {
    line_comment: None,
    hash_comment: true,
    block_comment: None,
    nested_block_comments: false,
    strings: &[
        StringRule::Triple { quote: '"' },
        StringRule::Triple { quote: '\'' },
        StringRule::Quoted { quote: '"' },
    ],
    single_quote: SingleQuoteRole::String,
    backtick_strings: false,
    line_directive: None,
    line_breaks: LineBreaks::EndStatement {
        joining: &[('(', ')'), ('[', ']'), ('{', '}')],
        continuation: Some('\\'),
    },
};

const JAVASCRIPT: LayoutRules = LayoutRules {
    line_comment: Some("//"),
    hash_comment: false,
    block_comment: Some(("/*", "*/")),
    nested_block_comments: false,
    strings: &[StringRule::Quoted { quote: '"' }],
    single_quote: SingleQuoteRole::String,
    backtick_strings: true,
    line_directive: None,
    line_breaks: LineBreaks::EndStatement {
        joining: &[('(', ')'), ('[', ']')],
        continuation: None,
    },
};

/// Each line's marked text, per side, moved text written `~text`; `None` when
/// the block can't be judged.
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
    let texts = |lines: &[&str], marks: &[Vec<WordSpan>]| {
        lines
            .iter()
            .zip(marks)
            .map(|(line, spans)| {
                spans
                    .iter()
                    .map(|span| {
                        let text = &line[span.range.clone()];
                        match span.kind {
                            SpanKind::Changed => text.to_string(),
                            SpanKind::Moved => format!("~{text}"),
                        }
                    })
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
    let unmarked = |lines: usize| vec![Vec::<WordSpan>::new(); lines];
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
fn a_break_that_moves_text_out_of_a_comment_marks_it_moved() {
    assert_eq!(
        marked("x(); // y z", "x(); // y\nz", &C_LIKE),
        Some((lines(&[&["~z"]]), lines(&[&[], &["~z"]])))
    );
    assert_eq!(
        marked("x # y z", "x # y\nz", &PERL_LIKE),
        Some((lines(&[&["~z"]]), lines(&[&[], &["~z"]])))
    );
}

#[test]
fn a_join_into_a_comment_marks_the_commented_out_code_moved() {
    assert_eq!(
        marked("x(); // note\nz();", "x(); // note z();", &C_LIKE),
        Some((lines(&[&[], &["~z();"]]), lines(&[&["~z();"]])))
    );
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
fn a_directive_split_without_a_continuation_marks_the_moved_text() {
    assert_eq!(
        marked("#define M(a) foo(a)", "#define M(a)\nfoo(a)", &C_LIKE),
        Some((lines(&[&["~foo(a)"]]), lines(&[&[], &["~foo(a)"]])))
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

#[test]
fn a_large_insertion_between_shared_ends_keeps_the_line_diff() {
    let long = format!("before {}\nafter", "x ".repeat(MAX_EDIT_DEPTH + 1));
    assert!(marked("before after", &long, &RUST).is_none());
    assert!(marked(&long, "before after", &RUST).is_none());
}

#[test]
fn dense_rewraps_are_bounded_even_when_all_atoms_match() {
    let half = ",".repeat(128 * 1024);
    assert!(marked(&format!("{half}{half}"), &format!("{half}\n{half}"), &RUST).is_none());
}

#[test]
fn the_cpp_raw_delimiter_may_end_at_its_length_limit() {
    let cpp = LayoutRules {
        strings: &[StringRule::CppRaw, StringRule::Quoted { quote: '"' }],
        ..C_LIKE
    };
    let delimiter = "a".repeat(MAX_CPP_RAW_DELIMITER);
    let literal = format!("R\"{delimiter}(a \" b){delimiter}\"");
    assert!(marked(&literal, &literal, &cpp).is_some());
    assert!(cpp_raw_opener(&format!("R\"{delimiter}b(")).is_none());
    assert!(cpp_raw_opener(&format!("R\"{delimiter}界(")).is_none());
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

#[test]
fn a_python_statement_split_marks_the_moved_text() {
    assert_eq!(
        marked("return x", "return\nx", &PYTHON),
        Some((lines(&[&["~x"]]), lines(&[&[], &["~x"]])))
    );
}

#[test]
fn a_break_inside_joining_brackets_is_layout() {
    assert_eq!(
        marked(
            "total = call(a, b)",
            "total = call(a,\n             b)",
            &PYTHON
        ),
        Some((lines(&[&[]]), lines(&[&[], &[]])))
    );
}

#[test]
fn a_continued_statement_is_layout() {
    assert_eq!(
        marked("x = a + b", "x = a + \\\n    b", &PYTHON),
        Some((lines(&[&[]]), lines(&[&[], &[]])))
    );
}

#[test]
fn a_python_comment_rewraps_freely() {
    assert_eq!(
        marked("# keep the old value", "# keep the\n# old value", &PYTHON),
        Some((lines(&[&[]]), lines(&[&[], &[]])))
    );
}

/// A block body's braces do not join lines in JavaScript, so splitting one
/// moves its statements.
#[test]
fn a_split_block_body_moves_its_statement() {
    assert_eq!(
        marked(
            "if (a) { return value }",
            "if (a) {\n  return value\n}",
            &JAVASCRIPT
        ),
        Some((
            lines(&[&["~return value }"]]),
            lines(&[&[], &["~return value"], &["~}"]])
        ))
    );
}

#[test]
fn a_paragraph_rewrap_is_layout() {
    assert_eq!(
        marked("one two three four", "one two\nthree four", &PROSE),
        Some((lines(&[&[]]), lines(&[&[], &[]])))
    );
}

#[test]
fn a_removed_blank_line_moves_the_paragraph_it_joined() {
    assert_eq!(
        marked(
            "first para\n\nsecond para",
            "first para\nsecond para",
            &PROSE
        ),
        Some((
            lines(&[&[], &[], &["~second para"]]),
            lines(&[&[], &["~second para"]])
        ))
    );
}

#[test]
fn a_joined_list_item_is_moved() {
    assert_eq!(
        marked("- a\n- b", "- a - b", &PROSE),
        Some((lines(&[&[], &["~- b"]]), lines(&[&["~- b"]])))
    );
}

#[test]
fn a_join_after_a_hard_break_is_moved() {
    assert_eq!(
        marked("first  \nsecond", "first second", &PROSE),
        Some((lines(&[&[], &["~second"]]), lines(&[&["~second"]])))
    );
}

#[test]
fn a_joined_heading_underline_is_moved() {
    assert_eq!(
        marked("Title\n=====", "Title =====", &PROSE),
        Some((lines(&[&[], &["~====="]]), lines(&[&["~====="]])))
    );
}

#[test]
fn a_fenced_code_rewrap_is_not_judged() {
    assert_eq!(
        marked(
            "```rust\nlet a = b;\n```",
            "```rust\nlet a =\nb;\n```",
            &PROSE
        ),
        None
    );
}

#[test]
fn shorter_fences_and_fences_with_text_do_not_end_fenced_code() {
    for (open, inner, close) in [("````md", "```", "````"), ("~~~", "~~~code", "~~~~ ")] {
        let mut lexer = LayoutLexer::new(&PROSE);
        lexer.advance_line(open);
        lexer.advance_line(inner);
        let options = LayoutOptions {
            rules: &PROSE,
            ignore_case: false,
            ignore_whitespace: false,
        };
        let compare = |state| {
            compare_block(
                &["return value"],
                &["return", "value"],
                [state; 2],
                options,
                &CancellationToken::new(),
            )
            .unwrap()
        };
        assert!(compare(lexer.state()).is_none(), "{open:?} then {inner:?}");
        lexer.advance_line(close);
        assert!(compare(lexer.state()).is_some(), "{close:?}");
    }
}

/// A bracket opened above the block is not counted, so a break inside it
/// still reads as moved: a bracket misread above (one in a regex) can never
/// hide a break.
#[test]
fn joining_depth_counts_from_the_block_start() {
    assert_eq!(
        marked("    alpha, beta)", "    alpha,\n    beta)", &PYTHON),
        Some((lines(&[&["~beta)"]]), lines(&[&[], &["~beta)"]])))
    );
}

#[test]
fn a_continuation_marker_against_the_operator_is_layout() {
    assert_eq!(
        marked("x = a + b", "x = a +\\\n    b", &PYTHON),
        Some((lines(&[&[]]), lines(&[&[], &[]])))
    );
}

#[test]
fn a_backslash_must_immediately_precede_the_line_ending() {
    let joined = "x = a + b";
    assert_eq!(
        marked(joined, "x = a + \\\r\n    b", &PYTHON),
        Some((lines(&[&[]]), lines(&[&[], &[]])))
    );
    for tail in [" ", "\t"] {
        let split = format!("x = a + \\{tail}\n    b");
        let (old, new) = marked(joined, &split, &PYTHON).unwrap();
        assert_eq!(old, lines(&[&["~b"]]));
        assert_eq!(new[1], ["~b"]);
    }
}

#[test]
fn commented_out_code_is_one_changed_mark() {
    assert_eq!(
        marked("x(); y();", "x(); // y();", &C_LIKE),
        Some((lines(&[&["y();"]]), lines(&[&["// y();"]])))
    );
}

#[test]
fn a_comment_changing_style_keeps_its_words() {
    assert_eq!(
        marked("x(); // keep it", "x(); /* keep it */", &C_LIKE),
        Some((lines(&[&["//"]]), lines(&[&["/*", "*/"]])))
    );
}

#[test]
fn an_edit_beside_a_break_does_not_hide_it() {
    assert_eq!(
        marked("return x", "return\ny + x", &PYTHON),
        Some((lines(&[&["~x"]]), lines(&[&[], &["y +", "~x"]])))
    );
    assert_eq!(
        marked("foo(x)", "bar\n(x)", &PYTHON),
        Some((lines(&[&["foo", "~(x)"]]), lines(&[&["bar"], &["~(x)"]])))
    );
}

#[test]
fn a_line_comment_may_take_a_line_of_its_own() {
    assert_eq!(
        marked("x = 1  # note", "x = 1\n# note", &PYTHON),
        Some((lines(&[&[]]), lines(&[&[], &[]])))
    );
}

#[test]
fn whitespace_inside_moved_text_is_not_marked_again() {
    assert_eq!(
        marked("return x  + 1", "return\nx + 1", &PYTHON),
        Some((lines(&[&["~x  + 1"]]), lines(&[&[], &["~x + 1"]])))
    );
}

#[test]
fn brackets_inside_strings_do_not_join_lines() {
    assert_eq!(
        marked("x = \"(\" + y", "x = \"(\" +\ny", &PYTHON),
        Some((lines(&[&["~y"]]), lines(&[&[], &["~y"]])))
    );
}

#[test]
fn a_joined_numbered_item_is_moved() {
    assert_eq!(
        marked("1. a\n2. b", "1. a 2. b", &PROSE),
        Some((lines(&[&[], &["~2. b"]]), lines(&[&["~2. b"]])))
    );
}

#[test]
fn a_join_after_a_backslash_hard_break_is_moved() {
    assert_eq!(
        marked("first\\\nsecond", "first second", &PROSE),
        Some((lines(&[&["\\"], &["~second"]]), lines(&[&["~second"]])))
    );
}

#[test]
fn a_split_into_paragraphs_is_moved() {
    assert_eq!(
        marked("one two", "one\n\ntwo", &PROSE),
        Some((lines(&[&["~two"]]), lines(&[&[], &[], &["~two"]])))
    );
}

const LATEX: LayoutRules = LayoutRules {
    line_comment: Some("%"),
    ..PROSE
};

const VISUAL_BASIC: LayoutRules = LayoutRules {
    line_comment: Some("'"),
    hash_comment: false,
    line_breaks: LineBreaks::EndStatement {
        joining: &[],
        continuation: Some('_'),
    },
    ..PERL_LIKE
};

#[test]
fn a_latex_comment_rewraps_across_its_markers() {
    assert_eq!(
        marked("text % one two", "text % one\n% two", &LATEX),
        Some((lines(&[&[]]), lines(&[&[], &[]])))
    );
}

#[test]
fn text_a_rewrap_takes_out_of_a_latex_comment_is_moved() {
    assert_eq!(
        marked("a % b c", "a % b\nc", &LATEX),
        Some((lines(&[&["~c"]]), lines(&[&[], &["~c"]])))
    );
}

#[test]
fn an_escaped_percent_is_text() {
    assert_eq!(
        marked("50\\% of x", "50\\% of\nx", &LATEX),
        Some((lines(&[&[]]), lines(&[&[], &[]])))
    );
}

#[test]
fn the_continuation_marker_must_stand_alone() {
    assert_eq!(
        marked("x = a + b", "x = a + _\nb", &VISUAL_BASIC),
        Some((lines(&[&[]]), lines(&[&[], &[]])))
    );
    assert_eq!(
        marked("x = foo_ y", "x = foo_\ny", &VISUAL_BASIC),
        Some((lines(&[&["~y"]]), lines(&[&[], &["~y"]])))
    );
}

/// The block ends at the removed blank line when the paragraph after it is
/// unchanged, so the join is outside what the block can mark.
#[test]
fn a_paragraph_break_at_a_blocks_edge_is_not_judged() {
    assert_eq!(marked("one two\n", "one\ntwo", &PROSE), None);
    assert_eq!(marked("\none two", "one\ntwo", &PROSE), None);
    let block = compare_block(
        &[""],
        &[],
        [LexState::default(); 2],
        LayoutOptions {
            rules: &PROSE,
            ignore_case: false,
            ignore_whitespace: false,
        },
        &CancellationToken::new(),
    )
    .expect("not cancelled");
    assert_eq!(block, None, "a blank line removed alone");
}

#[test]
fn a_blank_line_at_a_code_blocks_edge_is_layout() {
    assert_eq!(
        marked("x = 1\n", "x = 1", &PYTHON),
        Some((lines(&[&[], &[]]), lines(&[&[]])))
    );
}

const R: LayoutRules = LayoutRules {
    line_comment: None,
    hash_comment: true,
    single_quote: SingleQuoteRole::String,
    line_breaks: LineBreaks::EndStatement {
        joining: &[('(', ')'), ('[', ']')],
        continuation: None,
    },
    ..JAVASCRIPT
};

/// A `{}` body nested in a call starts a count of its own: the effect's
/// `return` split from its value now returns undefined.
#[test]
fn a_body_nested_in_a_call_still_ends_statements_at_a_break() {
    assert_eq!(
        marked(
            "run(() => { return cleanup })",
            "run(() => { return\ncleanup })",
            &JAVASCRIPT
        ),
        Some((lines(&[&["~cleanup })"]]), lines(&[&[], &["~cleanup })"]])))
    );
    assert_eq!(
        marked(
            "lapply(xs, function(x) { y <- x + 1 })",
            "lapply(xs, function(x) { y <- x\n+ 1 })",
            &R
        ),
        Some((lines(&[&["~+ 1 })"]]), lines(&[&[], &["~+ 1 })"]])))
    );
}

#[test]
fn a_call_inside_a_body_still_joins_its_lines() {
    assert_eq!(
        marked(
            "run(() => { go(a, b) })",
            "run(() => { go(a,\nb) })",
            &JAVASCRIPT
        ),
        Some((lines(&[&[]]), lines(&[&[], &[]])))
    );
}

/// Whitespace changed inside code that was also commented out is part of
/// the one changed mark, never a second mark inside it.
#[test]
fn commented_out_code_with_new_spacing_is_one_changed_mark() {
    assert_eq!(
        marked("x(); y ();", "x(); // y();", &C_LIKE),
        Some((lines(&[&["y ();"]]), lines(&[&["// y();"]])))
    );
}

#[test]
fn a_join_onto_a_heading_is_moved() {
    assert_eq!(
        marked("# Title\ntext", "# Title text", &PROSE),
        Some((lines(&[&[], &["~text"]]), lines(&[&["~text"]])))
    );
}

/// The search's own check stops a long block mid-match, after the check
/// `compare_block` makes before it starts.
#[test]
fn a_comparison_cancelled_mid_match_stops() {
    let cancel = CancellationToken::new();
    cancel.cancel();
    let old: Vec<u32> = (0..200).collect();
    let new: Vec<u32> = (1000..1200).collect();
    assert!(matched_pairs(&old, &new, &cancel).is_err());
}

/// A comment line removed whole is marked whole: its continuation marker is
/// layout only while some of the comment stays.
#[test]
fn a_comment_line_that_changed_whole_is_marked_with_its_marker() {
    assert_eq!(
        marked(
            "// Tracking is process-wide. Tests can\n// inflate a sample.\nlet a = 1;",
            "let a = 2;",
            &RUST
        ),
        Some((
            lines(&[
                &["// Tracking is process-wide. Tests can"],
                &["// inflate a sample."],
                &["1"]
            ]),
            lines(&[&["2"]])
        ))
    );
    // A rewrapped comment that kept a word on the line keeps its marker plain.
    assert_eq!(
        marked(
            "// one two\n// three four",
            "// one two\n// three five",
            &RUST
        ),
        Some((lines(&[&[], &["four"]]), lines(&[&[], &["five"]])))
    );
}

/// A continuation line reworded on both sides is still a comment, so its
/// marker stays plain on both, as a comment's first line does.
#[test]
fn a_reworded_continuation_line_marks_only_its_words() {
    assert_eq!(
        marked("// one\n// two", "// one\n// three", &RUST),
        Some((lines(&[&[], &["two"]]), lines(&[&[], &["three"]])))
    );
    assert_eq!(
        marked("/* one\n * two */", "/* one\n * three */", &C_LIKE),
        Some((lines(&[&[], &["two"]]), lines(&[&[], &["three"]])))
    );
}

/// Code commented out or in under a comment keeps its words matched, so the
/// marker is whitespace's to mark, once, with whitespace changes shown.
#[test]
fn uncommenting_a_line_under_a_comment_marks_no_text_twice() {
    for (old, new) in [
        ("// note\n// foo", "// note\nfoo"),
        ("// note\nfoo", "// note\n// foo"),
    ] {
        for ignore_whitespace in [false, true] {
            let marks =
                marked_with(old, new, &RUST, false, ignore_whitespace).expect("a judged block");
            for side in [&marks.0, &marks.1] {
                assert!(
                    side[1].iter().any(|text| text.contains("foo")),
                    "{old:?} -> {new:?}: {marks:?}"
                );
            }
        }
    }
}
