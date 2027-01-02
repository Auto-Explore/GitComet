use super::*;

/// One source table for the identifier → language registry. Kept as a macro so
/// each identifier list sits beside its language and the twin spellings
/// (`.jsx`/`.tsx` → `Tsx`, `ml`/`mli` → `OCaml`/`OCamlInterface`, and so on)
/// stay in the same row; the macro expands to the same match arms as before.
macro_rules! language_registry {
    ($($language:path => [$($identifier:literal),+ $(,)?]),+ $(,)?) => {
        fn diff_syntax_language_for_identifier(identifier: &str) -> Option<DiffSyntaxLanguage> {
            Some(match identifier {
                $($($identifier => $language,)+)+
                _ => return None,
            })
        }
    };
}

language_registry! {
    DiffSyntaxLanguage::Markdown => ["md", "markdown", "mdown", "mkd", "mkdn", "mdwn", "mdx", "mdc"],
    DiffSyntaxLanguage::MarkdownInline => ["markdown-inline", "markdown_inline"],
    DiffSyntaxLanguage::Html => ["html", "htm"],
    DiffSyntaxLanguage::Razor => ["cshtml", "razor"],
    DiffSyntaxLanguage::Vue => ["vue"],
    DiffSyntaxLanguage::Svelte => ["svelte"],
    // The first six are the grammar's own declared file-types; `dj` is the
    // Django addition. The markup-bodied reading is the right default for a bare
    // identifier; `diff_syntax_language_for_path` splits off the rest.
    DiffSyntaxLanguage::Jinja => ["njk", "nunjucks", "j2", "jinja", "jinja2", "twig", "dj"],
    DiffSyntaxLanguage::Xml => [
        "xml", "svg", "xsl", "xslt", "xsd", "xhtml", "plist", "csproj", "fsproj", "vbproj",
        "sln", "slnx", "props", "targets", "resx", "xaml", "wsdl", "rss", "atom", "opml",
        "glade", "ui", "iml",
    ],
    DiffSyntaxLanguage::Css => ["css", "less", "sass", "scss", "postcss", "pcss"],
    DiffSyntaxLanguage::Hcl => ["hcl", "tf", "tfvars"],
    DiffSyntaxLanguage::Bicep => ["bicep"],
    DiffSyntaxLanguage::Blood => ["blood"],
    DiffSyntaxLanguage::Lua => ["lua"],
    DiffSyntaxLanguage::Nix => ["nix"],
    DiffSyntaxLanguage::Makefile => ["mk", "make", "makefile", "gnumakefile"],
    DiffSyntaxLanguage::Cmake => ["cmake", "cmakelists.txt"],
    DiffSyntaxLanguage::Dockerfile => ["dockerfile", "containerfile"],
    // systemd unit types, `.desktop` entries, and the dotted and undotted
    // spellings of git's own config -- all INI, none of them named `.ini`.
    DiffSyntaxLanguage::Ini => [
        "ini", "cfg", "editorconfig", ".editorconfig", "gitconfig", ".gitconfig", "gitmodules",
        ".gitmodules", "desktop", "service", "timer", "socket", "target", "mount", "automount",
        "path", "slice", "swap", "netdev", "network", "nspawn",
    ],
    // Deliberately last of the config family, and deliberately grammarless --
    // see `DiffSyntaxLanguage::Conf`.
    DiffSyntaxLanguage::Conf => ["conf", "cnf"],
    DiffSyntaxLanguage::Dotenv => ["env", "dotenv", ".env"],
    DiffSyntaxLanguage::Llvm => ["ll", "llvm"],
    DiffSyntaxLanguage::Just => ["just", "justfile", ".justfile"],
    DiffSyntaxLanguage::Caddyfile => ["caddyfile", ".caddyfile"],
    // Every one of these is git's own ignore syntax, byte for byte -- the
    // tools copied the format rather than inventing one.
    DiffSyntaxLanguage::Gitignore => [
        "gitignore", ".gitignore", "dockerignore", ".dockerignore", ".npmignore",
        ".eslintignore", ".prettierignore", ".helmignore", ".gcloudignore", ".vscodeignore",
    ],
    DiffSyntaxLanguage::Wat => ["wat", "wast"],
    DiffSyntaxLanguage::Spirv => ["spvasm"],
    DiffSyntaxLanguage::JavaProperties => ["properties"],
    DiffSyntaxLanguage::Jsonnet => ["jsonnet", "libsonnet"],
    DiffSyntaxLanguage::Proto => ["proto", "protobuf"],
    DiffSyntaxLanguage::Gleam => ["gleam"],
    DiffSyntaxLanguage::Dhall => ["dhall"],
    DiffSyntaxLanguage::CoffeeScript => ["coffee", "coffeescript", "cson", "iced"],
    DiffSyntaxLanguage::Csv => ["csv"],
    DiffSyntaxLanguage::Kdl => ["kdl"],
    DiffSyntaxLanguage::Ron => ["ron"],
    DiffSyntaxLanguage::Cue => ["cue"],
    DiffSyntaxLanguage::Ebnf => ["ebnf"],
    // `.v` is also Verilog and Coq. Neither is wired, and the one the corpus
    // covers is V, so it takes the extension rather than leaving it blank.
    DiffSyntaxLanguage::V => ["v", "vsh", "vv"],
    DiffSyntaxLanguage::Pascal => ["pas", "dpr", "pascal"],
    DiffSyntaxLanguage::Crontab => ["crontab", "cron", "cronfile"],
    // Not `.ils` or `.cil`: neither is a thing. `ilasm` reads `.il`.
    DiffSyntaxLanguage::Cil => ["il"],
    DiffSyntaxLanguage::Smali => ["smali"],
    DiffSyntaxLanguage::Elm => ["elm"],
    DiffSyntaxLanguage::DeviceTree => ["dts", "dtsi", "dtso", "its", "devicetree"],
    DiffSyntaxLanguage::Fish => ["fish"],
    DiffSyntaxLanguage::Newick => ["nwk", "nh", "nhx", "newick"],
    // Not `.cls`: detection is by path alone, and a Salesforce project holds a
    // `.cls` per class where a LaTeX project holds one document class at most.
    // (Linguist tells them apart by content, which this lookup never reads.)
    DiffSyntaxLanguage::Latex => ["tex", "sty", "aux", "latex"],
    DiffSyntaxLanguage::Apex => ["cls", "trigger", "apex", "apexc"],
    DiffSyntaxLanguage::Qml => ["qml"],
    DiffSyntaxLanguage::Vhdl => ["vhd", "vhdl"],
    DiffSyntaxLanguage::Ada => ["adb", "ads", "ada"],
    DiffSyntaxLanguage::CommonLisp => ["lisp", "lsp", "asd", "commonlisp", "common-lisp"],
    DiffSyntaxLanguage::Racket => ["rkt", "racket"],
    DiffSyntaxLanguage::Scheme => ["scm", "sch", "ss", "scheme"],
    DiffSyntaxLanguage::EmacsLisp => ["el", ".emacs", "_emacs", "cask", "elisp", "emacs-lisp"],
    DiffSyntaxLanguage::Janet => ["janet", "jdn"],
    DiffSyntaxLanguage::Kotlin => ["kt", "kts", "kotlin"],
    DiffSyntaxLanguage::Zig => ["zig"],
    // `.gradle` is Groovy unless it is `.gradle.kts`, and that suffix resolves
    // to `kts` before this arm is ever reached. `Jenkinsfile` has no extension
    // and matches on the file-name pass.
    DiffSyntaxLanguage::Groovy => ["groovy", "gvy", "gy", "gsh", "gradle", "jenkinsfile"],
    DiffSyntaxLanguage::Clojure => ["clj", "cljs", "cljc", "cljd", "edn", "clojure"],
    DiffSyntaxLanguage::Elixir => ["ex", "exs", "elixir"],
    DiffSyntaxLanguage::Erlang => ["erl", "hrl", "escript", "erlang", "rebar.config", "rebar.lock"],
    // Not `.lhs`: literate Haskell is bird tracks or LaTeX with Haskell inside,
    // and the grammar parses neither.
    DiffSyntaxLanguage::Haskell => ["hs", "hs-boot", "haskell"],
    DiffSyntaxLanguage::Julia => ["jl", "julia"],
    DiffSyntaxLanguage::OCaml => ["ml", "ocaml"],
    DiffSyntaxLanguage::OCamlInterface => ["mli"],
    DiffSyntaxLanguage::Solidity => ["sol", "solidity"],
    // `.s` is lowercased from `.S` (preprocessed assembly) by the caller, which
    // is what we want -- both are assembly. `.asm` covers the MASM/NASM side.
    DiffSyntaxLanguage::Assembly => ["asm", "s", "nasm", "assembly"],
    DiffSyntaxLanguage::Rust => ["rs", "rust"],
    DiffSyntaxLanguage::Python => ["py", "python", "pyi", "mpy"],
    // `.json5` is JavaScript, not JSON. Its additions over JSON -- comments,
    // unquoted keys, single quotes, trailing commas -- are all ordinary
    // ECMAScript object-literal syntax, so tree-sitter-javascript parses the
    // corpus sample with zero errors where tree-sitter-json produces 72 in 58
    // lines.
    DiffSyntaxLanguage::JavaScript => ["js", "mjs", "cjs", "javascript", "json5"],
    DiffSyntaxLanguage::Jsdoc => ["jsdoc"],
    DiffSyntaxLanguage::Tsx => ["jsx"],
    DiffSyntaxLanguage::TypeScript => ["ts", "cts", "mts", "typescript"],
    DiffSyntaxLanguage::Tsx => ["tsx"],
    DiffSyntaxLanguage::Regex => ["regex", "regexp"],
    DiffSyntaxLanguage::Go => ["go", "golang"],
    DiffSyntaxLanguage::GoMod => ["gomod", "go.mod"],
    DiffSyntaxLanguage::GoWork => ["gowork", "go.work"],
    DiffSyntaxLanguage::C => ["c", "h"],
    DiffSyntaxLanguage::Cpp => [
        "cc", "cpp", "cxx", "hpp", "hh", "hxx", "c++", "cppm", "ixx", "cu", "cuh", "ipp", "inl",
        "ino", "ccm", "cxxm", "c++m", "h++",
    ],
    DiffSyntaxLanguage::ObjectiveC => ["m", "objc", "objective-c"],
    DiffSyntaxLanguage::CSharp => ["cs", "c#", "csharp"],
    DiffSyntaxLanguage::FSharp => ["fs", "fsx", "fsi", "f#", "fsharp"],
    DiffSyntaxLanguage::VisualBasic => ["vb", "vbs", "vbnet", "visualbasic"],
    DiffSyntaxLanguage::Java => ["java"],
    DiffSyntaxLanguage::Php => ["php", "phtml"],
    DiffSyntaxLanguage::Ruby => [
        "rb", "ruby", "gemspec", "podspec", "rake", "gemfile", "rakefile", "podfile",
        "vagrantfile", "brewfile",
    ],
    DiffSyntaxLanguage::PowerShell => ["ps1", "psm1", "psd1", "powershell", "pwsh"],
    DiffSyntaxLanguage::Swift => ["swift"],
    DiffSyntaxLanguage::R => ["r"],
    DiffSyntaxLanguage::Dart => ["dart"],
    DiffSyntaxLanguage::Scala => ["scala", "sc", "sbt"],
    DiffSyntaxLanguage::Perl => ["pl", "pm", "perl"],
    DiffSyntaxLanguage::Json => [
        "json", "jsonc", "geojson", "topojson", "flake.lock", "bun.lock", "composer.lock",
        "pipfile.lock", "deno.lock", ".prettierrc",
        "prettierrc", ".babelrc", "babelrc", ".eslintrc", "eslintrc", ".stylelintrc",
        "stylelintrc", ".jshintrc", "jshintrc", ".swcrc", "swcrc", ".luaurc", "luaurc",
    ],
    DiffSyntaxLanguage::Toml => ["toml", "cargo.lock", "poetry.lock", "uv.lock", "pipfile"],
    DiffSyntaxLanguage::Yaml => [
        "yaml", "yml", "pixi.lock", ".clang-format", "clang-format", ".clang-tidy",
        "clang-tidy", ".clangd", "clangd", "bst",
    ],
    DiffSyntaxLanguage::Sql => ["sql"],
    DiffSyntaxLanguage::Diff => ["diff", "patch"],
    DiffSyntaxLanguage::GitCommit => [
        "commit_editmsg", "merge_msg", "tag_editmsg", "notes_editmsg", "edit_description",
        "gitcommit", "git-commit",
    ],
    DiffSyntaxLanguage::Bash => [
        "sh", "bash", "zsh", "shell", "shellscript", "console", ".bashrc", "bashrc",
        ".bash_profile", "bash_profile", ".bash_aliases", "bash_aliases", ".bash_logout",
        "bash_logout", ".profile", "profile", ".zshrc", "zshrc", ".zshenv", "zshenv",
        ".zsh_profile", "zsh_profile", ".zsh_aliases", "zsh_aliases", ".zsh_histfile",
        "zsh_histfile", ".zlogin", "zlogin", ".zprofile", "zprofile", "bats", "pkgbuild",
        "apkbuild",
    ],
}

/// Extensions whose body is HTML, so a template wrapping one keeps the injection.
fn jinja_body_is_markup(inner_extension: &str) -> bool {
    matches!(
        inner_extension,
        "" | "html" | "htm" | "xhtml" | "xml" | "svg" | "vue" | "hbs" | "mustache"
    )
}

/// `foo.j2` alone says nothing about what is being templated: `base.html.j2` is
/// HTML, `values.yaml.j2` and `deploy.sh.j2` are not, and injecting HTML into the
/// latter makes the HTML grammar open elements on `<<EOF` and `2>&1`. The inner
/// extension is the only signal available.
fn jinja_language_for_path(p: &std::path::Path) -> DiffSyntaxLanguage {
    let inner_extension = p
        .file_stem()
        .map(std::path::Path::new)
        .and_then(|stem| stem.extension())
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let inner_extension = ascii_lowercase_for_match(inner_extension);
    if jinja_body_is_markup(inner_extension.as_ref()) {
        DiffSyntaxLanguage::Jinja
    } else {
        DiffSyntaxLanguage::JinjaText
    }
}

/// `Dockerfile.dev` and `.env.local` name their kind before the first dot of
/// a suffix that names nothing.
fn language_for_file_name_variant(file_name: &str) -> Option<DiffSyntaxLanguage> {
    if file_name.starts_with("dockerfile.") || file_name.starts_with("containerfile.") {
        Some(DiffSyntaxLanguage::Dockerfile)
    } else if file_name.starts_with(".env.") {
        Some(DiffSyntaxLanguage::Dotenv)
    } else {
        None
    }
}

pub fn diff_syntax_language_for_path(
    path: impl AsRef<std::path::Path>,
) -> Option<DiffSyntaxLanguage> {
    let p = path.as_ref();
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
    if matches!(ext, "C" | "H") {
        return Some(DiffSyntaxLanguage::Cpp);
    }
    let ext = ascii_lowercase_for_match(ext);
    let resolved = diff_syntax_language_for_identifier(ext.as_ref()).or_else(|| {
        let file_name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let file_name = ascii_lowercase_for_match(file_name);
        diff_syntax_language_for_identifier(file_name.as_ref())
            .or_else(|| language_for_file_name_variant(file_name.as_ref()))
    })?;
    Some(match resolved {
        DiffSyntaxLanguage::Jinja => jinja_language_for_path(p),
        other => other,
    })
}

/// Names written after a code fence for a grammar the table lists under
/// another. Not in the table, where each would also match as a file
/// extension: `.env.docker` is not a Dockerfile.
fn language_for_code_fence_alias(name: &str) -> Option<DiffSyntaxLanguage> {
    match name {
        "terraform" => Some(DiffSyntaxLanguage::Hcl),
        "docker" => Some(DiffSyntaxLanguage::Dockerfile),
        "postgresql" | "mysql" => Some(DiffSyntaxLanguage::Sql),
        "python3" => Some(DiffSyntaxLanguage::Python),
        _ => None,
    }
}

pub fn diff_syntax_language_for_code_fence_info(info: &str) -> Option<DiffSyntaxLanguage> {
    let token = info
        .trim()
        .split(|ch: char| ch.is_ascii_whitespace() || ch == ',')
        .find(|segment| !segment.is_empty())?;
    let token = token.trim_matches(|ch| matches!(ch, '{' | '}'));
    let token = token.trim_start_matches('.');
    let token = token.strip_prefix("language-").unwrap_or(token);
    let token = ascii_lowercase_for_match(token);
    diff_syntax_language_for_identifier(token.as_ref())
        .or_else(|| language_for_code_fence_alias(token.as_ref()))
        .or_else(|| diff_syntax_language_for_path(token.as_ref()))
}

pub(super) fn empty_line_syntax_tokens() -> Arc<[SyntaxToken]> {
    static EMPTY: OnceLock<Arc<[SyntaxToken]>> = OnceLock::new();
    Arc::clone(EMPTY.get_or_init(|| Arc::from([])))
}

fn should_cache_single_line_syntax_tokens(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_TREESITTER_LINE_BYTES
}

fn single_line_syntax_token_cache_key(
    language: DiffSyntaxLanguage,
    mode: DiffSyntaxMode,
    text: &str,
) -> SingleLineSyntaxTokenCacheKey {
    SingleLineSyntaxTokenCacheKey {
        language,
        mode,
        text_hash: treesitter_text_hash(text),
    }
}

fn syntax_tokens_for_line_uncached(
    text: &str,
    language: DiffSyntaxLanguage,
    mode: DiffSyntaxMode,
) -> Vec<SyntaxToken> {
    if matches!(language, DiffSyntaxLanguage::Markdown) {
        return syntax_tokens_for_line_markdown(text);
    }

    match mode {
        DiffSyntaxMode::HeuristicOnly => syntax_tokens_for_line_heuristic(text, language),
        DiffSyntaxMode::Auto => {
            if matches!(language, DiffSyntaxLanguage::Yaml) {
                return syntax_tokens_for_line_heuristic(text, language);
            }
            if !should_use_treesitter_for_line(text) {
                return syntax_tokens_for_line_heuristic(text, language);
            }
            if is_heuristic_sufficient_for_line(text, language) {
                return syntax_tokens_for_line_heuristic(text, language);
            }
            if let Some(tokens) = syntax_tokens_for_line_treesitter(text, language) {
                return tokens;
            }
            syntax_tokens_for_line_heuristic(text, language)
        }
    }
}

pub fn syntax_tokens_for_line_shared(
    text: &str,
    language: DiffSyntaxLanguage,
    mode: DiffSyntaxMode,
) -> Arc<[SyntaxToken]> {
    if text.is_empty() {
        return empty_line_syntax_tokens();
    }

    if !should_cache_single_line_syntax_tokens(text) {
        return Arc::from(syntax_tokens_for_line_uncached(text, language, mode));
    }

    let key = single_line_syntax_token_cache_key(language, mode, text);
    if let Some(tokens) = TS_LINE_TOKEN_CACHE.with(|cache| cache.borrow_mut().get(key, text)) {
        return tokens;
    }

    let tokens: Arc<[SyntaxToken]> =
        Arc::from(syntax_tokens_for_line_uncached(text, language, mode));
    TS_LINE_TOKEN_CACHE.with(|cache| {
        cache.borrow_mut().insert(key, text, Arc::clone(&tokens));
    });
    tokens
}

#[cfg(any(test, feature = "test-support"))]
pub fn syntax_tokens_for_line(
    text: &str,
    language: DiffSyntaxLanguage,
    mode: DiffSyntaxMode,
) -> Vec<SyntaxToken> {
    syntax_tokens_for_line_shared(text, language, mode)
        .as_ref()
        .to_vec()
}

/// Single source of truth for tree-sitter grammar + query asset per language.
/// Returns `None` for languages without a wired tree-sitter grammar.
pub(super) fn tree_sitter_grammar(
    language: DiffSyntaxLanguage,
) -> Option<(tree_sitter::Language, TreesitterQueryAsset)> {
    match language {
        DiffSyntaxLanguage::Markdown => Some((
            tree_sitter_md::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(
                MARKDOWN_HIGHLIGHTS_QUERY,
                MARKDOWN_INJECTIONS_QUERY,
            ),
        )),
        DiffSyntaxLanguage::MarkdownInline => Some((
            tree_sitter_md::INLINE_LANGUAGE.into(),
            TreesitterQueryAsset::highlights(MARKDOWN_INLINE_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Hcl => Some((
            tree_sitter_hcl::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(HCL_HIGHLIGHTS_QUERY, HCL_INJECTIONS_QUERY),
        )),
        DiffSyntaxLanguage::Html => Some((
            tree_sitter_html::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(HTML_HIGHLIGHTS_QUERY, HTML_INJECTIONS_QUERY),
        )),
        DiffSyntaxLanguage::Razor => Some((
            tree_sitter_razor_modern::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections_and_supplement(
                CSHARP_HIGHLIGHTS_QUERY,
                RAZOR_INJECTIONS_QUERY,
                RAZOR_HIGHLIGHTS_QUERY,
            ),
        )),
        DiffSyntaxLanguage::Jinja => Some((
            tree_sitter_jinja_dialects::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(JINJA_HIGHLIGHTS_QUERY, JINJA_INJECTIONS_QUERY),
        )),
        DiffSyntaxLanguage::JinjaText => Some((
            tree_sitter_jinja_dialects::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(
                JINJA_HIGHLIGHTS_QUERY,
                JINJA_TEXT_INJECTIONS_QUERY,
            ),
        )),
        DiffSyntaxLanguage::Vue => Some((
            tree_sitter_vue::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(VUE_HIGHLIGHTS_QUERY, VUE_INJECTIONS_QUERY),
        )),
        DiffSyntaxLanguage::Svelte => Some((
            tree_sitter_svelte_ng::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(SVELTE_HIGHLIGHTS_QUERY, SVELTE_INJECTIONS_QUERY),
        )),
        DiffSyntaxLanguage::Css => Some((
            tree_sitter_css::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(CSS_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Bicep => Some((tree_sitter_bicep::LANGUAGE.into(), BICEP_QUERIES)),
        // The Rust binding exports only the grammar. Our query also colours
        // service names and the types listed in `needs` and `fails` clauses.
        DiffSyntaxLanguage::Blood => Some((
            tree_sitter_blood::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(BLOOD_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Nix => Some((
            tree_sitter_nix::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(NIX_HIGHLIGHTS_QUERY, NIX_INJECTIONS_QUERY),
        )),
        DiffSyntaxLanguage::Lua => Some((
            tree_sitter_lua::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(
                tree_sitter_lua::HIGHLIGHTS_QUERY,
                tree_sitter_lua::INJECTIONS_QUERY,
            ),
        )),
        DiffSyntaxLanguage::JavaProperties => Some((
            tree_sitter_properties::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(tree_sitter_properties::HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Pascal => Some((
            tree_sitter_pascal::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(PASCAL_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Proto => Some((
            tree_sitter_proto::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(PROTO_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Jsonnet => Some((
            tree_sitter_jsonnet::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(tree_sitter_jsonnet::HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Csv => Some((
            tree_sitter_csv::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(CSV_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Kdl => Some((
            tree_sitter_kdl::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(KDL_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Ron => Some((
            tree_sitter_ron::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(RON_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Cue => Some((
            tree_sitter_cue::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(CUE_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Ebnf => Some((
            tree_sitter_ebnf::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(EBNF_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Dhall => Some((
            tree_sitter_dhall::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(DHALL_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::CoffeeScript => Some((
            tree_sitter_coffee::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(COFFEE_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Gleam => Some((
            tree_sitter_gleam::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(tree_sitter_gleam::HIGHLIGHT_QUERY),
        )),
        DiffSyntaxLanguage::V => Some((
            tree_sitter_v::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(tree_sitter_v::HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Cil => Some((
            tree_sitter_cil::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(CIL_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Smali => Some((
            tree_sitter_smali::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(SMALI_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Elm => Some((
            tree_sitter_elm::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(ELM_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::DeviceTree => Some((
            tree_sitter_devicetree::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(DEVICETREE_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Fish => Some((
            tree_sitter_fish::language(),
            TreesitterQueryAsset::highlights(FISH_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Newick => Some((
            tree_sitter_newick::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(NEWICK_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Latex => Some((
            tree_sitter_latex::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(LATEX_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Apex => Some((
            tree_sitter_sfapex::apex::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(APEX_HIGHLIGHTS_QUERY),
        )),
        // qmljs extends the TypeScript grammar, so TypeScript's query is its base.
        DiffSyntaxLanguage::Qml => Some((
            tree_sitter_qmljs::LANGUAGE.into(),
            TreesitterQueryAsset::with_supplement(
                TYPESCRIPT_HIGHLIGHTS_QUERY,
                QML_SUPPLEMENT_QUERY,
            ),
        )),
        DiffSyntaxLanguage::Vhdl => Some((
            tree_sitter_vhdl::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(VHDL_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Ada => Some((
            tree_sitter_ada::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(ADA_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::CommonLisp => Some((
            tree_sitter_commonlisp::LANGUAGE_COMMONLISP.into(),
            TreesitterQueryAsset::highlights(COMMONLISP_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Racket => Some((
            tree_sitter_racket::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(RACKET_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Scheme => Some((
            tree_sitter_scheme::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(SCHEME_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::EmacsLisp => Some((
            tree_sitter_elisp::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(ELISP_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Janet => Some((
            tree_sitter_janet_simple::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(JANET_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Crontab => Some((
            tree_sitter_crontab::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(
                CRONTAB_HIGHLIGHTS_QUERY,
                CRONTAB_INJECTIONS_QUERY,
            ),
        )),
        DiffSyntaxLanguage::Caddyfile => Some((
            tree_sitter_caddyfile::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(CADDYFILE_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Gitignore => Some((
            tree_sitter_gitignore::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(GITIGNORE_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Just => Some((
            tree_sitter_just::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(JUST_HIGHLIGHTS_QUERY, JUST_INJECTIONS_QUERY),
        )),
        DiffSyntaxLanguage::Spirv => Some((
            tree_sitter_spirv::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(SPIRV_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Wat => Some((
            tree_sitter_wat::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(WAT_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Cmake => Some((
            tree_sitter_cmake::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(
                CMAKE_HIGHLIGHTS_QUERY,
                tree_sitter_cmake::INJECTIONS_QUERY,
            ),
        )),
        DiffSyntaxLanguage::Dockerfile => Some((
            tree_sitter_containerfile::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(tree_sitter_containerfile::HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Ini => Some((
            tree_sitter_ini::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(tree_sitter_ini::HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Llvm => Some((
            tree_sitter_llvm::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(tree_sitter_llvm::HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Makefile => Some((
            tree_sitter_make::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections_and_supplement(
                tree_sitter_make::HIGHLIGHTS_QUERY,
                MAKEFILE_INJECTIONS_QUERY,
                MAKEFILE_SUPPLEMENT_QUERY,
            ),
        )),
        DiffSyntaxLanguage::Kotlin => Some((
            tree_sitter_kotlin_sg::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(tree_sitter_kotlin_sg::HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Zig => Some((
            tree_sitter_zig::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(
                ZIG_HIGHLIGHTS_QUERY,
                tree_sitter_zig::INJECTIONS_QUERY,
            ),
        )),
        DiffSyntaxLanguage::Groovy => Some((
            dekobon_tree_sitter_groovy::LANGUAGE.into(),
            TreesitterQueryAsset::with_supplement(
                dekobon_tree_sitter_groovy::HIGHLIGHTS_QUERY,
                GROOVY_SUPPLEMENT_QUERY,
            ),
        )),
        DiffSyntaxLanguage::Clojure => Some((
            tree_sitter_clojure_orchard::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(CLOJURE_HIGHLIGHTS_QUERY),
        )),
        // Highlights only. `tree_sitter_elixir::INJECTIONS_QUERY` sets
        // `injection.combined` on every one of its seven sigil patterns, and a
        // combined layer is parsed as one document via set_included_ranges -- see
        // `combined_injection_declarations_are_exactly_the_known_set`. Wiring it up
        // is a deliberate decision about clipping and cache behaviour, not a
        // drop-in, and `~H` sigils need a HEEx grammar we do not have anyway.
        DiffSyntaxLanguage::Elixir => Some((
            tree_sitter_elixir::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(tree_sitter_elixir::HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Erlang => Some((
            tree_sitter_erlang::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(tree_sitter_erlang::HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Haskell => Some((
            tree_sitter_haskell::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(
                HASKELL_HIGHLIGHTS_QUERY,
                tree_sitter_haskell::INJECTIONS_QUERY,
            ),
        )),
        DiffSyntaxLanguage::Julia => Some((
            tree_sitter_julia::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(JULIA_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::OCaml => Some((
            tree_sitter_ocaml::LANGUAGE_OCAML.into(),
            TreesitterQueryAsset::highlights(OCAML_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::OCamlInterface => Some((
            tree_sitter_ocaml::LANGUAGE_OCAML_INTERFACE.into(),
            TreesitterQueryAsset::highlights(OCAML_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Solidity => Some((
            tree_sitter_solidity::LANGUAGE.into(),
            TreesitterQueryAsset::with_supplement(
                SOLIDITY_HIGHLIGHTS_QUERY,
                SOLIDITY_SUPPLEMENT_QUERY,
            ),
        )),
        DiffSyntaxLanguage::Assembly => Some((
            tree_sitter_asm::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(ASM_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Rust => Some((
            tree_sitter_rust::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(RUST_HIGHLIGHTS_QUERY, RUST_INJECTIONS_QUERY),
        )),
        DiffSyntaxLanguage::Python => Some((
            tree_sitter_python_orchard::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(PYTHON_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Go => Some((
            tree_sitter_go::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(GO_HIGHLIGHTS_QUERY, GO_INJECTIONS_QUERY),
        )),
        DiffSyntaxLanguage::GoMod => Some((
            tree_sitter_gomod::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(GOMOD_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::GoWork => Some((
            tree_sitter_gowork::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(GOWORK_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::C => Some((
            tree_sitter_c::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(C_HIGHLIGHTS_QUERY, C_INJECTIONS_QUERY),
        )),
        DiffSyntaxLanguage::Cpp => Some((
            tree_sitter_cpp::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(CPP_HIGHLIGHTS_QUERY, CPP_INJECTIONS_QUERY),
        )),
        DiffSyntaxLanguage::ObjectiveC => Some((
            tree_sitter_objc::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections_and_supplement(
                OBJC_HIGHLIGHTS_QUERY,
                tree_sitter_objc::INJECTIONS_QUERY,
                OBJC_SUPPLEMENT_QUERY,
            ),
        )),
        DiffSyntaxLanguage::CSharp => Some((
            tree_sitter_c_sharp::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(CSHARP_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::FSharp => Some((
            tree_sitter_fsharp::LANGUAGE_FSHARP.into(),
            TreesitterQueryAsset::with_injections(
                tree_sitter_fsharp::HIGHLIGHTS_QUERY,
                tree_sitter_fsharp::INJECTIONS_QUERY,
            ),
        )),
        DiffSyntaxLanguage::Java => Some((
            tree_sitter_java::LANGUAGE.into(),
            TreesitterQueryAsset::with_supplement(
                tree_sitter_java::HIGHLIGHTS_QUERY,
                JAVA_SUPPLEMENT_QUERY,
            ),
        )),
        DiffSyntaxLanguage::Perl => Some((
            tree_sitter_perl::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(PERL_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Php => Some((
            tree_sitter_php::LANGUAGE_PHP.into(),
            TreesitterQueryAsset::with_injections_and_supplement(
                tree_sitter_php::HIGHLIGHTS_QUERY,
                PHP_INJECTIONS_QUERY,
                PHP_SUPPLEMENT_QUERY,
            ),
        )),
        DiffSyntaxLanguage::Ruby => Some((
            tree_sitter_ruby::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(RUBY_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::PowerShell => Some((
            tree_sitter_powershell::LANGUAGE.into(),
            TreesitterQueryAsset::with_supplement(
                POWERSHELL_HIGHLIGHTS_QUERY,
                POWERSHELL_SUPPLEMENT_QUERY,
            ),
        )),
        DiffSyntaxLanguage::Swift => Some((
            tree_sitter_swift::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(
                tree_sitter_swift::HIGHLIGHTS_QUERY,
                tree_sitter_swift::INJECTIONS_QUERY,
            ),
        )),
        DiffSyntaxLanguage::R => Some((
            tree_sitter_r::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(tree_sitter_r::HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Dart => Some((
            tree_sitter_dart::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(tree_sitter_dart::HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Scala => Some((
            tree_sitter_scala::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(tree_sitter_scala::HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Json => Some((
            tree_sitter_json::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(JSON_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Toml => Some((
            tree_sitter_toml_ng::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(tree_sitter_toml_ng::HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Yaml => Some((
            tree_sitter_yaml::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(YAML_HIGHLIGHTS_QUERY, YAML_INJECTIONS_QUERY),
        )),
        DiffSyntaxLanguage::Sql => Some((
            tree_sitter_sequel::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(tree_sitter_sequel::HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Diff => Some((
            tree_sitter_diff::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(tree_sitter_diff::HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::GitCommit => Some((
            tree_sitter_gitcommit::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(GITCOMMIT_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::TypeScript => Some((
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            TreesitterQueryAsset::with_injections(
                TYPESCRIPT_HIGHLIGHTS_QUERY,
                TYPESCRIPT_INJECTIONS_QUERY,
            ),
        )),
        DiffSyntaxLanguage::Tsx => Some((
            tree_sitter_typescript::LANGUAGE_TSX.into(),
            TreesitterQueryAsset::with_injections(TSX_HIGHLIGHTS_QUERY, TSX_INJECTIONS_QUERY),
        )),
        DiffSyntaxLanguage::JavaScript => Some((
            tree_sitter_javascript::LANGUAGE.into(),
            TreesitterQueryAsset::with_injections(
                JAVASCRIPT_HIGHLIGHTS_QUERY,
                JAVASCRIPT_INJECTIONS_QUERY,
            ),
        )),
        DiffSyntaxLanguage::Jsdoc => Some((
            tree_sitter_jsdoc::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(JSDOC_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Regex => Some((
            tree_sitter_regex::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(REGEX_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Bash => Some((
            tree_sitter_bash::LANGUAGE.into(),
            TreesitterQueryAsset::highlights(BASH_HIGHLIGHTS_QUERY),
        )),
        DiffSyntaxLanguage::Xml => Some((
            tree_sitter_xml::LANGUAGE_XML.into(),
            TreesitterQueryAsset::with_supplement(XML_HIGHLIGHTS_QUERY, XML_SUPPLEMENT_QUERY),
        )),
        // Languages without a wired tree-sitter grammar, or grammars gated off
        // by the current feature set, fall back to heuristic-only highlighting.
        _ => None,
    }
}

fn init_highlight_spec(language: DiffSyntaxLanguage) -> TreesitterHighlightSpec {
    // A `Query` allocates through tree-sitter's C, and this is the only place
    // the app builds one -- so like the `TS_PARSER`/`TS_CURSOR` initialisers,
    // it has to route that C at mimalloc before the first byte is taken. A
    // thread that only ever compiles queries never touches those thread-locals.
    super::ensure_tree_sitter_allocator();
    let (ts_language, asset) =
        tree_sitter_grammar(language).expect("tree-sitter grammar should exist");
    let combined;
    let highlights = match asset.supplement {
        None => asset.highlights,
        Some(supplement) => {
            combined = format!("{}\n{supplement}", asset.highlights);
            combined.as_str()
        }
    };
    let query =
        tree_sitter::Query::new(&ts_language, highlights).expect("highlights.scm should compile");
    let capture_kinds = query
        .capture_names()
        .iter()
        .map(|name| syntax_kind_from_capture_name(name))
        .collect::<Vec<_>>();
    let discarded_capture = query.capture_index_for_name("comment.discarded");
    let injection_query = asset.injections.map(|source| {
        tree_sitter::Query::new(&ts_language, source).expect("injections.scm should compile")
    });
    let injection_patterns = injection_query
        .as_ref()
        .map(injection_patterns_for_query)
        .transpose()
        .expect("injection query properties should be valid")
        .unwrap_or_default();
    let has_combined_injections = injection_patterns
        .iter()
        .any(|pattern| matches!(pattern, InjectionPattern::Combined(_)));
    TreesitterHighlightSpec {
        ts_language,
        query,
        capture_kinds,
        discarded_capture,
        injection_query,
        injection_patterns,
        has_combined_injections,
    }
}

macro_rules! highlight_spec_entry {
    ($language_variant:ident) => {{
        static SPEC: OnceLock<TreesitterHighlightSpec> = OnceLock::new();
        Some(SPEC.get_or_init(|| init_highlight_spec(DiffSyntaxLanguage::$language_variant)))
    }};
}

/// Builds the highlight specs an injection query can reach, so the render path
/// does not have to.
///
/// `init_highlight_spec` compiles a grammar's queries, and for the big grammars
/// that is not cheap: measured cold on this machine, TypeScript is ~86ms, Tsx
/// ~80ms, Rust ~48ms, JavaScript ~30ms (Vue's own is ~3ms, Css ~0.5ms). None of
/// it is covered by `DIFF_SYNTAX_FOREGROUND_PARSE_BUDGET_NON_TEST` -- that
/// budget interrupts `parse`, not `Query::new` -- so whichever thread first
/// needs a spec pays the whole cost inline.
///
/// For a root document that lands during prepare, which is already off the UI
/// thread or already budgeted. Injected languages are the problem: their specs
/// are first touched by `ensure_injection_cached`, which runs while building
/// line tokens for lines that are about to be drawn. Vue makes that sharply
/// worse than other languages, because a single `.vue` file reaches three specs
/// -- Vue for the template, TypeScript for `<script lang="ts">` plus every
/// interpolation and directive, Css for `<style>` -- where a `.ts` file reaches
/// one. Scrolling from the template into the script block was an ~86ms stall.
///
/// Targets are read back off the compiled injection query rather than listed
/// here, so this keeps working when a query changes. It only sees
/// `#set! injection.language` targets, not the ones carried in an
/// `@injection.language` capture (Vue's `lang="scss"`), which is fine: the
/// captured ones resolve to Css, and Css is one of the cheap specs.
fn warm_reachable_highlight_specs(language: DiffSyntaxLanguage) {
    let Some(spec) = tree_sitter_highlight_spec(language) else {
        return;
    };
    let Some(injection_query) = spec.injection_query.as_ref() else {
        return;
    };
    for pattern_ix in 0..injection_query.pattern_count() {
        for setting in injection_query.property_settings(pattern_ix) {
            if setting.key.as_ref() != "injection.language" {
                continue;
            }
            let Some(target) = setting
                .value
                .as_deref()
                .and_then(injection_language_from_name)
            else {
                continue;
            };
            let _ = tree_sitter_highlight_spec(target);
        }
    }
}

fn highlight_spec_warmup_sender() -> Option<&'static std::sync::mpsc::Sender<DiffSyntaxLanguage>> {
    static SENDER: OnceLock<Option<std::sync::mpsc::Sender<DiffSyntaxLanguage>>> = OnceLock::new();
    SENDER
        .get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::channel::<DiffSyntaxLanguage>();
            let builder = std::thread::Builder::new().name("gitcomet-syntax-warm".to_string());
            let _handle = builder
                .spawn(move || {
                    while let Ok(language) = rx.recv() {
                        warm_reachable_highlight_specs(language);
                    }
                })
                .ok()?;
            Some(tx)
        })
        .as_ref()
}

/// Asks the warm-up thread to build the specs `language` can inject into.
///
/// Cheap and idempotent: at most one request per language per process. Racing
/// the render path is harmless -- `OnceLock::get_or_init` makes the loser wait
/// on the winner instead of duplicating the work -- so the worst case is the
/// status quo and the common case (a `.vue` opens showing its template, and the
/// script block is not drawn until the user scrolls) hides the cost entirely.
pub(super) fn request_highlight_spec_warmup(language: DiffSyntaxLanguage) {
    static REQUESTED: OnceLock<Mutex<FxHashSet<DiffSyntaxLanguage>>> = OnceLock::new();
    let requested = REQUESTED.get_or_init(|| Mutex::new(FxHashSet::default()));
    {
        let Ok(mut requested) = requested.lock() else {
            return;
        };
        if !requested.insert(language) {
            return;
        }
    }
    if let Some(sender) = highlight_spec_warmup_sender() {
        let _ = sender.send(language);
    }
}

/// Compile this language's process-wide highlight queries on a background caller.
pub fn warm_highlight_spec(language: DiffSyntaxLanguage) {
    let _ = tree_sitter_highlight_spec(language);
}

pub(super) fn tree_sitter_highlight_spec(
    language: DiffSyntaxLanguage,
) -> Option<&'static TreesitterHighlightSpec> {
    match language {
        DiffSyntaxLanguage::Markdown => highlight_spec_entry!(Markdown),
        DiffSyntaxLanguage::MarkdownInline => highlight_spec_entry!(MarkdownInline),
        DiffSyntaxLanguage::Hcl => highlight_spec_entry!(Hcl),
        DiffSyntaxLanguage::Html => highlight_spec_entry!(Html),
        DiffSyntaxLanguage::Razor => highlight_spec_entry!(Razor),
        DiffSyntaxLanguage::Vue => highlight_spec_entry!(Vue),
        DiffSyntaxLanguage::Svelte => highlight_spec_entry!(Svelte),
        DiffSyntaxLanguage::Jinja => highlight_spec_entry!(Jinja),
        DiffSyntaxLanguage::JinjaText => highlight_spec_entry!(JinjaText),
        DiffSyntaxLanguage::Css => highlight_spec_entry!(Css),
        DiffSyntaxLanguage::Bicep => highlight_spec_entry!(Bicep),
        DiffSyntaxLanguage::Blood => highlight_spec_entry!(Blood),
        DiffSyntaxLanguage::Lua => highlight_spec_entry!(Lua),
        DiffSyntaxLanguage::Nix => highlight_spec_entry!(Nix),
        DiffSyntaxLanguage::JavaProperties => highlight_spec_entry!(JavaProperties),
        DiffSyntaxLanguage::Pascal => highlight_spec_entry!(Pascal),
        DiffSyntaxLanguage::Proto => highlight_spec_entry!(Proto),
        DiffSyntaxLanguage::Jsonnet => highlight_spec_entry!(Jsonnet),
        DiffSyntaxLanguage::Csv => highlight_spec_entry!(Csv),
        DiffSyntaxLanguage::Kdl => highlight_spec_entry!(Kdl),
        DiffSyntaxLanguage::Ron => highlight_spec_entry!(Ron),
        DiffSyntaxLanguage::Cue => highlight_spec_entry!(Cue),
        DiffSyntaxLanguage::Ebnf => highlight_spec_entry!(Ebnf),
        DiffSyntaxLanguage::Dhall => highlight_spec_entry!(Dhall),
        DiffSyntaxLanguage::CoffeeScript => highlight_spec_entry!(CoffeeScript),
        DiffSyntaxLanguage::Gleam => highlight_spec_entry!(Gleam),
        DiffSyntaxLanguage::V => highlight_spec_entry!(V),
        DiffSyntaxLanguage::Cil => highlight_spec_entry!(Cil),
        DiffSyntaxLanguage::Smali => highlight_spec_entry!(Smali),
        DiffSyntaxLanguage::Elm => highlight_spec_entry!(Elm),
        DiffSyntaxLanguage::DeviceTree => highlight_spec_entry!(DeviceTree),
        DiffSyntaxLanguage::Fish => highlight_spec_entry!(Fish),
        DiffSyntaxLanguage::Newick => highlight_spec_entry!(Newick),
        DiffSyntaxLanguage::Latex => highlight_spec_entry!(Latex),
        DiffSyntaxLanguage::Apex => highlight_spec_entry!(Apex),
        DiffSyntaxLanguage::Qml => highlight_spec_entry!(Qml),
        DiffSyntaxLanguage::Vhdl => highlight_spec_entry!(Vhdl),
        DiffSyntaxLanguage::Ada => highlight_spec_entry!(Ada),
        DiffSyntaxLanguage::CommonLisp => highlight_spec_entry!(CommonLisp),
        DiffSyntaxLanguage::Racket => highlight_spec_entry!(Racket),
        DiffSyntaxLanguage::Scheme => highlight_spec_entry!(Scheme),
        DiffSyntaxLanguage::EmacsLisp => highlight_spec_entry!(EmacsLisp),
        DiffSyntaxLanguage::Janet => highlight_spec_entry!(Janet),
        DiffSyntaxLanguage::Crontab => highlight_spec_entry!(Crontab),
        DiffSyntaxLanguage::Caddyfile => highlight_spec_entry!(Caddyfile),
        DiffSyntaxLanguage::Gitignore => highlight_spec_entry!(Gitignore),
        DiffSyntaxLanguage::Just => highlight_spec_entry!(Just),
        DiffSyntaxLanguage::Spirv => highlight_spec_entry!(Spirv),
        DiffSyntaxLanguage::Wat => highlight_spec_entry!(Wat),
        DiffSyntaxLanguage::Cmake => highlight_spec_entry!(Cmake),
        DiffSyntaxLanguage::Dockerfile => highlight_spec_entry!(Dockerfile),
        DiffSyntaxLanguage::Ini => highlight_spec_entry!(Ini),
        DiffSyntaxLanguage::Llvm => highlight_spec_entry!(Llvm),
        DiffSyntaxLanguage::Makefile => highlight_spec_entry!(Makefile),
        DiffSyntaxLanguage::Kotlin => highlight_spec_entry!(Kotlin),
        DiffSyntaxLanguage::Zig => highlight_spec_entry!(Zig),
        DiffSyntaxLanguage::Groovy => highlight_spec_entry!(Groovy),
        DiffSyntaxLanguage::Clojure => highlight_spec_entry!(Clojure),
        DiffSyntaxLanguage::Elixir => highlight_spec_entry!(Elixir),
        DiffSyntaxLanguage::Erlang => highlight_spec_entry!(Erlang),
        DiffSyntaxLanguage::Haskell => highlight_spec_entry!(Haskell),
        DiffSyntaxLanguage::Julia => highlight_spec_entry!(Julia),
        DiffSyntaxLanguage::OCaml => highlight_spec_entry!(OCaml),
        DiffSyntaxLanguage::OCamlInterface => highlight_spec_entry!(OCamlInterface),
        DiffSyntaxLanguage::Solidity => highlight_spec_entry!(Solidity),
        DiffSyntaxLanguage::Assembly => highlight_spec_entry!(Assembly),
        DiffSyntaxLanguage::Rust => highlight_spec_entry!(Rust),
        DiffSyntaxLanguage::Python => highlight_spec_entry!(Python),
        DiffSyntaxLanguage::Go => highlight_spec_entry!(Go),
        DiffSyntaxLanguage::GoMod => highlight_spec_entry!(GoMod),
        DiffSyntaxLanguage::GoWork => highlight_spec_entry!(GoWork),
        DiffSyntaxLanguage::C => highlight_spec_entry!(C),
        DiffSyntaxLanguage::Cpp => highlight_spec_entry!(Cpp),
        DiffSyntaxLanguage::ObjectiveC => highlight_spec_entry!(ObjectiveC),
        DiffSyntaxLanguage::CSharp => highlight_spec_entry!(CSharp),
        DiffSyntaxLanguage::FSharp => highlight_spec_entry!(FSharp),
        DiffSyntaxLanguage::Java => highlight_spec_entry!(Java),
        DiffSyntaxLanguage::Perl => highlight_spec_entry!(Perl),
        DiffSyntaxLanguage::Php => highlight_spec_entry!(Php),
        DiffSyntaxLanguage::Ruby => highlight_spec_entry!(Ruby),
        DiffSyntaxLanguage::PowerShell => highlight_spec_entry!(PowerShell),
        DiffSyntaxLanguage::Swift => highlight_spec_entry!(Swift),
        DiffSyntaxLanguage::R => highlight_spec_entry!(R),
        DiffSyntaxLanguage::Dart => highlight_spec_entry!(Dart),
        DiffSyntaxLanguage::Scala => highlight_spec_entry!(Scala),
        DiffSyntaxLanguage::Json => highlight_spec_entry!(Json),
        DiffSyntaxLanguage::Toml => highlight_spec_entry!(Toml),
        DiffSyntaxLanguage::Yaml => highlight_spec_entry!(Yaml),
        DiffSyntaxLanguage::Sql => highlight_spec_entry!(Sql),
        DiffSyntaxLanguage::Diff => highlight_spec_entry!(Diff),
        DiffSyntaxLanguage::GitCommit => highlight_spec_entry!(GitCommit),
        DiffSyntaxLanguage::TypeScript => highlight_spec_entry!(TypeScript),
        DiffSyntaxLanguage::Tsx => highlight_spec_entry!(Tsx),
        DiffSyntaxLanguage::JavaScript => highlight_spec_entry!(JavaScript),
        DiffSyntaxLanguage::Jsdoc => highlight_spec_entry!(Jsdoc),
        DiffSyntaxLanguage::Regex => highlight_spec_entry!(Regex),
        DiffSyntaxLanguage::Bash => highlight_spec_entry!(Bash),
        DiffSyntaxLanguage::Xml => highlight_spec_entry!(Xml),
        _ => None,
    }
}

pub(super) fn syntax_kind_from_capture_name(mut name: &str) -> Option<SyntaxTokenKind> {
    // Try the full dotted capture name first and then progressively trim suffix
    // segments so vendored names like `punctuation.bracket.html` keep their
    // semantic class instead of collapsing all the way to `punctuation`.
    loop {
        if let Some(kind) = syntax_kind_for_capture_name(name) {
            return Some(kind);
        }

        let (prefix, _) = name.rsplit_once('.')?;
        name = prefix;
    }
}

fn syntax_kind_for_capture_name(name: &str) -> Option<SyntaxTokenKind> {
    Some(match name {
        // Comments
        "comment.doc" | "comment.documentation" => SyntaxTokenKind::CommentDoc,
        "comment" => SyntaxTokenKind::Comment,
        // Strings
        "escape" | "string.escape" => SyntaxTokenKind::StringEscape,
        "string.regex" | "string.regexp" | "string.special.regex" => SyntaxTokenKind::StringRegex,
        "string.special" => SyntaxTokenKind::StringSpecial,
        "string" | "character" => SyntaxTokenKind::String,
        "diff.plus" => SyntaxTokenKind::DiffPlus,
        "diff.minus" => SyntaxTokenKind::DiffMinus,
        "diff.delta" => SyntaxTokenKind::DiffDelta,
        // Keywords
        // `keyword.conditional.ternary` is `?`/`:`, not a control-flow word.
        "keyword.conditional.ternary" => SyntaxTokenKind::Keyword,
        "conditional"
        | "keyword.control"
        | "keyword.conditional"
        | "keyword.repeat"
        | "keyword.return"
        | "repeat" => SyntaxTokenKind::KeywordControl,
        "exception"
        | "keyword"
        | "keyword.declaration"
        | "keyword.import"
        | "include"
        | "storageclass" => SyntaxTokenKind::Keyword,
        "preproc" => SyntaxTokenKind::Preproc,
        // Numbers & booleans
        "float" | "number" | "number.float" => SyntaxTokenKind::Number,
        "boolean" => SyntaxTokenKind::Boolean,
        // Functions
        "function.method" => SyntaxTokenKind::FunctionMethod,
        "function.special" | "function.special.definition" => SyntaxTokenKind::FunctionSpecial,
        "constructor" => SyntaxTokenKind::Constructor,
        "function" | "function.definition" | "method" => SyntaxTokenKind::Function,
        // Types
        "module.builtin" | "type.builtin" => SyntaxTokenKind::TypeBuiltin,
        "concept" | "type.interface" => SyntaxTokenKind::TypeInterface,
        "module" | "namespace" => SyntaxTokenKind::Namespace,
        // Note "array" is deliberately absent: PowerShell is the only query that
        // uses it, on `(array_expression)`, which spans the whole `@(1, 2)` --
        // parens, commas and the spaces between. Painting that as a type made an
        // array literal read as one long type name. Left unmapped, the elements
        // inside keep their own colours.
        "selector" | "type" | "type.class" => SyntaxTokenKind::Type,
        // Variables - general `@variable` renders as plain text (no color) to avoid
        // "everything is highlighted" noise. Sub-captures get distinct treatment.
        "parameter" | "variable.parameter" => SyntaxTokenKind::VariableParameter,
        "variable.builtin" => SyntaxTokenKind::VariableBuiltin,
        "variable.special" => SyntaxTokenKind::VariableSpecial,
        "variable.member" | "variable.other.member" => SyntaxTokenKind::Property,
        "variable" => SyntaxTokenKind::Variable,
        // Properties
        "field" | "property" | "property.definition" => SyntaxTokenKind::Property,
        // Tags (HTML/JSX)
        "tag" | "tag.doctype" => SyntaxTokenKind::Tag,
        // Attributes
        "attribute" | "attribute.jsx" => SyntaxTokenKind::Attribute,
        // Constants
        "constant.builtin" => SyntaxTokenKind::ConstantBuiltin,
        "constant" => SyntaxTokenKind::Constant,
        // Operators
        "operator" => SyntaxTokenKind::Operator,
        // Punctuation
        "punctuation.bracket" => SyntaxTokenKind::PunctuationBracket,
        "delimiter" | "punctuation.delimiter" => SyntaxTokenKind::PunctuationDelimiter,
        "punctuation.special" => SyntaxTokenKind::PunctuationSpecial,
        "punctuation.list_marker" | "punctuation.list_marker.markup" => {
            SyntaxTokenKind::PunctuationListMarker
        }
        "punctuation" => SyntaxTokenKind::Punctuation,
        // Lifetime (Rust)
        "lifetime" => SyntaxTokenKind::Lifetime,
        // Labels (goto, DTD notation names)
        "label" => SyntaxTokenKind::Label,
        // Markup (XML text content, CDATA, URIs)
        "link_uri.markup" | "markup.link" | "text.uri" => SyntaxTokenKind::MarkupLink,
        "markup.raw" | "text.literal" | "text.literal.markup" => SyntaxTokenKind::TextLiteral,
        "markup.heading" | "text.title" | "title.markup" => SyntaxTokenKind::MarkupHeading,
        "emphasis.markup"
        | "emphasis.strong.markup"
        | "link_text.markup"
        | "markup"
        | "strikethrough.markup" => SyntaxTokenKind::Variable,
        // Skip `@none`, `@embedded`, most `@text.*`, and other non-semantic captures.
        _ => return None,
    })
}
