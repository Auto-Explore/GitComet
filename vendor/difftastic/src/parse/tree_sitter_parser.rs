//! Load and configure parsers written with tree-sitter.

use std::cell::Cell;
use std::ops::ControlFlow;
use std::sync::{LazyLock, Mutex};

use line_numbers::{LineNumber, LinePositions, SingleLineSpan};
use streaming_iterator::StreamingIterator as _;
use tree_sitter as ts;
use typed_arena::Arena;

use super::syntax::{self, MatchedPos, StringKind};
use crate::constants::Side;
use crate::hash::{DftHashMap, DftHashSet};
use crate::interrupt::Interrupted;
use crate::options::DiffOptions;
use crate::parse::guess_language as guess;
use crate::parse::syntax::{AtomKind, Syntax};

/// A language may contain certain nodes that are in other languages
/// and should be parsed as such (e.g. HTML `<script>` nodes
/// containing JavaScript). This struct describes how to identify such
/// nodes, and what languages we should parse them as.
///
/// Note that we don't support sub-languages more than one layer deep.
pub(crate) struct TreeSitterSubLanguage {
    /// How to identify a node. The query must contain exactly one
    /// capture group (the name is arbitrary).
    query: ts::Query,

    /// What language parser to use (refers in turn to a TreeSitterConfig).
    parse_as: guess::Language,
}

/// Configuration for a tree-sitter parser.
pub(crate) struct TreeSitterConfig {
    /// The tree-sitter language parser.
    pub(crate) language: ts::Language,

    /// Force these tree-sitter nodes to be difftastic atoms and
    /// ignore their children.
    ///
    /// Difftastic only cares about list delimiters and atom
    /// contents. This ensures that `"x"` and `" x"` are different,
    /// but `[x]` and `[ x]` are not.
    ///
    /// This causes problems for tree-sitter grammars that have more
    /// complex structure for literals. If string interpolation
    /// produces an AST with a separate interpolation node, difftastic
    /// will think that `"$x"` and `" $x"` are the same, because the atom
    /// is just `$x` and the delimiter is `"`.
    ///
    /// This problem also occurs when the tree-sitter AST is missing
    /// some children. This is known limitation of tree-sitter, and
    /// occurs more often for complex string syntax.
    /// <https://github.com/tree-sitter/tree-sitter/issues/1156>
    ///
    /// By forcing the tree-sitter subtree to be a difftastic atom, we
    /// guarantee a correct diff, at the cost of losing some structure
    /// in the tree-sitter AST.
    atom_nodes: DftHashSet<TreeSitterNodeName>,

    /// We want to consider delimiter tokens as part of lists, not
    /// standalone atoms. Tree-sitter includes delimiter tokens, so
    /// mark which token pairs we consider to be delimiters.
    delimiter_tokens: Vec<(&'static str, &'static str)>,

    /// Tokens that we may ignore if they occur in a trailing
    /// position. This ensures that `[1, 2]` and `[1, 2,]` don't show
    /// as a change, and reformatting doesn't change diff results.
    ///
    /// We need this to be opt-in, as some languages treat trailing
    /// tokens as meaningful in some positions. E.g. `(1)` and `(1,)`
    /// are different in Python (the latter is a tuple).
    ///
    /// Note that core diffing still sees these tokens, and we only
    /// handle them specially in post-processing.
    ignore_trailing_tokens: Vec<(TreeSitterNodeName, &'static str)>,

    /// The tree-sitter query used for syntax highlighting this
    /// language.
    highlight_query: ts::Query,

    /// Sub-languages in use, if any.
    sub_languages: Vec<TreeSitterSubLanguage>,
}

// TODO: define a proper type instead of an alias.
type TreeSitterNodeName = &'static str;

// TODO: begin/end and object/end.
const OCAML_ATOM_NODES: [&str; 6] = [
    "character",
    "string",
    "quoted_string",
    "tag",
    "type_variable",
    "attribute_id",
];

// Constructing a tree sitter query is relatively expensive: it
// can take tens of milliseconds.
//
// This is a problem when diffing many files in the same
// directory, so ensure we only construct the TreeSitterConfig
// once per language rather than once per file.
static CONFIG_CACHE: LazyLock<Mutex<DftHashMap<guess::Language, &'static TreeSitterConfig>>> =
    LazyLock::new(|| Mutex::new(DftHashMap::default()));

pub(crate) fn from_language(language: guess::Language) -> &'static TreeSitterConfig {
    // A config whose build panicked was never inserted, so a poisoned map is
    // still whole.
    let mut cache = CONFIG_CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache
        .entry(language)
        .or_insert_with(|| Box::leak(Box::new(build_config(language))))
}

fn build_config(language: guess::Language) -> TreeSitterConfig {
    use guess::Language::*;
    match language {
        Ada => {
            let language_fn = tree_sitter_ada::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string_literal", "character_literal"]
                    .into_iter()
                    .collect(),
                delimiter_tokens: vec![("(", ")"), ("[", "]")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(
                    &language,
                    include_str!("../../vendored_parsers/highlights/ada.scm"),
                )
                .unwrap(),
                sub_languages: vec![],
            }
        }
        Apex => {
            let language_fn = tree_sitter_sfapex::apex::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: [
                    "string_literal",
                    "null_literal",
                    "boolean",
                    "int",
                    "decimal_floating_point_literal",
                    "date_literal",
                    "currency_literal",
                ]
                .into_iter()
                .collect(),
                delimiter_tokens: vec![("[", "]"), ("(", ")"), ("{", "}")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(
                    &language,
                    tree_sitter_sfapex::apex::HIGHLIGHTS_QUERY,
                )
                .unwrap(),
                sub_languages: vec![],
            }
        }
        Asm => {
            let language_fn = tree_sitter_asm::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: vec!["string"].into_iter().collect(),
                delimiter_tokens: vec![("(", ")"), ("[", "]"), ("{", "}")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_asm::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Bash => {
            let language_fn = tree_sitter_bash::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string", "raw_string", "heredoc_body", "simple_expansion"]
                    .into_iter()
                    .collect(),
                delimiter_tokens: vec![("(", ")"), ("{", "}"), ("[", "]")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_bash::HIGHLIGHT_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        C => {
            let language_fn = tree_sitter_c::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string_literal", "char_literal"].into_iter().collect(),
                delimiter_tokens: vec![("(", ")"), ("{", "}"), ("[", "]")],
                ignore_trailing_tokens: vec![("enumerator_list", ","), ("initializer_list", ",")],
                highlight_query: ts::Query::new(&language, tree_sitter_c::HIGHLIGHT_QUERY).unwrap(),
                sub_languages: vec![],
            }
        }
        CPlusPlus => {
            let language_fn = tree_sitter_cpp::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            let mut highlight_query = tree_sitter_c::HIGHLIGHT_QUERY.to_owned();
            highlight_query.push_str(tree_sitter_cpp::HIGHLIGHT_QUERY);

            TreeSitterConfig {
                language: language.clone(),
                // The C++ grammar extends the C grammar, so the node
                // names are generally the same.
                atom_nodes: ["string_literal", "char_literal", "raw_string_literal"]
                    .into_iter()
                    .collect(),
                delimiter_tokens: vec![("(", ")"), ("{", "}"), ("[", "]"), ("<", ">")],
                ignore_trailing_tokens: vec![("enumerator_list", ","), ("initializer_list", ",")],
                highlight_query: ts::Query::new(&language, &highlight_query).unwrap(),
                sub_languages: vec![],
            }
        }
        Clojure => {
            let language_fn = tree_sitter_clojure_orchard::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["kwd_lit", "regex_lit"].into_iter().collect(),
                delimiter_tokens: vec![("{", "}"), ("(", ")"), ("[", "]")]
                    .into_iter()
                    .collect(),
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(
                    &language,
                    tree_sitter_clojure_orchard::HIGHLIGHTS_QUERY,
                )
                .unwrap(),
                sub_languages: vec![],
            }
        }
        CMake => {
            let language_fn = tree_sitter_cmake::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["argument"].into_iter().collect(),
                delimiter_tokens: vec![("(", ")")].into_iter().collect(),
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(
                    &language,
                    include_str!("../../vendored_parsers/highlights/cmake.scm"),
                )
                .unwrap(),
                sub_languages: vec![],
            }
        }
        CommonLisp => {
            let language_fn = tree_sitter_commonlisp::LANGUAGE_COMMONLISP;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["str_lit", "char_lit"].into_iter().collect(),
                delimiter_tokens: vec![("(", ")")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, "").unwrap(),
                sub_languages: vec![],
            }
        }
        CSharp => {
            let language_fn = tree_sitter_c_sharp::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: [
                    "string_literal",
                    "verbatim_string_literal",
                    "character_literal",
                    "modifier",
                ]
                .into_iter()
                .collect(),
                delimiter_tokens: vec![("{", "}"), ("(", ")")],
                ignore_trailing_tokens: vec![
                    ("enum_member_declaration_list", ","),
                    ("initializer_expression", ","),
                    ("anonymous_object_creation_expression", ","),
                    ("switch_expression", ","),
                ],
                highlight_query: ts::Query::new(
                    &language,
                    include_str!("../../vendored_parsers/highlights/c-sharp.scm"),
                )
                .unwrap(),
                sub_languages: vec![],
            }
        }
        Css => {
            let language_fn = tree_sitter_css::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: [
                    "integer_value",
                    "float_value",
                    "color_value",
                    "string_value",
                ]
                .into_iter()
                .collect(),
                delimiter_tokens: vec![("{", "}"), ("(", ")")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_css::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Dart => {
            let language_fn = tree_sitter_dart::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string_literal", "script_tag"].into_iter().collect(),
                delimiter_tokens: vec![("{", "}"), ("(", ")"), ("[", "]"), ("<", ">")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_dart::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        DeviceTree => {
            let language_fn = tree_sitter_devicetree::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["byte_string_literal", "string_literal"]
                    .into_iter()
                    .collect(),
                delimiter_tokens: vec![("<", ">"), ("{", "}"), ("(", ")")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(
                    &language,
                    include_str!("../../vendored_parsers/highlights/devicetree.scm"),
                )
                .unwrap(),
                sub_languages: vec![],
            }
        }
        Dockerfile => {
            let language_fn = tree_sitter_containerfile::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: [
                    "shell_command",
                    "json_string",
                    "double_quoted_string",
                    "single_quoted_string",
                    "unquoted_string",
                    "image_name",
                    "image_tag",
                    "image_digest",
                    "heredoc_block",
                ]
                .into_iter()
                .collect(),
                delimiter_tokens: vec![("[", "]"), ("{", "}")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(
                    &language,
                    tree_sitter_containerfile::HIGHLIGHTS_QUERY,
                )
                .unwrap(),
                sub_languages: vec![],
            }
        }
        Elixir => {
            let language_fn = tree_sitter_elixir::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: vec!["string", "sigil"].into_iter().collect(),
                delimiter_tokens: vec![
                    ("(", ")"),
                    ("{", "}"),
                    ("[", "]"),
                    ("<<", ">>"),
                    ("do", "end"),
                ]
                .into_iter()
                .collect(),
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_elixir::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Elm => {
            let language_fn = tree_sitter_elm::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string_constant_expr"].into_iter().collect(),
                delimiter_tokens: vec![("{", "}"), ("[", "]"), ("(", ")")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_elm::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        EmacsLisp => {
            let language_fn = tree_sitter_elisp::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: [].into_iter().collect(),
                ignore_trailing_tokens: vec![],
                delimiter_tokens: vec![("{", "}"), ("(", ")"), ("[", "]")]
                    .into_iter()
                    .collect(),
                highlight_query: ts::Query::new(&language, tree_sitter_elisp::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Erlang => {
            let language_fn = tree_sitter_erlang::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: [].into_iter().collect(),
                delimiter_tokens: vec![("(", ")"), ("{", "}"), ("[", "]"), ("<<", ">>")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_erlang::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Fish => {
            let language = tree_sitter_fish::language();
            let highlight_query =
                ts::Query::new(&language, tree_sitter_fish::HIGHLIGHTS_QUERY).unwrap();

            TreeSitterConfig {
                language,
                atom_nodes: ["single_quote_string", "double_quote_string"]
                    .into_iter()
                    .collect(),
                delimiter_tokens: vec![("(", ")"), ("{", "}"), ("[", "]")],
                ignore_trailing_tokens: vec![],
                highlight_query,
                sub_languages: vec![],
            }
        }
        FSharp => {
            let language_fn = tree_sitter_fsharp::LANGUAGE_FSHARP;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string", "triple_quoted_string"].into_iter().collect(),
                delimiter_tokens: vec![("(", ")"), ("[", "]"), ("{", "}")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_fsharp::HIGHLIGHTS_QUERY)
                    .unwrap(),

                sub_languages: vec![],
            }
        }
        Gleam => {
            let language_fn = tree_sitter_gleam::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string"].into_iter().collect(),
                delimiter_tokens: vec![("(", ")"), ("[", "]"), ("{", "}"), ("<<", ">>")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_gleam::HIGHLIGHT_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Go => {
            let language_fn = tree_sitter_go::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["interpreted_string_literal", "raw_string_literal"]
                    .into_iter()
                    .collect(),
                delimiter_tokens: vec![("{", "}"), ("[", "]"), ("(", ")")]
                    .into_iter()
                    .collect(),
                ignore_trailing_tokens: vec![
                    ("parameter_list", ","),
                    ("argument_list", ","),
                    ("literal_value", ","),
                ],
                highlight_query: ts::Query::new(&language, tree_sitter_go::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Haskell => {
            let language_fn = tree_sitter_haskell::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: [].into_iter().collect(),
                delimiter_tokens: vec![("[", "]"), ("(", ")"), ("{", "}")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_haskell::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Hcl => {
            let language_fn = tree_sitter_hcl::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string_lit", "heredoc_template"].into_iter().collect(),
                delimiter_tokens: vec![
                    ("[", "]"),
                    ("(", ")"),
                    ("{", "}"),
                    ("%{", "}"),
                    ("%{~", "~}"),
                    ("${", "}"),
                ],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(
                    &language,
                    include_str!("../../vendored_parsers/highlights/hcl.scm"),
                )
                .unwrap(),
                sub_languages: vec![],
            }
        }
        Html => {
            let language_fn = tree_sitter_html::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: [
                    "doctype",
                    "quoted_attribute_value",
                    "raw_text",
                    "tag_name",
                    "text",
                ]
                .into_iter()
                .collect(),
                delimiter_tokens: vec![("<", ">"), ("<!", ">"), ("<!--", "-->")]
                    .into_iter()
                    .collect(),
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_html::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![
                    TreeSitterSubLanguage {
                        query: ts::Query::new(&language, "(style_element (raw_text) @contents)")
                            .unwrap(),
                        parse_as: Css,
                    },
                    TreeSitterSubLanguage {
                        query: ts::Query::new(&language, "(script_element (raw_text) @contents)")
                            .unwrap(),
                        parse_as: JavaScript,
                    },
                ],
            }
        }
        Janet => {
            let language = tree_sitter::Language::new(tree_sitter_janet_simple::LANGUAGE);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: [].into_iter().collect(),
                delimiter_tokens: vec![
                    ("@{", "}"),
                    ("@(", ")"),
                    ("@[", "]"),
                    ("{", "}"),
                    ("(", ")"),
                    ("[", "]"),
                ]
                .into_iter()
                .collect(),
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(
                    &language,
                    tree_sitter_janet_simple::HIGHLIGHTS_QUERY,
                )
                .unwrap(),
                sub_languages: vec![],
            }
        }
        Java => {
            let language_fn = tree_sitter_java::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: [
                    "string_literal",
                    // The Java parser has a subnode (boolean_type
                    // ("bool")) for built-in types. This isn't a
                    // problem for diffing, but the syntax
                    // highlighting only applies to the parent node, so flatten.
                    //
                    // TODO: our syntax highlighting logic should
                    // consider parent tree-sitter nodes when applying
                    // the highlights.scm.
                    "boolean_type",
                    "integral_type",
                    "floating_point_type",
                    "void_type",
                ]
                .into_iter()
                .collect(),
                delimiter_tokens: vec![("(", ")"), ("{", "}"), ("[", "]"), ("<", ">")],
                // There aren't many places where Java allows trailing commas.
                ignore_trailing_tokens: vec![
                    ("enum_body", ","),
                    ("array_initializer", ","),
                    ("element_value_array_initializer", ","),
                ],
                highlight_query: ts::Query::new(&language, tree_sitter_java::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        JavaScript | JavascriptJsx => {
            let language_fn = tree_sitter_javascript::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string", "template_string", "regex"].into_iter().collect(),
                delimiter_tokens: vec![
                    ("[", "]"),
                    ("(", ")"),
                    ("{", "}"),
                    // We may see a standalone < token in an expression
                    // like 1 < 2, but we should never see both a < and a
                    // > at the same level in JSX.
                    ("<", ">"),
                ],
                ignore_trailing_tokens: vec![
                    ("object", ","),
                    ("object_pattern", ","),
                    ("array", ","),
                    ("array_pattern", ","),
                    ("arguments", ","),
                    ("formal_parameters", ","),
                    ("named_imports", ","),
                    ("export_clause", ","),
                ],
                highlight_query: ts::Query::new(&language, tree_sitter_javascript::HIGHLIGHT_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Json => {
            let language_fn = tree_sitter_json::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string"].into_iter().collect(),
                delimiter_tokens: vec![("{", "}"), ("[", "]")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_json::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Julia => {
            let language_fn = tree_sitter_julia::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: [
                    "string_literal",
                    "prefixed_string_literal",
                    "command_literal",
                    "character_literal",
                ]
                .into_iter()
                .collect(),
                delimiter_tokens: vec![("{", "}"), ("[", "]"), ("(", ")")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(
                    &language,
                    include_str!("../../vendored_parsers/highlights/julia.scm"),
                )
                .unwrap(),
                sub_languages: vec![],
            }
        }
        Kotlin => {
            let language = tree_sitter::Language::new(tree_sitter_kotlin_sg::LANGUAGE);
            TreeSitterConfig {
                language: language.clone(),
                // Flattening nullable type means we can't diff the
                // structure of complex types within, but it beats
                // ignoring nullable changes.
                // https://github.com/Wilfred/difftastic/issues/411
                atom_nodes: ["nullable_type", "string_literal", "character_literal"]
                    .into_iter()
                    .collect(),
                delimiter_tokens: vec![("(", ")"), ("{", "}"), ("[", "]"), ("<", ">")]
                    .into_iter()
                    .collect(),
                ignore_trailing_tokens: vec![
                    ("value_arguments", ","),
                    ("function_value_parameters", ","),
                    ("primary_constructor", ","),
                    ("enum_class_body", ","),
                ],
                highlight_query: ts::Query::new(&language, tree_sitter_kotlin_sg::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        LaTeX => {
            let language = tree_sitter::Language::new(tree_sitter_latex::LANGUAGE);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: [].into_iter().collect(),
                delimiter_tokens: vec![("{", "}"), ("[", "]")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(
                    &language,
                    include_str!("../../vendored_parsers/highlights/latex.scm"),
                )
                .unwrap(),
                sub_languages: vec![],
            }
        }
        Lua => {
            let language_fn = tree_sitter_lua::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string"].into_iter().collect(),
                delimiter_tokens: vec![("(", ")"), ("{", "}"), ("[", "]")]
                    .into_iter()
                    .collect(),
                ignore_trailing_tokens: vec![
                    ("table_constructor", ","),
                    ("table_constructor", ";"),
                ],
                highlight_query: ts::Query::new(&language, tree_sitter_lua::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Make => {
            let language_fn = tree_sitter_make::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["shell_text", "text"].into_iter().collect(),
                delimiter_tokens: vec![("(", ")")].into_iter().collect(),
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_make::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![TreeSitterSubLanguage {
                    query: ts::Query::new(&language, "(shell_function (shell_command) @contents)")
                        .unwrap(),
                    parse_as: Bash,
                }],
            }
        }
        Newick => {
            let language_fn = tree_sitter_newick::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: [].into_iter().collect(),
                delimiter_tokens: vec![("(", ")")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(
                    &language,
                    include_str!("../../vendored_parsers/highlights/newick.scm"),
                )
                .unwrap(),
                sub_languages: vec![],
            }
        }
        Nix => {
            let language_fn = tree_sitter_nix::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string_expression", "indented_string_expression"]
                    .into_iter()
                    .collect(),
                delimiter_tokens: vec![("{", "}"), ("[", "]"), ("(", ")")]
                    .into_iter()
                    .collect(),
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_nix::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        ObjC => {
            let language_fn = tree_sitter_objc::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string_literal"].into_iter().collect(),
                delimiter_tokens: vec![
                    ("(", ")"),
                    ("{", "}"),
                    ("[", "]"),
                    ("@(", ")"),
                    ("@{", "}"),
                    ("@[", "]"),
                ],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_objc::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        OCaml => {
            let language_fn = tree_sitter_ocaml::LANGUAGE_OCAML;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: OCAML_ATOM_NODES.iter().copied().collect(),
                delimiter_tokens: vec![("(", ")"), ("[", "]"), ("{", "}"), ("[|", "|]")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_ocaml::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        OCamlInterface => {
            let language_fn = tree_sitter_ocaml::LANGUAGE_OCAML_INTERFACE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: OCAML_ATOM_NODES.iter().copied().collect(),
                delimiter_tokens: vec![("(", ")"), ("[", "]"), ("{", "}")],
                ignore_trailing_tokens: vec![],
                // TODO: why doesn't tree_sitter_ocaml::HIGHLIGHTS_QUERY work here?
                highlight_query: ts::Query::new(&language, "").unwrap(),
                sub_languages: vec![],
            }
        }
        Pascal => {
            let language_fn = tree_sitter_pascal::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: [].into_iter().collect(),
                delimiter_tokens: vec![("(", ")"), ("[", "]")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(
                    &language,
                    include_str!("../../vendored_parsers/highlights/pascal.scm"),
                )
                .unwrap(),
                sub_languages: vec![],
            }
        }
        Perl => {
            let language_fn = tree_sitter_perl::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: [
                    "scalar_variable",
                    "array_variable",
                    "hash_variable",
                    "string_single_quoted",
                    "string_double_quoted",
                    "string_q_quoted",
                    "string_qq_quoted",
                    "heredoc_body_statement",
                    "regex_pattern_qr",
                    "substitution_pattern_s",
                    "transliteration_tr_or_y",
                ]
                .into_iter()
                .collect(),
                delimiter_tokens: vec![("(", ")"), ("{", "}"), ("[", "]")],
                highlight_query: ts::Query::new(
                    &language,
                    include_str!("../../vendored_parsers/highlights/perl.scm"),
                )
                .unwrap(),
                ignore_trailing_tokens: vec![],
                sub_languages: vec![],
            }
        }
        Php => {
            let language_fn = tree_sitter_php::LANGUAGE_PHP;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string", "encapsed_string"].into_iter().collect(),
                delimiter_tokens: vec![("(", ")"), ("[", "]"), ("{", "}")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_php::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Proto => {
            let language_fn = tree_sitter_proto::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string"].into_iter().collect(),
                delimiter_tokens: vec![("{", "}")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(
                    &language,
                    include_str!("../../vendored_parsers/highlights/proto.scm"),
                )
                .unwrap(),
                sub_languages: vec![],
            }
        }
        Python => {
            let language_fn = tree_sitter_python_orchard::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string"].into_iter().collect(),
                delimiter_tokens: vec![("(", ")"), ("[", "]"), ("{", "}")],
                ignore_trailing_tokens: vec![
                    ("dictionary", ","),
                    ("list", ","),
                    ("set", ","),
                    // Deliberately not considering tuple, to avoid
                    // treating (1) and (1,) as equivalent.
                    ("argument_list", ","),
                    ("parameters", ","),
                    ("import_from_statement", ","),
                ],
                highlight_query: ts::Query::new(
                    &language,
                    tree_sitter_python_orchard::HIGHLIGHTS_QUERY,
                )
                .unwrap(),
                sub_languages: vec![],
            }
        }
        Qml => {
            let language_fn = tree_sitter_qmljs::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            let mut highlight_query = tree_sitter_javascript::HIGHLIGHT_QUERY.to_owned();
            highlight_query.push_str(tree_sitter_typescript::HIGHLIGHTS_QUERY);
            highlight_query.push_str(tree_sitter_qmljs::HIGHLIGHTS_QUERY);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string", "template_string", "regex"].into_iter().collect(),
                delimiter_tokens: vec![("{", "}"), ("(", ")"), ("[", "]"), ("<", ">")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, &highlight_query).unwrap(),
                sub_languages: vec![],
            }
        }
        R => {
            let language_fn = tree_sitter_r::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string"].into_iter().collect(),
                delimiter_tokens: vec![("{", "}"), ("(", ")"), ("[", "]")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_r::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Racket => {
            let language_fn = tree_sitter_racket::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string", "byte_string", "regex", "here_string"]
                    .into_iter()
                    .collect(),
                delimiter_tokens: vec![("{", "}"), ("(", ")"), ("[", "]")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_racket::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Ruby => {
            let language_fn = tree_sitter_ruby::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string", "heredoc_body", "regex"].into_iter().collect(),
                delimiter_tokens: vec![
                    ("{", "}"),
                    ("(", ")"),
                    ("[", "]"),
                    ("|", "|"),
                    ("def", "end"),
                    ("begin", "end"),
                    ("class", "end"),
                ],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_ruby::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Rust => {
            let language_fn = tree_sitter_rust::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["char_literal", "string_literal", "raw_string_literal"]
                    .into_iter()
                    .collect(),
                delimiter_tokens: vec![("{", "}"), ("(", ")"), ("[", "]"), ("|", "|"), ("<", ">")],
                ignore_trailing_tokens: vec![
                    ("arguments", ","),
                    ("parameters", ","),
                    ("type_parameters", ","),
                    ("field_declaration_list", ","),
                    ("field_initializer_list", ","),
                    ("array_expression", ","),
                    ("tuple_expression", ","),
                    ("use_list", ","),
                    ("enum_variant_list", ","),
                    // I believe that you can't distinguish code
                    // with/without commas in macros, and this is
                    // important to keep vec![1] and vec![1,] as equivalent.
                    ("token_tree", ","),
                ],
                highlight_query: ts::Query::new(&language, tree_sitter_rust::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Scala => {
            let language_fn = tree_sitter_scala::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string", "interpolated_string_expression"]
                    .into_iter()
                    .collect(),
                delimiter_tokens: vec![("{", "}"), ("(", ")"), ("[", "]")],
                ignore_trailing_tokens: vec![
                    ("arguments", ","),
                    ("parameters", ","),
                    ("class_parameters", ","),
                    ("type_parameters", ","),
                    ("type_arguments", ","),
                    ("tuple_expression", ","),
                    ("tuple_type", ","),
                    ("tuple_pattern", ","),
                    ("bindings", ","),
                    ("namespace_selectors", ","),
                ],
                highlight_query: ts::Query::new(&language, tree_sitter_scala::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Scheme => {
            let language_fn = tree_sitter_scheme::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string"].into_iter().collect(),
                delimiter_tokens: vec![("{", "}"), ("(", ")"), ("[", "]")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_scheme::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Smali => {
            let language = tree_sitter::Language::new(tree_sitter_smali::LANGUAGE);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string"].into_iter().collect(),
                delimiter_tokens: Vec::new(),
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_smali::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: Vec::new(),
            }
        }
        Solidity => {
            let language_fn = tree_sitter_solidity::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string", "hex_string_literal", "unicode_string_literal"]
                    .into_iter()
                    .collect(),
                delimiter_tokens: vec![("[", "]"), ("(", ")"), ("{", "}")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_solidity::HIGHLIGHT_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Sql => {
            let language_fn = tree_sitter_sequel::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);
            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["identifier"].into_iter().collect(),
                delimiter_tokens: vec![("(", ")")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_sequel::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Swift => {
            let language_fn = tree_sitter_swift::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["line_string_literal"].into_iter().collect(),
                delimiter_tokens: vec![("{", "}"), ("(", ")"), ("[", "]"), ("<", ">")],
                ignore_trailing_tokens: vec![
                    ("value_arguments", ","),
                    ("array_literal", ","),
                    ("dictionary_literal", ","),
                ],
                highlight_query: ts::Query::new(&language, tree_sitter_swift::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Toml => {
            let language_fn = tree_sitter_toml_ng::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string", "quoted_key"].into_iter().collect(),
                delimiter_tokens: vec![("{", "}"), ("[", "]")],
                ignore_trailing_tokens: vec![
                    // Arrays have always supported trailing commas.
                    ("array", ","),
                    // Inline tables support trailing commas as of TOML 1.1
                    // https://github.com/toml-lang/toml/pull/904
                    // but the tree-sitter parser doesn't allow that syntax yet.
                ],
                highlight_query: ts::Query::new(&language, tree_sitter_toml_ng::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        TypeScript | TypeScriptTsx => {
            let language_fn = if language == TypeScript {
                tree_sitter_typescript::LANGUAGE_TYPESCRIPT
            } else {
                tree_sitter_typescript::LANGUAGE_TSX
            };
            let language = tree_sitter::Language::new(language_fn);

            let mut highlight_query = tree_sitter_javascript::HIGHLIGHT_QUERY.to_owned();
            highlight_query.push_str(tree_sitter_typescript::HIGHLIGHTS_QUERY);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string", "template_string", "regex", "predefined_type"]
                    .into_iter()
                    .collect(),
                delimiter_tokens: vec![("{", "}"), ("(", ")"), ("[", "]"), ("<", ">")],
                ignore_trailing_tokens: vec![
                    ("object", ","),
                    ("object_pattern", ","),
                    ("array", ","),
                    ("array_pattern", ","),
                    ("arguments", ","),
                    ("formal_parameters", ","),
                    ("named_imports", ","),
                    ("export_clause", ","),
                    ("object_type", ","),
                    ("interface_body", ","),
                    ("enum_body", ","),
                    ("tuple_type", ","),
                    ("type_arguments", ","),
                ],
                highlight_query: ts::Query::new(&language, &highlight_query).unwrap(),
                sub_languages: vec![],
            }
        }
        Xml => {
            let language_fn = tree_sitter_xml::LANGUAGE_XML;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                // XMLDecl is the <?xml ...?> header, but the parser
                // just treats it as a sequence of tokens rather than
                // e.g. string subexpressions, so flatten.
                ignore_trailing_tokens: vec![],
                atom_nodes: ["AttValue", "XMLDecl"].into_iter().collect(),
                delimiter_tokens: vec![("<", ">")],
                highlight_query: ts::Query::new(&language, tree_sitter_xml::XML_HIGHLIGHT_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Yaml => {
            let language_fn = tree_sitter_yaml::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: [
                    "string_scalar",
                    "double_quote_scalar",
                    "single_quote_scalar",
                ]
                .into_iter()
                .collect(),
                ignore_trailing_tokens: vec![("flow_sequence", ","), ("flow_mapping", ",")],
                delimiter_tokens: vec![("{", "}"), ("(", ")"), ("[", "]")],
                highlight_query: ts::Query::new(&language, tree_sitter_yaml::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Vhdl => {
            let language_fn = tree_sitter_vhdl::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: [].into_iter().collect(),
                delimiter_tokens: vec![("(", ")")],
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_vhdl::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
        Zig => {
            let language_fn = tree_sitter_zig::LANGUAGE;
            let language = tree_sitter::Language::new(language_fn);

            TreeSitterConfig {
                language: language.clone(),
                atom_nodes: ["string"].into_iter().collect(),
                delimiter_tokens: vec![("{", "}"), ("[", "]"), ("(", ")")]
                    .into_iter()
                    .collect(),
                ignore_trailing_tokens: vec![],
                highlight_query: ts::Query::new(&language, tree_sitter_zig::HIGHLIGHTS_QUERY)
                    .unwrap(),
                sub_languages: vec![],
            }
        }
    }
}

/// Parse `src` with tree-sitter.
#[cfg(test)]
pub(crate) fn to_tree(src: &str, config: &TreeSitterConfig) -> tree_sitter::Tree {
    let mut parser = ts::Parser::new();
    parser
        .set_language(&config.language)
        .expect("Incompatible tree-sitter version");

    parser.parse(src, None).unwrap()
}

#[derive(Debug)]
pub(crate) enum TreeStop {
    ByteLimit(usize),
    NestingLimit,
    Interrupted,
}

pub(crate) fn to_tree_with_limit(
    diff_options: &DiffOptions,
    config: &TreeSitterConfig,
    lhs_src: &str,
    rhs_src: &str,
) -> Result<(tree_sitter::Tree, tree_sitter::Tree), TreeStop> {
    if lhs_src.len() > diff_options.byte_limit || rhs_src.len() > diff_options.byte_limit {
        let num_bytes = std::cmp::max(lhs_src.len(), rhs_src.len());
        return Err(TreeStop::ByteLimit(num_bytes));
    }

    let mut parser = ts::Parser::new();
    parser
        .set_language(&config.language)
        .expect("Incompatible tree-sitter version");
    let lhs_tree = parse_unless_stopped(&mut parser, lhs_src, diff_options.should_stop)
        .ok_or(TreeStop::Interrupted)?;
    let rhs_tree = parse_unless_stopped(&mut parser, rhs_src, diff_options.should_stop)
        .ok_or(TreeStop::Interrupted)?;
    if nested_deeper_than(&lhs_tree, diff_options.nesting_limit)
        || nested_deeper_than(&rhs_tree, diff_options.nesting_limit)
    {
        return Err(TreeStop::NestingLimit);
    }
    Ok((lhs_tree, rhs_tree))
}

// GitComet: conversion and diffing recurse once per tree level, so a tree deeper
// than `limit` (edges from the root) would overflow the stack.
fn nested_deeper_than(tree: &tree_sitter::Tree, limit: usize) -> bool {
    let mut cursor = tree.walk();
    loop {
        if cursor.depth() as usize > limit {
            return true;
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return false;
            }
        }
    }
}

// GitComet: the depth of each of `nodes` in `tree`, from one walk of the tree.
fn depths_in<'tree>(
    tree: &'tree tree_sitter::Tree,
    nodes: &[ts::Node<'tree>],
) -> DftHashMap<usize, usize> {
    if nodes.is_empty() {
        return DftHashMap::default();
    }
    let wanted: DftHashSet<usize> = nodes.iter().map(ts::Node::id).collect();
    let mut depths = DftHashMap::default();
    let mut cursor = tree.walk();
    loop {
        if wanted.contains(&cursor.node().id()) {
            depths.insert(cursor.node().id(), cursor.depth() as usize);
            if depths.len() == wanted.len() {
                return depths;
            }
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return depths;
            }
        }
    }
}

// GitComet: a parse that `should_stop` cancels returns `None`.
fn parse_unless_stopped(
    parser: &mut ts::Parser,
    src: &str,
    should_stop: &dyn Fn() -> bool,
) -> Option<tree_sitter::Tree> {
    let mut progress = |_: &ts::ParseState| {
        if should_stop() {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let bytes = src.as_bytes();
    parser.parse_with_options(
        &mut |offset, _| bytes.get(offset..).unwrap_or_default(),
        None,
        Some(ts::ParseOptions::new().progress_callback(&mut progress)),
    )
}

/// Find any nodes that can be parsed as other languages (e.g. JavaScript embedded in HTML),
/// and return a map of their node IDs mapped to parsed trees. Every time we see such a node,
/// we will ignore it and recurse into the root node of the given tree instead.
pub(crate) fn parse_subtrees(
    src: &str,
    config: &TreeSitterConfig,
    tree: &tree_sitter::Tree,
    diff_options: &DiffOptions,
) -> Result<
    DftHashMap<
        usize,
        (
            tree_sitter::Tree,
            &'static TreeSitterConfig,
            HighlightedNodeIds,
        ),
    >,
    Interrupted,
> {
    let mut subtrees = DftHashMap::default();

    for language in &config.sub_languages {
        let mut nodes = vec![];
        for_each_match_unless_stopped(&language.query, tree, src, diff_options.should_stop, |m| {
            let node = m.nodes_for_capture_index(0).next().unwrap();
            if !node.byte_range().is_empty() {
                nodes.push(node);
            }
        })?;

        let host_depths = depths_in(tree, &nodes);
        for node in nodes {
            let subconfig = from_language(language.parse_as);
            let mut parser = ts::Parser::new();
            parser
                .set_language(&subconfig.language)
                .expect("Incompatible tree-sitter version");
            parser
                .set_included_ranges(&[node.range()])
                .expect("Incompatible tree-sitter version");

            let tree = parse_unless_stopped(&mut parser, src, diff_options.should_stop)
                .ok_or(Interrupted)?;
            let budget = diff_options
                .nesting_limit
                .saturating_sub(host_depths[&node.id()]);
            if nested_deeper_than(&tree, budget) {
                debug!(
                    "{:?} nested past the limit; diffed with the host grammar",
                    language.parse_as
                );
                continue;
            }
            let sub_highlights = tree_highlights(&tree, src, subconfig, diff_options.should_stop)?;

            subtrees.insert(node.id(), (tree, subconfig, sub_highlights));
        }
    }

    Ok(subtrees)
}

// GitComet: runs `query` over `tree` and reports `Interrupted` when `should_stop`
// cut the query short.
pub(crate) fn for_each_match_unless_stopped<'tree>(
    query: &ts::Query,
    tree: &'tree tree_sitter::Tree,
    src: &str,
    should_stop: &dyn Fn() -> bool,
    mut each: impl FnMut(&ts::QueryMatch<'_, 'tree>),
) -> Result<(), Interrupted> {
    let stopped = Cell::new(false);
    let mut progress = |_: &ts::QueryCursorState| {
        if should_stop() {
            stopped.set(true);
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let mut cursor = ts::QueryCursor::new();
    let mut matches = cursor.matches_with_options(
        query,
        tree.root_node(),
        src.as_bytes(),
        ts::QueryCursorOptions::new().progress_callback(&mut progress),
    );
    while let Some(m) = matches.next() {
        each(m);
    }
    if stopped.get() {
        return Err(Interrupted);
    }
    Ok(())
}

/// Calculate which tree-sitter node IDs should have which syntax
/// highlighting.
pub(crate) fn tree_highlights(
    tree: &tree_sitter::Tree,
    src: &str,
    config: &TreeSitterConfig,
    should_stop: &dyn Fn() -> bool,
) -> Result<HighlightedNodeIds, Interrupted> {
    let mut keyword_ish_capture_ids: Vec<u32> = vec![];
    let mut string_capture_ids = vec![];
    let mut type_capture_ids = vec![];
    let mut comment_capture_ids = vec![];

    // Query names are often written with namespacing, so
    // highlights.scm might contain @constant or the more specific
    // @constant.builtin.
    //
    // We support e.g. arbitrary @constant.foo so we get the benefit
    // of all the relevant highlighting queries.
    let cn = config.highlight_query.capture_names();
    for (idx, name) in cn.iter().enumerate() {
        let name = *name;
        if name == "type"
            || name.starts_with("type.")
            || name.starts_with("storage.type.")
            || name.starts_with("keyword.type.")
            || name == "tag"
            || name == "constructor"
        {
            // TODO: this doesn't capture (type_ref) in Elm as that
            // applies to the parent node.
            type_capture_ids.push(idx as u32);
        } else if name == "keyword"
            || name.starts_with("keyword.")
            || name == "constant"
            || name.starts_with("constant.")
            || name == "operator"
            || name == "repeat"
            || name == "conditional"
            || name == "boolean"
            || name == "exception"
            || name == "include"
        {
            keyword_ish_capture_ids.push(idx as u32);
        }

        if name == "string"
            || name.starts_with("string.")
            || name == "character"
            || name.starts_with("character.")
        {
            string_capture_ids.push(idx as u32);
        }

        // Rust uses 'label' for lifetimes, and highglighting
        // lifetimes consistently with types seems reasonable.
        if name == "label" {
            type_capture_ids.push(idx as u32);
        }

        if name == "comment" || name.starts_with("comment.") {
            comment_capture_ids.push(idx as u32);
        }
    }

    let mut comment_ids = DftHashSet::default();
    let mut keyword_ids = DftHashSet::default();
    let mut string_ids = DftHashSet::default();
    let mut type_ids = DftHashSet::default();

    for_each_match_unless_stopped(&config.highlight_query, tree, src, should_stop, |m| {
        for c in m.captures() {
            if comment_capture_ids.contains(&c.index) {
                comment_ids.insert(c.node.id());
            } else if keyword_ish_capture_ids.contains(&c.index) {
                keyword_ids.insert(c.node.id());
            } else if string_capture_ids.contains(&c.index) {
                string_ids.insert(c.node.id());
            } else if type_capture_ids.contains(&c.index) {
                type_ids.insert(c.node.id());
            }
        }
    })?;

    Ok(HighlightedNodeIds {
        comment_ids,
        keyword_ids,
        string_ids,
        type_ids,
    })
}

pub(crate) fn comment_positions(
    tree: &tree_sitter::Tree,
    src: &str,
    config: &TreeSitterConfig,
    diff_options: &DiffOptions,
) -> Result<Vec<MatchedPos>, Interrupted> {
    let arena = Arena::new();
    let options = DiffOptions {
        ignore_comments: false,
        ..*diff_options
    };

    let (nodes, _errors) = to_syntax(tree, src, &arena, config, &options)?;
    let positions = syntax::comment_positions(&nodes);

    Ok(positions
        .into_iter()
        .map(|pos| MatchedPos {
            kind: syntax::MatchKind::Ignored {
                highlight: syntax::TokenKind::Atom(AtomKind::Comment),
            },
            pos,
        })
        .collect())
}

#[derive(Debug)]
pub(crate) enum SyntaxStop {
    ParseErrors(ExceededParseErrorLimit),
    Interrupted,
}

impl From<Interrupted> for SyntaxStop {
    fn from(_: Interrupted) -> Self {
        Self::Interrupted
    }
}

#[derive(Debug)]
pub(crate) struct ExceededParseErrorLimit {
    /// The total number of parse errors found across both inputs.
    pub(crate) error_count: usize,
    /// The line, zero-indexed column, and side of the first parse
    /// error, if any. The right-hand side is preferred when both sides
    /// have errors.
    pub(crate) first_error_pos: Option<(LineNumber, usize, Side)>,
}

/// Parse error information accumulated while walking a tree-sitter AST.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct ParseErrors {
    /// The number of error nodes seen.
    count: usize,
    /// The line and zero-indexed column of the first error node seen,
    /// if any.
    first_pos: Option<(LineNumber, usize)>,
}

impl ParseErrors {
    /// Record an error node, remembering the position of the first one.
    fn record(&mut self, node: &ts::Node) {
        self.count += 1;
        if self.first_pos.is_none() {
            let pos = node.start_position();
            self.first_pos = Some(((pos.row as u32).into(), pos.column));
        }
    }
}

pub(crate) fn to_syntax_with_limit<'a>(
    lhs_src: &str,
    rhs_src: &str,
    lhs_tree: &tree_sitter::Tree,
    rhs_tree: &tree_sitter::Tree,
    arena: &'a Arena<Syntax<'a>>,
    config: &TreeSitterConfig,
    diff_options: &DiffOptions,
) -> Result<(Vec<&'a Syntax<'a>>, Vec<&'a Syntax<'a>>), SyntaxStop> {
    let (lhs_nodes, lhs_errors) = to_syntax(lhs_tree, lhs_src, arena, config, diff_options)?;
    let (rhs_nodes, rhs_errors) = to_syntax(rhs_tree, rhs_src, arena, config, diff_options)?;
    syntax::init_all_info(&lhs_nodes, &rhs_nodes);

    let error_count = lhs_errors.count + rhs_errors.count;
    if error_count > diff_options.parse_error_limit {
        // Prefer the right-hand side, since that's the file named in
        // the header, and only fall back to the left-hand side when the
        // right has no parse errors.
        let first_error_pos = match (rhs_errors.first_pos, lhs_errors.first_pos) {
            (Some((line, column)), _) => Some((line, column, Side::Right)),
            (None, Some((line, column))) => Some((line, column, Side::Left)),
            (None, None) => None,
        };
        return Err(SyntaxStop::ParseErrors(ExceededParseErrorLimit {
            error_count,
            first_error_pos,
        }));
    }

    Ok((lhs_nodes, rhs_nodes))
}

pub(crate) fn to_syntax<'a>(
    tree: &tree_sitter::Tree,
    src: &str,
    arena: &'a Arena<Syntax<'a>>,
    config: &TreeSitterConfig,
    diff_options: &DiffOptions,
) -> Result<(Vec<&'a Syntax<'a>>, ParseErrors), Interrupted> {
    let ignore_comments = diff_options.ignore_comments;
    // Don't return anything on an empty input. Most parsers return a
    // zero-width top-level AST node on empty files, which is
    // confusing and not useful for diffing.
    if src.trim().is_empty() {
        return Ok((vec![], ParseErrors::default()));
    }

    let highlights = tree_highlights(tree, src, config, diff_options.should_stop)?;

    // Parse sub-languages, if any, which will be used both for
    // highlighting and for more precise Syntax nodes where applicable.
    let subtrees = parse_subtrees(src, config, tree, diff_options)?;

    let nl_pos = LinePositions::from(src);
    let mut cursor = tree.walk();

    let mut errors = ParseErrors::default();
    let root_node = cursor.node();
    if root_node.is_error() {
        errors.record(&root_node);
    }

    // The tree always has a single root, whereas we want nodes for
    // each top level syntax item.
    cursor.goto_first_child();

    let nodes = all_syntaxes_from_cursor(
        arena,
        src,
        &nl_pos,
        &mut cursor,
        &mut errors,
        config,
        &highlights,
        &subtrees,
        ignore_comments,
    );
    Ok((nodes, errors))
}

/// Parse `src` with tree-sitter and convert to difftastic Syntax.
#[cfg(test)]
pub(crate) fn parse<'a>(
    arena: &'a Arena<Syntax<'a>>,
    src: &str,
    config: &TreeSitterConfig,
    ignore_comments: bool,
) -> Vec<&'a Syntax<'a>> {
    let tree = to_tree(src, config);
    let options = DiffOptions {
        ignore_comments,
        ..DiffOptions::default()
    };
    let (nodes, _errors) =
        to_syntax(&tree, src, arena, config, &options).expect("never asked to stop");
    nodes
}

fn child_tokens<'a>(src: &'a str, cursor: &mut ts::TreeCursor) -> Vec<Option<&'a str>> {
    let mut tokens = vec![];

    cursor.goto_first_child();
    loop {
        let node = cursor.node();

        // We're only interested in tree-sitter nodes that are plain tokens,
        // not lists or comments.
        if node.child_count() > 1 || node.is_extra() {
            tokens.push(None);
        } else {
            tokens.push(Some(&src[node.start_byte()..node.end_byte()]));
        }

        if !cursor.goto_next_sibling() {
            break;
        }
    }
    cursor.goto_parent();

    tokens
}

/// Are any of the children of the node at `cursor` delimiters? Return
/// their indexes if so.
fn find_delim_positions(
    src: &str,
    cursor: &mut ts::TreeCursor,
    lang_delims: &[(&str, &str)],
) -> Option<(usize, usize)> {
    let tokens = child_tokens(src, cursor);

    for (i, token) in tokens.iter().enumerate() {
        for (open_delim, close_delim) in lang_delims {
            if *token == Some(open_delim) {
                for (j, token) in tokens.iter().skip(i + 1).enumerate() {
                    if *token == Some(close_delim) {
                        return Some((i, i + 1 + j));
                    }
                }
            }
        }
    }

    None
}

#[derive(Debug)]
pub(crate) struct HighlightedNodeIds {
    keyword_ids: DftHashSet<usize>,
    comment_ids: DftHashSet<usize>,
    string_ids: DftHashSet<usize>,
    type_ids: DftHashSet<usize>,
}

/// Convert all the tree-sitter nodes at this level to difftastic
/// syntax nodes.
///
/// `cursor` should be pointing at the first tree-sitter node in a level.
fn all_syntaxes_from_cursor<'a>(
    arena: &'a Arena<Syntax<'a>>,
    src: &str,
    nl_pos: &LinePositions,
    cursor: &mut ts::TreeCursor,
    errors: &mut ParseErrors,
    config: &TreeSitterConfig,
    highlights: &HighlightedNodeIds,
    subtrees: &DftHashMap<
        usize,
        (
            tree_sitter::Tree,
            &'static TreeSitterConfig,
            HighlightedNodeIds,
        ),
    >,
    ignore_comments: bool,
) -> Vec<&'a Syntax<'a>> {
    let mut nodes: Vec<&Syntax> = vec![];

    loop {
        nodes.extend(syntax_from_cursor(
            arena,
            src,
            nl_pos,
            cursor,
            errors,
            config,
            highlights,
            subtrees,
            ignore_comments,
        ));

        if !cursor.goto_next_sibling() {
            break;
        }
    }

    nodes
}

/// Convert the tree-sitter node at `cursor` to a difftastic syntax
/// node.
fn syntax_from_cursor<'a>(
    arena: &'a Arena<Syntax<'a>>,
    src: &str,
    nl_pos: &LinePositions,
    cursor: &mut ts::TreeCursor,
    errors: &mut ParseErrors,
    config: &TreeSitterConfig,
    highlights: &HighlightedNodeIds,
    subtrees: &DftHashMap<
        usize,
        (
            tree_sitter::Tree,
            &'static TreeSitterConfig,
            HighlightedNodeIds,
        ),
    >,
    ignore_comments: bool,
) -> Option<&'a Syntax<'a>> {
    let node = cursor.node();

    // See if we should go into a sub-document instead (e.g. embedded JavaScript in HTML).
    if let Some((subtree, subconfig, subhighlights)) = subtrees.get(&node.id()) {
        let mut sub_cursor = subtree.walk();
        return syntax_from_cursor(
            arena,
            src,
            nl_pos,
            &mut sub_cursor,
            errors,
            subconfig,
            subhighlights,
            &DftHashMap::default(),
            ignore_comments,
        );
    }

    if node.is_error() {
        errors.record(&node);
    }

    let kind = node.kind();
    if kind == "block_scalar" {
        yaml_block_scalar(arena, src, nl_pos, node)
    } else if config.atom_nodes.contains(kind) || highlights.comment_ids.contains(&node.id()) {
        // Treat nodes like string literals as atoms, regardless
        // of whether they have children.
        //
        // Also, if this node is highlighted as a comment, treat it as
        // an atom unconditionally.
        atom_from_cursor(arena, src, nl_pos, cursor, highlights, ignore_comments)
    } else if highlights.keyword_ids.contains(&node.id()) && node.child_count() == 1 {
        // If this list has a single child, and the list itself (not
        // the child) is marked as a keyword, treat it as an atom with
        // keyword highlighting.
        atom_from_cursor(arena, src, nl_pos, cursor, highlights, ignore_comments)
    } else if node.child_count() > 0 {
        Some(list_from_cursor(
            arena,
            src,
            nl_pos,
            cursor,
            errors,
            config,
            highlights,
            subtrees,
            ignore_comments,
        ))
    } else {
        atom_from_cursor(arena, src, nl_pos, cursor, highlights, ignore_comments)
    }
}

/// Does `node` match the ignorable trailing tokens configuration for
/// this language?
fn can_ignore_last_child(
    config: &TreeSitterConfig,
    node: &ts::Node<'_>,
    children: &[&Syntax<'_>],
) -> bool {
    for (node_kind, token_str) in &config.ignore_trailing_tokens {
        if node.kind() != *node_kind {
            continue;
        }

        if let Some(Syntax::Atom { content, .. }) = children.last() {
            if content == token_str {
                return true;
            }
        }
    }

    false
}

/// Convert the tree-sitter node at `cursor` to a difftastic list
/// node.
fn list_from_cursor<'a>(
    arena: &'a Arena<Syntax<'a>>,
    src: &str,
    nl_pos: &LinePositions,
    cursor: &mut ts::TreeCursor,
    errors: &mut ParseErrors,
    config: &TreeSitterConfig,
    highlights: &HighlightedNodeIds,
    subtrees: &DftHashMap<
        usize,
        (
            tree_sitter::Tree,
            &'static TreeSitterConfig,
            HighlightedNodeIds,
        ),
    >,
    ignore_comments: bool,
) -> &'a Syntax<'a> {
    let list_root_node = cursor.node();

    // We may not have an enclosing delimiter for this list. Use "" as
    // the delimiter text and the start/end of this node as the
    // delimiter positions.
    let outer_open_content = "";
    let outer_open_position =
        nl_pos.from_region(list_root_node.start_byte(), list_root_node.start_byte());
    let outer_close_content = "";
    let outer_close_position =
        nl_pos.from_region(list_root_node.end_byte(), list_root_node.end_byte());

    // TODO: this should probably only allow the delimiters to be the
    // first and last child in the list.
    let (i, j) = match find_delim_positions(src, cursor, &config.delimiter_tokens) {
        Some((i, j)) => (i as isize, j as isize),
        None => (-1, list_root_node.child_count() as isize),
    };

    let mut inner_open_content = outer_open_content;
    let mut inner_open_position = outer_open_position.clone();
    let mut inner_close_content = outer_close_content;
    let mut inner_close_position = outer_close_position.clone();

    // Tree-sitter trees include the delimiter tokens, so `(x)` is
    // parsed as:
    //
    // "(" "x" ")"
    //
    // However, there's no guarantee that the first token is a
    // delimiter. For example, the C parser treats `foo[0]` as:
    //
    // "foo" "[" "0" "]"
    //
    // Store the syntax nodes before, between and after the
    // delimiters, so we can construct lists.
    let mut before_delim = vec![];
    let mut between_delim = vec![];
    let mut after_delim = vec![];

    let mut node_i = 0;
    cursor.goto_first_child();
    loop {
        let node = cursor.node();
        if node_i < i {
            before_delim.extend(syntax_from_cursor(
                arena,
                src,
                nl_pos,
                cursor,
                errors,
                config,
                highlights,
                subtrees,
                ignore_comments,
            ));
        } else if node_i == i {
            inner_open_content = &src[node.start_byte()..node.end_byte()];
            inner_open_position = nl_pos.from_region(node.start_byte(), node.end_byte());
        } else if node_i < j {
            between_delim.extend(syntax_from_cursor(
                arena,
                src,
                nl_pos,
                cursor,
                errors,
                config,
                highlights,
                subtrees,
                ignore_comments,
            ));
        } else if node_i == j {
            inner_close_content = &src[node.start_byte()..node.end_byte()];
            inner_close_position = nl_pos.from_region(node.start_byte(), node.end_byte());
        } else if node_i > j {
            after_delim.extend(syntax_from_cursor(
                arena,
                src,
                nl_pos,
                cursor,
                errors,
                config,
                highlights,
                subtrees,
                ignore_comments,
            ));
        }

        if !cursor.goto_next_sibling() {
            break;
        }
        node_i += 1;
    }
    cursor.goto_parent();

    if can_ignore_last_child(config, &list_root_node, &between_delim) {
        if let Some(Syntax::Atom {
            position, content, ..
        }) = between_delim.pop()
        {
            let position = position.clone();
            let new_last_child =
                Syntax::new_atom(arena, position, content.clone(), AtomKind::CanIgnore);
            between_delim.push(new_last_child);
        }
    }

    let inner_list = Syntax::new_list(
        arena,
        inner_open_content,
        inner_open_position,
        between_delim,
        inner_close_content,
        inner_close_position,
    );

    if before_delim.is_empty() && after_delim.is_empty() {
        // The common case "(" "x" ")", so we don't need the outer list.
        inner_list
    } else {
        // Wrap the inner list in an additional list that includes the
        // syntax nodes before and after the delimiters.
        //
        // "foo" "[" "0" "]" // tree-sitter nodes
        //
        // (List "foo" (List "0")) // difftastic syntax nodes
        let mut children = before_delim;
        children.push(inner_list);
        children.append(&mut after_delim);

        Syntax::new_list(
            arena,
            outer_open_content,
            outer_open_position,
            children,
            outer_close_content,
            outer_close_position,
        )
    }
}

/// GitComet: a YAML literal (`|`) or folded (`>`) block scalar as a list of
/// its lines. The header is the open delimiter and each body line is an atom,
/// so a command added to a `run: |` script is one novel line and the commands
/// around it stay matched. Indentation, trailing spaces and blank lines are
/// the scalar's content, so every line is kept whole, blank ones as empty
/// atoms.
fn yaml_block_scalar<'a>(
    arena: &'a Arena<Syntax<'a>>,
    src: &str,
    nl_pos: &LinePositions,
    node: ts::Node<'_>,
) -> Option<&'a Syntax<'a>> {
    let range = yaml_block_scalar_range(src, node);
    let mut lines = src[range.clone()]
        .lines()
        .zip(nl_pos.from_region(range.start, range.end))
        .map(|(line, span)| {
            // `lines` drops the `\r` of a CRLF ending and the span has it.
            let end_col = span.start_col + line.len() as u32;
            (line, vec![SingleLineSpan { end_col, ..span }])
        });

    let (header, header_position) = lines.next()?;
    let body = lines
        .map(|(line, position)| {
            Syntax::new_atom(arena, position, line.to_owned(), AtomKind::Normal)
        })
        .collect();

    Some(Syntax::new_list_keeping_empty_atoms(
        arena,
        header,
        header_position,
        body,
        "",
        vec![],
    ))
}

/// The bytes of a block scalar, with the trailing whitespace that belongs to
/// it. The grammar ends the node at its last non-space character, which leaves
/// out the last line's trailing spaces and, for the keep indicator (`|+`,
/// `>+`), the trailing blank lines that are part of the value.
fn yaml_block_scalar_range(src: &str, node: ts::Node<'_>) -> std::ops::Range<usize> {
    let range = node.byte_range();
    let rest = &src[range.end..];
    let keeps_trailing_lines = node
        .child(0)
        .is_some_and(|indicator| src[indicator.byte_range()].contains('+'));

    let trailing = if keeps_trailing_lines {
        rest.split_inclusive('\n')
            .take_while(|line| line.trim_ascii().is_empty())
            .map(str::len)
            .sum()
    } else {
        rest.len() - rest.trim_start_matches([' ', '\t']).len()
    };
    range.start..range.end + trailing
}

/// Convert the tree-sitter node at `cursor` to a difftastic atom.
fn atom_from_cursor<'a>(
    arena: &'a Arena<Syntax<'a>>,
    src: &str,
    nl_pos: &LinePositions,
    cursor: &mut ts::TreeCursor,
    highlights: &HighlightedNodeIds,
    ignore_comments: bool,
) -> Option<&'a Syntax<'a>> {
    let node = cursor.node();
    let position = nl_pos.from_region(node.start_byte(), node.end_byte());
    let mut content = &src[node.start_byte()..node.end_byte()];

    // The C and C++ grammars have a '\n' node with the
    // preprocessor. This isn't useful for difftastic, because it's
    // not visible, but leads us to highlight unchanged lines that
    // happen to have preceding newline node.
    if node.kind() == "\n" {
        return None;
    }

    // JSX trims whitespace at the beginning and end of text nodes.
    // TODO: match the exact trimming behaviour used in React.
    //
    // https://reactjs.org/blog/2014/02/20/react-v0.9.html#jsx-whitespace
    // https://github.com/facebook/react/pull/480
    if node.kind() == "jsx_text" {
        content = content.trim();
    }

    let is_highlighted = highlights.keyword_ids.contains(&node.id())
        || highlights.string_ids.contains(&node.id())
        || highlights.type_ids.contains(&node.id());

    // tree-sitter says "extra nodes represent things like comments",
    // but occasionally grammars use extra nodes for things that
    // aren't comments.
    //
    // For example, the Ruby parser treats heredocs as extra, but
    // highlights them as a string. We'd rather treat them as a
    // string, so only consider extra nodes as comments if no other
    // highlighting is present.
    let is_extra_comment = !is_highlighted && node.is_extra();

    let highlight = if node.is_error() {
        AtomKind::TreeSitterError
    } else if node.kind() == "comment"
        || highlights.comment_ids.contains(&node.id())
        || is_extra_comment
    {
        // Most parsers use 'comment' as their comment node name, but
        // also use syntax highlighting to catch other comment nodes.

        if ignore_comments {
            return None;
        }

        AtomKind::Comment
    } else if highlights.keyword_ids.contains(&node.id()) {
        AtomKind::Keyword
    } else if highlights.string_ids.contains(&node.id()) {
        AtomKind::String(StringKind::StringLiteral)
    } else if highlights.type_ids.contains(&node.id()) {
        AtomKind::Type
    } else if node.kind() == "CharData" || node.kind() == "text" || node.kind() == "shell_text" {
        AtomKind::String(StringKind::Text)
    } else {
        AtomKind::Normal
    };

    Some(Syntax::new_atom(
        arena,
        position,
        content.to_owned(),
        highlight,
    ))
}

#[cfg(test)]
mod tests {
    use strum::IntoEnumIterator as _;

    use super::*;

    /// Simple smoke test for tree-sitter parsing. Having a test also
    /// ensures that this file has its coverage measured.
    /// <https://github.com/mozilla/grcov/issues/617>
    #[test]
    fn test_parse() {
        let arena = Arena::new();
        let css_config = from_language(guess::Language::Css);
        parse(&arena, ".foo {}", css_config, false);
    }

    #[test]
    fn test_parse_empty_file() {
        let arena = Arena::new();
        let config = from_language(guess::Language::EmacsLisp);
        let res = parse(&arena, "", config, false);

        let expected: Vec<&Syntax> = vec![];
        assert_eq!(res, expected);
    }

    /// Test that HTML with CSS inside it is parsed as such, instead of
    /// being left as a single atom.
    #[test]
    fn test_subtrees() {
        let arena = Arena::new();
        let config = from_language(guess::Language::Html);
        let res = parse(&arena, "<style>.a { color: red; }</style>", config, false);

        match res[0] {
            Syntax::List { children, .. } => {
                // <style>, content, </style>.
                assert_eq!(children.len(), 3);

                // A list is what we want; it shows that the CSS was parsed
                // into multiple tokens, so we do not check it further.
                assert!(matches!(children[1], Syntax::List { .. }));
            }
            _ => {
                panic!("Top level isn't a list");
            }
        };
    }

    /// A panic while the config cache is locked leaves it usable.
    #[test]
    fn a_panic_holding_the_config_cache_leaves_it_usable() {
        let _ = std::thread::spawn(|| {
            let _cache = CONFIG_CACHE.lock();
            panic!("poison the config cache");
        })
        .join();
        assert!(CONFIG_CACHE.is_poisoned());
        from_language(guess::Language::Json);
    }

    /// Ensure that we don't crash when loading any of the
    /// configs. This can happen on bad highlighting/foo.scm files.
    #[test]
    fn test_configs_valid() {
        for language in guess::Language::iter() {
            from_language(language);
        }
    }

    fn assert_names_exist(
        language: &ts::Language,
        names: &[TreeSitterNodeName],
        description: &str,
    ) {
        let mut missing_names: Vec<&str> = vec![];

        for name in names {
            let id = language.id_for_node_kind(name, true);
            if id == 0 {
                missing_names.push(*name);
            }
        }

        if !missing_names.is_empty() {
            let missing_description = missing_names.into_iter().collect::<Vec<&str>>().join(", ");
            panic!("{description} refers to tree-sitter node names that don't exist: {missing_description}");
        }
    }

    #[test]
    fn test_tree_sitter_node_names_exist() {
        for language in guess::Language::iter() {
            let config = from_language(language);

            let atom_nodes = config.atom_nodes.iter().copied().collect::<Vec<_>>();

            assert_names_exist(
                &config.language,
                &atom_nodes,
                &format!("atom_nodes for {:?}", language),
            );

            let ignore_trailing_nodes = config
                .ignore_trailing_tokens
                .iter()
                .map(|(n, _)| *n)
                .collect::<Vec<_>>();
            assert_names_exist(
                &config.language,
                &ignore_trailing_nodes,
                &format!("ignore_trailing_tokens for {:?}", language),
            );
        }
    }
}
