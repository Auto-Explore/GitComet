# Deep search: implementation plan

Status: phases 1 to 5 are implemented in one change, apart from the items
listed under "Not done yet" below. The user documentation is
[deep-search.md](deep-search.md). Performance statements are design reasoning
until the probe (`crates/gitcomet-git-gix/examples/deep-search-probe.rs`)
measures them on large repositories.

### Not done yet

- The tree-sitter "ignore comments and strings" filter (section 4).
- Blob dedupe across worktrees: each worktree's files are read on their own.
- Spilling the snippet arena to disk for very large result sets.
- A shared worker budget across searches in several tabs or windows.
- Criterion benches and performance budgets in CI. Only the probe exists.
- An app menu entry. The command palette and the shortcut open the dialog.

## 1. What we are building

A repository-wide search opened with `Cmd-Shift-F` (macOS) / `Ctrl-Shift-F`
(Windows, Linux) or the command palette entry "Deep Search".

- One large dialog on top of all content: query input, scope toggles, streaming
  results.
- Four sources: file paths, file contents, commit messages, commit contents
  (lines added or removed by a commit).
- Two reaches: the current worktree, or every worktree of the current
  repository.
- Each repository tab has its own search: its own query, progress and results.
- The search runs in the background and survives closing the dialog. A chip at
  the start of the bottom status bar shows the active tab's progress and hit
  count; clicking it reopens the dialog with its results.
- A result row shows a snippet and a pointer (file path and line, or commit
  hash and file). Opening a row navigates the main window to the hit in full.
- Recent searches are remembered per repository and can be recalled.

Decided so far:

| Decision | Outcome |
| --- | --- |
| Shortcut | `secondary-shift-f` only. The Fetch All shortcut was removed to free it. No double-Shift trigger. |
| Dialogs | One dialog serves as both search box and results view. No preview pane: rows carry a snippet, and opening a row navigates the main window. |
| State | Per repository tab, like history find. |
| Regex | Supported, on bytes (`regex::bytes`, available in the workspace `regex` 1.13.2 with default features). |
| Globs | Include and exclude patterns are in scope, matched with `globset` (0.4.22, from the ripgrep project). |
| Limits | No caps on file size or hit count up front. Optimise first; set limits only where phase 6 measurements demand them. |
| Git access | In-process with gix. No `git grep` / `git log -G` subprocesses. |
| Index | No persistent index in the first version. Revisit after measuring. |
| Tree-sitter | Not in the matching path. Used for result highlighting, later for a post-match filter. |
| New crates | `globset`. `grep-searcher` and `grep-regex` only if the phase 2 bench-off shows they beat the direct pipeline. Each goes in `[workspace.dependencies]` with the licence list regenerated. |

## 2. Architecture

Follows the existing layering (`docs/architecture.md`): core holds contracts,
git-gix implements them, state owns the message loop, the UI renders snapshots.
History find is the template for a streaming, cancellable search
(`crates/gitcomet-state/src/history_find.rs`,
`store/effects/history_find.rs`, `store/reducer/history_find.rs`).

### 2.1 Core (`gitcomet-core`)

New module `deep_search.rs`:

- `DeepSearchQuery`
  - `text`, `options: TextSearchOptions` (match case, whole word, regex)
  - `sources`: paths, contents, commit messages, commit contents (independent flags)
  - `reach`: `CurrentWorktree` or `AllWorktrees`
  - `include_untracked` (default on), `include_ignored` (default off)
  - `path_include`, `path_exclude`: glob lists
  - `history`: current branch or all branches
- `DeepSearchHit`, a small fixed-size record so millions of hits stay cheap:
  - `Path { worktree, path, range }`
  - `Content { worktree, path, line, column, snippet }`
  - `CommitMessage { commit, line, column, snippet }`
  - `CommitContent { commit, path, side, line, column, snippet }` (`side` is added or removed)
  - `worktree` and `path` are indexes into interned tables; `snippet` is an
    offset into a snippet arena.
- `DeepSearchBatch { source, hits, snippets, scanned, total }`.

Matches are per line: a match never spans a newline. That is what makes
chunked scanning of large files exact (section 2.2).

Snippets are captured at search time so results stay consistent with what was
searched even if the file changes afterwards. A snippet is the matching line,
cut to a window around the match for very long lines. That window is a display
choice, not a search limit: every match is still found and counted.

New byte matcher next to `TextSearchMatcher` in `text_search.rs`:

- `ByteSearchMatcher` over `&[u8]`: `memchr::memmem` for case-sensitive
  literals, the existing ASCII-folding search for case-insensitive ASCII
  literals, `regex::bytes` for everything else.
- Same `TextSearchOptions`, same `set_cancellation`.
- `TextSearchMatcher` stays as is for its current callers.

New methods on `GitRepository` (`services.rs`), each taking the query, a
`CancellationToken` and a sink callback, with a default "unsupported"
implementation:

- `deep_search_paths`
- `deep_search_contents`
- `deep_search_commit_messages`
- `deep_search_commit_contents`

Per the architecture rule for cancellable reads, each checks the token before
starting and before reporting success.

### 2.2 Backend (`gitcomet-git-gix`)

New directory `src/repo/deep_search/`, one file per source plus shared
plumbing, so no file or function approaches the size limits (3,500 lines per
file, 150 lines per function).

**Shared plumbing (`pipeline.rs`)**

- Worker pool with `std::thread::scope`, sized
  `clamp(available_parallelism - 1, 1, 8)`. Each worker has its own gix handle
  from `GixRepo::repo()`.
- A reorder buffer keyed by sequence number so batches reach the sink in a
  stable order (path order, or newest commit first) even though workers finish
  out of order. This keeps the result list from jumping.
- Cancellation checked per item, and bridged into gix interrupts with the
  existing watcher (`status/cancellation.rs`).

**Paths (`paths.rs`)**

- Tracked paths from the index snapshot, untracked from a cancellable dirwalk.
- `list_worktree_files` is not cancellable today (`file_browser.rs:64`); add a
  cancellable walk. The pathspec guard test requires prefix-scoped gix walks to
  stay in `repo/status.rs`, so the walk helper lives beside `status/scan.rs`.
- Matching: substring or regex on the path, reported with match ranges.

**Contents (`contents.rs`)**

1. Enumerate candidate files in path order (same walk as paths), applying
   include and exclude globs (`globset`, compiled once per search).
2. Per file, on a worker: skip symlinks and submodules; skip binary using the
   existing 8,000-byte NUL sniff (`text_format/sniff.rs`). Skipping binary is
   search semantics, as in git, not a size limit.
3. Read into a per-worker buffer that is reused between files. Files up to a
   block size are read whole; larger files are scanned in blocks that end on a
   line boundary, so there is no file size cap and memory stays bounded.
4. Run the byte matcher over the buffer, not line by line. Most files have no
   hit and cost one read plus one scan.
5. Only for buffers with hits: compute line numbers (newline count up to each
   hit) and capture snippets.
6. Files that start with a UTF-16 byte-order mark are decoded with the existing
   codec first, then searched as text.

No memory mapping: the workspace forbids `unsafe`.

Phase 2 includes a bench-off between this direct pipeline and ripgrep's
library crates (`grep-searcher` with `grep-regex`), on the pinned real
repositories. The faster one ships.

**Commit messages (`messages.rs`)**

- Walk the history index in order; build it if the history view has not.
- Decode full messages in parallel blocks of 256 (`HISTORY_BLOCK_SIZE`) through
  the same path as `commit_messages(ids)`.
- Match subject and body. Newest first.

**Commit contents (`commit_contents.rs`)**

Semantics: a commit matches when the pattern appears in a line it added or
removed (like `git log -G`). Merges are compared with their first parent and
are off by default.

1. Per commit, tree-diff against the parent. Unchanged subtrees are skipped by
   object id, so this is cheap.
2. For each changed blob pair, look up a shared memo `object id -> contains a
   match`. A blob is scanned at most once per search, however many commits
   touch it. Each blob is the new side of one commit and the old side of the
   next, so the memo roughly halves the scans.
3. If neither side contains a match, skip the pair. This is the common case.
4. Otherwise compute the line diff and test only the added and removed lines.
   Emit hits.
5. Commits are handed to workers in blocks and emitted newest first through
   the reorder buffer.

The memo is a sharded `Mutex<HashMap>` from object id to one byte. Binary
blobs are recorded as non-matching.

**All worktrees**

- `list_worktrees`, then `open_worktree` per entry, reusing the handle-cache
  approach of `schedule_load_worktree_dirty` (`store/effects/repo_load.rs:331`).
- History sources run once per repository, not once per worktree, because the
  object store is shared. In this reach they search all branches.
- Content search runs per worktree. Optimisation (phase 4): a tracked file
  whose index entry is unmodified is identified by its blob id, so identical
  files across worktrees are scanned once and the hits fanned out.

### 2.3 State (`gitcomet-state`)

- `RepoState.deep_search: DeepSearchState`, per repository tab like
  `HistoryState.find`: `seq`, the active query, status (idle, running, done,
  cancelled, failed), per-source progress, results, the cancellation token.
- Results are chunked `Arc` slices of hit records plus the interned path
  tables and the snippet arena. The arena spills to an anonymous temporary
  file past a memory threshold, the way history find stores its text
  (`history_find/cache.rs`), so a search with millions of hits does not hold
  them all in memory.
- One typed family `Msg::DeepSearch(DeepSearchMsg)`: `Start`, `Cancel`,
  `Clear`, and the worker replies `Chunk { seq, .. }`, `Finished { seq, .. }`.
  Replies live in the same family so `InternalMsg` does not grow.
- One `Effect::DeepSearch`.
- The reducer cancels the previous token, bumps `seq`, and drops replies whose
  `seq` is stale.
- A dedicated deep-search executor coordinates searches; the backend's scoped
  workers do the parallel work. Sources run in order of cost: paths, messages,
  contents, commit contents.
- Several tabs can search at once. They share one worker budget per store so
  two searches do not oversubscribe the machine; the active tab's search gets
  the larger share.
- Chunks are published about every 100 ms.
- Clock budget: the state crate is exactly at its cap of 56 clock calls, three
  of them in history find's report loop (`history_find/cache.rs:156-181`).
  Extract that loop's timing into a small shared `ReportThrottle` used by both
  searches. Deep search then adds no clock call.
- Search history: recent queries with their scopes in the per-repository
  preferences (`session/repository_preferences.rs`), most recent 50.

Query refinement, as history find already does for its own matches: when a new
literal query extends the previous one with the same options, only the files,
messages and blobs that matched before can match now, so the search rescans
those candidates instead of everything. This is what keeps search-as-you-type
cheap on large repositories.

Bookkeeping this triggers:

- Rows in `msg/class.rs`, `msg/message_debug.rs` and
  `msg/repository_requirement.rs`.
- The scorecard baseline caps `Msg` at 235 and `Effect` at 74 variants. One new
  variant of each needs the baseline raised by hand with a stated reason.

Resource budget (`docs/repository-resource-budget.md`):

- Parking a tab releases its backend and cancels its work. A running deep
  search therefore counts as an unfinished operation and pins its tab: add it
  to `has_unfinished_operation` (`store/repository_budget.rs:62`).
- Finished results stay with the tab through parking. Parking releases data
  that is cheap to reload, and a deep search is not. With the arena spilled to
  disk the retained memory is small.
- For the all-worktrees reach, sibling worktrees are opened by the search
  itself through `open_worktree`. Those handles do not wake or pin the
  siblings' tabs.

### 2.4 UI (`gitcomet-ui-gpui`)

**Opening and closing**

- `Command::DeepSearch` in `view/commands.rs` plus a row in `COMMANDS`
  (`view/command_palette.rs`), category "Search", requires a repository.
- The shortcut must also close the dialog, and `run_builtin_shortcut` ignores
  keys while an overlay is open. Follow the Go to dialog instead: a dedicated
  `ToggleDeepSearch` action (`view/mod.rs`), bound in `bind_app_keys`
  (`app/bindings.rs`), a window listener (`gitcomet_view_render.rs`) and the
  app-level fallback (`app/routing.rs`).
- App menu entry next to the command palette entry.

**Dialog (`view/deep_search/`)**

A root-owned entity like `RevealCommitView`, added to `frame_overlay` and to
every overlay predicate (`is_overlay_open`, `background_hovers_blocked`,
`hook_activity_auto_open_blocked`, tooltip clearing).

- `mod.rs`: entity, open, close, `sync_from_state`.
- `input.rs`: query input, Match Case / Whole Word / Regex toggles, history
  recall.
- `scopes.rs`: source chips (Paths, Contents, Messages, Changes), reach switch
  (This worktree, All worktrees), a filter popover for globs and the
  untracked/ignored switches.
- `results.rs`: `uniform_list` over a flattened row model (group header rows
  and hit rows), collapsible groups, per-source counts. Rows are built only
  for the visible range, reading snippets from the arena on demand.
- `rows.rs`: the row for each hit kind: pointer (path and line, or short hash,
  subject and path) plus the highlighted snippet.
- `navigate.rs`: opening a hit (section 2.5).

Behaviour:

- The dialog shows the active tab's search. Switching tabs switches the
  search shown.
- Size via `DialogSize::large`, about 80% of the window. Scrim, surface and
  `TabScope::modal` as in the palette.
- Paths and commit messages search as you type after a 120 ms settle. Contents
  start after 250 ms with at least two characters. Commit contents start on
  Enter only.
- Up and Down move the selection; Enter opens the hit and closes the dialog;
  Escape hides the dialog and leaves the search running.
- Snippets are highlighted with `syntax_highlights_for_line`
  (`rows/diff_text/build.rs:1266`) with the match ranges overlaid.

**Status-bar chip**

- New `BuiltinBarItem::DeepSearch` in `gitcomet-extension-api/src/bars.rs`,
  default location `StatusBarStart`, beside `FilesystemProgress`.
- While running: spinner, hit count, progress, cancel. When finished: hit
  count, until the search is cleared.
- It shows the active tab's search. Click reopens the dialog. The status bar's
  redraw subscription gains the deep-search summary only, not the result list.

Reusable pieces (chip, scope chips, result row) get pages in the component
gallery; the dialog itself does not.

### 2.5 Opening a hit

The app can already open a file, reveal a commit and open a commit's file
diff, in the active tab or in another tab once it has loaded. What it cannot
do is land on a line: no message takes a line, and the main diff pane has
nowhere to hold a line target until content arrives. That is the new code.

**New: a pending landing in `DiffRenderer`**

- `{ repo, target, side, line, match range, query }`, set by deep search before
  it dispatches the selection.
- Applied from render once the rows exist, next to
  `maybe_autoscroll_diff_to_first_change`; it turns off
  `diff_autoscroll_pending` so the first-change jump does not override it.
- Cleared in `apply_input` when the target changes to something else.
- Model: the extension-hosted pane's `pending_reveal` and its retry loop
  (`view/hosted/diff_pane.rs:70, 597-616`).
- On landing it also arms in-diff search with the deep-search query and
  options, finalised with `DiffSearchFinalizeMode::RevealLine`, so the exact
  match is the current one and the others are highlighted.

**New: a pending destination at the root view**

For a hit in another worktree, the tab has to open and load first. Generalise
`PendingSubmoduleNavigation` (`repo_open.rs:15-28`, polled from
`state_apply.rs:913`): it already waits for the tab to be active and ready,
and gives up on a newer navigation or a failed open.

**Recipe per hit kind**

| Hit | Existing calls | New code |
| --- | --- | --- |
| File path | `show_repository_canvas`, then `Msg::OpenFileContent` (or `OpenFileEditor` when the file has unsaved edits), as a file-browser click does. `queue_repository_document` (`documents.rs:1550`) already covers the other-tab case. | None |
| Line in a file | As above | Pending landing on the file preview: row index is the line index, mapped through the wrap projection. In the editor, select the range once it has text. |
| Commit message | `GitCometView::reveal_commit_in_history` (`gitcomet_view.rs:461`) in the same tab; `navigate_to_history` with `HistoryAction::Reveal` (`nav_timeline_host.rs:1201`) for another tab, which also makes it one Back/Forward step. | None for navigation |
| Line a commit changed | Reveal the commit, then `Msg::SelectDiff` with `DiffTarget::commit(id, path)`. The reveal goes first because it closes a full-screen diff. | Pending landing using `hosted_reveal_at(side, line)` (`hosted_binding.rs:491`): new side for an added line, old side for a removed one. |

**Known gaps to handle or accept**

- A commit hidden by an author filter is selected and shown in details but not
  scrolled to in the graph, unless it is a branch tip. Deep search should clear
  the author filter when it reveals a hit.
- The matched text in a commit message body is not highlighted on arrival;
  history find only marks the subject line.
- The all-files stream view scrolls through a different path
  (`stream.scroll_request`) and needs its own landing.
- Deep search diffs against the first parent, so its line numbers agree with
  the diff pane.
- To verify in phase 2: that a text selection paints in file-preview rows, and
  how a linked worktree already open in another window behaves.

## 3. Efficiency summary

The rule for this feature: optimise hard first, and add a limit only when a
phase 6 measurement shows nothing else will do.

| Source | Work per search | Levers |
| --- | --- | --- |
| Paths | One pass over the path list | Already in memory |
| Commit messages | Decode every message once | Parallel block decode, decoded text cached for later queries, refinement |
| Contents | Read and scan every candidate file | Byte matching on whole buffers, parallel workers, reused buffers, early binary skip, refinement, blob dedupe across worktrees |
| Commit contents | Tree diff per commit, scan changed blobs | Blob memo, skip when neither side matches, per-worker pack caches, refinement |

Across all sources:

- Hits are small fixed-size records with interned paths; snippets live in an
  arena that spills to disk. Hit count is bounded by disk, not memory.
- The result list is virtualised, and the store publishes summaries and chunk
  handles, not copies of the results.
- Literal queries use SIMD substring search; regex queries rely on the regex
  crate's own literal prefilters. Line numbers and snippets are computed only
  for buffers that matched.

If commit-content search is still too slow on large histories, the next step is a
per-blob trigram filter stored on disk and keyed by object id. Blobs are
immutable, so it never needs invalidation. That needs a cache directory
convention, which does not exist yet (`platform/dirs.rs` has no `cache_dir`).

## 4. Tree-sitter

- **Now:** highlighting of result lines only, through the existing single-line
  path.
- **Phase 5:** optional filter "ignore comments and strings". It parses only
  files that already have hits, off the UI thread, under the existing 8 MiB
  parse limit, and drops hits whose range falls inside a comment or string
  token. `gitcomet-state` may depend on `gitcomet-syntax` under the boundary
  rules, but the filter is simpler in the UI layer where the syntax workers
  already live.
- **Not planned:** symbol search. It needs tags queries, and none exist for
  the roughly 93 grammars.

## 5. Phases

Each phase is one reviewable pull request and leaves the app shippable.

1. **Skeleton.** Core types and byte matcher; per-repository state family,
   effect, executor, pin; dialog with input and result list; shortcut, palette
   and menu entries; status-bar chip. Sources: paths and commit messages, with
   navigation for both.
2. **File contents.** Cancellable walk, content pipeline, the bench-off
   against ripgrep's library crates, snippet highlighting, open-at-line.
3. **Commit contents.** Tree-diff pipeline, blob memo, progress as commits
   scanned of total, open-commit-at-file-and-line.
4. **All worktrees.** Worktree enumeration, shared history pass, blob dedupe
   across worktrees, resource-budget pin.
5. **Refinement.** Search history, include and exclude globs,
   untracked/ignored switches, query refinement, the tree-sitter filter.
6. **Performance and documentation.** Benches, budgets, real-repository
   probe, user documentation.

## 6. Testing

- **Core:** unit tests for the byte matcher (literal, case folding, whole word,
  regex, cancellation, matches at block boundaries) and snippet windows.
- **Backend:** integration tests on temporary repositories for each source:
  ignored and untracked files, binary and oversized files, UTF-16 files,
  linked worktrees, merges, cancellation mid-run, stable ordering. Tests that
  need non-UTF-8 file names are gated off macOS.
- **State:** reducer tests for stale `seq`, cancel, clear, the pin, results kept through parking.
- **UI:** gpui tests for the shortcut toggling the dialog, focus restore,
  Escape keeping the search alive, the chip reopening the dialog. Add the
  shortcut to the table in `app/tests.rs`.
- **Performance:** criterion cases in `benches/performance/search.rs` with
  synthetic fixtures, a `deep-search-probe` example in
  `crates/gitcomet-git-gix/examples` for the pinned real repositories (git,
  bun, chromium), and budget entries for `perf_budget_report`.

## 7. Documentation

- `docs/deep-search.md`: user-facing description.
- `docs/shortcuts.md`: the new shortcut and the dialog's keys. This file is
  compiled into the in-app cheat sheet.
- `docs/architecture.md`: the deep-search message family and its cancellation
  rule, linked to tests.

## 8. Settled questions

| Question | Answer |
| --- | --- |
| Per window or shared state? | Per repository tab. |
| Is the regex byte API available? | Yes. The workspace `regex` 1.13.2 uses default features, and `regex::bytes` is not feature-gated. |
| Glob matching | In scope, with `globset`. gix's own glob and pathspec matchers stay out of it, which also keeps clear of the pathspec guard test. |
| Clock budget | State is at its cap (56 of 56). Share a `ReportThrottle` with history find; no new clock call. |
| Preview depth | No preview pane. Snippet and pointer in the row, full view by navigation. |
| Default limits | None up front. Decide in phase 6 from measurements. |

Found while checking: `python3 scripts/ci/scorecard.py check` already fails on
the current branch tip, independent of this work (`toast_host.rs::render` is
155 lines against a recorded 150, and `glob-super gitcomet-ui-gpui` is 372
against 370). Phase 1 should start from a tip where that is fixed.
