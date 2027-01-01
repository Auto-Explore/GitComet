# Vendored dependencies

## Git filter drivers

`gix-filter/` contains the published MIT OR Apache-2.0 source of
[`gix-filter` 0.37.0](https://github.com/GitoxideLabs/gitoxide/tree/541b4db0a59644b617a8b706b83af23e0b17f7f3/gix-filter).
The crate archive has SHA-256
`3e0be902515f7d8039eda97acc917c9080065ba57b385291a949df68d66b6c71`.
The workspace patches it for all gix callers.

The local changes in [the driver](gix-filter/src/driver/mod.rs) keep a child
guard from the start of the handshake through the lifetime of a process
filter, and through setup and streaming of a single-file filter. An early
return, broken protocol, or abandoned reader terminates and reaps the
child. Normal shutdown still closes the pipes and waits for Git-compatible
exit. A pipeline remembers failed process starts until shutdown so a
missing helper cannot trigger a new attempt on every file.

Required filters fail if they lack the requested operation. A process
must send a status before its output. Only an empty trailer can inherit
success. Empty reads and reads after the trailer leave subsequent files'
packets intact.

For synchronous status walks the backend also installs a reservation on
each worker's first filter launch. The worker keeps that reservation until
its driver cache has shut down. If the number of configured drivers exceeds
the capacity for one worker, it closes and reaps a cached driver before
launching another. Pipelines that can have outstanding delayed results
do not use this option.

When updating gix, compare the patched driver with the new release and run
the [filter tests](../crates/gitcomet-git-gix/src/repo/status/filter_tests.rs).

## Git worktree status

`gix-status/` contains the published MIT OR Apache-2.0 source of
[`gix-status` 0.38.0](https://github.com/GitoxideLabs/gitoxide/tree/541b4db0a59644b617a8b706b83af23e0b17f7f3/gix-status).
The crate archive has SHA-256
`7a18285b7f0da9b951dc07039f1baee038f593de30aa85ac8de9d4a4894516a8`.

Git records a size of zero to flag a file that changed while its stat
information still matched the index. If the file is then truncated to
zero, a metadata match can hide the edit. The local change to the
[worktree comparison](gix-status/src/index_as_worktree/function.rs)
requires a content check when a nonempty blob has a zero index size.
This applies equally to Git's on-disk marker and a status refresh held
in memory. When updating gix, check both `truncation_after_` cases in the
[status tests](../crates/gitcomet-git-gix/src/repo/status/tests.rs).

## Razor views and components

`tree-sitter-razor-modern/` vendors the MIT grammar at upstream revision
[`0f2ac3c7`](https://github.com/alfpricot/tree-sitter-razor-modern/commit/0f2ac3c7eb05b3cf41ff2370c42d8d2d6f2b4319),
rebased on GitComet's existing C# 14 grammar and scanner. Its local boundary
patches, Unicode table derivation, source-range injection contract, licensing,
and regeneration commands are recorded in
[the grammar README](tree-sitter-razor-modern/README.md). The generated parser
uses ABI 15 and the existing threshold-128 table retune with CLI 0.26.5.

The shared HTML scanner also accepts `.` inside tag names so qualified Blazor
components retain one complete tag-name token. Its Rust regression checks both
opening and closing qualified names; this does not add Razor syntax to HTML.

## Objective-C blocks

`block/` contains the published MIT-licensed `block` 0.1.6 source from
[SSheldon/rust-block](https://github.com/SSheldon/rust-block). That is still
the latest release, and upstream's `master` retains the uninhabited `Class`
declaration that Rust reports as a future compatibility warning on macOS.
The root `[patch.crates-io]` keeps the existing GPUI and Metal dependencies.

The technical fix replaces the private empty `Class` enum with an inhabited
`#[repr(C)]` opaque struct, as in `objc` 0.2.7, and changes the stack-block
class address from `&_NSConcreteStackBlock` to
`ptr::addr_of!(_NSConcreteStackBlock)`. Only a pointer to that private type is
stored in the block header, so the public API and pointer ABI are unchanged.
The address follows [Clang's block ABI](https://clang.llvm.org/docs/Block-ABI-Apple.html)
and avoids constructing a Rust reference to the external runtime storage.
See [Rust issue #74840](https://github.com/rust-lang/rust/issues/74840).

Extern declarations and function pointers spell the existing default `"C"` ABI
explicitly to fix `missing_abi` warnings that become visible when the dependency
is built from local source. No calling convention changes.

The published crate's tests and `src/test_utils.rs` are unchanged. Its C test
helper is copied from upstream revision
`642ea4a4a5853a21b55b05c34832a5f1bb1af61c`, with `cc` replacing the deprecated
`gcc` build crate. The MIT license text comes from upstream's
[license-file PR #14](https://github.com/SSheldon/rust-block/pull/14), revision
`0c123b7be1e5e5fb14d561352a461c909b931baf`; the published package declares MIT
but omits a license file. Both manifests are normalized while preserving the
upstream metadata and 2015 edition. These crates are excluded from the main
workspace so workspace formatting and lints do not rewrite upstream source.

`cargo test --manifest-path vendor/block/Cargo.toml` exercises the six upstream
C interop tests, two documentation examples, and a regression that invokes a
capturing block before and after copying it, retains the heap block, and checks
that the captured value drops exactly once.

## GPUI text storage

The root workspace manifest pins GPUI to a Havunen/gpui-ce revision, and
`crates/gitcomet-ui-kit/gpui-revision` repeats it for the kit's public
`GPUI_REVISION` (a kit test fails when they differ). Since
`d0e01e8854` it stores shaped-line decorations in the shared layout instead of
reserving 32 decoration runs in every shaped line. That superseded the compact
text-storage patch previously vendored in `gpui/`, so that crate and the Cargo
patch are no longer needed. Platform, renderer and test text-backend crates use
the same upstream revision.

## GPUI WGPU renderer

GPUI revision `18e1b2f65899ccbc36304fbb8f9ee703ea86adc4` includes lazy creation
of the four smoothing pipelines and bounded parallel creation of ordinary DX12
pipelines. This supersedes the renderer previously vendored in `gpui-wgpu/`.
The renderer and other GPUI crates now use the same pinned upstream revision,
without a renderer patch. Windows continues to use DX12.

## Difftastic

`difftastic/` is the MIT-licensed library that `crates/gitcomet-difftastic`
calls in-process. On 2026-12-13 GitComet vendored upstream `master` through
[`73772cae1be347af12d8628220679253bab589d8`](https://github.com/Wilfred/difftastic/commit/73772cae1be347af12d8628220679253bab589d8)
(2026-12-03, “Visit neighbours instead of storing them”). Upstream's manifest
identifies this snapshot as 0.73.0, still unreleased at import time.

The [changes since 0.72.0](https://github.com/Wilfred/difftastic/compare/0.72.0...73772cae1be347af12d8628220679253bab589d8)
switch Python to `tree-sitter-python-orchard` for Python 3.15 lazy imports
and lower the graph limit to 2,000,000 vertices. The search skips superseded
queue entries, visits neighbours as it generates them and stores the winning
edge with each predecessor. Following those links now gives the route without
recomputing neighbours. GitComet's syntax highlighter shares the Python grammar.

The original import used the 0.71.0 baseline. Each update applies the diff
between two upstream snapshots prepared the same way.

- Source: `https://codeload.github.com/Wilfred/difftastic/tar.gz/refs/tags/0.71.0`,
  sha256 `d6afd26103c6492a91307dc6779c7dd0ca4d4c85499f81d7dc53fdfa5107331d`;
  for 0.72.0, the tree of tag `0.72.0`, commit
  `6201bc988aba1f5fc49cd0799461fba2aed5e0cf` (`git archive 0.72.0` gives the
  same files as the tag tarball). For the current snapshot, use
  `git archive 73772cae1be347af12d8628220679253bab589d8` in the upstream repository.
- Keep only `Cargo.toml`, `LICENSE`, `README.md`, `clippy.toml`, `src/**` and
  `vendored_parsers/highlights/*.scm`; delete everything else.
- Follow symlinks to their target files, and store `src/main.rs` as `src/lib.rs`.

Difftastic is a workspace member. All dependencies use `workspace = true`
and each grammar resolves to the same package as in `gitcomet-syntax`.
When two crates define the same `tree_sitter_<lang>` symbol, the linker
silently keeps one. `scripts/ci/grammar_symbols.py` catches those collisions.
The manifest pins edition 2021 to keep `cargo fmt` from rewriting upstream
files and forbids `unsafe` code.

Changes against the baseline (`git log -- vendor/difftastic`):

- A library: the CLI, terminal display, file reading, directory and conflict
  modes are removed. `src/api.rs` is GitComet's entry point and
  `src/api_tests.rs` holds GitComet's tests: rendered output per language,
  fallbacks, stopping and nesting. `api::compare` repeats
  the CLI's final-newline step and reports lines in the caller's numbering;
  `diff_file_content` guesses the language from the new text unless that is
  empty, and `api::supports` makes the same guess without parsing.
- tree-sitter 0.27: `QueryMatch::captures()` is a method.
- Linear diffs of syntax nodes and words use the Git backend's
  `gix-imara-diff` fork. This shares one histogram implementation and one
  version of `hashbrown` between the two diff engines. The fork follows Git's
  order when aligning additions and removals, so repeated tokens can match
  a different occurrence than in upstream Difftastic.
- Language detection uses `std::sync::LazyLock` for its regexes. Graph
  diagnostics log arena sizes in bytes. This keeps `lazy_static` and
  `humansize` out of Difftastic's dependencies.
- Grammars: every language uses the workspace's grammar crate. Kotlin, Perl,
  Rust, Java and Dart replace upstream's forks; janet-simple, LaTeX and Smali
  moved into their own crates here; Verilog and Fortran are dropped. `*.cls` is
  Apex's, not LaTeX's, matching GitComet's highlighter. Perl's
  config and `vendored_parsers/highlights/perl.scm` are written for GitComet's
  Perl grammar; the other `.scm` files there are upstream's.
- Fallback reasons are a typed `TextFallbackReason`, and `display/json.rs` builds
  plain data instead of JSON.
- `split_atom_words` anchors a changed string's words on the atom's first line
  span, which `MatchedPos::new` filtered out when it was empty, so a string that
  starts with a newline (a Perl heredoc) keeps its rows.
- Stopping: `api::compare` takes a `should_stop` closure, checked by
  tree-sitter's parse and query progress callbacks (embedded languages
  included), on the graph search's first vertex and every
  `STOP_CHECK_INTERVAL` vertices, on every edit-distance row when comparing
  string or comment contents, and between phases; a stop returns
  `Interrupted`. The similarity calculation preserves strsim's Unicode
  character scores; strsim remains a test oracle. The longest stretch without
  a check is about 0.5 s, in the syntax conversion and `mark_unchanged` of a
  1 MB release diff.
- Nesting: a tree deeper than the caller's limit falls back with
  `NestingLimit` before the recursive conversion. An embedded language's tree
  gets only the depth its host leaves, or is left to the host grammar, so one
  limit bounds both. Diff passes recurse up to twice that limit, since a node
  can gain a wrapper list.
- Fallbacks skip difftastic's line diff (`line_parser.rs` is removed), and no
  `DFT_*` environment variable is read (`clippy.toml` disallows `std::env`
  reads). Panic messages avoid formatting whole syntax trees or following
  graph vertices back through their predecessors. A panic
  while building one grammar's config leaves the config cache usable for
  every other language.
- Speed: `display/json.rs` groups novel positions by line once instead of
  rescanning them for every line, and `display/hunks.rs` scans a hunk's
  matched lines forward from its start instead of back from the end. A 1 MB
  release diff took 11 s before and 2.4 s after.
- GitComet stores the first vertex as the hash table key and retains a second
  vertex only when the same position has a different delimiter stack. Comment
  and string similarity scores use edit distance on the changed middle and the
  original Unicode character count.
- 0.72.0 is taken in full for the files GitComet keeps (`diff/unchanged.rs`,
  `display/hunks.rs`, `parse/tree_sitter_parser.rs`), except where it removes
  languages: F# and Smali stay, since GitComet ships both grammars anyway, and
  Verilog was already gone. Its delimiter and trailing-punctuation settings
  apply to GitComet's grammar for each language, Java's to tree-sitter-java.
  Its terminal-width change has no counterpart here, and its
  `vendored_parsers/` changes are deletions only, so the LaTeX and Smali
  crates still match 0.71.0's copies. Janet moved past it to upstream's own
  revision in the 2026-12-02 grammar sweep.

To upgrade, use the pinned commit above as the old baseline. Prepare that
commit and the new tag or commit with the same recipe, then apply their
upstream diff to `difftastic/` and record the new revision here. Run
`cargo test -p difftastic -p gitcomet-difftastic -p gitcomet-syntax` to check
grammar compatibility, comparison output and cancellation. Check for duplicate
versions with `cargo tree --locked -p difftastic -e normal,no-proc-macro -d`
and grammar symbols with `python3 scripts/ci/grammar_symbols.py`. Check new
forks against the workspace dependencies too, since different package names
can hide a second implementation. Regenerate the licence list with
`bash scripts/generate-open-source-licenses.sh`.

## Tree-sitter grammars

Each `tree-sitter-*` directory here is a grammar GitComet compiles from source
rather than pulling from crates.io. Every one of them carries its reason in its
own `Cargo.toml` header. There are three reasons in play:

- **Unresolvable dependency.** The crate pins `tree-sitter ~0.20`
  (`tree-sitter-smali`, among others), and the `links = "tree-sitter"` key makes
  that unresolvable alongside the workspace's 0.27. Depending on
  `tree-sitter-language` instead drops the pin.
- **No release, or a needed fix.** No crates.io release exists
  (`tree-sitter-janet-simple`, and `tree-sitter-latex`, whose crates.io namesake
  is a different grammar), or upstream's
  grammar has a bug GitComet patches (`tree-sitter-asm`'s `mnemonic` token,
  `tree-sitter-ruby`'s `=begin` rule, `tree-sitter-properties`' process-global
  scanner flag, `tree-sitter-solidity`'s highlight query, which tree-sitter
  0.26.11+ rejects), or the fix is unreleased (`tree-sitter-v` 0.0.5, whose
  latest release, 0.0.4, shipped a mismatched parser and GNU-only build wiring).
- **The small-state retune.** Fifteen grammars are upstream's own source,
  regenerated only to make the parse tables smaller. That is what the rest of
  this file is about.

GitComet's highlighter keeps most of its queries in
`crates/gitcomet-syntax/src/queries/`. A grammar vendors upstream's `queries/`
only when something reads its query constants -- GitComet's highlighter or
vendor/difftastic -- and its `Cargo.toml` header says which.

## The small-state retune

`tree-sitter generate` gives each LR state one of two representations:

- a **dense row** in `ts_parse_table` — `SYMBOL_COUNT` × 2 bytes, indexed
  directly, O(1);
- a **compact entry** in `ts_small_parse_table` — grouped by action and scanned.

It picks per state, in `tree-sitter-generate`'s `render.rs`:

```rust
let threshold = cmp::min(SMALL_STATE_THRESHOLD, self.parse_table.symbols.len() / 2);
//                       ^ 64
```

A state gets a dense row when it has more than `threshold` entries. The
`symbols.len() / 2` half is the real break-even — a dense row costs
`2 × SYMBOL_COUNT` bytes, so a state is worth making dense at roughly half that
many entries. The constant `64` only ever binds for a grammar with **more than
128 symbols**, and then it binds hard: F# has 538 symbols, so its break-even is
269, but the generator switches at 64 and hands dense 1076-byte rows to 9,268
states that did not need them.

Regenerating with the threshold raised to 128 took the 19 parsers that actually
reach the binary from **67.8 MB to 45.0 MB** of parse tables — a 22.75 MiB saving
that shows up 1:1 in the executable's `.rodata`:

| grammar | default | th=128 |
|---|---:|---:|
| fsharp | 11.37 MB | 6.17 MB |
| kotlin-sg | 5.48 | 2.96 |
| c-sharp | 5.06 | 3.41 |
| objc | 5.05 | 3.55 |
| ocaml (2 parsers) | 4.32 | 2.60 |
| julia | 5.91 | 4.45 |
| haskell | 3.57 | 2.16 |
| cpp | 3.37 | 2.19 |
| swift | 3.52 | 2.41 |
| typescript (2 parsers) | 2.71 | 1.83 |
| scala | 3.71 | 2.97 |
| sequel | 2.31 | 1.86 |
| rust | 1.06 | 0.67 |
| php | 1.01 | 0.71 |
| powershell | 0.88 | 0.63 |

The already-vendored `coffee` (6.47 → 4.73 MB) and `ruby` (2.00 → 1.72 MB) were
regenerated at the same setting and are included in that total.

Those numbers are from the original pass. Several grammars have been moved
forward to newer upstream revisions since, which changes both columns — `julia`
shrank by half when upstream halved its automaton, `sequel` grew with three
years of new statements — so treat the table as the shape of the win rather than
current figures. Each grammar's own `Cargo.toml` header carries what it is now.

`perl` is deliberately **not** on this list even though it would save 1.19 MB.
See "When regeneration is not safe" below.

### Why this is safe

The threshold is consumed only by the renderer. It selects how a state's actions
are *written*, never which states exist or what they do — so the automaton is
identical and every parse is identical.

That holds only while the CLI you regenerate with builds the same automaton
upstream shipped, which is **not** guaranteed by the ABI and not guaranteed by
staying inside one minor version. Compare the counts against upstream's own
`parser.c` — the one in their repository at the rev you vendored, or in the
crates.io tarball — and accept only `LARGE_STATE_COUNT` moving:

```sh
grep -E '^#define (STATE_COUNT|SYMBOL_COUNT|TOKEN_COUNT|EXTERNAL_TOKEN_COUNT|FIELD_COUNT|PRODUCTION_ID_COUNT)' \
  vendor/tree-sitter-<name>/src/parser.c
```

`grammar.json` and `node-types.json` should come out byte-identical too.

**This was assumed rather than checked once, and the drift shipped.** The
original pass compared `ts_node_string` on one corpus sample per grammar, which
is far too weak: `tree-sitter-c-sharp` went out with `STATE_COUNT` 8058 where
upstream ships 8053, and `case string when IsOid(x):` — valid C# — became two
`ERROR` nodes. `tree-sitter-typescript` drifted the same way (5878/5994 against
5870/5986), though 8,749 real files parsed identically there, so nothing was
visible. Both are regenerated with **tree-sitter-cli 0.26.5**, which reproduces
upstream's parsers exactly; 0.26.13 does not. Their `Cargo.toml` headers say so,
and `vendored_csharp_grammar_parses_a_when_clause_on_a_type_pattern` guards the
C# case.

Matching counts are necessary but not sufficient: two CLIs can agree on every
count and still resolve one action differently. So when upstream commits a
`parser.c`, run the chosen CLI once *without* `TS_SMALL_STATE_THRESHOLD` and
`cmp` the output with upstream's file -- it should be byte-identical -- then
regenerate at 128. For PHP 0.25.2 that rules out 0.27.0, the CLI in upstream's
lockfile; 0.27.2 is the one that reproduces it.

So: pick the CLI by what reproduces upstream's output, not by what is newest.
Upstream's `package.json` `devDependencies.tree-sitter-cli` is the first thing
to try. One caveat — a CLI older than 0.26 emits pre-0.26 parser source
(`.version`, `TSLexMode`), which does not compile against the shared headers in
`vendor/tree-sitter-headers`, so 0.26.x is the practical floor even when an
older CLI is what upstream used.

### When regeneration is not safe

**A newer CLI can build a different automaton.** Regenerating preserves the
representation only while the chosen CLI reproduces the automaton upstream
shipped. For `tree-sitter-perl`, 0.26.13 does not: it yields
`STATE_COUNT` 4634 where the crate ships 4698 — from `grammar.js` as readily as
from `grammar.json` — and `languages/perl/pod.pl` then parses with a
`scalar_variable` nested differently. No errors either way, but it is a real
parse change and not the one this exercise is meant to make, so perl stays a
crates.io dependency. Check `STATE_COUNT` and `SYMBOL_COUNT` against the shipped
`parser.c` before trusting a regeneration; only `LARGE_STATE_COUNT` should move.

**An old scanner may not survive the current `array.h`.** tree-sitter changed the
array API around 0.25: `_array__reserve` and `_array__grow` used to take an
`Array *` and mutate it, and now take and return `contents`, with the macros
assigning the result back. Code written against the old contract compiles clean
against the new header and then corrupts memory, with no diagnostic anywhere.

`tree-sitter-php` is the worked example. Its heredoc scanner popped and deleted
in a single expression:

```c
array_delete(&array_pop(&scanner->heredocs).word);
```

Taking the address of a member of the popped element is UB under the new
contract, because `array_delete` writes back into the storage the pop just
released — so the crates.io release segfaults on any heredoc:

```php
<?php
$x = <<<TEXT
  hi
  TEXT;
```

The fix is upstream's, not ours: commit `8b7d062` splits the pop from the delete,
and `1f30145` moves the grammar to the new header. At the September sweep neither
was released, so the crate was pinned to git rev `3f2465c`. The October sweep
moves it to 0.25.1, which includes both fixes and further heredoc improvements.
It uses the shared headers like every other grammar.

The general rule: if a vendored scanner misbehaves only under the shared header,
look upstream for the fix before pinning an old copy of `array.h`. Pinning works,
but it keeps a grammar on a header that will drift further every release.

### What it costs

Compact entries are scanned, not indexed, so parsing gets slower. Measured on a
1.4 MB F# file — the worst case here, because F# has the most symbols and so the
most states moved:

| threshold | parse tables | parse time |
|---|---:|---:|
| default (64) | 11.32 MB | 502.6 ms |
| **128** | **6.12 MB** | **536.1 ms  (+6.7%)** |
| 224 | 5.05 MB | 610.9 ms (+21.5%) |

Julia, with 243 symbols, costs +1.6% at 128. 128 is deliberate: it is close to
the break-even for a mid-sized grammar, and it keeps a dense fast path for the
hottest states instead of pushing everything into the scanned table. Going
further buys about 3 MB for three times the slowdown, which the diff pane's 1 ms
foreground parse budget cannot spend.

## Regenerating a grammar

The threshold is not exposed by the released CLI, so this needs a patched
`tree-sitter-generate`. The change is four lines:

```rust
// tree-sitter-generate/src/render.rs, in the fn that sets large_state_count
let threshold = std::env::var("TS_SMALL_STATE_THRESHOLD")
    .ok()
    .and_then(|v| v.parse::<usize>().ok())
    .unwrap_or_else(|| cmp::min(SMALL_STATE_THRESHOLD, self.parse_table.symbols.len() / 2));
```

```sh
# 1. Build the CLI recorded in the grammar's Cargo.toml against its patched
#    generator. F#, PHP and Swift use 0.27.2, Scala 0.26.8, PowerShell
#    0.26.13; C# and TypeScript still use 0.26.5.
cargo install tree-sitter-cli --version 0.27.2 --root /tmp/tsroot --locked \
  --config "patch.crates-io.tree-sitter-generate.path='/path/to/patched/tree-sitter-generate'"

# 2. Regenerate, from the grammar's own directory. The CLI writes into
#    <cwd>/src, so running this from the crate root of a multi-grammar crate
#    (fsharp, ocaml, php, typescript) creates a stray src/ and silently leaves
#    the real parser untouched. The CLI also reads `tree-sitter.json` only
#    from <cwd>, and without it writes language metadata 0.0.0 into parser.c,
#    so a multi-grammar crate copies its root file in for the run.
cd vendor/tree-sitter-fsharp/fsharp
cp ../tree-sitter.json .
TS_SMALL_STATE_THRESHOLD=128 /tmp/tsroot/bin/tree-sitter generate --abi 15 src/grammar.json

# 3. Drop the private headers the CLI just wrote, and the copied
#    tree-sitter.json; the shared headers are used.
rm -rf src/tree_sitter tree-sitter.json
```

Pass `--abi` explicitly and keep the ABI upstream shipped — mixing an ABI change
into a regeneration would break the "representation only" guarantee above.
ABI 15 additionally requires a `tree-sitter.json`; `fsharp` and `swift` have one
written here because upstream's published crate omits it.

Confirm the result before committing. Where upstream commits a `parser.c`,
first run the same CLI without `TS_SMALL_STATE_THRESHOLD`: its output should be
byte-identical to upstream's file. Matching counts are not enough -- CLI 0.26.13
reproduces every count of Scala v0.26.14 yet gives one state a different action
for `(`, while upstream's 0.26.8 reproduces the file exactly. Then
`LARGE_STATE_COUNT` in the retuned `parser.c` should have dropped, every other
count should match upstream's (see "Why this is safe"), and
`cargo test -p gitcomet-syntax --lib vendored_grammars_keep_the_small_state_retune`
should still pass — `vendored_grammars_keep_the_small_state_retune` holds the
`LARGE_STATE_COUNT` bounds, so a regeneration that moves one updates that list.

## Taking a newer upstream

The grammars here are pinned, so nothing tells you when upstream fixes a bug.
The last full sweep was 2026-10-08. A check on 2026-11-20 took only fixes that
need no regeneration and lists what is waiting for the next one, and a sweep on
2026-12-02 took that list, F#, Scala and Swift first. All three are below, and
each updated `Cargo.toml` header has the details.
The routine that worked:

1. Find the rev each copy corresponds to by hashing its `grammar.js`,
   `scanner.c` and queries against upstream's history, rather than trusting the
   version number — several crates.io releases are not the tag they claim, and
   `tree-sitter-cue 0.0.1` is a snapshot of an unmerged PR.
2. Read every commit since that touches `grammar.js`, `grammar/`, `src/scanner.c`
   or `queries/`, and ignore the rest.
3. **Prove each fix**: build the pinned and the new grammar, parse the samples in
   `fixtures/syntax_test` plus a real corpus, and compare ERROR/MISSING counts
   and trees. Several "fixes" are tree-shape changes that cost more than they
   give — `cpp`, `ocaml` and `latex` were declined on that basis. Count the
   bytes under ERROR nodes as well as the nodes, and when the root itself is an
   ERROR count what is under it rather than the whole file: better recovery
   often means more, smaller ERROR nodes. Upstream's own `tree-sitter test`
   corpus, run on the regenerated parser, is a cheap second check.
4. Check the query. A grammar that renames or removes a node breaks the `.scm`
   that names it, and `language.rs` `.expect()`s that compile, so the app panics
   rather than losing a colour. `swift`, `cue` and `kdl` all needed their query
   updated in the same commit as the grammar.
5. Watch for a fork that lags: `tree-sitter-kotlin-sg` is ast-grep's fork of
   fwcd's grammar, and the fixes land in fwcd first.

## Upstream sweep: 2026-12-02

F#, Scala and Swift move to upstream's latest grammar, scanner and queries, as
regenerated parsers with the 128-state retune. Each vendored copy matched its
recorded revision exactly before the update, with no local patches, so the new
files are upstream's own.

| Crate | From | To | CLI | Counts against upstream |
|---|---|---|---|---|
| fsharp | 0.3.12 (`aefd0c8`) | [`2e040fe`](https://github.com/ionide/tree-sitter-fsharp/commit/2e040feeae1044d9b763b592d83f829de5b4ec82), 0.3.13 + 2 | 0.27.2 | Without the retune, both parser.c files are byte-identical to upstream's; LARGE_STATE_COUNT 9150 → 2443 and 213 → 2 |
| scala | `db390f312` | [v0.26.14](https://github.com/tree-sitter/tree-sitter-scala/commit/c79c32802938e735c11877af1cff14a3ef88488e) | 0.26.8 | Without the retune, parser.c is byte-identical to upstream's; LARGE_STATE_COUNT 2556 → 556 (0.91 MiB of tables) |
| swift | 0.7.4 (`171fa3b` + `0c5444e`) | [`a8bf5cf`](https://github.com/alex-pinkus/tree-sitter-swift/commit/a8bf5cf40bf3ff4588ebbfe40b71c7df5754681f) | 0.27.2 | No upstream parser.c; 0.27.0 builds the same automaton; node-types.json now byte-identical to upstream |

grammar.json and node-types.json are byte-identical to upstream's for all four
parsers. The first cut of this sweep (#845) generated Scala with 0.26.13, which
matches every count but differs from upstream's table in one state, and wrote
F# language metadata 0.0.0 because `tree-sitter.json` was not in the working
directory (the 0.3.12 parsers had the same 0.0.0). Both were regenerated; the
0.26.13 and 0.26.8 Scala parsers give identical trees on all 8,881 corpus
files. Upstream's own suites pass against the regenerated parsers, with their
highlight and tag assertions: F# 783 parses, Scala 344 and Swift 325. GitComet's
queries are unaffected: Scala and Swift's upstream queries did not change, the
F# highlights change moves with the grammar, and Swift's only removed node types
are the anonymous `final` and `super` tokens, which no query names.

Old and new parsers compared on the corpora below and `fixtures/syntax_test`:

| Parser | Corpus | Files | Files with errors before → after | Trees changed |
|---|---|---:|---:|---:|
| F# | dotnet/fsharp Compiler and FSharp.Core, .fs/.fsx | 261 | 95 → 59 | 112 |
| F# signature | same repository, .fsi | 222 | 145 → 14 | 151 |
| F# (main grammar on .fsi, as GitComet uses it) | same | 222 | 151 → 150 | 52 |
| Scala | scala3 tests/pos, tests/run, compiler, library; scala 2.13 library and compiler | 8,880 | 24 → 15 | 503 |
| Swift | swift-collections Sources and Tests, plus fixtures | 716 | 207 → 197 | 301 |

No corpus file newly fails. One fixture does: `languages/fsharp/pipelines.fsx`
has `"unbalanced quotes. *)` inside a block comment. F# lexes strings inside
block comments (the language spec says so), so that quote opens a string that
runs past the `*)`. The new scanner follows the spec (`(* "*)" *)`
is now one comment, which the old parser broke on), so the fixture needs a
balanced quote.

Corpus revisions: [scala/scala3 `0ec026018`](https://github.com/scala/scala3/commit/0ec0260181390a036385641a789510de758f5067),
[scala/scala `439b08093`](https://github.com/scala/scala/commit/439b08093ee14c3fd4a2e74f27089d230baedcbd),
[dotnet/fsharp `c82fbeb7f`](https://github.com/dotnet/fsharp/commit/c82fbeb7f075af7656309bfa9a78d193491cd698),
[apple/swift-collections `1fafba020`](https://github.com/apple/swift-collections/commit/1fafba0208bc3daf47ecd707fc41d2f40c4337e7).

### The rest of the waiting list

The other grammars on the 2026-11-20 list, by the same routine. Where upstream
commits a `parser.c`, the chosen CLI reproduces it byte for byte at the default
threshold before the retune is applied; each updated `Cargo.toml` header has
the fixes, counts and corpus results.

| Crate | From | To | CLI (ABI) | Upstream parser.c at default threshold | LARGE_STATE_COUNT |
|---|---|---|---|---|---:|
| php, php_only | 0.25.1 `58d5643` | [0.25.2 + 1 `c1e1349`](https://github.com/tree-sitter/tree-sitter-php/commit/c1e13490bd656b8869cd47e6f74997ed46750a08) | 0.27.2 (15) | byte-identical (0.27.0 is not) | 838 → 331, 827 → 287 |
| powershell | 0.26.4 | [v0.26.6 `65ea691`](https://github.com/airbus-cert/tree-sitter-powershell/commit/65ea6919e816a7ac142acec7ee72757f89db8439) | 0.26.13 (15) | byte-identical | 510 → 83 |
| kotlin-sg | fwcd `1852ea1` + 2 | [fwcd `d6af96d`](https://github.com/fwcd/tree-sitter-kotlin/commit/d6af96d2e23ef0a8ff5ab512864378cf08fba311) | 0.27.2 (14) | made by 0.24.7; counts match, trees identical on 1,085 files | 7159 → 1468 |
| sequel | `b7057b7` + scanner | [v0.3.13 `4cd7224`](https://github.com/derekstride/tree-sitter-sql/commit/4cd7224bfcf1fee23227c4d626760341c9b26772) + T-SQL exclusions | 0.26.13 (14) | none committed; 0.27.2 output identical | 10 |
| cue | `dd7b90e` | [0.2.0 `eefee1c`](https://github.com/eonpatapon/tree-sitter-cue/commit/eefee1c1ee76ccf0d7880814155b67c1738d5f89) | upstream's (15) | upstream's file; 0.26.8 rebuilds it byte for byte | not retuned |
| v | 0.0.4 `ca35516` | [0.0.5 `91ed9d2`](https://github.com/undivisible/tree-sitter-v/commit/91ed9d2b70372def8a286a2510dd21f20a87f450) | upstream's 0.25.10 (15) | upstream's file; 0.26.13 matches its counts | not retuned |
| janet-simple | `e6c04e4` (difftastic's copy) | [`3c1bdcf`](https://github.com/sogaiu/tree-sitter-janet-simple/commit/3c1bdcfff374138da03a1db25c75efce623910fe) | upstream's 0.25.1 (14) | upstream's file, with its own header | not retuned |

Upstream's own test corpus passes on every parser shipped here: PHP 163,
PowerShell 165, Kotlin 1,462, CUE 119 and V 135. SQL passes 571 and fails
exactly the 9 T-SQL body tests that the local exclusions give up; those
exclusions still save 12,939 states at 0.3.13.

| Parser | Corpus and fixtures | Files | Files with errors before → after | Newly failing | Bytes under ERROR before → after |
|---|---|---:|---:|---:|---:|
| PHP | WordPress | 2,077 | 2 → 1 | 0 | 219 → 199 |
| PowerShell | PowerShell repository | 558 | 186 → 149 | 0 | 821,679 → 262,324 |
| Kotlin | kotlinx.coroutines | 1,085 | 16 → 0 | 0 | 153 → 0 |
| SQL | project SQL fixtures | 6 | 6 → 5 | 0 | 7,114 → 6,989 |
| CUE | cue-lang/cue | 292 | 79 → 10 | 2 | 1,664 → 17 |
| V | vlang/v vlib, cmd, examples | 10,170 | 7,634 → 6,900 | 302 | 7.69 MB → 5.52 MB |
| Janet | janet, spork | 215 | 1 → 1 | 0 | 27 → 27 |

The newly failing files are expected or accepted. CUE's two are CUE's own parser
tests whose expected outcome is a syntax error. V's 302 sit beside 1,036 newly
clean files; they fail mostly on `uint`/`u128`, generic calls such as
`f[T](x)`, `import x as _` and `:08x` format specifiers, and 0.0.4's parser
could not be regenerated from its own grammar.js anyway.

Queries:

- **CUE**: GitComet's query is rebased on upstream's 0.2.0 one. Its additions
  (`foo?:`/`foo!:` fields, labels as types) stay. Upstream moved
  `(identifier) @variable` ahead of the field and call patterns because the
  later pattern wins, which is also GitComet's rule; in the old order it
  overrode them.
- **SQL**: upstream fixed its Lua `%d` number pattern (42289bc), so
  `sql_supplement.scm` is removed; `@float` maps to Number.
- **V**: upstream's highlights.scm now compiles against its parser, so GitComet
  uses `tree_sitter_v::HIGHLIGHTS_QUERY` and its patched copy is removed.
- PHP, PowerShell, Kotlin and Janet remove or rename no named node, and every
  query compiles (`cargo test -p gitcomet-syntax -p difftastic`).

Declined:

- **latex** (`fa8df44`): label and counter commands become typed nodes, and
  labels may hold `_`, `/` and `:`. But the counter rules accept only unsigned
  digits or `\value{...}`, so `\addtocounter{footnote}{-1}` and
  `\setcounter{x}{\textheight}` become ERRORs. On latex3 (71 .tex files) 4 files
  newly fail and none become clean. The gains reshape trees the old parser
  already read without errors. Also, `TS_SMALL_STATE_THRESHOLD=128` leaves this
  grammar's 2,531 dense rows unchanged, so a regeneration would not shrink it.
- **c-sharp** and **razor-modern**: master's last change, and v0.24.0, predate
  the 2026-11-20 check, and the new work is on the `dev` branch, so they still
  wait together.

Corpus revisions checked:

- [WordPress/WordPress `9d0582e3b`](https://github.com/WordPress/WordPress/commit/9d0582e3b3bd6c9fc88de77a7a9832880bd181cf)
- [PowerShell/PowerShell `a3b84e764`](https://github.com/PowerShell/PowerShell/commit/a3b84e764a9487c665594c4132de1553bed44bf8)
- [Kotlin/kotlinx.coroutines `8de702c6c`](https://github.com/Kotlin/kotlinx.coroutines/commit/8de702c6c9d4767607f43e6228825c60ae1c6841)
- [cue-lang/cue `807589727`](https://github.com/cue-lang/cue/commit/807589727185dfcea72a20faee79dbe50bef236b)
- [vlang/v `26dcf9e47`](https://github.com/vlang/v/commit/26dcf9e474007a845354d4c428431639796864dd)
- [janet-lang/janet `2a0fbe5d7`](https://github.com/janet-lang/janet/commit/2a0fbe5d7123ae39823c7e47b092d98bb53acd1d), [janet-lang/spork `c55a6f242`](https://github.com/janet-lang/spork/commit/c55a6f242bee5d22e8d8448905ef2d166bdfa913)
- [latex3/latex3 `ed66dddb1`](https://github.com/latex3/latex3/commit/ed66dddb1199ea9b69728f57e4c224fe50aa1c6a)

## Upstream check: 2026-11-20

Every externally sourced grammar was compared with its upstream history since
the 2026-10-08 boundary below, or since the revision in its `Cargo.toml` for the
six crates added after that sweep (janet-simple, LaTeX, properties,
razor-modern, Smali, Solidity). Each boundary is an ancestor of upstream HEAD,
and the vendored grammar, scanner and query files match their boundary, apart
from the documented local patches.

Taken here: scanner or query fixes that apply to the vendored files unchanged,
add no external token, and leave `parser.c` alone.

| Crate | Upstream | Fix |
|---|---|---|
| kotlin-sg | fwcd c8f0180, 57091f6 | The 513th open string start called `abort()` and killed the host. A `$` run past 255, or past 65535 inside a string, saturated or wrapped and moved the interpolation trigger. |
| swift | 0c5444e | Input ending exactly in `#if`, `#else`, `#elseif` or `#endif` read past the end of the directive's string. |
| ocaml | a1c562e (query) | OxCaml's SIMD types are builtin types. |

Waiting for the next full sweep. Each needs `parser.c` regenerated, its counts
checked against upstream, and its fixes proved on a corpus. The 2026-12-02
sweep above takes all of it except c-sharp and razor-modern, which still wait,
and latex, which was declined.

- **c-sharp**: 14 commits, almost all fixes for valid C#. They cover generic
  names against comparisons, `?.` before logical operators, list patterns,
  `#if` around bodies, interpolated-string scanner fixes, and C# 14 `#:`
  directives. Upstream now generates with CLI 0.27.2. razor-modern imports this
  grammar and repeats its external-token order, so the two move together.
- **cue**: 24 commits, a deliberate move toward CUE's own parser. It adds new
  syntax and changes some tree shapes (`-1` becomes a unary expression).
- **kotlin-sg**: fwcd's grammar fixes after 1852ea1.
- **php** (0.25.2): cast keywords as names, and cast precedence.
- **powershell** (0.26.6): native-command arguments such as `git log -- path`.
- **sequel** (0.3.13): new dialect syntax and fixes. Upstream commits no
  `parser.c`.
- **v**: upstream found that the 0.0.4 crate's parser does not match its own
  `grammar.js`, and regenerated one that does, with a new scanner.
- **janet-simple**, **latex**: lexical fixes. LaTeX's label nodes change shape,
  so GitComet's query and difftastic's must change in the same commit.
- **razor-modern**: v1.0.0 is a breaking rewrite. GitComet's copy is rebased on
  its own C# grammar, so only a manual port fits.

No relevant upstream change: asm, caddyfile, coffee, cpp, css, csv, dhall, ebnf,
gitignore, haskell, html, jinja-dialects, julia, just, kdl, objc, ron, ruby,
rust, spirv, typescript, vue and wat. Smali's two commits are cosmetic.
properties still needs its local end-of-file patch, and solidity still needs its
query patch, since upstream PR #80 is open.

The shared `parser.h`, `alloc.h` and `array.h` are unchanged from tree-sitter
0.27.0 through 0.27.2.

## Upstream sweep: 2026-10-08

All 34 externally sourced grammar crates were checked against their upstream
Git histories, using the September 12 sweep as the previous review boundary.
Recorded revisions and crates.io VCS metadata were checked against the vendored
grammar/scanner inputs; generated parser formatting, build wrappers and local
patches were excluded from the source comparison. Merge ancestry was checked as
well as dates: SQL PR #361 was authored in April but only merged on September 18.

Five grammars are updated in full (F#, Haskell, OCaml, PHP, Swift), and the SQL
scanner gets its upstream serialization/deserialization fix. All six keep the
shared build wiring and headers. The 128-state retune is preserved. For the
updated parsers committed upstream, all automaton counts except
LARGE_STATE_COUNT, plus grammar.json and node-types.json, match upstream exactly.
Swift commits no parser.c; its regenerated node-types.json differs from upstream
only by omitting two anonymous entries (`?` and `??`). Each updated Cargo.toml records the complete
revision, generator and counts. The shared build helper now watches common/
scanner headers as well as the src/ wrappers that include them.

| Crate | Previously vendored sources | Upstream head checked | Result |
|---|---|---|---|
| asm | `839741fef4dab5128952334624905c82b40c7133` | [839741fef](https://github.com/RubixDev/tree-sitter-asm/commit/839741fef4dab5128952334624905c82b40c7133) | No new grammar, scanner or used-query changes since the last sweep. |
| c-sharp | `9150f7d` | [8c0abe0b8](https://github.com/tree-sitter/tree-sitter-c-sharp/commit/8c0abe0b84a3681d3e6852ce2e2a1eecb4f731c5) | Only repository/binding metadata changed; grammar, scanner and node types unchanged. |
| caddyfile | `7374a9d1080e4c5685397edcda7bf20b873d6e69` | [7374a9d10](https://github.com/matthewpi/tree-sitter-caddyfile/commit/7374a9d1080e4c5685397edcda7bf20b873d6e69) | No new grammar, scanner or used-query changes since the last sweep. |
| coffee | `3bb4dbd68ca926c76b3baadb529da4de3726ea37` | [3bb4dbd68](https://github.com/svkozak/tree-sitter-coffeescript/commit/3bb4dbd68ca926c76b3baadb529da4de3726ea37) | No new grammar, scanner or used-query changes since the last sweep. |
| cpp | `5cb9b693cfd7bfacab1d9ff4acac1a4150700609` | [c00922280](https://github.com/tree-sitter/tree-sitter-cpp/commit/c009222808634c1014f82438d4883753516a2c24) | Only a new query inheritance comment since the last sweep; product uses its own complete C++ query. Earlier grammar expansion remains declined. |
| css | 0.25.0 + local fixes | [dda5cfc57](https://github.com/tree-sitter/tree-sitter-css/commit/dda5cfc5722c429eaba1c910ca32c2c0c5bb1a3f) | No new grammar, scanner or used-query changes since the last sweep. |
| csv | `f6bf6e3` | [f6bf6e35e](https://github.com/amaanq/tree-sitter-csv/commit/f6bf6e35eb0b95fbadea4bb39cb9709507fcb181) | No new grammar, scanner or used-query changes since the last sweep. |
| cue | `dd7b90e` | [dd7b90e07](https://github.com/eonpatapon/tree-sitter-cue/commit/dd7b90e0770ff18070c515937ba3c3d6d93db00e) | No new grammar, scanner or used-query changes since the last sweep. |
| dhall | `62013259b26ac210d5de1abf64cf1b047ef88000` | [62013259b](https://github.com/jbellerb/tree-sitter-dhall/commit/62013259b26ac210d5de1abf64cf1b047ef88000) | No new grammar, scanner or used-query changes since the last sweep. |
| ebnf | 0.1.0 crate (`ae69c45`, crates/tree-sitter-ebnf) | [8e635b0b7](https://github.com/RubixDev/ebnf/commit/8e635b0b723c620774dfb8abf382a7f531894b40) | No new grammar, scanner or used-query changes since the last sweep. |
| fsharp | `0d3ccbb` | [aefd0c874](https://github.com/ionide/tree-sitter-fsharp/commit/aefd0c8741bdf3aeb827a228aa4a996a6536697e) | Updated to 0.3.12, grammar/scanner/queries; retune preserved. |
| gitignore | `f4685bf11ac466dd278449bcfe5fd014e94aa504` | [f4685bf11](https://github.com/shunsambongi/tree-sitter-gitignore/commit/f4685bf11ac466dd278449bcfe5fd014e94aa504) | No new grammar, scanner or used-query changes since the last sweep. |
| haskell | `v0.23.1` | [97288e585](https://github.com/tree-sitter/tree-sitter-haskell/commit/97288e585b0bd44199720280d067fa35bacd81ff) | Updated to 0.24.1; paired product query fixed for 0.27, scoped type-variable patch preserved. |
| html | 0.23.2 + local fix | [73a394732](https://github.com/tree-sitter/tree-sitter-html/commit/73a3947324f6efddf9e17c0ea58d454843590cc0) | No new grammar, scanner or used-query changes since the last sweep. |
| jinja-dialects | v0.1.1 + front matter | [4f832fe6f](https://github.com/bennypowers/tree-sitter-jinja-dialects/commit/4f832fe6feeae8c9e5963d835bec0272a8331b47) | No new grammar, scanner or used-query changes since the last sweep. |
| julia | v0.25.0 (`e0f9dcd`) | [e0f9dcd18](https://github.com/tree-sitter/tree-sitter-julia/commit/e0f9dcd180fdcfcfa8d79a3531e11d99e79321d3) | No new grammar, scanner or used-query changes since the last sweep. |
| just | `5685543a6e64f66335e25518c9ae8ffa1dae3d01` | [5685543a6](https://github.com/casey/tree-sitter-just/commit/5685543a6e64f66335e25518c9ae8ffa1dae3d01) | No new grammar, scanner or used-query changes since the last sweep. |
| kdl | v2.0.0 (`e8ff98a`) | [e8ff98a11](https://github.com/amaanq/tree-sitter-kdl/commit/e8ff98a113e175b84b92ec2096820517c1e10a66) | No new grammar, scanner or used-query changes since the last sweep. |
| kotlin-sg | ast-grep 0.4.1 + fwcd `1852ea1` | [1a6f9b1ee](https://github.com/ast-grep/tree-sitter-kotlin/commit/1a6f9b1ee1125a7357493eeb95da48d16ac302b4) | No new grammar/scanner changes in either ast-grep or fwcd. |
| objc | `v3.0.2` | [181a81b8f](https://github.com/tree-sitter-grammars/tree-sitter-objc/commit/181a81b8f23a2d593e7ab4259981f50122909fda) | No new grammar, scanner or used-query changes since the last sweep. |
| ocaml | `v0.25.0` | [3b2e14e06](https://github.com/tree-sitter/tree-sitter-ocaml/commit/3b2e14e0697d405c9aa0beddfa09b71f45abc504) | Updated to 0.26.0 + nested-comment scanner fix; use upstream query for all three parsers. |
| php | `3f2465c217d0a966d41e584b42d75522f2a3149e` | [58d564308](https://github.com/tree-sitter/tree-sitter-php/commit/58d5643086ae60e93a3746cca648363ee97c8761) | Updated to 0.25.1, grammar/scanner; retune preserved. |
| powershell | `v0.26.4` | [e7bd348c4](https://github.com/airbus-cert/tree-sitter-powershell/commit/e7bd348c49fdfd5c853a146a670965ba516a6239) | No new applicable changes; earlier region-fold query is unused by GitComet. |
| ron | 0.2.0 + regeneration compatibility | [78938553b](https://github.com/amaanq/tree-sitter-ron/commit/78938553b93075e638035f624973083451b29055) | No new grammar, scanner or used-query changes since the last sweep. |
| ruby | 0.23.1 + scanner `ad907a6` | [ad907a69d](https://github.com/tree-sitter/tree-sitter-ruby/commit/ad907a69da0c8a4f7a943a7fe012712208da6dee) | No new grammar, scanner or used-query changes since the last sweep. |
| rust | `v0.24.2` | [77a374726](https://github.com/tree-sitter/tree-sitter-rust/commit/77a3747266f4d621d0757825e6b11edcbf991ca5) | No new grammar, scanner or used-query changes since the last sweep. |
| scala | `db390f312` | [db390f312](https://github.com/tree-sitter/tree-sitter-scala/commit/db390f312a54b04b13790e1767bfac32665c17ac) | No new grammar, scanner or used-query changes since the last sweep. |
| sequel | `b7057b7` | [97614d051](https://github.com/derekstride/tree-sitter-sql/commit/97614d051eebfd3bc5d97c0bdb5a1638719ca811) | Applied PR #361 scanner fix only; local T-SQL exclusions and parser tables preserved. |
| spirv | `57032ecc3e8472593137910ecc154356420c26df` | [57032ecc3](https://github.com/JuliaGPU/tree-sitter-spirv/commit/57032ecc3e8472593137910ecc154356420c26df) | No new grammar, scanner or used-query changes since the last sweep. |
| swift | `00bbb0a` | [171fa3bc3](https://github.com/alex-pinkus/tree-sitter-swift/commit/171fa3bc343233fe07f5e17205aaada33d778825) | Updated to 0.7.4, Swift 6 grammar/scanner/query; retune preserved. |
| typescript | `v0.23.2` | [75b3874ed](https://github.com/tree-sitter/tree-sitter-typescript/commit/75b3874edb2dc714fb1fd77a32013d0f8699989f) | No new grammar, scanner or used-query changes since the last sweep. |
| v | `ca35516130a1e7044405e2e1c8fc84b7fb20d544` | [ed235d6c4](https://github.com/undivisible/tree-sitter-v/commit/ed235d6c43c9e29ebcabe8c237cc6823599201c5) | No new grammar, scanner or used-query changes since the last sweep. |
| vue | `ce8011a414fdf8091f4e4071752efc376f4afb08` | [ce8011a41](https://github.com/tree-sitter-grammars/tree-sitter-vue/commit/ce8011a414fdf8091f4e4071752efc376f4afb08) | No new grammar, scanner or used-query changes since the last sweep. |
| wat | `2ca28a9` + escape fix | [2ca28a9f9](https://github.com/wasm-lsp/tree-sitter-wasm/commit/2ca28a9f9d709847bf7a3de0942a84e912f59088) | No new grammar, scanner or used-query changes since the last sweep. |

The Kotlin parent [fwcd/tree-sitter-kotlin](https://github.com/fwcd/tree-sitter-kotlin/commit/1852ea17b7f60fb3f9d84e0b1555d56b46b39fb1)
was checked independently of ast-grep's fork. The shared parser.h, array.h and
alloc.h are byte-identical to the headers emitted by tree-sitter-cli 0.27.0;
Tree-sitter's runtime-private headers have a different allocator contract and
are not replacements for these generated-parser templates. tree-sitter-build,
CIL and crontab are local code and have no external upstream to update.

### Verification of this sweep

The five updated upstream suites passed: F# 582 parses, Haskell 725, OCaml 110,
PHP 148 and Swift 296, together with their supplied highlight/tag assertions.
Swift's legacy test/outline sample directory was excluded from the temporary
checkout because the 0.27 CLI treats it as a query-test directory and tries to
compile its Swift samples as .scm; its corpus and highlight suites ran in full.
The SQL scanner also passed an AddressSanitizer check with 1,024 repeated
deserialization/serialization cycles and no memory leaks. A 32,768-level nested
OCaml comment aborted the old parser with a 1 MiB stack and parsed cleanly with
the updated scanner. Product highlight and injection queries were checked
against the new parsers.
Haskell's old declaration query failed under 0.27 and was updated while retaining
the product's scoped type-variable rule. OCaml's upstream query now serves
implementations, interfaces and standalone types, so the obsolete product copy
was removed.

The old vendored parsers and candidates were also compared using the workspace's
tree-sitter 0.27 runtime, the project fixtures, and the source corpora below.
No previously clean file started failing. Counts include existing unsupported
syntax and deliberately invalid fixture sections; they are comparisons, not
claims that every file parses perfectly.

| Parser | Corpus and fixtures | Files | Files with errors before → after | Trees changed |
|---|---|---:|---:|---:|
| F# | dotnet/fsharp Compiler and FSharp.Core, .fs/.fsx | 260 | 94 → 93 | 23 |
| F# signature | same repository, .fsi | 220 | 148 → 145 | 35 |
| Haskell | haskell/text src | 56 | 0 → 0 | 9 (type_synonym rename) |
| OCaml | ocaml/ocaml compiler and stdlib, .ml | 243 | 0 → 0 | 210 |
| OCaml interface | same repository, .mli | 238 | 2 → 2 | 79 |
| PHP | WordPress wp-includes and wp-admin | 1318 | 2 → 2 | 0 |
| Swift | swift-collections Sources and Tests | 696 | 373 → 203 | 343 |
| SQL | project SQL fixtures | 5 | 5 → 5 | 0 |

F#'s signature grammar changes recovery in 12 already failing files, with three
other files becoming clean. GitComet currently uses the main F# grammar for .fsi;
the separate signature grammar's upstream highlight assertions also pass.
OCaml tree changes accompany the upstream OxCaml/fuzzer improvements, while all
checked implementation files remain clean and the interface error counts stay
unchanged. Targeted product tests cover let-in/quotations, the Haskell node rename
and cases keyword, deeply nested OCaml comments, PHP grouped uses/clone/nowdoc
closers, Swift sending/inline-array/unsafe syntax, and read-only SQL scanner
serialization. The product syntax suite passed: 536 tests, zero failures, one
ignored. It checks every vendored grammar's ABI and the retuned table bounds.
The standalone SQL binding tests and doc test, cargo fmt --all --check and
git diff --check passed as well.

Corpus revisions checked:

- [dotnet/fsharp `3917a24af`](https://github.com/dotnet/fsharp/commit/3917a24af543fd79527d06c1710a3ebd42207be8)
- [haskell/text `ba2c00651`](https://github.com/haskell/text/commit/ba2c00651f9059e0825f301328e5454dfcdeb530)
- [ocaml/ocaml `6471927db`](https://github.com/ocaml/ocaml/commit/6471927db51e6e153fcb591b1ade057f4ac9381a)
- [WordPress/WordPress `12fd26898`](https://github.com/WordPress/WordPress/commit/12fd2689863299e255366d484c184f96e4530af4)
- [apple/swift-collections `3b69cedba`](https://github.com/apple/swift-collections/commit/3b69cedbaa49957e97c092ae400bb57602ef941f)
