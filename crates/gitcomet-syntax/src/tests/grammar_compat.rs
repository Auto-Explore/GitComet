use super::prepared_documents::VUE_SFC_FIXTURE;
use super::*;

#[test]
fn vendored_rust_query_compiles() {
    let lang: tree_sitter::Language = tree_sitter_rust::LANGUAGE.into();
    let source = RUST_HIGHLIGHTS_QUERY;
    tree_sitter::Query::new(&lang, source).expect("vendored Rust highlights.scm should compile");
}

#[test]
fn vendored_css_query_compiles() {
    let lang: tree_sitter::Language = tree_sitter_css::LANGUAGE.into();
    let source = CSS_HIGHLIGHTS_QUERY;
    tree_sitter::Query::new(&lang, source).expect("vendored CSS highlights.scm should compile");
}

#[test]
fn vendored_bash_query_compiles() {
    let lang: tree_sitter::Language = tree_sitter_bash::LANGUAGE.into();
    tree_sitter::Query::new(&lang, BASH_HIGHLIGHTS_QUERY)
        .expect("vendored Bash highlights.scm should compile");
}

#[test]
fn vendored_html_query_compiles() {
    let lang: tree_sitter::Language = tree_sitter_html::LANGUAGE.into();
    let source = HTML_HIGHLIGHTS_QUERY;
    tree_sitter::Query::new(&lang, source).expect("vendored HTML highlights.scm should compile");
}

#[test]
fn vendored_html_injections_query_compiles() {
    let lang: tree_sitter::Language = tree_sitter_html::LANGUAGE.into();
    tree_sitter::Query::new(&lang, HTML_INJECTIONS_QUERY)
        .expect("vendored HTML injections.scm should compile");
}

/// The Vue grammar is the one grammar we vendor rather than pull from
/// crates.io, so nothing external will tell us when it stops matching the
/// workspace `tree-sitter`. It binds through `tree-sitter-language`, which
/// means a tree-sitter upgrade only stays safe while this holds.
#[test]
fn vendored_vue_grammar_is_abi_compatible_with_workspace_tree_sitter() {
    let vue: tree_sitter::Language = tree_sitter_vue::LANGUAGE.into();
    let abi = vue.abi_version();
    assert!(
        (tree_sitter::MIN_COMPATIBLE_LANGUAGE_VERSION..=tree_sitter::LANGUAGE_VERSION)
            .contains(&abi),
        "vendored Vue grammar ABI {abi} is outside the range this tree-sitter supports \
             ({}..={}); regenerate vendor/tree-sitter-vue with a newer tree-sitter-cli",
        tree_sitter::MIN_COMPATIBLE_LANGUAGE_VERSION,
        tree_sitter::LANGUAGE_VERSION,
    );
}

// There is deliberately no test comparing the vendored ABI against the
// crates.io grammars'. Being *older* than tree-sitter-html is not a defect
// -- ABI versions stay supported across a wide range, which is exactly what
// the test above checks. Asserting `vue.abi >= html.abi` would instead turn
// any routine `cargo update` that bumps an unrelated grammar into a red CI
// while Vue still parses perfectly.

/// Every grammar in `vendor/` loads with the workspace's tree-sitter.
///
/// The vendored crates depend on `tree-sitter-language`, not on
/// `tree-sitter`, so nothing in cargo's resolution notices when a grammar's
/// generated ABI drifts out of range -- it fails at `set_language`, at run
/// time, on whichever file the user happened to open.
#[test]
fn vendored_grammars_are_abi_compatible_with_workspace_tree_sitter() {
    // (label, vendor directory, language) -- the directory is what the
    // failure message tells the reader to regenerate, and two crates hold
    // more than one grammar.
    let vendored: &[(&str, &str, tree_sitter::Language)] = &[
        ("asm", "tree-sitter-asm", tree_sitter_asm::LANGUAGE.into()),
        (
            "razor",
            "tree-sitter-razor-modern",
            tree_sitter_razor_modern::LANGUAGE.into(),
        ),
        (
            "c-sharp",
            "tree-sitter-c-sharp",
            tree_sitter_c_sharp::LANGUAGE.into(),
        ),
        (
            "caddyfile",
            "tree-sitter-caddyfile",
            tree_sitter_caddyfile::LANGUAGE.into(),
        ),
        ("cil", "tree-sitter-cil", tree_sitter_cil::LANGUAGE.into()),
        (
            "coffee",
            "tree-sitter-coffee",
            tree_sitter_coffee::LANGUAGE.into(),
        ),
        ("cpp", "tree-sitter-cpp", tree_sitter_cpp::LANGUAGE.into()),
        (
            "crontab",
            "tree-sitter-crontab",
            tree_sitter_crontab::LANGUAGE.into(),
        ),
        ("css", "tree-sitter-css", tree_sitter_css::LANGUAGE.into()),
        ("csv", "tree-sitter-csv", tree_sitter_csv::LANGUAGE.into()),
        ("cue", "tree-sitter-cue", tree_sitter_cue::LANGUAGE.into()),
        (
            "dhall",
            "tree-sitter-dhall",
            tree_sitter_dhall::LANGUAGE.into(),
        ),
        (
            "ebnf",
            "tree-sitter-ebnf",
            tree_sitter_ebnf::LANGUAGE.into(),
        ),
        (
            "fsharp",
            "tree-sitter-fsharp",
            tree_sitter_fsharp::LANGUAGE_FSHARP.into(),
        ),
        (
            "fsharp (signature)",
            "tree-sitter-fsharp",
            tree_sitter_fsharp::LANGUAGE_SIGNATURE.into(),
        ),
        (
            "gitignore",
            "tree-sitter-gitignore",
            tree_sitter_gitignore::LANGUAGE.into(),
        ),
        (
            "haskell",
            "tree-sitter-haskell",
            tree_sitter_haskell::LANGUAGE.into(),
        ),
        (
            "html",
            "tree-sitter-html",
            tree_sitter_html::LANGUAGE.into(),
        ),
        (
            "janet-simple",
            "tree-sitter-janet-simple",
            tree_sitter_janet_simple::LANGUAGE.into(),
        ),
        (
            "jinja-dialects",
            "tree-sitter-jinja-dialects",
            tree_sitter_jinja_dialects::LANGUAGE.into(),
        ),
        (
            "julia",
            "tree-sitter-julia",
            tree_sitter_julia::LANGUAGE.into(),
        ),
        (
            "just",
            "tree-sitter-just",
            tree_sitter_just::LANGUAGE.into(),
        ),
        ("kdl", "tree-sitter-kdl", tree_sitter_kdl::LANGUAGE.into()),
        (
            "kotlin-sg",
            "tree-sitter-kotlin-sg",
            tree_sitter_kotlin_sg::LANGUAGE.into(),
        ),
        (
            "latex",
            "tree-sitter-latex",
            tree_sitter_latex::LANGUAGE.into(),
        ),
        (
            "objc",
            "tree-sitter-objc",
            tree_sitter_objc::LANGUAGE.into(),
        ),
        (
            "ocaml",
            "tree-sitter-ocaml",
            tree_sitter_ocaml::LANGUAGE_OCAML.into(),
        ),
        (
            "ocaml (interface)",
            "tree-sitter-ocaml",
            tree_sitter_ocaml::LANGUAGE_OCAML_INTERFACE.into(),
        ),
        (
            "ocaml (type)",
            "tree-sitter-ocaml",
            tree_sitter_ocaml::LANGUAGE_OCAML_TYPE.into(),
        ),
        (
            "php",
            "tree-sitter-php",
            tree_sitter_php::LANGUAGE_PHP.into(),
        ),
        (
            "php (only)",
            "tree-sitter-php",
            tree_sitter_php::LANGUAGE_PHP_ONLY.into(),
        ),
        (
            "powershell",
            "tree-sitter-powershell",
            tree_sitter_powershell::LANGUAGE.into(),
        ),
        (
            "properties",
            "tree-sitter-properties",
            tree_sitter_properties::LANGUAGE.into(),
        ),
        ("ron", "tree-sitter-ron", tree_sitter_ron::LANGUAGE.into()),
        (
            "ruby",
            "tree-sitter-ruby",
            tree_sitter_ruby::LANGUAGE.into(),
        ),
        (
            "rust",
            "tree-sitter-rust",
            tree_sitter_rust::LANGUAGE.into(),
        ),
        (
            "scala",
            "tree-sitter-scala",
            tree_sitter_scala::LANGUAGE.into(),
        ),
        (
            "sequel",
            "tree-sitter-sequel",
            tree_sitter_sequel::LANGUAGE.into(),
        ),
        (
            "smali",
            "tree-sitter-smali",
            tree_sitter_smali::LANGUAGE.into(),
        ),
        (
            "solidity",
            "tree-sitter-solidity",
            tree_sitter_solidity::LANGUAGE.into(),
        ),
        (
            "spirv",
            "tree-sitter-spirv",
            tree_sitter_spirv::LANGUAGE.into(),
        ),
        (
            "swift",
            "tree-sitter-swift",
            tree_sitter_swift::LANGUAGE.into(),
        ),
        (
            "typescript",
            "tree-sitter-typescript",
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        ),
        (
            "typescript (tsx)",
            "tree-sitter-typescript",
            tree_sitter_typescript::LANGUAGE_TSX.into(),
        ),
        ("v", "tree-sitter-v", tree_sitter_v::LANGUAGE.into()),
        ("vue", "tree-sitter-vue", tree_sitter_vue::LANGUAGE.into()),
        ("wat", "tree-sitter-wat", tree_sitter_wat::LANGUAGE.into()),
    ];
    for (name, dir, language) in vendored {
        let abi = language.abi_version();
        assert!(
            (tree_sitter::MIN_COMPATIBLE_LANGUAGE_VERSION..=tree_sitter::LANGUAGE_VERSION)
                .contains(&abi),
            "vendored {name} grammar ABI {abi} is outside the range this tree-sitter \
                 supports ({}..={}); regenerate vendor/{dir} with a newer \
                 tree-sitter-cli",
            tree_sitter::MIN_COMPATIBLE_LANGUAGE_VERSION,
            tree_sitter::LANGUAGE_VERSION,
        );
        let mut parser = tree_sitter::Parser::new();
        parser
            .set_language(language)
            .unwrap_or_else(|err| panic!("vendored {name} grammar should load: {err}"));
    }
}

/// The grammars vendored for the small-state retune stay retuned.
///
/// `LARGE_STATE_COUNT` is how many parse states got a dense `ts_parse_table`
/// row -- `SYMBOL_COUNT` * 2 bytes each -- instead of a compact
/// `ts_small_parse_table` entry. It is the one number in a generated parser
/// that says whether the retune survived, and regenerating with a stock
/// tree-sitter-cli silently multiplies it: F# goes from 2,542 back to 9,268,
/// and the release binary grows by about 21 MB with no other symptom. Nothing
/// else in the build would notice, because the parse trees are identical
/// either way -- that is the whole point of the transformation.
///
/// vendor/README.md has the patched-CLI recipe. If a bound here is exceeded
/// because the grammar itself was updated, re-measure and move the number;
/// if it is exceeded because the CLI was not patched, regenerate.
#[test]
fn vendored_grammars_keep_the_small_state_retune() {
    // (grammar directory under vendor/, LARGE_STATE_COUNT as regenerated at
    // TS_SMALL_STATE_THRESHOLD=128)
    const RETUNED: &[(&str, usize)] = &[
        ("tree-sitter-c-sharp", 2156),
        ("tree-sitter-razor-modern", 2818),
        ("tree-sitter-coffee", 42),
        ("tree-sitter-cpp", 845),
        ("tree-sitter-fsharp/fsharp", 2443),
        ("tree-sitter-fsharp/fsharp_signature", 2),
        ("tree-sitter-haskell", 117),
        ("tree-sitter-julia", 2069),
        ("tree-sitter-kotlin-sg", 1468),
        ("tree-sitter-objc", 2356),
        ("tree-sitter-ocaml/grammars/interface", 102),
        ("tree-sitter-ocaml/grammars/ocaml", 132),
        ("tree-sitter-ocaml/grammars/type", 100),
        ("tree-sitter-php/php", 331),
        ("tree-sitter-php/php_only", 287),
        ("tree-sitter-powershell", 83),
        ("tree-sitter-ruby", 741),
        ("tree-sitter-rust", 67),
        ("tree-sitter-scala", 556),
        ("tree-sitter-sequel", 10),
        ("tree-sitter-swift", 935),
        ("tree-sitter-typescript/tsx", 176),
        ("tree-sitter-typescript/typescript", 166),
    ];

    let vendor = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("vendor");
    for (grammar, expected_large_states) in RETUNED {
        let parser = vendor.join(grammar).join("src").join("parser.c");
        // The #defines are in the first few lines; these files run to tens of
        // megabytes, so read a prefix rather than the whole thing.
        let mut head = String::new();
        {
            use std::io::Read as _;
            let file = std::fs::File::open(&parser)
                .unwrap_or_else(|err| panic!("{} should exist: {err}", parser.display()));
            std::io::BufReader::new(file)
                .take(4096)
                .read_to_string(&mut head)
                .unwrap_or_else(|err| panic!("{} should be readable: {err}", parser.display()));
        }

        let large_states = head
            .lines()
            .find_map(|line| line.strip_prefix("#define LARGE_STATE_COUNT "))
            .and_then(|count| count.trim().parse::<usize>().ok())
            .unwrap_or_else(|| panic!("{} should define LARGE_STATE_COUNT", parser.display()));

        assert!(
            large_states <= *expected_large_states,
            "vendor/{grammar} has LARGE_STATE_COUNT {large_states}, above the {expected_large_states} \
                 it was vendored with -- it looks regenerated with a stock tree-sitter-cli. \
                 See vendor/README.md; the fix is to regenerate with \
                 TS_SMALL_STATE_THRESHOLD=128 against a patched tree-sitter-generate."
        );
    }
}

#[test]
fn vendored_asm_grammar_is_abi_compatible_with_workspace_tree_sitter() {
    let asm: tree_sitter::Language = tree_sitter_asm::LANGUAGE.into();
    let abi = asm.abi_version();
    assert!(
        (tree_sitter::MIN_COMPATIBLE_LANGUAGE_VERSION..=tree_sitter::LANGUAGE_VERSION)
            .contains(&abi),
        "vendored asm grammar ABI {abi} is outside the range this tree-sitter supports \
             ({}..={}); regenerate vendor/tree-sitter-asm with a newer tree-sitter-cli",
        tree_sitter::MIN_COMPATIBLE_LANGUAGE_VERSION,
        tree_sitter::LANGUAGE_VERSION,
    );
}

/// The two reasons vendor/tree-sitter-asm exists rather than the crates.io
/// crate, asserted from this side of the boundary.
///
/// `tree-sitter test` in that directory covers the same ground against the
/// grammar's own corpus; this covers it against the grammar GitComet
/// actually links, so a `cargo update` or a botched regeneration that
/// reverted either edit fails here rather than silently in a diff view.
#[test]
fn vendored_asm_grammar_parses_dotted_mnemonics_and_directives() {
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_asm::LANGUAGE.into())
        .expect("the vendored asm grammar should load");
    let source = concat!(
        ".section .text\n",
        ".LBB0_1:\n",
        "    .p2align 4\n",
        "    b.eq .LBB0_1\n",
        "main:\n",
        "    ret\n",
    );
    let tree = parser.parse(source, None).expect("asm should parse");
    assert!(
        !tree.root_node().has_error(),
        "upstream's `word` cannot span the dot in `b.eq`, and its `meta_ident` \
             is lowercase-only, so both of those lines error without the vendored \
             grammar's edits: {}",
        tree.root_node().to_sexp(),
    );
    assert!(
        tree.root_node().to_sexp().contains("mnemonic"),
        "the `mnemonic` token is what makes `b.eq` one node: {}",
        tree.root_node().to_sexp(),
    );
}

fn parse_vendored(language: tree_sitter::Language, source: &str) -> tree_sitter::Tree {
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&language)
        .expect("the vendored grammar should load");
    parser.parse(source, None).expect("the source should parse")
}

/// A heredoc word over 255 bytes parses instead of aborting.
///
/// Ruby 0.23.1's scanner serialized the word length in one byte, so a longer
/// word failed its own `assert(size == length)` on deserialize -- a SIGABRT,
/// since nothing defines NDEBUG. See vendor/tree-sitter-ruby.
#[test]
fn vendored_ruby_grammar_survives_a_heredoc_word_over_255_bytes() {
    let word = "A".repeat(300);
    let source = format!("x = <<~{word}\n  body\n{word}\nputs x\n");
    let tree = parse_vendored(tree_sitter_ruby::LANGUAGE.into(), &source);
    let sexp = tree.root_node().to_sexp();
    assert!(!tree.root_node().has_error(), "{sexp}");
    assert!(sexp.contains("heredoc_body"), "{sexp}");
}

/// Concurrent `.properties` parses all finish with the single-threaded tree.
///
/// Upstream 0.3.0's scanner kept its `_eof` flag in a C global, so a racing
/// parse could emit a second `_eof` at end of input and replay it from the
/// token cache forever. See vendor/tree-sitter-properties.
#[test]
fn vendored_properties_grammar_parses_concurrently() {
    use std::sync::atomic::{AtomicBool, Ordering};
    // A 3-byte parse takes microseconds; only the loop can miss this.
    const PARSE_BUDGET: Duration = Duration::from_secs(1);
    // Unfixed, this caught the loop in 10/10 runs pinned to 2 or to 4 CPUs.
    const RUN_FOR: Duration = Duration::from_millis(300);
    const THREADS: usize = 4;

    let language: tree_sitter::Language = tree_sitter_properties::LANGUAGE.into();
    let expected = parse_vendored(language.clone(), "a=b")
        .root_node()
        .to_sexp();
    let stop = Arc::new(AtomicBool::new(false));
    let deadline = Instant::now() + RUN_FOR;
    let workers: Vec<_> = (0..THREADS)
        .map(|_| {
            let language = language.clone();
            let expected = expected.clone();
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || -> Result<(), String> {
                let mut parser = tree_sitter::Parser::new();
                parser
                    .set_language(&language)
                    .expect("the vendored grammar should load");
                let mut parses = 0usize;
                while Instant::now() < deadline && !stop.load(Ordering::Relaxed) {
                    // Ends right after a property, where `_eof` is valid.
                    let Some(tree) =
                        parse_treesitter_tree(&mut parser, b"a=b", None, Some(PARSE_BUDGET))
                    else {
                        stop.store(true, Ordering::Relaxed);
                        return Err(format!(
                            "a 3-byte parse ran past {PARSE_BUDGET:?} after {parses} parses"
                        ));
                    };
                    let sexp = tree.root_node().to_sexp();
                    if sexp != expected {
                        stop.store(true, Ordering::Relaxed);
                        return Err(format!("a parse produced {sexp} instead of {expected}"));
                    }
                    parses += 1;
                }
                Ok(())
            })
        })
        .collect();
    for worker in workers {
        if let Err(problem) = worker.join().expect("parse worker panicked") {
            panic!("{problem}, with {THREADS} threads parsing .properties at once");
        }
    }
}

/// An ordinary CSV field may hold a space, one character, or a leading digit.
///
/// The 1.2.0 `text` token required two characters, banned spaces and banned a
/// leading digit, so `New York` split into two fields and `B` did not parse at
/// all -- 43 ERROR nodes in the corpus sample. See vendor/tree-sitter-csv.
#[test]
fn vendored_csv_grammar_parses_spaces_and_short_fields() {
    let tree = parse_vendored(
        tree_sitter_csv::LANGUAGE.into(),
        "name,city,score\nB,New York,12\n",
    );
    let sexp = tree.root_node().to_sexp();
    assert!(!tree.root_node().has_error(), "{sexp}");
    let second_row = tree
        .root_node()
        .child(1)
        .expect("the document should have a second row");
    assert_eq!(
        second_row.named_child_count(),
        3,
        "`B,New York,12` is three fields: {sexp}"
    );
}

/// A NUL byte inside a comment or string is consumed rather than rescanned.
///
/// The scanner returned without advancing, so every later `/` rescanned up to
/// the NUL: quadratic, and 18 s on a 64 KB file. The bound here is loose on
/// purpose -- the fixed scanner does this in milliseconds, and the broken one
/// cannot come close whatever the machine is doing. See
/// vendor/tree-sitter-kotlin-sg.
#[test]
fn vendored_kotlin_grammar_does_not_rescan_a_nul_byte() {
    let source = format!("{}\0", "/*".repeat(16 * 1024));
    let started = std::time::Instant::now();
    parse_vendored(tree_sitter_kotlin_sg::LANGUAGE.into(), &source);
    let elapsed = started.elapsed();
    assert!(
        elapsed < std::time::Duration::from_secs(5),
        "parsing 32 KB of `/*` before a NUL took {elapsed:?}; the scanner is rescanning"
    );
}

/// A class with two modifiers is a declaration, not an infix expression.
///
/// Without the dynamic precedence this parsed as `infix_expression` with a
/// lambda body and no ERROR node, so the query coloured `public abstract class`
/// as three variables. See vendor/tree-sitter-kotlin-sg.
#[test]
fn vendored_kotlin_grammar_reads_modifier_led_declarations() {
    let tree = parse_vendored(
        tree_sitter_kotlin_sg::LANGUAGE.into(),
        "public abstract class B {}\ninternal open object First {}\n",
    );
    let sexp = tree.root_node().to_sexp();
    assert!(!tree.root_node().has_error(), "{sexp}");
    assert!(
        sexp.contains("class_declaration") && sexp.contains("object_declaration"),
        "both should be declarations: {sexp}"
    );
    assert!(
        !sexp.contains("infix_expression"),
        "neither should be an infix expression: {sexp}"
    );
}

/// `case <type> when <expr>:` keeps its `when_clause`.
///
/// This is the regression the retune itself caused: regenerating with
/// tree-sitter-cli 0.26.13 built a different automaton than upstream ships
/// (STATE_COUNT 8500 against 8495) and turned this line into two ERROR nodes.
/// vendor/tree-sitter-c-sharp is generated with 0.26.5 for that reason.
#[test]
fn vendored_csharp_grammar_parses_a_when_clause_on_a_type_pattern() {
    let tree = parse_vendored(
        tree_sitter_c_sharp::LANGUAGE.into(),
        "class C { int M(object o) { switch (o) { case string when IsOid(o): return 1; } return 0; } }",
    );
    let sexp = tree.root_node().to_sexp();
    assert!(!tree.root_node().has_error(), "{sexp}");
    assert!(sexp.contains("when_clause"), "{sexp}");
}

/// `(x) && y` is a logical AND, not a cast of `&y`.
///
/// 0.23.5 read it as a cast, with no ERROR to show for it. See
/// vendor/tree-sitter-c-sharp.
#[test]
fn vendored_csharp_grammar_reads_parenthesized_operand_before_logical_and() {
    let tree = parse_vendored(
        tree_sitter_c_sharp::LANGUAGE.into(),
        "class C { void M(object o, bool c) { if ((o) && c) {} } }",
    );
    let sexp = tree.root_node().to_sexp();
    assert!(!tree.root_node().has_error(), "{sexp}");
    assert!(
        sexp.contains("binary_expression") && !sexp.contains("cast_expression"),
        "{sexp}"
    );
}

/// Three CUE forms that the 2023 crates.io snapshot got silently wrong.
///
/// None of them produced an ERROR: `-2.5` split into `number` and a stray
/// `.5`, `b =~ "x"` became a field plus a unary, and `b[2]` became a field plus
/// a list. dd7b90e also split `2Ki` into a number and a stray identifier.
/// See vendor/tree-sitter-cue.
#[test]
fn vendored_cue_grammar_reads_negative_floats_regex_match_and_indexing() {
    let tree = parse_vendored(
        tree_sitter_cue::LANGUAGE.into(),
        "a: -2.5\nb: c =~ \"x\"\nd: e[2]\ntls?: string\nport!: int\nf: 2Ki\n",
    );
    let sexp = tree.root_node().to_sexp();
    assert!(!tree.root_node().has_error(), "{sexp}");
    // Since eefee1c, as in CUE's own parser, `-2.5` is a unary minus on one float.
    assert!(
        sexp.contains("(unary_expression argument: (float))"),
        "`-2.5` keeps its float whole: {sexp}"
    );
    assert!(
        sexp.contains("(si_unit (number) unit: (multiplier))"),
        "`2Ki` is one number with a multiplier: {sexp}"
    );
    assert!(sexp.contains("index_expression"), "{sexp}");
    assert!(
        sexp.contains("optional") && sexp.contains("required"),
        "`tls?:` and `port!:` are optional/required labels: {sexp}"
    );
}

/// `const` fields in a struct definition parse.
///
/// 0.23.1 produced two ERROR nodes here; it is the most common of the fixes
/// v0.25.0 brings. See vendor/tree-sitter-julia.
#[test]
fn vendored_julia_grammar_parses_const_struct_fields() {
    let tree = parse_vendored(
        tree_sitter_julia::LANGUAGE.into(),
        "struct S\n    const x::Int\n    y::Float64\nend\n",
    );
    assert!(
        !tree.root_node().has_error(),
        "{}",
        tree.root_node().to_sexp()
    );
}

/// KDL 2 syntax parses, and so does the KDL 1 it replaced.
///
/// Real `.kdl` files are split between the two versions, so v2.0.0 would not be
/// worth taking if it dropped v1. See vendor/tree-sitter-kdl.
#[test]
fn vendored_kdl_grammar_parses_both_kdl_versions() {
    let v2 = parse_vendored(
        tree_sitter_kdl::LANGUAGE.into(),
        "node #true #null (u8)3 key=#false {\n  child \"a\"\n}\n",
    );
    assert!(!v2.root_node().has_error(), "{}", v2.root_node().to_sexp());

    let v1 = parse_vendored(
        tree_sitter_kdl::LANGUAGE.into(),
        "node true null key=false {\n  child r#\"raw\"#\n}\n",
    );
    assert!(!v1.root_node().has_error(), "{}", v1.root_node().to_sexp());
}

/// The KDL query compiles promptly.
///
/// Every `node` pattern in it is anchored on the `name:` field. Matching a
/// `node` child positionally instead makes tree-sitter enumerate the node's
/// possible children, and on this grammar that takes seconds -- minutes for
/// `(node (node_field ...))`. It is a startup cost paid on the first `.kdl`
/// file opened, so it is worth a tripwire.
#[test]
fn kdl_highlights_query_compiles_promptly() {
    let lang: tree_sitter::Language = tree_sitter_kdl::LANGUAGE.into();
    let started = std::time::Instant::now();
    tree_sitter::Query::new(&lang, KDL_HIGHLIGHTS_QUERY)
        .expect("vendored KDL highlights.scm should compile");
    let elapsed = started.elapsed();
    assert!(
        elapsed < std::time::Duration::from_secs(2),
        "the KDL highlights query took {elapsed:?} to compile; a `node` pattern lost its `name:` field"
    );
}

#[test]
fn vendored_cue_query_compiles() {
    let lang: tree_sitter::Language = tree_sitter_cue::LANGUAGE.into();
    tree_sitter::Query::new(&lang, CUE_HIGHLIGHTS_QUERY)
        .expect("vendored CUE highlights.scm should compile");
}

#[test]
fn vendored_swift_queries_compile() {
    let lang: tree_sitter::Language = tree_sitter_swift::LANGUAGE.into();
    // `nil` became `nil_literal` upstream, so this query and the grammar have to
    // be updated together or the app panics on the first Swift file.
    tree_sitter::Query::new(&lang, tree_sitter_swift::HIGHLIGHTS_QUERY)
        .expect("vendored Swift highlights.scm should compile");
    tree_sitter::Query::new(&lang, tree_sitter_swift::INJECTIONS_QUERY)
        .expect("vendored Swift injections.scm should compile");
}

/// Swift's `try!` keeps its `!`, and a prefix operator binds to the whole
/// navigation expression.
///
/// `-v.x` parsed as `(-v).x` before. The `try!` half is also the observable
/// end of the LLP64 shift fix: where that undefined shift folds to zero, the
/// scanner stops suppressing `!` after `try` and this parses as `try (!foo)()`.
#[test]
fn vendored_swift_grammar_reads_try_bang_and_prefix_navigation() {
    let tree = parse_vendored(
        tree_sitter_swift::LANGUAGE.into(),
        "func f(v: P) -> Int {\n  let a = try! g()\n  let b = -v.x\n  return b\n}\n",
    );
    let sexp = tree.root_node().to_sexp();
    assert!(!tree.root_node().has_error(), "{sexp}");
    assert!(
        sexp.contains("prefix_expression"),
        "`-v.x` is a prefix expression over the navigation: {sexp}"
    );
}

/// Two Scala forms that used to ERROR, one per fix family.
///
/// `implicit` in front of a parenthesized lambda parameter list, and a
/// multi-statement `while` body. See vendor/tree-sitter-scala.
#[test]
fn vendored_scala_grammar_closes_two_parse_gaps() {
    let tree = parse_vendored(
        tree_sitter_scala::LANGUAGE.into(),
        "object A {\n  val f = implicit (x: Int) => x\n  def g(c: Boolean): Unit =\n    while (c) {\n      println(1)\n      println(2)\n    }\n}\n",
    );
    assert!(
        !tree.root_node().has_error(),
        "{}",
        tree.root_node().to_sexp()
    );
}

/// Backtick-quoted identifiers and `HAVING` without `GROUP BY`.
///
/// Both produced two ERROR nodes on 0.3.11. See vendor/tree-sitter-sequel.
#[test]
fn vendored_sequel_grammar_parses_backticks_and_bare_having() {
    let backticks = parse_vendored(
        tree_sitter_sequel::LANGUAGE.into(),
        "SELECT `my col`, `a-b` FROM `tbl`;",
    );
    assert!(
        !backticks.root_node().has_error(),
        "{}",
        backticks.root_node().to_sexp()
    );

    let having = parse_vendored(
        tree_sitter_sequel::LANGUAGE.into(),
        "SELECT x, count(*) FROM t HAVING count(*) > 1;",
    );
    assert!(
        !having.root_node().has_error(),
        "{}",
        having.root_node().to_sexp()
    );
}

/// `static member val` is an auto-property, not a method named `val`.
///
/// Reading it as a method swallowed the declaration that followed into an
/// application expression, with no ERROR node. See vendor/tree-sitter-fsharp.
#[test]
fn vendored_fsharp_grammar_reads_static_member_val() {
    let tree = parse_vendored(
        tree_sitter_fsharp::LANGUAGE_FSHARP.into(),
        "type Counter() =\n    static member val Count = 0 with get, set\n    member this.Bump() = 1\n",
    );
    let sexp = tree.root_node().to_sexp();
    assert!(!tree.root_node().has_error(), "{sexp}");
    assert_eq!(
        sexp.matches("member_defn").count(),
        2,
        "the second member must not be swallowed by the first: {sexp}"
    );
}

#[test]
fn vendored_fsharp_grammar_parses_let_in_after_if_and_multiline_quotations() {
    let tree = parse_vendored(
        tree_sitter_fsharp::LANGUAGE_FSHARP.into(),
        "let f c = let x = if c then 1 else 2 in x\n\
         let quote = <@\n    let x = 1\n    x + 1\n@>\n",
    );
    let sexp = tree.root_node().to_sexp();
    assert!(!tree.root_node().has_error(), "{sexp}");
    assert!(sexp.contains("if_expression"), "{sexp}");
    assert!(sexp.contains("literal_expression"), "{sexp}");
}

#[test]
fn vendored_haskell_grammar_names_type_synonyms_and_highlights_cases() {
    let tree = parse_vendored(tree_sitter_haskell::LANGUAGE.into(), "type Name = String\n");
    let sexp = tree.root_node().to_sexp();
    assert!(!tree.root_node().has_error(), "{sexp}");
    assert!(sexp.contains("type_synonym"), "{sexp}");

    let lines = [
        "{-# LANGUAGE LambdaCase #-}",
        "choose = \\cases",
        "  Just x -> x",
        "  Nothing -> 0",
    ];
    let doc = prepare_test_document(DiffSyntaxLanguage::Haskell, &lines.join("\n"));
    let kinds = token_kinds_for_line_fragment(doc, 1, lines[1], "cases");
    assert!(
        kinds.contains(&SyntaxTokenKind::KeywordControl),
        "{kinds:?}"
    );
}

#[test]
fn vendored_ocaml_scanner_handles_deeply_nested_comments() {
    // Recursive scanning exhausted the test thread's stack at this depth.
    let comment = format!("{} text {}\n", "(*".repeat(32_768), "*)".repeat(32_768));
    for (language, suffix) in [
        (tree_sitter_ocaml::LANGUAGE_OCAML, "let x = 1\n"),
        (tree_sitter_ocaml::LANGUAGE_OCAML_INTERFACE, "val x : int\n"),
        (tree_sitter_ocaml::LANGUAGE_OCAML_TYPE, "int\n"),
    ] {
        let tree = parse_vendored(language.into(), &format!("{comment}{suffix}"));
        let root = tree.root_node();
        assert!(!root.has_error(), "{}", root.to_sexp());
        let first = root
            .named_child(0)
            .expect("the leading comment should exist");
        assert_eq!(first.kind(), "comment");
        assert_eq!(first.end_byte(), comment.len() - 1);
    }
}

#[test]
fn vendored_php_grammar_parses_group_uses_clone_arguments_and_nowdoc_closers() {
    let tree = parse_vendored(
        tree_sitter_php::LANGUAGE_PHP.into(),
        "<?php\nuse \\Foo\\{Bar, Baz};\n\
         clone($a, withProperties: ['b' => 1]);\n\
         get_post($id, OBJECT, 'edit');\n\
         $a = <<<'SQL'\nx\nSQL.PHP_EOL;\n",
    );
    let sexp = tree.root_node().to_sexp();
    assert!(!tree.root_node().has_error(), "{sexp}");
    assert!(sexp.contains("clone_expression arguments:"), "{sexp}");
    assert!(sexp.contains("nowdoc"), "{sexp}");
}

#[test]
fn vendored_swift_grammar_parses_sending_inline_arrays_and_unsafe_expressions() {
    let tree = parse_vendored(
        tree_sitter_swift::LANGUAGE.into(),
        "func send(_ value: sending Foo) -> sending Foo {\n\
         let numbers: [3 of Int] = [1, 2, 3]\n\
         let result = unsafe read(value)\n\
         return copy result\n}\n",
    );
    let sexp = tree.root_node().to_sexp();
    assert!(!tree.root_node().has_error(), "{sexp}");
    assert!(sexp.contains("unsafe_expression"), "{sexp}");
    assert!(sexp.contains("array_type"), "{sexp}");

    let line = "let result = unsafe read(value)";
    let doc = prepare_test_document(DiffSyntaxLanguage::Swift, line);
    let kinds = token_kinds_for_line_fragment(doc, 0, line, "unsafe");
    assert!(kinds.contains(&SyntaxTokenKind::Keyword), "{kinds:?}");
}

#[test]
fn vendored_vue_grammar_parses_with_workspace_tree_sitter() {
    let source = concat!(
        "<template>\n",
        "  <p v-if=\"ok\">{{ msg }}</p>\n",
        "</template>\n",
        "\n",
        "<script setup lang=\"ts\">\n",
        "const msg: string = 'hi';\n",
        "</script>\n",
    );
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_vue::LANGUAGE.into())
        .expect("vendored Vue grammar should load into the workspace tree-sitter");
    let tree = parser
        .parse(source, None)
        .expect("vendored Vue grammar should parse an SFC");
    assert!(
        !tree.root_node().has_error(),
        "vendored Vue grammar produced an ERROR node for a well-formed SFC: {}",
        tree.root_node().to_sexp(),
    );
}

/// Every language the Vue injections name has to be a language this
/// repository actually ships a grammar for, or the injection silently
/// no-ops. Reading the targets back off the compiled query keeps this
/// honest when the query changes.
#[test]
fn vue_injection_targets_resolve_to_working_grammars() {
    let lang: tree_sitter::Language = tree_sitter_vue::LANGUAGE.into();
    let query = tree_sitter::Query::new(&lang, VUE_INJECTIONS_QUERY)
        .expect("vendored Vue injections.scm should compile");

    let mut checked = 0;
    for pattern_ix in 0..query.pattern_count() {
        for setting in query.property_settings(pattern_ix) {
            if setting.key.as_ref() != "injection.language" {
                continue;
            }
            let Some(value) = setting.value.as_deref() else {
                continue;
            };
            let language = diff_syntax_language_for_code_fence_info(value).unwrap_or_else(|| {
                panic!("vue_injections.scm names an unknown injection language {value:?}")
            });
            assert!(
                tree_sitter_highlight_spec(language).is_some(),
                "vue_injections.scm injects {value:?}, but {language:?} has no grammar wired up",
            );
            checked += 1;
        }
    }
    assert!(
        checked >= 5,
        "expected several `#set! injection.language` targets in vue_injections.scm, found {checked}"
    );
}

/// The point of `request_highlight_spec_warmup` is to keep the expensive
/// specs off the render path, and the expensive one a `.vue` file reaches is
/// TypeScript (~86ms cold to compile, against Vue's own ~3ms). The warm-up
/// discovers its targets by walking `#set! injection.language` on the
/// compiled query, so a query edit that moved TypeScript behind an
/// `@injection.language` capture would silently stop warming it and put the
/// stall back. Assert it stays reachable the way the warm-up can see it.
#[test]
fn vue_spec_warmup_reaches_typescript_through_a_set_directive() {
    let lang: tree_sitter::Language = tree_sitter_vue::LANGUAGE.into();
    let query = tree_sitter::Query::new(&lang, VUE_INJECTIONS_QUERY)
        .expect("vendored Vue injections.scm should compile");

    let mut warmable = Vec::new();
    for pattern_ix in 0..query.pattern_count() {
        for setting in query.property_settings(pattern_ix) {
            if setting.key.as_ref() != "injection.language" {
                continue;
            }
            if let Some(language) = setting
                .value
                .as_deref()
                .and_then(diff_syntax_language_for_code_fence_info)
            {
                warmable.push(language);
            }
        }
    }

    assert!(
        warmable.contains(&DiffSyntaxLanguage::TypeScript),
        "TypeScript must stay reachable from a `#set! injection.language` in \
             vue_injections.scm, or the warm-up cannot pre-build the one spec that \
             actually costs anything. Reachable targets: {warmable:?}"
    );
    for language in warmable {
        assert!(
            tree_sitter_highlight_spec(language).is_some(),
            "the warm-up would try to build {language:?}, which has no grammar wired up",
        );
    }
}

/// The warm-up runs on its own thread and races the render path by design.
/// This is a smoke test for the plumbing: repeated requests must be cheap and
/// must not deadlock against `OnceLock::get_or_init` on this thread.
#[test]
fn highlight_spec_warmup_requests_are_idempotent() {
    for _ in 0..3 {
        for language in [
            DiffSyntaxLanguage::Vue,
            DiffSyntaxLanguage::Html,
            DiffSyntaxLanguage::Markdown,
            DiffSyntaxLanguage::Rust,
        ] {
            request_highlight_spec_warmup(language);
        }
    }

    // Touching a warmed language from this thread must still return a spec,
    // whether this thread or the warm-up thread won the race.
    assert!(tree_sitter_highlight_spec(DiffSyntaxLanguage::Vue).is_some());
    assert!(tree_sitter_highlight_spec(DiffSyntaxLanguage::TypeScript).is_some());
}

/// `lang="…"` values are read out of the document at runtime, so unlike the
/// `#set!` targets above they cannot be enumerated from the query. Drive
/// them end to end instead: build a real SFC for each value and check the
/// block actually came out highlighted. Asserting on
/// `diff_syntax_language_for_code_fence_info` alone would not do -- that is
/// only half the path, and it would keep passing if the query rule that
/// forwards the attribute were deleted.
#[test]
fn vue_lang_attribute_values_highlight_their_block() {
    // (lang, block body, tag, kind the injected grammar must produce)
    let cases: &[(&str, &str, &str, SyntaxTokenKind)] = &[
        (
            "css",
            ".a { color: red; }",
            "style",
            SyntaxTokenKind::Property,
        ),
        (
            "scss",
            ".a { color: red; }",
            "style",
            SyntaxTokenKind::Property,
        ),
        (
            "less",
            ".a { color: red; }",
            "style",
            SyntaxTokenKind::Property,
        ),
        (
            "postcss",
            ".a { color: red; }",
            "style",
            SyntaxTokenKind::Property,
        ),
        (
            "sass",
            ".a { color: red; }",
            "style",
            SyntaxTokenKind::Property,
        ),
        (
            "ts",
            "const value = 42;",
            "script",
            SyntaxTokenKind::Keyword,
        ),
        (
            "js",
            "const value = 42;",
            "script",
            SyntaxTokenKind::Keyword,
        ),
        (
            "tsx",
            "const value = 42;",
            "script",
            SyntaxTokenKind::Keyword,
        ),
        (
            "jsx",
            "const value = 42;",
            "script",
            SyntaxTokenKind::Keyword,
        ),
        // Not in any `#any-of?` list anywhere: it resolves purely through the
        // shared alias table, which is the whole point of forwarding the
        // attribute verbatim rather than enumerating values in the query.
        (
            "typescript",
            "const value = 42;",
            "script",
            SyntaxTokenKind::Keyword,
        ),
        (
            "mts",
            "const value = 42;",
            "script",
            SyntaxTokenKind::Keyword,
        ),
    ];

    for (lang, body, tag, expected) in cases {
        let text = format!("<{tag} lang=\"{lang}\">\n{body}\n</{tag}>");
        let doc = prepare_test_document(DiffSyntaxLanguage::Vue, &text);
        let tokens = syntax_tokens_for_prepared_document_line(doc, 1)
            .unwrap_or_else(|| panic!("`lang=\"{lang}\"` body should have prepared tokens"));
        assert!(
            tokens.iter().any(|t| t.kind == *expected),
            "`<{tag} lang=\"{lang}\">` should inject a grammar producing {expected:?}, \
                 got: {tokens:?}"
        );
    }
}

/// The failure mode this guards is specific: the html base rules are vetoed
/// by `#not-match? "\\slang\\s*="`, so a `lang` the vue rules do not handle
/// used to lose the fallback *and* match nothing, leaving the block with no
/// highlighting whatsoever.
#[test]
fn vue_unknown_lang_attribute_does_not_silently_disable_highlighting() {
    // A value no grammar in this repo can serve: no injection is the correct
    // outcome, and the surrounding markup must keep working. (Asserting only
    // `is_some()` here would be vacuous -- a blank block returns `Some(vec![])`.)
    let doc = prepare_vue_document(&["<script lang=\"coffee\">", "x = 1", "</script>"]);
    let tokens = syntax_tokens_for_prepared_document_line(doc, 0)
        .expect("the opening tag should have prepared tokens");
    assert!(
        tokens.iter().any(|t| t.kind == SyntaxTokenKind::Tag),
        "an unservable lang must not disturb the host grammar: {tokens:?}"
    );

    // …and the servable-but-unenumerated case really does highlight.
    let doc = prepare_vue_document(&["<style lang=\"pcss\">", ".a { color: red; }", "</style>"]);
    let tokens = syntax_tokens_for_prepared_document_line(doc, 1)
        .expect("style body should have prepared tokens");
    assert!(
        tokens.iter().any(|t| t.kind == SyntaxTokenKind::Property),
        "`lang=\"pcss\"` resolves to Css through the alias table and must highlight: \
             {tokens:?}"
    );
}

/// The tree-sitter parser is a thread-local reused across languages, with a
/// fast path that skips `set_language`. Adding a grammar that is loaded a
/// different way (vendored, not from crates.io) should not disturb that.
#[test]
fn vue_documents_interleave_with_other_language_documents() {
    let vue = prepare_vue_document(VUE_SFC_FIXTURE);
    let html = prepare_html_document(&["<style>", "body { color: red; }", "</style>"]);
    let vue_again = prepare_vue_document(VUE_SFC_FIXTURE);

    assert!(
        syntax_tokens_for_prepared_document_line(html, 1)
            .expect("html line tokens should be available")
            .iter()
            .any(|t| t.kind == SyntaxTokenKind::Property),
        "an HTML document prepared after a Vue one should still highlight"
    );
    for doc in [vue, vue_again] {
        assert!(
            syntax_tokens_for_prepared_document_line(doc, 7)
                .expect("vue script line tokens should be available")
                .iter()
                .any(|t| t.kind == SyntaxTokenKind::Keyword),
            "Vue documents should still highlight when interleaved with other languages"
        );
    }
}

#[test]
fn vendored_vue_query_compiles() {
    let lang: tree_sitter::Language = tree_sitter_vue::LANGUAGE.into();
    tree_sitter::Query::new(&lang, VUE_HIGHLIGHTS_QUERY)
        .expect("vendored Vue highlights.scm should compile");
}

#[test]
fn vendored_vue_injections_query_compiles() {
    let lang: tree_sitter::Language = tree_sitter_vue::LANGUAGE.into();
    tree_sitter::Query::new(&lang, VUE_INJECTIONS_QUERY)
        .expect("vendored Vue injections.scm should compile");
}

/// vue_highlights.scm inlines queries/html_highlights.scm, because the Vue
/// grammar inherits html and TreesitterQueryAsset takes a single source.
/// Nothing structural keeps the copy honest, so an edit to the html file
/// that is not mirrored here would silently skip .vue files.
///
/// The check is order-sensitive on purpose. Rule order is load-bearing:
/// `normalize_non_overlapping_tokens` resolves overlaps last-capture-wins,
/// so the html `(attribute_value) @string` rule has to come *before* the
/// `@variable` directive override for the override to take effect. A
/// per-line containment check would pass on a reordered copy.
#[test]
fn vue_highlights_query_embeds_the_html_base_verbatim() {
    let html_rules = query_rule_lines(HTML_HIGHLIGHTS_QUERY);
    let vue_rules = query_rule_lines(VUE_HIGHLIGHTS_QUERY);
    assert!(
        !html_rules.is_empty(),
        "html_highlights.scm should not be comment-only"
    );

    let embedded = vue_rules
        .windows(html_rules.len())
        .any(|window| window == html_rules.as_slice());
    assert!(
        embedded,
        "vue_highlights.scm must contain queries/html_highlights.scm as a contiguous, \
             in-order block -- the Vue grammar inherits html, and rule order decides which \
             capture wins. Mirror the change into the `--- html base ---` section.\n\
             expected block:\n{html_rules:#?}\nvue rules:\n{vue_rules:#?}"
    );
}

/// `configure_query_cursor` caps in-progress matches at TS_QUERY_MATCH_LIMIT
/// and nothing consults `did_exceed_match_limit`, so an overflow silently
/// drops injections. The Vue injection query has the most patterns of any in
/// the repo and anchors several on very common template nodes, which makes
/// it the one most likely to hit the cap.
#[test]
fn vue_injection_query_stays_under_the_match_limit_on_a_dense_template() {
    let mut lines = vec!["<template>".to_string(), "  <ul>".to_string()];
    for ix in 0..120 {
        lines.push(format!(
            "    <li v-if=\"n{ix} > {ix}\" :key=\"k{ix}\" :class=\"[a{ix}, b{ix}]\" \
                 @click.stop=\"pick{ix}($event)\" #row=\"{{ v{ix} }}\">{{{{ n{ix} + 1 }}}}</li>"
        ));
    }
    lines.push("  </ul>".to_string());
    lines.push("</template>".to_string());
    let text = lines.join("\n");

    let (patterns, overflowed) = injection_matches(
        tree_sitter_vue::LANGUAGE.into(),
        VUE_INJECTIONS_QUERY,
        &text,
    );
    let matched = patterns.len();

    assert!(
        !overflowed,
        "the Vue injection query overflowed the {TS_QUERY_MATCH_LIMIT}-match in-progress \
             pool on a {}-line template; tree-sitter discards matches on overflow, so some \
             directives and interpolations would silently lose highlighting",
        lines.len(),
    );
    assert!(
        matched > 0,
        "the dense template should produce injection matches at all"
    );
}

#[test]
fn vendored_javascript_query_compiles() {
    let lang: tree_sitter::Language = tree_sitter_javascript::LANGUAGE.into();
    tree_sitter::Query::new(&lang, JAVASCRIPT_HIGHLIGHTS_QUERY)
        .expect("vendored JavaScript highlights.scm should compile against JS grammar");
}

#[test]
fn vendored_javascript_injections_query_compiles() {
    let lang: tree_sitter::Language = tree_sitter_javascript::LANGUAGE.into();
    tree_sitter::Query::new(&lang, JAVASCRIPT_INJECTIONS_QUERY)
        .expect("vendored JavaScript injections.scm should compile against JS grammar");
}

#[test]
fn vendored_typescript_query_compiles() {
    let lang: tree_sitter::Language = tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into();
    tree_sitter::Query::new(&lang, TYPESCRIPT_HIGHLIGHTS_QUERY)
        .expect("vendored TypeScript highlights.scm should compile");
}

#[test]
fn vendored_typescript_injections_query_compiles() {
    let lang: tree_sitter::Language = tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into();
    tree_sitter::Query::new(&lang, TYPESCRIPT_INJECTIONS_QUERY)
        .expect("vendored TypeScript injections.scm should compile");
}

#[test]
fn vendored_tsx_query_compiles() {
    let lang: tree_sitter::Language = tree_sitter_typescript::LANGUAGE_TSX.into();
    tree_sitter::Query::new(&lang, TSX_HIGHLIGHTS_QUERY)
        .expect("vendored TSX highlights.scm should compile");
}

#[test]
fn vendored_tsx_injections_query_compiles() {
    let lang: tree_sitter::Language = tree_sitter_typescript::LANGUAGE_TSX.into();
    tree_sitter::Query::new(&lang, TSX_INJECTIONS_QUERY)
        .expect("vendored TSX injections.scm should compile");
}

#[test]
fn vendored_go_queries_compile() {
    let lang: tree_sitter::Language = tree_sitter_go::LANGUAGE.into();
    tree_sitter::Query::new(&lang, GO_HIGHLIGHTS_QUERY)
        .expect("vendored Go highlights.scm should compile");
    tree_sitter::Query::new(&lang, GO_INJECTIONS_QUERY)
        .expect("vendored Go injections.scm should compile");
}

#[test]
fn vendored_json_query_compiles() {
    let lang: tree_sitter::Language = tree_sitter_json::LANGUAGE.into();
    tree_sitter::Query::new(&lang, JSON_HIGHLIGHTS_QUERY)
        .expect("vendored JSON highlights.scm should compile");
}

#[test]
fn vendored_python_query_compiles() {
    let lang: tree_sitter::Language = tree_sitter_python_orchard::LANGUAGE.into();
    tree_sitter::Query::new(&lang, PYTHON_HIGHLIGHTS_QUERY)
        .expect("vendored Python highlights.scm should compile");
}

#[test]
fn vendored_yaml_queries_compile() {
    let lang: tree_sitter::Language = tree_sitter_yaml::LANGUAGE.into();
    tree_sitter::Query::new(&lang, YAML_HIGHLIGHTS_QUERY)
        .expect("vendored YAML highlights.scm should compile");
    tree_sitter::Query::new(&lang, YAML_INJECTIONS_QUERY)
        .expect("vendored YAML injections.scm should compile");
}

#[test]
fn vendored_csharp_query_compiles() {
    let lang: tree_sitter::Language = tree_sitter_c_sharp::LANGUAGE.into();
    tree_sitter::Query::new(&lang, CSHARP_HIGHLIGHTS_QUERY)
        .expect("vendored C# highlights.scm should compile");
}

#[test]
fn vendored_c_queries_compile() {
    let lang: tree_sitter::Language = tree_sitter_c::LANGUAGE.into();
    tree_sitter::Query::new(&lang, C_HIGHLIGHTS_QUERY)
        .expect("vendored C highlights.scm should compile");
    tree_sitter::Query::new(&lang, C_INJECTIONS_QUERY)
        .expect("vendored C injections.scm should compile");
}

#[test]
fn vendored_cpp_queries_compile() {
    let lang: tree_sitter::Language = tree_sitter_cpp::LANGUAGE.into();
    tree_sitter::Query::new(&lang, CPP_HIGHLIGHTS_QUERY)
        .expect("vendored C++ highlights.scm should compile");
    tree_sitter::Query::new(&lang, CPP_INJECTIONS_QUERY)
        .expect("vendored C++ injections.scm should compile");
}

#[test]
fn vendored_injected_web_language_queries_compile() {
    let jsdoc_lang: tree_sitter::Language = tree_sitter_jsdoc::LANGUAGE.into();
    tree_sitter::Query::new(&jsdoc_lang, JSDOC_HIGHLIGHTS_QUERY)
        .expect("vendored JSDoc highlights.scm should compile");

    let regex_lang: tree_sitter::Language = tree_sitter_regex::LANGUAGE.into();
    tree_sitter::Query::new(&regex_lang, REGEX_HIGHLIGHTS_QUERY)
        .expect("vendored regex highlights.scm should compile");
}

#[test]
fn vendored_repo_queries_compile() {
    let markdown_lang: tree_sitter::Language = tree_sitter_md::LANGUAGE.into();
    tree_sitter::Query::new(&markdown_lang, MARKDOWN_HIGHLIGHTS_QUERY)
        .expect("Markdown block highlights.scm should compile");
    tree_sitter::Query::new(&markdown_lang, MARKDOWN_INJECTIONS_QUERY)
        .expect("Markdown block injections.scm should compile");

    let markdown_inline_lang: tree_sitter::Language = tree_sitter_md::INLINE_LANGUAGE.into();
    tree_sitter::Query::new(&markdown_inline_lang, MARKDOWN_INLINE_HIGHLIGHTS_QUERY)
        .expect("Markdown inline highlights.scm should compile");

    let diff_lang: tree_sitter::Language = tree_sitter_diff::LANGUAGE.into();
    tree_sitter::Query::new(&diff_lang, tree_sitter_diff::HIGHLIGHTS_QUERY)
        .expect("Diff highlights.scm should compile");

    let gitcommit_lang: tree_sitter::Language = tree_sitter_gitcommit::LANGUAGE.into();
    tree_sitter::Query::new(&gitcommit_lang, GITCOMMIT_HIGHLIGHTS_QUERY)
        .expect("Git commit highlights.scm should compile");

    let gomod_lang: tree_sitter::Language = tree_sitter_gomod::LANGUAGE.into();
    tree_sitter::Query::new(&gomod_lang, GOMOD_HIGHLIGHTS_QUERY)
        .expect("go.mod highlights.scm should compile");

    let gowork_lang: tree_sitter::Language = tree_sitter_gowork::LANGUAGE.into();
    tree_sitter::Query::new(&gowork_lang, GOWORK_HIGHLIGHTS_QUERY)
        .expect("go.work highlights.scm should compile");
}

#[test]
fn vendored_xml_query_compiles() {
    let lang: tree_sitter::Language = tree_sitter_xml::LANGUAGE_XML.into();
    tree_sitter::Query::new(&lang, XML_HIGHLIGHTS_QUERY)
        .expect("XML highlights.scm should compile against XML grammar");
}

#[test]
fn xml_treesitter_captures_tag_and_attribute() {
    let text = r#"<root attr="value">text</root>"#;
    let tokens = syntax_tokens_for_line(text, DiffSyntaxLanguage::Xml, DiffSyntaxMode::Auto);
    assert!(
        tokens.iter().any(|t| t.kind == SyntaxTokenKind::Tag),
        "XML should capture tags: {tokens:?}"
    );
    assert!(
        tokens.iter().any(|t| t.kind == SyntaxTokenKind::Property),
        "XML should capture attributes as properties: {tokens:?}"
    );
    assert!(
        tokens.iter().any(|t| t.kind == SyntaxTokenKind::String),
        "XML should capture attribute values as strings: {tokens:?}"
    );
}

#[test]
fn xml_treesitter_captures_comment() {
    let text = "<!-- a comment -->";
    let tokens = syntax_tokens_for_line(text, DiffSyntaxLanguage::Xml, DiffSyntaxMode::Auto);
    assert!(
        tokens.iter().any(|t| t.kind == SyntaxTokenKind::Comment),
        "XML should capture comments: {tokens:?}"
    );
}

/// SQL 0.3.13's own query colours integer and decimal literals; before it, its
/// Lua `%d` pattern never matched under tree-sitter's regex engine and a local
/// supplement stood in.
#[test]
fn sql_treesitter_colours_integer_and_decimal_literals() {
    let text = "SELECT 1, 2.5, '3' FROM t;";
    let tokens = syntax_tokens_for_line(text, DiffSyntaxLanguage::Sql, DiffSyntaxMode::Auto);
    let kind_of = |literal: &str| {
        tokens
            .iter()
            .find(|t| &text[t.range.clone()] == literal)
            .map(|t| t.kind)
    };
    assert_eq!(kind_of("1"), Some(SyntaxTokenKind::Number), "{tokens:?}");
    assert_eq!(kind_of("2.5"), Some(SyntaxTokenKind::Number), "{tokens:?}");
    assert_eq!(kind_of("'3'"), Some(SyntaxTokenKind::String), "{tokens:?}");
}

#[test]
fn javascript_treesitter_captures_function_and_keyword() {
    let text = "function foo() { return 42; }";
    let tokens = syntax_tokens_for_line(text, DiffSyntaxLanguage::JavaScript, DiffSyntaxMode::Auto);
    assert!(
        tokens.iter().any(|t| t.kind == SyntaxTokenKind::Function),
        "JS should capture function names: {tokens:?}"
    );
    assert!(
        tokens.iter().any(
            |t| t.kind == SyntaxTokenKind::Keyword || t.kind == SyntaxTokenKind::KeywordControl
        ),
        "JS should capture keywords: {tokens:?}"
    );
    assert!(
        tokens.iter().any(|t| t.kind == SyntaxTokenKind::Number),
        "JS should capture numbers: {tokens:?}"
    );
}

#[test]
fn typescript_treesitter_preserves_arrow_operator_inside_arrow_function() {
    let text = "const fn = (x: number): number => x + 1;";
    let tokens = syntax_tokens_for_line(text, DiffSyntaxLanguage::TypeScript, DiffSyntaxMode::Auto);
    assert!(
        tokens
            .iter()
            .any(|t| t.kind == SyntaxTokenKind::Function && &text[t.range.clone()] == "fn"),
        "TypeScript should capture the arrow function name, got: {tokens:?}"
    );
    assert!(
        tokens
            .iter()
            .any(|t| t.kind == SyntaxTokenKind::Operator && &text[t.range.clone()] == "=>"),
        "TypeScript should preserve the fat-arrow operator, got: {tokens:?}"
    );
}

#[test]
fn typescript_block_and_line_comments_among_object_properties_stay_comments() {
    let text = TS_COMPILER_OPTIONS_HELPERS;
    let lines: Vec<&str> = text.split('\n').collect();
    let document = prepare_test_document(DiffSyntaxLanguage::TypeScript, text);

    // Rows 5-8 and 35-38 are block comments, rows 14 and 23 line comments
    // (rows 23 and 36 hold backticks).
    for line_ix in (4..=7).chain([13, 22]).chain(34..=37) {
        let line = lines[line_ix];
        let tokens = syntax_tokens_for_prepared_document_line(document, line_ix)
            .unwrap_or_else(|| panic!("line {line_ix} tokens should be available"));
        let comment_start = line.len() - line.trim_start().len();
        assert!(
            tokens
                .iter()
                .any(|token| token.kind == SyntaxTokenKind::Comment
                    && token.range.start <= comment_start
                    && token.range.end >= line.len()),
            "row {} should be one comment span: {line:?} {tokens:?}",
            line_ix + 1
        );
        assert!(
            tokens
                .iter()
                .all(|token| token.kind == SyntaxTokenKind::Comment),
            "row {} should have no non-comment tokens: {line:?} {tokens:?}",
            line_ix + 1
        );
    }

    let row_15 = lines[14];
    assert_eq!(
        token_kinds_for_line_fragment(document, 14, row_15, "ignoreDeprecations"),
        vec![SyntaxTokenKind::Property],
    );
    assert_eq!(
        token_kinds_for_line_fragment(document, 14, row_15, "'6.0'"),
        vec![SyntaxTokenKind::String],
    );
}

#[test]
fn html_highlight_spec_compiles_injection_query() {
    let spec = tree_sitter_highlight_spec(DiffSyntaxLanguage::Html)
        .expect("HTML highlight spec should exist");
    assert!(
        spec.injection_query.is_some(),
        "HTML should compile and retain its vendored injections.scm"
    );
}

#[test]
fn javascript_highlight_spec_compiles_injection_query() {
    let spec = tree_sitter_highlight_spec(DiffSyntaxLanguage::JavaScript)
        .expect("JavaScript highlight spec should exist");
    assert!(
        spec.injection_query.is_some(),
        "JavaScript should compile and retain its injections.scm"
    );
}

fn capture_name_is_intentionally_ignored(name: &str) -> bool {
    // PowerShell tags `(array_expression)` `@array`, which spans the whole
    // `@(1, 2)` including the parens and the spaces between elements. There
    // is no kind that span should take -- colouring it at all swallows the
    // elements' own colours -- so it is left unmapped on purpose.
    name == "array"
        || name == "none"
        || name == "clean"
        || name == "assignvalue"
        || name == "embedded"
        || name == "error"
        || name == "nested"
        || name == "spell"
        || name == "nospell"
        || name == "injection.content"
        || name.starts_with("text.")
        || name.starts_with('_')
}

/// Predicates `Query::new` accepts but the engine never evaluates, so their
/// rule applies unconditionally. Each entry is (language, operator, rules,
/// why that is still right). Anything else fails: rewrite it with an evaluated
/// predicate (`#match?` for `#lua-match?`) or delete the rule.
const UNEVALUATED_PREDICATES: &[(DiffSyntaxLanguage, &str, usize, &str)] = &[
    // `#is-not? local` needs a locals query, which GitComet does not run. Each
    // rule also carries an evaluated `#match?`/`#eq?` that names the builtins.
    (
        DiffSyntaxLanguage::JavaScript,
        "is-not?",
        2,
        "an evaluated #match?/#eq? names the builtins",
    ),
    (
        DiffSyntaxLanguage::TypeScript,
        "is-not?",
        2,
        "an evaluated #match?/#eq? names the builtins",
    ),
    (
        DiffSyntaxLanguage::Tsx,
        "is-not?",
        2,
        "an evaluated #match?/#eq? names the builtins",
    ),
    (
        DiffSyntaxLanguage::Qml,
        "is-not?",
        2,
        "the TypeScript query it extends; an evaluated #match?/#eq? names the builtins",
    ),
    (
        DiffSyntaxLanguage::Nix,
        "is-not?",
        2,
        "an evaluated #match? names the builtins",
    ),
    (
        DiffSyntaxLanguage::Gleam,
        "is-not?",
        3,
        "it only drops calls of local closures, which are calls anyway",
    ),
    (
        DiffSyntaxLanguage::Julia,
        "has-ancestor?",
        1,
        "#any-of? limits it to `begin`/`end`, identifiers only inside an index",
    ),
    (
        DiffSyntaxLanguage::FSharp,
        "offset!",
        2,
        "the injected markdown/xml then starts at the comment marker, which it renders as text",
    ),
];

/// Captures a wired query emits that no kind maps, left plain on purpose.
const UNMAPPED_CAPTURES: &[(DiffSyntaxLanguage, &str)] = &[
    (DiffSyntaxLanguage::Gleam, "warning"),
    (DiffSyntaxLanguage::Dhall, "whole_identifier"),
    (DiffSyntaxLanguage::Cue, "symbol"),
];

/// `#set!` keys on highlight patterns, which GitComet never reads (it reads
/// settings on injection patterns only): (language, key, rules, why).
const UNREAD_HIGHLIGHT_SETTINGS: &[(DiffSyntaxLanguage, &str, usize, &str)] = &[(
    DiffSyntaxLanguage::Zig,
    "priority",
    1,
    "it lets escapes beat strings in nvim; here `(escape_sequence)` comes later and wins anyway",
)];

/// The (language, name) pairs in `found` that `allowed` does not explain with
/// the exact count, and the `allowed` rows nothing in `found` still needs.
fn unexplained(
    found: &[(DiffSyntaxLanguage, String)],
    allowed: &[(DiffSyntaxLanguage, &str, usize, &str)],
) -> Vec<String> {
    let mut unexplained: Vec<String> = found
        .iter()
        .filter(|(language, name)| {
            let count = found
                .iter()
                .filter(|other| other.0 == *language && &other.1 == name)
                .count();
            !allowed
                .iter()
                .any(|(l, n, c, _)| l == language && n == name && *c == count)
        })
        .map(|(language, name)| format!("{language:?} {name}"))
        .collect();
    unexplained.extend(
        allowed
            .iter()
            .filter(|(l, n, c, _)| {
                found
                    .iter()
                    .filter(|(language, name)| language == l && name == n)
                    .count()
                    != *c
            })
            .map(|(l, n, c, _)| format!("stale allowlist row: {l:?} {n} x{c}")),
    );
    unexplained.sort();
    unexplained.dedup();
    unexplained
}

#[test]
fn no_wired_query_relies_on_a_predicate_the_engine_skips() {
    let mut predicates: Vec<(DiffSyntaxLanguage, String)> = Vec::new();
    let mut settings: Vec<(DiffSyntaxLanguage, String)> = Vec::new();
    for language in all_supported_languages() {
        let Some(spec) = tree_sitter_highlight_spec(language) else {
            continue;
        };
        for query in std::iter::once(&spec.query).chain(spec.injection_query.as_ref()) {
            for pattern in 0..query.pattern_count() {
                predicates.extend(
                    query
                        .general_predicates(pattern)
                        .iter()
                        .map(|predicate| (language, predicate.operator.to_string())),
                );
                predicates.extend(query.property_predicates(pattern).iter().map(
                    |(_, positive)| {
                        (
                            language,
                            if *positive { "is?" } else { "is-not?" }.to_owned(),
                        )
                    },
                ));
            }
        }
        for pattern in 0..spec.query.pattern_count() {
            settings.extend(
                spec.query
                    .property_settings(pattern)
                    .iter()
                    .map(|setting| (language, setting.key.to_string())),
            );
        }
    }
    assert_eq!(
        unexplained(&predicates, UNEVALUATED_PREDICATES),
        Vec::<String>::new(),
        "unevaluated predicates"
    );
    assert_eq!(
        unexplained(&settings, UNREAD_HIGHLIGHT_SETTINGS),
        Vec::<String>::new(),
        "unread #set! keys on highlight patterns"
    );
}

#[test]
fn every_highlight_capture_is_supported_or_ignored() {
    let mut unsupported = Vec::new();
    let mut used_unmapped = Vec::new();
    for language in all_supported_languages() {
        let Some(spec) = tree_sitter_highlight_spec(language) else {
            continue;
        };
        used_unmapped.extend(UNMAPPED_CAPTURES.iter().filter(|(l, name)| {
            *l == language
                && spec.query.capture_names().contains(name)
                && syntax_kind_from_capture_name(name).is_none()
                && !capture_name_is_intentionally_ignored(name)
        }));
        unsupported.extend(
            spec.query
                .capture_names()
                .iter()
                .filter(|name| {
                    syntax_kind_from_capture_name(name).is_none()
                        && !capture_name_is_intentionally_ignored(name)
                        && !UNMAPPED_CAPTURES.contains(&(language, **name))
                })
                .map(|name| format!("{language:?} @{name}")),
        );
    }
    unsupported.extend(
        UNMAPPED_CAPTURES
            .iter()
            .filter(|row| !used_unmapped.contains(row))
            .map(|(l, name)| format!("stale allowlist row: {l:?} @{name}")),
    );
    assert!(
        unsupported.is_empty(),
        "unsupported captures: {unsupported:?}"
    );
}

/// A TypeScript file that once tripped the grammar's compatibility checks.
const TS_COMPILER_OPTIONS_HELPERS: &str = r#"import * as assert from 'node:assert/strict'
import * as ts from 'typescript'
import transformer from '../../src'

/*
 * Assertion based test helpers. The reference suite (tests/index.ts) compiles whole files and compares them
 * to tests/references*, these helpers compile small TSX snippets in memory so a test can pin one behaviour.
 */

// Same flavour of options as tests/index.ts: no "use strict" prologue, LF newlines
const baseCompilerOptions: ts.CompilerOptions = {
    jsx: ts.JsxEmit.Preserve,
    strict: false,
    // alwaysStrict=false is deprecated in TypeScript 6 and reported as a diagnostic without this
    ignoreDeprecations: '6.0',
    alwaysStrict: false,
    experimentalDecorators: true,
    target: ts.ScriptTarget.ESNext,
    module: ts.ModuleKind.ESNext,
    newLine: ts.NewLineKind.LineFeed
}

// Compiler options that can be passed as `compilerOptions` to the transform functions
export const es5: ts.CompilerOptions = {target: ts.ScriptTarget.ES5, module: ts.ModuleKind.ESNext}
export const es5CommonJS: ts.CompilerOptions = {target: ts.ScriptTarget.ES5, module: ts.ModuleKind.CommonJS}
export const es2015: ts.CompilerOptions = {target: ts.ScriptTarget.ES2015, module: ts.ModuleKind.ES2015}
export const commonJS: ts.CompilerOptions = {module: ts.ModuleKind.CommonJS}

export interface TranspileResult {
    code: string
    map: string | undefined
    diagnostics: readonly ts.Diagnostic[]
}

/*
 * Compiles `input` with the plugin as an `after` transformer and returns the emitted code untouched,
 * the source map when compilerOptions.sourceMap is set, and the syntactic diagnostics of the input.
 */"#;

/// nvim-treesitter's current control-flow names render as control flow, so a
/// query taken from it needs no renaming; its ternary operator stays a keyword.
#[test]
fn nvim_control_flow_capture_names_are_control_keywords() {
    for name in [
        "keyword.conditional",
        "keyword.repeat",
        "keyword.return",
        "keyword.control",
        "conditional",
        "repeat",
    ] {
        assert_eq!(
            syntax_kind_from_capture_name(name),
            Some(SyntaxTokenKind::KeywordControl),
            "{name}"
        );
    }
    assert_eq!(
        syntax_kind_from_capture_name("keyword.conditional.ternary"),
        Some(SyntaxTokenKind::Keyword)
    );
}
