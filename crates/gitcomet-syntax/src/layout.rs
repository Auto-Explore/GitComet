//! What layout comparison (#883) needs to know about each language.

use gitcomet_core::layout_diff::{LayoutRules, StringRule};

use crate::DiffSyntaxLanguage;
use crate::heuristic::{
    heuristic_allows_backtick_strings, heuristic_comment_config, heuristic_single_quote_role,
};

const QUOTED: StringRule = StringRule::Quoted { quote: '"' };
const TRIPLE: StringRule = StringRule::Triple { quote: '"' };

/// What a free-form language adds to the highlighter's lexical facts.
struct FreeForm {
    strings: &'static [StringRule],
    nested_block_comments: bool,
    line_directive: Option<&'static str>,
}

/// Quoted strings, nothing more.
const PLAIN: FreeForm = FreeForm {
    strings: &[QUOTED],
    nested_block_comments: false,
    line_directive: None,
};
/// C and Objective-C: `#` directives end at the line's end.
const C_FAMILY: FreeForm = FreeForm {
    line_directive: Some("#"),
    ..PLAIN
};
const CPP: FreeForm = FreeForm {
    strings: &[StringRule::CppRaw, QUOTED],
    ..C_FAMILY
};
const CSHARP: FreeForm = FreeForm {
    strings: &[StringRule::Verbatim, TRIPLE, QUOTED],
    ..C_FAMILY
};
const JAVA: FreeForm = FreeForm {
    strings: &[TRIPLE, QUOTED],
    ..PLAIN
};
const RUST: FreeForm = FreeForm {
    strings: &[StringRule::RustRaw, QUOTED],
    nested_block_comments: true,
    line_directive: None,
};

impl DiffSyntaxLanguage {
    /// How layout comparison reads this language: `None` where a line break
    /// can change meaning, so the mode keeps the ordinary comparison. Every
    /// language is listed, and a new one must choose.
    pub fn layout_rules(self) -> Option<LayoutRules> {
        use DiffSyntaxLanguage as L;
        let free_form = match self {
            // Free-form: a line break between two tokens is whitespace.
            L::Rust => RUST,
            L::Cpp => CPP,
            L::CSharp => CSHARP,
            L::Java => JAVA,
            L::C | L::ObjectiveC => C_FAMILY,
            L::Sql | L::Zig | L::Css | L::Json | L::Xml | L::Proto | L::Solidity | L::Apex => PLAIN,
            // A line break ends a statement, a list item or a paragraph, or
            // the language is not judged yet.
            L::Markdown
            | L::MarkdownInline
            | L::Html
            | L::Razor
            | L::Vue
            | L::Svelte
            | L::Jinja
            | L::JinjaText
            | L::Hcl
            | L::Bicep
            | L::Lua
            | L::Makefile
            | L::Cmake
            | L::Dockerfile
            | L::Ini
            | L::Conf
            | L::Dotenv
            | L::Just
            | L::Caddyfile
            | L::Gitignore
            | L::JavaProperties
            | L::Jsonnet
            | L::Crontab
            | L::Nix
            | L::Kotlin
            | L::Groovy
            | L::Clojure
            | L::Elixir
            | L::Erlang
            | L::Haskell
            | L::Julia
            | L::OCaml
            | L::OCamlInterface
            | L::Assembly
            | L::Llvm
            | L::Wat
            | L::Spirv
            | L::Gleam
            | L::Dhall
            | L::CoffeeScript
            | L::Csv
            | L::Kdl
            | L::Ron
            | L::Cue
            | L::Ebnf
            | L::V
            | L::Pascal
            | L::Cil
            | L::Smali
            | L::Elm
            | L::DeviceTree
            | L::Fish
            | L::Newick
            | L::Latex
            | L::Qml
            | L::Vhdl
            | L::Ada
            | L::CommonLisp
            | L::Racket
            | L::Scheme
            | L::EmacsLisp
            | L::Janet
            | L::Python
            | L::JavaScript
            | L::Jsdoc
            | L::TypeScript
            | L::Tsx
            | L::Regex
            | L::Go
            | L::GoMod
            | L::GoWork
            | L::FSharp
            | L::VisualBasic
            | L::Php
            | L::Ruby
            | L::PowerShell
            | L::Swift
            | L::R
            | L::Dart
            | L::Scala
            | L::Perl
            | L::Toml
            | L::Yaml
            | L::Diff
            | L::GitCommit
            | L::Bash => return None,
        };
        let comments = heuristic_comment_config(self);
        Some(LayoutRules {
            line_comment: comments.line_comment,
            hash_comment: comments.hash_comment,
            block_comment: comments.block_comment.map(|spec| (spec.start, spec.end)),
            nested_block_comments: free_form.nested_block_comments,
            strings: free_form.strings,
            single_quote: heuristic_single_quote_role(self),
            backtick_strings: heuristic_allows_backtick_strings(self),
            line_directive: free_form.line_directive,
        })
    }
}
