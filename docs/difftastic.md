# Difftastic

GitComet offers two diff engines: **Line by line** and **Difftastic**. Difftastic compares parsed syntax and highlights changed tokens. The existing line engine remains the default.

## Choosing an engine

Select **Global Settings → Diff → Diff Engine** to change the global default. The diff viewer's cog offers **Use default**, **Line by line**, and **Difftastic**. A viewer override survives file navigation, stays local to that viewer, and resets when the viewer closes. It is not saved with the session.

The engine is independent of presentation:

| Control | Choices | Effect |
| --- | --- | --- |
| Diff Engine | Line by line / Difftastic | How changes and line alignment are computed |
| Layout | Split / Inline | How the two sides are arranged |
| Content | Collapsed / Full | Whether unchanged regions are folded |

Only the changed tokens are highlighted; a changed line keeps the plain background, and its line number shows the change. A line whose own side has no changed tokens is not shown as removed or added: Inline shows such a pair once, from the side that changed, with both line numbers. An added or removed final newline is not a token either, so it changes no row. Split keeps both source texts side by side, including formatting that Difftastic considers structurally unchanged. In collapsed mode, a formatting-only comparison shows **Difftastic - Collapsed mode** and **No syntactic changes; text differs** on the main canvas, with **Show full text** and **Show line changes** actions. Ignore whitespace and Ignore case are unavailable while a structural result is displayed; the saved preferences remain intact. Show line changes selects the line engine with whitespace shown; when the viewer's engine changes again or the viewer closes, the whitespace mode returns to what it was.

If Difftastic cannot compare a file, the viewer uses the line engine and displays the reason. Unsupported languages, parse errors, resource limits (size, complexity, nesting depth, time), and internal Difftastic failures can cause a fallback. Unlike the Difftastic command-line tool, GitComet does not compare Fortran structurally, and it still compares F# and Smali, which the tool dropped in 0.72. The user's engine preference stays selected. Image and binary views retain their existing behavior. In the [merge tool](merge-tool.md), Difftastic only decides which words are highlighted. It compares each side with the base, or both sides with each other where there is none, and the merge itself goes line by line.

Standalone GUI file comparisons also use full sources and support both engines. Regular UTF-8 file pairs up to the source limit are eligible. Directory, patch-only, non-UTF-8, binary, symlink, oversized, mode-change, and BOM-change inputs retain the patch view. Before/After labels are preserved separately from the language-detection filename.

## Ignoring case in line comparisons

**Line by line** compares case by default. Turn on **Ignore case** in the diff viewer to ignore changes in capitalization. In **Full** mode, **Inline** shows the new spelling once with both line numbers. **Split** keeps each side's spelling without highlighting the case change. If `SELECT name` becomes `select email`, the word highlights cover `name` and `email`. The search box has its own case setting.

In **Collapsed** mode, lines that differ only by case are hidden, even beside other edits. The line numbers still refer to the original files. A hunk that changes only capitalization shows **Only letter case differs.** Use **Show changes** to see both spellings highlighted for that hunk. **Hide changes** folds it again. The rest of the file stays in Ignore case mode.

Right-click a hunk or use **Hunk actions** on the empty view. **Stage hunk**, **Unstage hunk**, and **Discard hunk** apply the entire Git hunk, including ignored changes in capitalization. Selected-line actions affect only visible edits, including case changes you have revealed.

## Partial stage, unstage, and discard

Select whole source lines or act on a structural change block. Token-level patch actions are not supported. A side-only selection includes only that side. A gutter button, or a right-click without a selection, on a pair changed on one side acts on both of its lines. Structural blocks exclude display context and do not expand to enclosing Git hunks.

GitComet prepares the exact Git patch for those whole lines and applies it at once, as the line engine applies its line and hunk actions. A queued action is rejected if its repository, target, viewer, or source generation changes before the worker starts applying it. The worker then revalidates the sources and attributes; a changed snapshot is rejected with a notice to try again on the current diff. An application lock excludes GitComet's other index and worktree changes and editor saves during validation and application; fetches and pushes do not hold it. External programs do not participate in that lock.

These actions preserve unrelated edits, line endings, and missing final newlines. Existing restrictions on managed payloads and linked-worktree partial actions remain in place.

## Building and packaging

GitComet uses [Difftastic `73772ca`](https://github.com/Wilfred/difftastic/commit/73772cae1be347af12d8628220679253bab589d8) from December 3, 2026, an unreleased 0.73.0 snapshot. It supports Python 3.15 lazy imports. Its lower graph limit reduces peak memory use and can cause heavily edited files to fall back to line-by-line comparison sooner than in 0.72.0.

Difftastic and its grammars are listed under **Global Settings → Links → Open source licenses**. The [vendoring notes](../vendor/README.md#difftastic) record the exact revision and upgrade procedure.

## Runtime contract

GitComet links a trimmed copy of Difftastic as a Rust library (`vendor/difftastic`; its changes are listed in `vendor/README.md`) and runs it in-process through `crates/gitcomet-difftastic`. It renders native paged rows from Difftastic's line alignment and changed-token byte ranges. Difftastic does not supply applicable Git patches; partial actions use GitComet's separate Git patch pipeline.

Each comparison allows 1,000,000 bytes per source, 2,000,000 graph vertices, syntax trees 1,000 levels deep, and five seconds. Queue wait is excluded. To limit peak memory use, GitComet runs one comparison at a time on its own thread with a 4 MiB stack. Obsolete work is cancelled and stops within about half a second. Difftastic reads no environment variables. A panic inside Difftastic becomes a fallback, not a crash report. The adapter validates zero-based source lines, UTF-8 byte ranges, and complete source coverage, and preserves carriage returns.

The hosted pane API exposes `DiffEngine`, `DiffPaneOptions.engine_override`, and `DiffPane::set_engine_override`. Hosted and repository viewers share prepared engine results, source-line anchors, cancellation, and engine-aware cache identity.

An extension can call `DiffPane::prefetch_target` with the committed file it expects to open next. For Difftastic the pane prepares one file in the background and reuses its rows when the selected file, patch and settings match. Visible comparisons take priority. The host skips working-tree targets, managed large files and blobs above Difftastic’s byte limit.
