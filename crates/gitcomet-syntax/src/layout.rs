//! What layout comparison (#883) needs to know about each language.

use gitcomet_core::layout_diff::{LayoutRules, LineBreaks, PROSE, StringRule};

use crate::DiffSyntaxLanguage;
use crate::heuristic::{
    heuristic_allows_backtick_strings, heuristic_comment_config, heuristic_single_quote_role,
};

const QUOTED: StringRule = StringRule::Quoted { quote: '"' };
const TRIPLE: StringRule = StringRule::Triple { quote: '"' };
const SINGLE_TRIPLE: StringRule = StringRule::Triple { quote: '\'' };

/// Parentheses and brackets join lines, but a `{}` body ends statements.
const PARENTHESES_JOIN: LineBreaks = LineBreaks::EndStatement {
    joining: &[('(', ')'), ('[', ']')],
    continuation: None,
};

/// LaTeX is prose with `%` comments.
const LATEX: LayoutRules = LayoutRules {
    line_comment: Some("%"),
    ..PROSE
};

/// What a language adds to the highlighter's lexical facts.
struct Code {
    strings: &'static [StringRule],
    nested_block_comments: bool,
    line_directive: Option<&'static str>,
    line_breaks: LineBreaks,
}

/// A line break between two tokens is only whitespace.
const FREE_FORM: Code = Code {
    strings: &[QUOTED],
    nested_block_comments: false,
    line_directive: None,
    line_breaks: LineBreaks::Whitespace,
};
/// C and Objective-C: `#` directives end at the line's end.
const C_FAMILY: Code = Code {
    line_directive: Some("#"),
    ..FREE_FORM
};
const CPP: Code = Code {
    strings: &[StringRule::CppRaw, QUOTED],
    ..C_FAMILY
};
const CSHARP: Code = Code {
    strings: &[StringRule::Verbatim, TRIPLE, QUOTED],
    ..C_FAMILY
};
const JAVA: Code = Code {
    strings: &[TRIPLE, QUOTED],
    ..FREE_FORM
};
const RUST: Code = Code {
    strings: &[StringRule::RustRaw, QUOTED],
    nested_block_comments: true,
    ..FREE_FORM
};

/// Any line break may end a statement. A language not known to be
/// free-form, or to join lines inside its brackets, reads this way, so no
/// break is hidden on a guess.
const STATEMENTS: Code = Code {
    line_breaks: LineBreaks::EndStatement {
        joining: &[],
        continuation: None,
    },
    ..FREE_FORM
};
/// A trailing `\` continues the line.
const BACKSLASH_CONTINUED: Code = Code {
    line_breaks: LineBreaks::EndStatement {
        joining: &[],
        continuation: Some('\\'),
    },
    ..FREE_FORM
};
const PYTHON: Code = Code {
    strings: &[TRIPLE, SINGLE_TRIPLE, QUOTED],
    line_breaks: LineBreaks::EndStatement {
        joining: &[('(', ')'), ('[', ']'), ('{', '}')],
        continuation: Some('\\'),
    },
    ..FREE_FORM
};
const SCRIPT: Code = Code {
    line_breaks: PARENTHESES_JOIN,
    ..FREE_FORM
};
const TRIPLE_QUOTED_SCRIPT: Code = Code {
    strings: &[TRIPLE, QUOTED],
    ..SCRIPT
};
const GROOVY: Code = Code {
    strings: &[TRIPLE, SINGLE_TRIPLE, QUOTED],
    ..SCRIPT
};
/// A CMake command's arguments may span lines inside its parentheses.
const CMAKE: Code = Code {
    line_breaks: LineBreaks::EndStatement {
        joining: &[('(', ')')],
        continuation: None,
    },
    ..FREE_FORM
};
const POWERSHELL: Code = Code {
    line_breaks: LineBreaks::EndStatement {
        joining: &[],
        continuation: Some('`'),
    },
    ..FREE_FORM
};
const VISUAL_BASIC: Code = Code {
    line_breaks: LineBreaks::EndStatement {
        joining: &[],
        continuation: Some('_'),
    },
    ..FREE_FORM
};

impl DiffSyntaxLanguage {
    /// How layout comparison reads this language. Every language is listed,
    /// and a new one must choose.
    pub fn layout_rules(self) -> LayoutRules {
        use DiffSyntaxLanguage as L;
        let code = match self {
            L::Markdown | L::MarkdownInline | L::GitCommit => return PROSE,
            L::Latex => return LATEX,
            L::Rust => RUST,
            L::Cpp => CPP,
            L::CSharp => CSHARP,
            L::Java => JAVA,
            L::C | L::ObjectiveC => C_FAMILY,
            L::Sql | L::Zig | L::Css | L::Json | L::Xml | L::Proto | L::Solidity | L::Apex => {
                FREE_FORM
            }
            L::Python => PYTHON,
            // Their script is JavaScript, or C# for Razor.
            L::JavaScript
            | L::Jsdoc
            | L::TypeScript
            | L::Tsx
            | L::Go
            | L::R
            | L::Html
            | L::Razor
            | L::Vue
            | L::Svelte => SCRIPT,
            L::Kotlin | L::Swift | L::Scala | L::Julia => TRIPLE_QUOTED_SCRIPT,
            L::Groovy => GROOVY,
            L::Bash | L::Fish | L::Makefile | L::Dockerfile | L::Ruby => BACKSLASH_CONTINUED,
            L::PowerShell => POWERSHELL,
            L::VisualBasic => VISUAL_BASIC,
            L::Cmake => CMAKE,
            L::Jinja
            | L::JinjaText
            | L::Hcl
            | L::Bicep
            | L::Lua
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
            | L::Clojure
            | L::Elixir
            | L::Erlang
            | L::Haskell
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
            | L::Newick
            | L::Qml
            | L::Vhdl
            | L::Ada
            | L::CommonLisp
            | L::Racket
            | L::Scheme
            | L::EmacsLisp
            | L::Janet
            | L::Regex
            | L::GoMod
            | L::GoWork
            | L::FSharp
            | L::Php
            | L::Dart
            | L::Perl
            | L::Toml
            | L::Yaml
            | L::Diff => STATEMENTS,
        };
        let comments = heuristic_comment_config(self);
        let line_comment = match self {
            // The highlighter spells these two with rules of its own.
            L::VisualBasic => Some("'"),
            L::Haskell => Some("--"),
            _ => comments.line_comment,
        };
        LayoutRules {
            line_comment,
            hash_comment: comments.hash_comment,
            block_comment: comments.block_comment.map(|spec| (spec.start, spec.end)),
            nested_block_comments: code.nested_block_comments,
            strings: code.strings,
            single_quote: heuristic_single_quote_role(self),
            backtick_strings: heuristic_allows_backtick_strings(self),
            line_directive: code.line_directive,
            line_breaks: code.line_breaks,
        }
    }
}
