# Architecture and performance review verification

The architecture and performance review (A01–A15) and component review
(C01–C20) used `12283bbd`. The checks below cover the reported failures and
the workloads used to decide which changes to keep. See [Architecture](architecture.md)
for the current ownership rules.

## Protecting files and repository state

| Finding | What the regression tests exercise |
| --- | --- |
| A01 | Two conflicts share a filename. [The launcher](../crates/gitcomet-app/src/launch.rs) resolves relative and absolute targets from the invocation directory, including linked worktrees. It rejects escapes, Git metadata and symlinks. [CLI tests](../crates/gitcomet-app/src/cli/tests.rs) reject explicit headless options with `--gui` while allowing normal Git setup. |
| A02 | A [child with a file size limit](../crates/gitcomet/tests/standalone_tool_mode_integration.rs) attempting a 16 KiB write replaced the original 8 KiB file with just 4 KiB of new data on Linux. It now exits with code 2 and preserves all original bytes. [Recovery tests](../crates/gitcomet-core/src/filesystem/engine/tests/merge.rs) inject failures while staging, installing and restoring. They check modes, hard links and the reported recovery location. |
| A02 | [The focused editor](../crates/gitcomet-ui-gpui/src/view/panels/tests/shortcuts/staging_conflicts.rs) retains edits and retries a failed write or Git checkout filter. Export leaves the conflict open. [A stale deletion](../crates/gitcomet-ui-gpui/src/view/panels/tests/status_staging.rs) preserves the external edit. Explicit abort returns 1. [Headless auto-merge](../crates/gitcomet-app/src/mergetool_mode/tests.rs) computes one final result before replacement. |
| A03 | [Resolver saves](../crates/gitcomet-ui-gpui/src/view/panels/tests/status_staging/save_receipts.rs) track the submitted revision, encoding and repository opening. Tests delay replies, switch tabs, edit during saves, reopen paths, fail staging and retry against disk. A confirmed reload discards only the matching draft. A watcher refresh cannot consume that confirmation for a different file version. |
| A04 | [Status tests](../crates/gitcomet-git-gix/src/repo/status/tests.rs) stage and unstage with the prior index timestamp restored. Results agree with Git with and without checksums. Missing and corrupt indexes cannot supply cached staged rows. A verified index is shared within the scan. |
| A07 | [Linked worktree scans](../crates/gitcomet-state/src/store/tests/worktree_scanning.rs) distinguish unreadable status, cancellation, clean status and confirmed removal. The last known row and selected diff survive an outage. Even an open force-removal prompt rechecks the stale status. |
| C01 | [Tab retirement](../crates/gitcomet-state/src/store/tests/auth_prompt/retirement.rs) covers single and bulk close, move and failed open. Challenges arriving on either side of closure leave other repositories and clone prompts usable. |
| C02 | [Closing 1, 10 and 50 tabs](../crates/gitcomet-state/src/store/effects/persistence/tests.rs) previously replaced the session file 2, 11 and 51 times. Each changed batch now replaces it once. Tests cover ordering, explicit Forget, failed opens and shutdown with writes pending. [Session fixtures](../crates/gitcomet-state/src/session/repo_update.rs) retain native paths, backups and extension data. |
| C03 | [Interleaved windows](../crates/gitcomet-ui-gpui/src/view/settings_window/tests/preferences.rs) update independent fields and preserve explicit clears. Three [unchanged patches](../crates/gitcomet-state/src/session/tests.rs) now cause zero encodes and writes. Opening a window before the writer finishes still applies queued edits in order. |
| C04 | [Six Git-generated zero-context changes](../crates/gitcomet-ui-gpui/src/view/panes/diff/diff_cache/file_diff/tests.rs) improved from two correct alignments to six. Empty ranges keep the gap position. Nonempty ranges use checked subtraction. A [12-header matrix](../crates/gitcomet-ui-gpui/src/view/panes/diff/diff_cache/patch_diff.rs) covers display, paging and planning, including combined and malformed headers. |

## Interactive paths and component ownership

| Finding | Evidence |
| --- | --- |
| A05 | [Pausing the store worker](../crates/gitcomet-ui-gpui/src/view/panels/popover/tests/stash.rs) proves input returns before repository acquisition completes. A [refresh during a preview](../crates/gitcomet-ui-gpui/src/view/panels/popover/tests/stash/external.rs) releases the old slot and starts only the newest queued selection. |
| A06 | [Queue selection](../crates/gitcomet-state/src/store/tests/repo_management/worker_commands/ordering.rs) matched the prior ordering over 43,690 short arrival sequences. For 100, 1,000 and 10,000 deferred completions the classification count fell from 10,000, 1,000,000 and 100,000,000 to one per completion. The [store burst test](../crates/gitcomet-state/tests/worker_burst.rs) checks publication order. The bound assumes a finite burst. |
| A08 | [Cancelling a file walk](../crates/gitcomet-git-gix/tests/file_history_cancellation.rs) reaps the Git child and discards incomplete results. A fresh request follows renames. [Cache tests](../crates/gitcomet-git-gix/src/repo/log/tests/follow.rs) enforce 16 entries, 50,000 rows and an estimated 16 MiB per repository. Oversized walks still return every commit. |
| A09 | The [focused diff launch](../crates/gitcomet-app/src/launch.rs) hands the window the original string allocation, including for a patch larger than 1 MiB. |
| A10 | [Cold syntax selection](../crates/gitcomet-ui-gpui/src/view/panels/tests/syntax_recovery.rs) paints the selection before the read and accepts the latest valid highlight. [Source identity tests](../crates/gitcomet-core/src/domain/tests.rs) cover replacement at equal length and modification time. An in-place rewrite preserving both can escape this display check. Saves have separate content checks. |
| A14 | [Stash commands](../crates/gitcomet-ui-gpui/src/view/panels/popover/tests/section_menus.rs) share validation across pickers, sidebar and menus. [Drop confirmation](../crates/gitcomet-ui-gpui/src/view/panels/popover/tests/section_menus.rs) checks the active opening and entry again before dispatch. |
| C05 | A [10,000-hunk patch](../crates/gitcomet-ui-gpui/src/view/panes/diff/diff_cache/file_diff/tests.rs) used 79,999 runs and 5,474,288 bytes of run and offset storage. Coalescing uses 20,001 runs and 1,368,592 bytes for the same 79,999 split and 89,999 inline rows. [Git apply and reverse](../crates/gitcomet-core/src/file_diff/from_patch/tests.rs) preserve the unselected hunk. |
| C06 | [Streaming validation](../crates/gitcomet-core/src/text_format/utf8.rs) copied 64 MiB of complete chunks into scratch space. It now copies zero complete chunks and carries only partial characters. [Line indexing](../crates/gitcomet-ui-gpui/src/view/panes/diff/helpers/line_index.rs) checks every split, CRLF, tabs and distinct final-newline policies. |
| C07 | [The page cursor](../crates/gitcomet-ui-gpui/src/view/panes/diff/diff_cache/paged_rows.rs) loads three pages for a 260-row window crossing two boundaries. Owned traversal clones 260 rows and borrowed traversal clones none. File and patch rows match eager output at positions 255–257 and the short final page. |
| C09 | Seven picker adapters now read cached rows by index. For [50,000 rows and 100 moves](../crates/gitcomet-ui-gpui/src/view/panels/popover/rows_cache.rs) path clones dropped from five million to zero. Enter clones one selected row. An unselected menu cannot trigger the filtered creation action. |
| C11 | [Panel actions](../crates/gitcomet-ui-gpui/src/view/panels/tests/status_staging/conflict_panels.rs) check binary, keep, delete and ancestor choices against a real Git index. [Collapsed rows](../crates/gitcomet-ui-gpui/src/view/panels/tests/conflict/action_origin.rs) keep stable conflict identity, focus and side alignment. [Autosolve](../crates/gitcomet-conflict-resolver/src/autosolve.rs) visits only unresolved blocks. |
| C13 | [Hover placement](../crates/gitcomet-ui-gpui/src/view/hover_layout.rs) covers ties, viewport edges and pointers outside a small window. |
| C14 | [Deferred requests](../crates/gitcomet-ui-gpui/src/view/panels/popover/tests/deferred_requests.rs) preserve point and bounds anchors and stop on closed or replaced window roots. |
| C15 | [Open and reload](../crates/gitcomet-state/src/store/tests/repo_management/navigation.rs) both cancel superseded reads. Reload alone retains the working-tree diff. |
| C16 | [Shared byte affixes](../crates/gitcomet-core/src/word_diff.rs) preserve non-overlap and offsets inside multibyte characters. |
| C17 | [Branch lookup](../crates/gitcomet-git-gix/src/repo/remotes.rs) observes checkout, detached HEAD and reattachment on one handle. |
| C18 | [Revision paths](../crates/gitcomet-git-gix/src/repo/diff/tests.rs) share tree traversal and preserve the distinction between an entry ID and object metadata when the object is missing. |
| C19 | [Captured and streamed Git output](../crates/gitcomet-git-gix/src/util/tests.rs) round-trip a 4 MiB binary payload. [Child lifecycle tests](../crates/gitcomet-git-gix/src/util/process/lifecycle.rs) cover termination, cancellation, draining and error precedence. |
| C20 | [Cut files](../crates/gitcomet-ui-kit/src/clipboard.rs) keep their owner on the clipboard and read as plain files in other applications. GPUI runs drags to other applications itself. |

## Repeated work in the application

The counts below describe specific fixtures. The release comparison measures
whole interactions separately. Repeat the checks using the state and UI test
contexts. The large fallback paging measurements are opt-in.

| Finding | Workload | Result |
| --- | --- | --- |
| A11 | [1,000 selections with 1, 10 and 50 tabs](../crates/gitcomet-state/src/store/repository_registry/tests.rs) | Each case previously rebuilt the registry 1,000 times, visiting up to 50,000 entries. The same selections now rebuild it zero times. Reopening, parking, rebinding and retirement still publish the new targets. |
| A12 | [40 visible rows straddling a boundary](../crates/gitcomet-ui-gpui/src/view/panes/history/tests/refresh/window.rs) in a 32-lane graph | The window paints 512 rows instead of 1,024. Retained row structures and spilled lane storage fell from 262,144 to 131,072 bytes. This excludes labels, allocation headers and the compact author context. Late text reuses the geometry. [Reference comparisons](../crates/gitcomet-ui-gpui/src/view/panes/history/indexed_graph/performance_regression_tests.rs) also cover 1 and 5,261 lanes. |
| A13 | [Four edits during the settling delay](../crates/gitcomet-ui-gpui/src/view/panes/history/tests/find.rs) over 50,000 rows | Full scans fell from four to zero while typing. The settled query or Enter scans once. |
| A13 | [100,000 indexed matches](../crates/gitcomet-ui-gpui/src/view/panes/history/tests/find/dense.rs) with and without hidden stash helpers | The UI previously mapped all 100,000 hits into a vector with 1 MiB capacity on each delivery. It now shares the worker's visible chunks. A completed search can reuse all 400,000 bytes of raw positions on replay. |
| C08 | [60 cursor and scroll updates](../crates/gitcomet-ui-gpui/src/view/panels/tests/file_diff/navigation.rs) and [100,000-row providers](../crates/gitcomet-ui-gpui/src/view/panes/diff/diff_cache/file_diff/tests.rs) | After warm-up, 120 source scans and 120 visual stop builds became zero in the redraw test. Large providers return the same ranges. Tests check strict neighbors, equal-length replacement, wrapping, tab width, scrollbar markers and focus. |
| C10 | [10,000 local branches](../crates/gitcomet-ui-gpui/src/view/tests/branch_actions.rs) with the current branch last | Full command context went from 70,000 comparisons to 10,000. Toggle Sidebar went from 70,000 to zero. A [changed push URL](../crates/gitcomet-git-gix/tests/integration/tag_push.rs) requires a fresh tag request even if the fetch URL stays the same. |
| C12 | [60 editor scroll updates](../crates/gitcomet-ui-gpui/src/view/panels/tests/file_edit_scroll.rs) over 401 lines | The gutter previously revisited 24,060 lines. It now retains the measured offsets. A [100,001-line layout](../crates/gitcomet-ui-kit/src/text_input/wrap_tests.rs) retains fewer than 100 shaped slots in the test viewport. [Save completion](../crates/gitcomet-ui-gpui/src/view/panels/tests/file_editor/saving.rs) matches one batch to the original buffers. |

### A15 and the fallback history path

The Gix backend builds an index for normal history browsing. The [viewport](../crates/gitcomet-ui-gpui/src/view/panes/history/viewport.rs)
requests another fallback page only if the matching index is missing and no
index load is running. This experiment deliberately kept paging to 50,000 rows.

The [reducer fixture](../crates/gitcomet-state/src/store/tests/external_and_history/paged_growth.rs) starts at 200 commits and appends 249 pages
of 200. Holding the displayed page through each append forces 6,225,000 earlier
commit records to be copied. With an unshared page, no earlier records are
cloned. Both versions share the text. The change in `f5dac9fdf` sizes a new
buffer for the combined page and copies an incoming shared page directly into
it. When the existing page is unique it grows in place if possible.

These are calls during the 249 reductions, measured with an isolated
`stats_alloc::Region` in the same fixture on the parent revision and the change.
The two inputs were retained independently. The growth column counts calls to
reallocate an existing buffer.

| Display holds previous page | Backend holds next page | Allocations before → after | Growth before → after |
| --- | --- | ---: | ---: |
| No | No | 1 → 1 | 223 → 223 |
| No | Yes | 250 → 1 | 223 → 223 |
| Yes | No | 499 → 499 | 249 → 0 |
| Yes | Yes | 748 → 499 | 249 → 0 |

An independent Heaptrack capture of the two uncached-input cases found
970 allocation and growth calls in `log_loaded` before and 721 after. Peak
heap across the test stayed at 19.71 MB.

The [presentation experiment](../crates/gitcomet-ui-gpui/src/view/panes/history/tests/base_cache/paged_growth.rs) constructs 6,275,000 rows over all
250 pages. A linear-only prototype can retain immutable chunks, recompute
the trailing boundary and build 50,498 rows. The test checks the final graph,
author initials and stable anchors against a full rebuild. The prototype
rejects merges and missing links and omits the cost of joining the chunks
for display. Keep it as a benchmark. Adopting it would require a representation
that corrects earlier merge edges and serves arbitrary row access. The current
measurements do not establish that cost for typical indexed sessions.

Run the fallback measurements individually with other work idle.

```sh
cargo test --locked -p gitcomet-state --lib -- paged_history_snapshot_growth --ignored --nocapture --test-threads=1
cargo test --locked --profile ci-test -p gitcomet-ui-gpui --lib -- paged_growth:: --ignored --nocapture --test-threads=1
```
