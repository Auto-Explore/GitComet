# Indexed history performance

The index stores topology and sparse probable-stash positions. Commit dates come
from range metadata. Large indexes use cached 64-bit prefixes for construction
and a 16-bit fanout table for full-ID lookup; the builder reports temporary sort
and parent storage separately from retained bytes. Range reads decode each object
once and retain the walk's parent order, including shallow and filtered edges.

The graph frontier maintains target lookup, ordered free columns and palette
occupancy. Its transition output describes affected lanes without materializing
paint arrays. Full-history attribution and span construction, and skipped
checkpoint prefixes, use those transitions. Checkpoints store explicit occupied
columns with 32-bit targets and compact attribution records. The stride remains
1,024 rows. The original frontier is retained only in tests as an oracle.

Graph windows, absolute selected-lane spans, metadata blocks and ref decorations
have independent cache dependencies. Geometry reuse checks the projection,
effective branch-head positions and resolved HEAD. Ref renames can reuse geometry
while recomputing attribution. Progress and unrelated block completions retain
the text/graph window and comparison cards. Tag visibility is part of the
decoration key, including when the tag revision is zero.

A [graph window](../crates/gitcomet-ui-gpui/src/view/panes/history/indexed_graph.rs)
paints the displayed rows. Extra rows needed to decide whether to repeat
author initials keep only the lane information used for that decision.
When commit text arrives later, the presentation reuses the same graph rows.
Looking up a selected lane outside the displayed window can replay a single
row without evicting the displayed geometry.

Near the first and last blocks, a narrower viewport can already fit inside
the current or pending window. The [view](../crates/gitcomet-ui-gpui/src/view/panes/history/indexed.rs)
reuses that window while it depends on the same text blocks, presentation,
selection and tags. A smaller set of source blocks releases the extra rows.
Returning to displayed rows cancels a jump that could replace them.

[Find](../crates/gitcomet-ui-gpui/src/view/panes/history/find.rs) highlights
visible text as the user types. A paged history waits for typing to settle
or for Enter before scanning all loaded rows. An indexed search uses the
displayed projection and stash labels together, even if a refresh fails.
The [search worker](../crates/gitcomet-state/src/history_find/cache.rs)
publishes sorted chunks of 32-bit positions. When raw and visible positions
agree, they share the same allocation. Otherwise the worker maps the hits
and omits hidden helpers. The store and view share the visible chunks.
Replaying a completed query can reuse the raw chunks and checks for
cancellation between them.

History lanes stay 28 design pixels apart at the default font size. The
font and UI scale determine lane spacing and node size. Loading more history,
scrolling and resizing the graph leave that spacing unchanged. Overflow
lanes share one line at the right edge. When that line would touch a
full-size author disc, it shares the last visible lane until there is
room. Commit rows, worktrees, author hover targets and dotted ref leaders
use the same device-pixel grid.

Straight runs use quads. The painter combines matching runs above and
below the row center before clipping and dashing them. A change of color
or dash style keeps the two halves separate. At a junction, each half of
a row orders the turns on each side by distance and draws a cubic curve
per distinct destination.
Consecutive turns of the same color reserve their vertex buffer together
and share one path submission. Solid and dashed turns sample the same
cubic. The painter takes more samples at higher display densities and
near sharp bends. Tests check that the approximation stays within a
quarter of a device pixel. The minimum vertical tangent grows with the
square root of the span, up to the height of the half row. The other
control point compensates to keep adjacent turns apart. At a crossing
the painter cuts a six-pixel opening in the vertical line, widening it
for steeper bends and thicker strokes. Both halves of the row share the
cuts, so a crossing near the row center leaves the background visible
on both sides of the curve. Joins keep their endpoints.

Local lanes use eight logical pixels of ink and five of space. The
pattern follows arc length around bends. At a row boundary its phase
matches the straight lane, including across inserted worktree rows.
The list position anchors the pattern so scrolling moves it with the graph.

At integer display scales, a straight dashed run at least one period
long uses one GPUI border quad. The quad spans complete dashes. A content
mask clips it to the row and any crossing gaps. GPUI rounds the number
of periods down and fits them to the quad. A small allowance in the
requested gap keeps rounding from dropping a period. The fitted gap
remains five pixels. At fractional scales the pitch can fall between
device pixels, so the painter snaps each dash separately. Short runs
also use individual rectangles.

When a node shares the edge with an unrelated lane, the lane retains
its color and stops four logical pixels short of the icon. The painter
checks each half of the row independently. A real join above the icon
or a merge into an existing lane below it still reaches the node.
Worktree changes connect to their commit with a dashed line. When
that connector also lands on the edge, it takes the lower half of the row.

The painter offsets each sample along the normal and extends each edge
by one device pixel. Each half of the stroke uses the signed inset `d`
in device pixels, positive inside the stroke. GPUI's path shader evaluates
`x² − y` divided by its gradient length. Sending `(d / 32, d)` keeps the
x gradient above GPUI's solid-fill cutoff while placing the zero crossing
at the stroke edge. This gives both edges a smooth one-pixel transition
in the existing draw pass.

When several branches share the edge, the selected branch takes precedence
on both straight runs and curves.
Nodes retain their own layer above the curves.

Selection follows the logical column over its connected span of rows.
Separate columns can share a palette entry or land on the same screen
pixel. The painter checks the selected column directly before choosing
the last eligible line at the edge. The sidebar matches the branch
that owns the selected lane, even when its tip has scrolled out of view.

For a cached commit, a binary search of the lane spans and a lookup in
the shared branch decorations let the row and its lane change in the same
frame. The worker resolves selections outside the cache. Returning to a
cached row cancels an obsolete selection request for the same graph.

The merge node keeps the receiving branch's color. Each line to a parent
uses the color of that parent, even when it takes over a lane at a branch
tip or sits outside the current window. The graph walk records the parent
row, column and color of each merge path. When two branches use the same
column on opposite sides of a merge, their highlights stop at the junction
even if they share a color. When a line already leads to the parent in
the same column, color and dash style, the first merge curves directly
into it at the merge row. Additional paths and changes in color or dash
style can use a spare gap between lanes. A separate line passes through
any worktree rows and bends into the parent on the parent's row.

The graph counts ordinary joins first. If two curves already enter the
parent, further merges join the existing lane on their own rows. This
also happens when no gap clears both neighboring author discs. The saved
checkpoints, selection spans and branch labels keep the original lane
identities.

Selecting a merge highlights its own lane, its direct parents and the lines
connecting them. On a side branch the highlight stops at the parent node.
Selecting an ordinary commit highlights its own lane. Merge curves that
join that lane stay dim, even when they end at the selected commit.
For each direct parent the graph keeps the endpoint and route from the
selected merge. When merges share a parent, only the selected connection
lights up, including where it joins a shared line in a narrow graph.
The sidebar still follows the selected commit's branch.

Selections and squash plans share their ID arrays. Shift selection transfers its
materialized range into the selection. Large comparison ordering runs on the
background executor; the store worker prepares squash eligibility once per
selection/topology revision. Only visible comparison cards resolve metadata.
Small comparisons remain ready in their first frame. Refreshes compute nearest
survivors only after the current anchor disappears, keep the old view interactive,
and recheck the current anchor before publication.

## Searching changed lines

Searching changed lines has to read the files each commit changed, so its
answers are kept apart, in a [cache of its own](../crates/gitcomet-state/src/history_find/changed_lines.rs).
It holds the last finished answer and the last interrupted one, moves both
onto a new index by commit id and then checks only the commits without an
answer. A longer query checks only the matches of the shorter one. The
answers survive a search in another repository and are freed when the bar
closes.

The [backend](../crates/gitcomet-git-gix/src/repo/log/changed_lines.rs)
compares the hashes of the matching lines in both versions of a file instead
of running a line diff; a merge compares which lines each parent has. Each
version is the new side of one commit and the old side of the next, so it
keeps up to 32 MiB of these hashes by blob id to avoid reading a blob twice.
It reads through a store of its own and reopens it as the data read adds up,
so packs do not stay mapped while a long search passes over them.

The first search in a new process, with the unoptimized test build on a busy
Linux machine (2026-12-22). A release build should be faster:

| Repository | Commits searched | Time | Peak resident memory |
| --- | ---: | ---: | ---: |
| GitComet | 908 | 24.7 s | 206 MiB |
| react | 6,000 | 27.8 s | 153 MiB |
| zed | 6,000 | 54.1 s | 235 MiB |

## Measurements

The recorded paired backend results
contain five before/after samples, pinned HEADs, ref digests, commit-graph hashes,
CPU and profile. These are optimized **test-profile** measurements on a shared
developer workstation, not dedicated-runner shipping limits.

| Repository | Commits | Median index seconds, before → after | Retained MiB, before → after | Median 256-row read p50 ms, before → after |
| --- | ---: | ---: | ---: | ---: |
| chromium | 1,922,916 | 7.350 → 5.347 | 80.8 → 63.1 | 3.44 → 1.88 |
| git | 83,182 | 4.233 → 4.053 | 4.8 → 4.0 | 2.74 → 1.61 |
| bun | 72,926 | 4.679 → 4.557 | 4.7 → 3.8 | 3.46 → 2.26 |

Chromium's pooled range-read p95 increased from 3.82 to 4.62 ms. Its first-touch
reads became more expensive, consistent with moving object reads out of index
construction. Warm reads improved. The other two snapshots have no commit-graph,
and their index-build time is largely unchanged.

| Repository | First-touch read p95 ms, before → after | Warm read p95 ms, before → after |
| --- | ---: | ---: |
| chromium | 3.996 → 5.342 | 3.717 → 2.029 |
| git | 3.261 → 1.877 | 3.233 → 1.864 |
| bun | 3.970 → 2.684 | 3.972 → 2.640 |

These are medians of five runs, each containing ten first-touch and thirty warm
256-row reads. Do not infer draw time from path counts or graph replay time.

## Frame and release measurements

The frame samples record five
paired runs at 5,261 frontier lanes and 80 graph pixels, plus one-pair width/scale
controls. The viewport displays 38 rows with the renderer's bounded overscan.

| Optimized test profile, default graph width | Before | After |
| --- | ---: | ---: |
| Median run draw p95 | 290.07 ms | 14.63 ms |
| Median run combined wheel/publication/draw p95 | 571.94 ms | 29.66 ms |
| Allocation operations per draw | 2,903,857.40 | 10,352.00 |
| Allocated bytes per draw | 2,861,201,251.70 bytes | 6,068,177.30 bytes |

Five separate release runs had a median draw p95 of **4.38 ms** at the
default graph width. This is below 16.7 ms on this workstation; dedicated-runner
calibration remains outstanding. These CPU draw timings exclude GPU/compositor
presentation. The default-width painter emitted 400 paths per frame.

The narrow two-million-row control had a median graph build of 291 → 321 ms and
first-touch 256-row window p95 of 0.170 → 0.195 ms. This modest narrow-graph
regression accompanies the wide-graph gains.

At 150% scale, minimum/default/wide graph cells emitted 80/400/1,200 paths per
frame, matching the corresponding 100% cases. Corrected scale controls use the
test profile and one pair per case. Their draw p95 values were 16.18/44.61/15.77 ms
amid substantial background-workstation noise; they do not establish timing
budgets. Recorded release cases use 100% scale. Earlier probes that configured
the view scale without applying it to the test window are retained only as
discarded samples in the JSON.

The release Criterion results
include narrow and wide construction, first touch, warm reuse, distant jumps,
changing selections, SHA-1/SHA-256 IDs, allocations and checkpoint payload bytes.
The eight 100k/2M phase probes are included in the frame results. At two million
rows and 5,261 lanes, combined index/graph construction took 1.41 seconds in the
test profile, with 191,526,448 bytes of checkpoint payload and a first-touch
40-row window p95 of 1.41 ms. Checkpoint payload estimates exclude Arc headers.

## Reproduction and budgets

- `cargo test -p gitcomet-core --lib history_index` checks SHA-1/SHA-256,
  random IDs, prefix collisions and the fanout threshold.
- `cargo test -p gitcomet-git-gix --test integration indexed` exercises all
  history modes, author filtering, commit-graph present/absent, shallow histories,
  timestamp parity, stash shapes, cancellation and object-read counts.
- `cargo test -p gitcomet-state --lib indexed_history` checks range concurrency,
  the 32-block bound, malformed responses, stale replies and shared selections.
- `cargo test -p gitcomet-ui-gpui --lib indexed_history` checks bounded work,
  decorations, graph reuse, comparison invalidation and refresh handoff.
- The `transitions_and_restored_checkpoints_match_original_frontier` and
  `checkpoint_windows_match_continuous_graph_and_attribution` UI tests compare
  geometry, attribution, spans and selected highlighting with the original.

The ignored `indexed_history_wide_graph_phase_benchmark` measures production
100k/2M graphs at 1, 64, 512 and 5,261 columns, and reports retained topology,
checkpoint bytes and first-touch/warm p50/p95/p99 window latency. The ignored
`indexed_history_real_frame_benchmark` feeds real GPUI wheel events, waits for
window publication and draws 38 rows. Set `GITCOMET_BENCH_GRAPH_WIDTH`,
`GITCOMET_BENCH_GRAPH_PIXELS` and `GITCOMET_BENCH_UI_SCALE` at setup to sweep
widths and UI scales. The normal wheel/thumb refresh test covers thumb input.

`cargo bench -p gitcomet-ui-gpui --features benchmarks --bench performance -- indexed_history`
uses the shipping release profile and existing allocation sidecars. Set
`GITCOMET_BENCH_COMMITS=2000000` for the large suite. `build_graph`, `first_touch`,
`warm` and `distant_jump` are distinct Criterion cases. Backend paired runs use
`scripts/profiling/benchmark-indexed-history.py` with two compiled integration-test binaries
and three `--repository` arguments. It rejects changes to refs or commit-graph
files during the five paired runs and alternates execution order.

`changing_selection` measures a fixed viewport with a changing off-screen anchor.
Warm sidecars include allocations, retained index bytes, estimated peak index
construction storage, checkpoint bytes and paint-row materializations. Peak index
storage is a conservative topology estimate, including external-parent capacity
growth, rather than a measurement of the process RSS.

`scripts/profiling/benchmark-indexed-history-frames.py --before BEFORE --after AFTER
--profile test --output OUTPUT` runs five alternating pairs of the ignored GPUI
frame probe. It records binary hashes, the 20k-commit fixture, the 38-row viewport,
100 frames per sample, draw and input/publication latency, and draw allocations.
At the standard font size, use `--case 5261:34:100`, `--case 5261:104:100`
and `--case 5261:398:100` for the minimum, default and maximum graph widths.
Use `--case 5261:104:150` to check the default at 150% UI scale. Compile
both binaries before starting the samples.

Set `GITCOMET_BENCH_GRAPH_MERGES=1` for both binaries to give every lane
after the first a second parent in the first lane. Try `--case 8:239:100`
for a busy graph with eight visible lanes or `--case 8:104:100` for the
same history in a narrower column. Merge runs write sidecars under
`indexed_history_merge_frames`. Leave the variable unset for parallel
lanes. By default all tips are local and the graph draws dashed lines.
Set `GITCOMET_BENCH_PUBLISHED=1` to put a remote ref on every tip and
measure solid lines. Confirm both binaries support the requested fixture
before comparing them. Older builds can silently ignore these variables.
For solid lines, check that both sidecar paths prefix the column count
with `published_`.

Set `GITCOMET_BENCH_CACHED_VIEWS=1` to enable view reuse as in the application.
Add `GITCOMET_BENCH_NO_REFRESH=1` to measure a wheel event without forcing
an extra window refresh.

For archived-source builds, use separate `CARGO_TARGET_DIR` directories; the
pairing scripts reject identical binaries and record their hashes.
These measurements exercise GPUI
layout and path submission in its test platform; they exclude compositor and GPU
presentation latency.

On the dedicated runner, archive five accepted **release** Criterion roots and
run `scripts/profiling/calibrate-indexed-history.py --runs ROOT1 ROOT2 ROOT3 ROOT4 ROOT5
--runner NAME --output baseline.json`. Set `GITCOMET_INDEXED_HISTORY_BASELINE`
(or the workflow's `PERF_HISTORY_BASELINE`) to that file. The existing budget
report then limits each calibrated case to 125% of its five-run median. Invalid
or non-release calibration is rejected. No dedicated-runner calibration is
invented from these workstation test-profile results. The warm scrolling draw
p95 target remains 16.7 ms, to be validated on that runner.

The workflow runs deterministic regressions in a separate job that fails on a
regression. Shared runner timings remain alerts; dedicated runner timing reports
use strict mode.
Work counters require tests/the benchmark feature and an opt-in capture. They
compile away in shipping builds and never read environment variables per row.

## Follow-up: bounded painting, exact checkpoints, cached parent resolution

Changes on 2026-09-12, each with a deterministic test:

- The painter coalesces lanes by displayed column: columns before the edge each
  win outright, the pinned tail is resolved by a backward scan that stops at its
  winner, and rows carry `from_node_cols` so lanes born at the node that land on
  the edge line need no scan. `displayed_column_coalescing_matches_generic_coalescing`
  checks every winner and its order against the hash-based coalescing over random
  frontiers, widths, joins, connectors and selections.
- Checkpoints are collected at exact capacity and restores are pre-sized
  (`checkpoints_carry_no_capacity_slack`, in both the walk and the graph).
- Index construction keeps its sorted prefix cache through parent resolution, so
  a bucket is a few contiguous cache lines and only the final full-ID check reads
  the ID table (`large_index_resolves_external_and_colliding_parents_through_the_prefix_cache`).
- `HistoryProjection::raw_position` is one partition point instead of a binary
  search over partition points, `IndexedGraph::step` maps each row once, and
  per-frame block bookkeeping steps by block
  (`sparse_projection_maps_thousands_of_hidden_rows_both_ways`,
  `block_stepping_matches_a_row_by_row_scan_across_hidden_rows`).
- Integration-branch containment bitsets and checkpoint labels are reused across
  rebuilds while their inputs hold still, so a divergence-only ref change no
  longer replays the graph
  (`integration_containment_and_labels_are_reused_when_their_inputs_hold_still`).
- The stored index shares the log snapshot's allocation, so snapshot equality is
  a pointer comparison (`built_index_shares_the_log_snapshot_allocation`).

Same workstation and harnesses as above; "before" is commit 9b217890.

| Case | Before | After |
| --- | ---: | ---: |
| Release draw p50, 64 / 512 / 5,261 lanes, 80 px | 1.75 / 1.94 / 4.30 ms | 1.69 / 1.68 / 1.73 ms |
| Release draw p95, same | 1.90 / 2.35 / 4.65 ms | 1.72 / 1.72 / 1.85 ms |
| Test-profile draw p50, same | 5.48 / 4.18 / 16.43 ms | 2.78 / 2.67 / 2.67 ms |
| Allocations per release draw | 9,051 | 8,896 |
| Checkpoint payload, 2M rows × 5,261 lanes | 191,526,448 B | 123,042,752 B |
| Index + graph construction, 2M rows, width 1 / 5,261 | 1.33 / 1.45 s | 0.68 / 0.75 s |
| First-touch 40-row window p95, 2M rows × 5,261 lanes | 1.21 ms | 1.12 ms |
| `finish()` at 1,922,916 rows, release scratch harness | 0.823 s | 0.175 s |
| Sequential row mapping, 2M rows, 200 / 2,000 hidden rows | 0.39 / 0.87 s | 0.05 / 0.07 s |
| Graph rebuild after a divergence-only ref change, 2M rows | full replay | 0.001 s, zero walks |

The ignored `history_index_finish_phase_timing` and
`integration_containment_walk_timing` tests reproduce the last two rows in-tree.

## Follow-up 2: quads for straight lanes, one layout node per row

Profiling the release frame benchmark after the follow-up above put about 90%
of samples inside GPUI (taffy layout, bounds tree, style refinement, element-id
hashing) and 10% in the allocator; the graph painter was under 3%. Sweeping
`GITCOMET_BENCH_ROWS` (4 versus 38 visible rows on the same binary) showed the
history rows themselves cost 0.86 ms of a 2.69 ms test-profile frame, with
about 114 allocations and 89 KB per row, most of it lyon tessellation of
straight lane segments.

- Straight vertical lane runs are painted as quads: the same rectangle a
  butt-capped stroke yields, without a tessellated path per segment. Only
  elbows and join stubs remain paths. Quads paint under paths within a layer, so
  on the collapsed edge line an elbow now covers a straight run that used to
  be painted after it; nothing else changes.
  (`indexed_history_actual_paint_paths_are_bounded_by_displayed_columns` now
  asserts straight rows tessellate nothing.)
- Rows in the indexed viewport position themselves absolutely instead of each
  sitting in a wrapper layout node.
- The benchmark's `GPUI window rebuild request` probe measured the UI-thread
  cost of handing the shown window to a rebuild at about 12 µs, so sharing the
  window across threads was not pursued.

| Case, 80 px graph, before → after | Test profile | Release |
| --- | ---: | ---: |
| Draw p50 at 38 rows, 64 lanes | 2.69 → 2.49 ms | 1.69 → 1.54 ms |
| Draw p50 at 38 rows, 5,261 lanes | 2.67 → 2.42 ms | 1.73 → 1.56 ms |
| Draw p50 at 4 rows, 64 lanes | 1.83 → 1.84 ms | — → 1.17 ms |
| Allocations per draw, 38 rows | 10,199 → 7,169 | 8,896 → 5,987 |
| Allocated bytes per draw, 38 rows | 6.06 → 3.27 MB | 5.61 → 2.86 MB |
| Tessellated paths per frame | 400 → 0 | 400 → 0 |

### What the benchmark's default frame overstates

The test binary mounts the shell views uncached (`stable_cached_views_enabled`
is false under `cfg(test)`), and the measured draw forces `window.refresh()`.
Shipping builds wrap the title bar, action bar, tabs bar, status bar, sidebar,
main pane and details pane in `AnyView::cached`, and a wheel event only
notifies the history view, so a scroll frame reuses every other pane's
prepaint and paint and lays out only the dirty subtree. `GITCOMET_BENCH_CACHED_VIEWS=1`
opts the benchmark into the shipping configuration after setup and
`GITCOMET_BENCH_NO_REFRESH=1` times that notify-only frame:

| Shipping-shaped frame, 80 px graph | Test profile | Release |
| --- | ---: | ---: |
| Draw p50 at 38 rows, 64 lanes | 1.29 ms | 0.84 ms |
| Draw p50 at 38 rows, 5,261 lanes | 1.30 ms | 0.85 ms |
| Draw p50 at 4 rows, 64 lanes | 0.79 ms | 0.50 ms |
| Allocations per draw, 38 rows | 3,015 | 2,509 |
| Refresh frame (hover change) at 38 rows, cached views | — | 1.59 ms |

So a release scroll frame costs about 0.84 ms, of which the rows are about
0.34 ms, roughly 10 µs each; the rest is the window's own layout and the cached
placeholders. A hover change or tooltip forces a refresh frame at about twice
that. Lane count no longer matters.

## Follow-up 3: memory on large repositories

Measured with the ignored backend benchmark, which now reports resident and
peak-resident memory from `/proc/self/status`, on the chromium checkout
(1,922,916 commits, 66 GB of packs, a commit-graph chain):

| Phase | Resident MiB | Peak MiB |
| --- | ---: | ---: |
| Repository opened | 8.7 | 8.7 |
| Index built (59.1 MiB of index) | 222 | 707 |
| Forty 256-row blocks read | 406 | 707 |
| Every block read once, before this follow-up | 1,906 | 1,906 |
| Every block read once, after | 891 | 896 |

Three things stand out. The build's peak is gix's date-order topology walk,
which computes in-degrees over every commit before yielding, plus the mapped
commit-graph; the builder's own tables are the 59 MiB that remain. The heap
structures are modest: at two million rows and 5,261 lanes the checkpoints are
now 51 MB and the lane spans 0.45 MB. What grows as a large history is scrolled
is the pack mapping: every page of a pack that a commit read touches stays
resident until the mapping is dropped, and `unsafe_code = "forbid"` rules out
advising the kernel directly.

- Indexed range reads now go through a dedicated object store that is re-opened
  every 64 blocks (`range_reader_repo`). Dropping the previous store unmaps its
  packs; a fresh open costs a config parse. Warm block reads stayed at 2.1 ms
  p50 and `indexed_range_reads_reopen_their_object_store_every_sixty_four_blocks`
  pins the cadence and result equality. The remaining growth is dominated by
  pack index pages, which every lookup re-touches: chromium's nine `.idx` files
  total 974 MB and its commit-graph 123 MB, and there is no multi-pack index.
- Checkpoints store one target and one colour per column, five bytes a column,
  instead of a twelve-byte record per live lane carrying its column and a lane
  identity; only the main lane's column is kept, since the identity is compared
  with nothing else. 2M rows × 5,261 lanes: 123,042,752 → 51,359,273 bytes,
  first-touch 40-row p95 1.14 → 1.13 ms. `dense_checkpoints_keep_holes_and_the_main_lane`
  checks hole reuse and head handling across restores against the oracle.
- The finished index shrinks its tables to size: 63.1 → 59.1 MiB at chromium
  scale (`finished_index_retains_no_growth_slack`).

Further index compaction, not done: splitting parents into a first-parent
column plus an overflow table for merges would save about 6 MiB of the 59 on
chromium at unchanged lookup cost with a rank bitset; referencing IDs by
commit-graph position instead of storing the 20-byte table would save about
30 MiB where a complete commit-graph exists, at the cost of a fallback path and
ID reads through the mapped graph.

## Verification

The full core, state, backend log-integration and GPUI library suites passed:
557, 884, 51 and 3,781 tests respectively. The budget reporter's 111 tests also
passed. Ignored performance probes were run separately. Workspace targets with
the benchmark feature compiled, shipping libraries passed Clippy with warnings
denied, and formatting and whitespace checks passed.
The budget reporter accepted the recorded release draw sidecar (4.386 ms p95
against 16.7 ms) and the warm graph sidecar (zero paint-row materializations).

Deterministic coverage includes zero timestamp-only reads in first-parent mode,
one lookup per range commit, zero paint rows during full construction and skipped
prefix replay, independent window and comparison invalidation, unchanged
decoration reuse, shared 100k selections, bounded emitted paths, and the existing
32-block/two-request/stale-result contracts. Generated and targeted graph cases
compare transitions, checkpoint restoration, attribution, spans and selection
highlighting with the retained original algorithm.

## Shared reads and compact text (2026-10-04)

Repository ownership now has three levels. A weak common-directory registry
finds common-repository owners of compatible object stores and immutable history
topology; a weak working-tree
registry reuses backend handles for matching `RepositoryOptions`. Each window
still owns its selections, graph presentation, publication sequences, progress
subscriptions and cancellation. Watchers remain independently owned, and full
activation refreshes remain enabled.

Both registries compare canonical paths and open filesystem identities. A
repository replaced at the same path cannot inherit the old registration. Store
compatibility includes object format, replacement mappings and their reference
namespace, recursively resolved alternate stores, trust and effective store
configuration. Attaching an object store preserves the working tree's own refs,
configuration and parsed index. LFS/annex detection, attributes, storage paths,
status and working-file caches stay with that working tree.

Each history request resolves its own HEAD, references and configuration. Its
exact query includes the common identity, object interpretation generation,
mode, normalized author filter, resolved tips and shallow boundaries. Excluded
references (the product's fixed list and the user's
[hidden refs](hidden-refs.md)) are left out before the tips resolve, so requests
that start from the same commits share results, and a new ref in a hidden
namespace keeps the tips cache and the built index. Matching all-branches requests across linked
worktrees share an index. Different HEAD-based histories and author filters stay
separate. Registrations coalesce before the build queue; each requester receives
progress and can leave independently. The last requester cancels the underlying
build. Completed index registrations are weak.

`GitRepository::read_history_range_shared` defaults to wrapping the existing
range method for other backends. The gix backend decodes a matching block once;
indexed delivery retains that `Arc<HistoryRange>` through the state reducer.
Optional decoded retention is limited to 32 MiB process-wide and 8,192 rows per
common repository across all its worktrees and queries. Byte accounting charges
array capacity, strings and Arc headers conservatively. Caller-pinned blocks
remain reusable through weak registrations after optional retention is evicted.
The opt-in `scenario_history_memory` diagnostic reports optional retained bytes,
caller-pinned bytes and retained rows separately; the two byte counts overlap
when both callers and the cache own a block and must not be added together.

Rotating range readers remain separate from persistent stores. Common-repository
maintenance cancels old builds, invalidates registrations and refreshes the
working-tree owners together. Active readers retain their old mappings until
they finish. History with changed replacement/alternate interpretation rejects
old indexes so a refresh can obtain the new generation.

The review follow-up separates physical mapping generations from history
interpretation generations. Pack-access recovery rotates mappings while keeping
compatible index registrations, so both the automatic retry and a later range
Retry can use the original index. Explicit maintenance still invalidates history.
Unreadable store identities use an owner-scoped fallback that stays stable
within one backend handle and prevents sharing with other worktrees. Recovery of
the filesystem identity changes the generation normally. Equal page/index
queries also intern their snapshot strings through weak registrations, retaining
pointer equality even when the index is shared or has weak observers.
The workspace CI runner with the `test` profile passed 9,271 tests (47 ignored)
after these fixes. This includes the vendored GPUI's portable tests; its upstream
renderer-source audit is excluded because the sibling renderer sources are not
vendored. All-target Clippy for the changed backend/UI crates also passed. The
CI run additionally corrected a missing benchmark requirement on
`interaction-probe`, the exported GPUI revision, scenario clipboard routing and
the new worker's product-specific labels.

The local GPUI patch reduces `ShapedLine` from 2,984 to 128 bytes on x86-64 using
empty, single-run and shared multiple-run decorations. Wrapped text uses the same
storage without reserving 32 slots. Text cache limits are unchanged. Author row
data caches Unicode initials and their hash. History's existing canvas now owns
its pointer tracker and hitbox, removing the extra tracker layout wrappers while
retaining the control's click handlers and ordinary interaction styling. See
`vendor/README.md` for the upstream revision and patch boundary.

Deterministic tests cover concurrent four-window index/block identity, linked
worktree query compatibility and isolation, independent cancellation, 100
close/reopen cycles, repository replacement, alternate/replacement changes,
worktree move/removal, repacking and active-reader release. Worktree tests edit
and stage independently and exercise conditional includes, `config.worktree`,
attributes and separate LFS settings. Existing history/status/large-file suites
also cover shallow histories, bare repositories, supported object/reference
formats and LFS/annex operations. Rendering tests cover more than 32 decoration
runs, Unicode, fractional geometry, wrapping/splitting, tooltips, cancelled
clicks and overlays, including the production view-cache path.

`scripts/profiling/shared-reads.py` runs five alternating release pairs for one,
two and four windows on one working tree, linked worktrees and unrelated
repositories. It records binary hashes, isolated profiles, compositor metadata,
window/input witnesses, memory, work counts and per-phase p95 input/draw latency.
Missing required pairs or metrics cannot pass its `max(5%, 1 ms)` regression
gate. Hover supplies draw timing; selection, scrolling and focus also supply
witnessed input-to-draw timing.
`--thp` compares the same candidate binary with the default allocator and
`MIMALLOC_ALLOW_THP=0`; `--transfers fetch lfs-fetch annex-get` instead creates
disposable transfer fixtures, verifies transferred content and requires inputs
to overlap each operation. Allocation diagnostics remain separate from latency
captures. Linux allocator defaults and GPU experiment defaults are unchanged;
the frozen macOS revisions remain comparison controls.

Verification for this change: 771 core tests, 1,240 state tests, 376 backend
library tests, 69 history integration tests, 50 large-file integration tests,
8 reftable tests, 183 status tests, 39 GPUI text-system tests, 383 history/UI tests
plus 5 control-interaction, 13 diff-rendering and 70 profiling-tool tests passed.
Ignored benchmark cases are excluded from those counts. The application release
build, CI UI Clippy command with warnings
denied, all-target Clippy for the affected application crates (with the backend
benchmark feature), formatting and whitespace checks passed.

### Native window measurements

The frozen baseline is `74f52422`; both executables use the shipping release
profile. The fixture contains 204,001 commits without a commit-graph. The linked
worktrees have matching resolved histories, and the unrelated repositories have
independent object databases. Five alternating pairs per case produced 90 valid
captures with isolated profiles, native window/selection witnesses and no
allocation instrumentation. Each capture selects 60 commits, moves the pointer
120 times, scrolls 60 times and then exercises each additional window.

Median settled PSS, in MiB:

| Repository relationship | Windows | Baseline | Candidate |
| --- | ---: | ---: | ---: |
| Same working tree | 1 | 409.3 | 404.7 |
| Same working tree | 2 | 498.9 | 474.3 |
| Same working tree | 4 | 622.1 | 531.4 |
| Linked worktrees | 1 | 400.3 | 407.4 |
| Linked worktrees | 2 | 509.8 | 468.2 |
| Linked worktrees | 4 | 626.0 | 541.5 |
| Unrelated repositories | 1 | 404.6 | 405.2 |
| Unrelated repositories | 2 | 592.5 | 600.9 |
| Unrelated repositories | 4 | 890.9 | 892.9 |

All nine cases pass the latency gate, using the median of each run's p95 for
each interaction phase. The largest draw-p95 increase is 0.364 ms; the largest
witnessed input-p95 increase is 0.327 ms. Four matching windows reduce topology
builds from four to one and range object reads from 1,024 to 256. Four unrelated
repositories still build four topologies. One-window memory is roughly unchanged
in this short workload; the representation-only capacity of the history and diff
gutter caches falls from 69.94 to 3 MiB of `ShapedLine` values at their unchanged
limits, excluding keys and referenced glyph/layout allocations.

The runner is an Arch Linux workstation with a Ryzen 9 5950X, 128 GiB RAM,
GTX 1080, hardware Vulkan and an isolated Mutter/Wayland compositor. Windows are
1400×900 on one 1600×1100 display. Some samples encountered unrelated host load;
all remain in the five-pair medians. These measurements cover CPU/platform draw
submission, not GPU/display completion or multiple fully visible monitors.
Windows/macOS native measurements were not repeated; their frozen controls and
disabled GPU experiment defaults are preserved.

Artifacts, binary hashes, input witnesses and raw phase records are under
`target/performance/shared-reads/`. `matrix/comparison.json` is the final analysis;
hover input latency is unavailable in the native driver and is deliberately not
invented. The initial incremental report mistakenly required it; recomputing the
report corrected that requirement without removing or replacing any capture.

### Transfers, large histories and allocator comparison

The complete experiment has 200 valid release captures across 20 comparisons,
each with five alternating pairs. All comparisons pass the input/draw latency
gate. Alongside the 90 window captures above, this includes 30 allocator/window
captures, 60 transfer captures and 20 background-history captures. The aggregate
results are in `target/performance/shared-reads/analysis.json`; the respective
`comparison.json` files and raw captures remain in `thp-matrix/`, `transfers/`,
`thp-transfers/`, `background/` and `thp-background/`.

Transfer runs keep four populated windows on the same repository while scrolling
and hovering. Git fetch transfers a 64 MiB payload through smart HTTP; LFS and
annex each transfer sixty 1 MiB files. Every run verifies content and witnesses
inputs overlapping the operation: at least 180 for fetch/LFS and 49 for annex.
Median operation duration and median per-run interaction p95, in milliseconds:

| Operation | Duration baseline → candidate | Draw p95 baseline → candidate | Input p95 baseline → candidate |
| --- | ---: | ---: | ---: |
| Git fetch | 11,090.2 → 11,076.7 | 1.824 → 1.807 | 17.461 → 17.402 |
| LFS fetch | 7,550.5 → 7,550.6 | 1.653 → 1.569 | 17.250 → 17.199 |
| Annex get | 602.7 → 612.9 | 2.170 → 2.097 | 17.044 → 17.036 |

The background fixture contains 2,040,001 commits at
`665aaa2a586666554165420c562803c25c75b335`. Loading it in a second window while
selecting commits in the foreground takes a median 6,033.3 ms in the baseline
and 6,103.4 ms in the candidate, a 1.2% increase. At least 239 foreground inputs
overlap loading in each run. Their draw p95 improves from 4.013 to 3.625 ms and
input p95 from 19.444 to 19.307 ms. Use `--background-repository` with the paired
runner to reproduce this workload.

The allocator experiments compare the same candidate binary with its default
environment and with `MIMALLOC_ALLOW_THP=0`. The host kernel has THP set to
`always`. Four-window median settled PSS, in MiB:

| Repository relationship | Default allocator | THP disabled |
| --- | ---: | ---: |
| Same working tree | 528.7 | 373.4 |
| Linked worktrees | 548.2 | 371.5 |
| Unrelated repositories | 891.1 | 726.6 |

Both transfer and background-loading input/draw comparisons also pass with THP
disabled. Fetch/LFS/annex median durations change from 11,156.0 / 7,550.4 / 643.2
ms to 11,151.4 / 7,554.1 / 627.9 ms. Large-history loading changes from 6,237.8 to
6,470.6 ms, a 3.7% increase, while settled PSS falls from 1,899.8 to 1,753.9 MiB.
This host shows a substantial memory benefit and a loading-time tradeoff.
Linux allocator defaults remain unchanged pending broader native evidence.

### Close/reopen resource retention

Separate diagnostic runs repeat 100 linked-worktree window close/reopen cycles.
The candidate builds one topology/index across the cycles; the baseline builds
104 topologies, including the initial window and three warm-up cycles. Candidate
file descriptors remain at 89 and threads at 79 (78 in the THP-disabled run).
Deterministic ownership tests separately verify that weak repository/index
registrations and obsolete object stores release their last owners.

Total process residency is not flat. PSS grows from 450.2 to 622.6 MiB in the
candidate, compared with 523.9 to 755.6 MiB in the baseline. With THP disabled,
candidate PSS grows from 325.4 to 412.3 MiB. These observations show reduced
growth, but do not establish that every process-wide cache or allocator page is
returned after closing a window. The lifecycle diagnostics ran alongside
compilation and are excluded from latency acceptance. Their raw captures are
preserved separately from the 200 paired performance captures.

## Reused repository handle and shared waits (2026-11-21)

History reads used to reopen the repository for every request: a shared range
block did it twice, and a page, an index build and the author list once each.
Every reopen parsed all Git config, conditional includes included, and read the
object store key again. The backend now keeps the handle of its last fresh open
and reuses it while all of the following hold:

- every config input keeps its stamp: the files a config load read or looked
  for, and the branch its `onbranch` includes were tested against;
- the store key read through the handle equals the attached store's: the
  object directory's identity, the resolved alternates, the replacement refs
  and the store options;
- the store was neither rotated by pack-access recovery nor invalidated by
  maintenance.

Otherwise it reopens and attaches a store as before, so a config, alternates
or replacement change is seen by the next read. Loose refs, `HEAD`, reftable
stacks and the shallow file are still read from disk on every request. Packed
refs are reloaded whenever their stamp changes, because gix by itself reloads
them only for a newer modification time. The 64-block range reader rotation is
unchanged and still opens its own store.

`Work::RepositoryReopen` counts every reopen. A warm 256-row shared block read
went from two to none
(`a_range_read_reuses_the_repository_while_its_inputs_are_unchanged`), and an
index build, a page and the author list from three to none. With only
repository-local config the validation takes 32 µs against 149 µs for one
reopen; 25 µs of it is the exact store key, which stat stamps could replace at
the price of missing two changes inside one timestamp tick.

Two waits no longer poll. Range decodes are single-flight per block, so
different blocks decode in parallel while callers of one block share its
decode. The date-order topology build is shared by the requests for its tips:
each leaves on its own cancellation and the build stops when all have left.

## Index grown from the previous one (2026-11-22)

An index is keyed by the exact tips of its walk, so any new commit used to
rebuild it from the root. When the store still holds a finished index for the
same unfiltered walk, the build now checks whether the new tips only add
commits on top of it:

- the added commits are found by walking from the new tips until rows of the
  held index are reached, at most 20,000 of them;
- every commit of the held index must still be reached: a tip it was walked
  from may be gone only if another of its rows has that tip as a parent;
- every added commit must be at least as new as the held index's first row.

Then date order puts all added commits before that first row and leaves the
older rows as they are, so the new index is the added rows followed by a
shifted copy of the held one (`HistoryIndexBuilder::finish_before`). Anything
else rebuilds as before: a rewritten or deleted tip that takes commits with
it, a commit dated before the newest row (a fetch of older work), first-parent,
author-filtered, merge-filtered and shallow walks.

A later change replays a bounded prefix when older fetched commits interleave
with existing rows. On the two-million-commit fixture, that refresh took
69.19 ms.

Rows that are in both indexes keep their relative order. Among equal committer
times a rebuild may order rows differently; both are valid date orders.

Release build, index requested again after one commit on top of `HEAD`:

| Repository | Rebuild | Grown |
| --- | ---: | ---: |
| Generated history, 2,040,001 commits | 5.0–6.7 s | 44–76 ms |
| Chromium, 1,792,921 commits, 39,250 refs | 6.6–11.5 s | 19–66 ms |

Without a commit-graph the first page of a refresh orders the header
topology, which is cached by tips in the same way and was scanned again from
every header. It grows by the same rules from the cached topology
(`Topology::grown`), reading only the added headers; its rows are found through
an ID-sorted row list made on first use and carried forward.

Release build, through the store: time from asking for a reload after one
commit on top of `HEAD` until the state holds the new index.

| Repository | Before | After |
| --- | ---: | ---: |
| git.git, 79,849 commits, no commit-graph | 312–352 ms | 20 ms |
| Generated history, 2,040,001 commits, no commit-graph | 4.4 s | 50–161 ms |
| Chromium, 1,792,921 commits, commit-graph | 3.1 s | 80–161 ms |

`Work::HistoryIndexExtend` and `Work::LogTopologyExtend` count grown indexes
and topologies; `Work::HistoryIndexBuild` and `Work::LogTopologyBuild` count
rebuilds. The tests in `tests/integration/log/incremental.rs` compare a held
index and the pages against `git log --all --date-order` across random
changes, and check date order itself where committer times tie.

## First index from the commit-graph's tables (2026-11-22)

With a commit-graph the paged walk is lazy: it serves the first page in tens
of milliseconds, but an index build that reads every commit paid its
per-commit bookkeeping 1.8 million times. The index build now orders the
whole history in one pass instead (`new_whole_history_walk`): the header
topology reads parents and committer times from the commit-graph by position
where the graph holds the commit, and from the object header otherwise. The
order is the paged walk's, equal timestamps included
(`indexed_history_compact_order_matches_gix_with_skew_ties_and_redundant_tips`
runs without a graph, with a whole one and with a partial one). This topology
belongs to the build alone and is not cached; pages keep the lazy walk.

Release build, first index after opening:

| Repository | Before | After |
| --- | ---: | ---: |
| Chromium, `HEAD`, 1,792,921 commits | 2.83 s | 0.65 s |
| Chromium, all branches, 1,820,508 commits | 3.43 s | 0.64 s |

## Commit headers read ahead from the packs (2026-11-22)

Without a commit-graph the header scan learns of a commit from its child, one
object at a time, which left every other core idle. A pack written by Git
starts with its commits, so `PackedCommits` (`repo/log/read_ahead.rs`) takes
the IDs of each pack's leading run of commits from the pack index and reads
their headers on the decode threads before the scan starts; the scan then
finds a row by table position, as it does with a commit-graph, and reads only
what the table lacks (loose objects, small packs, a commit whose parent is
outside the table). The order does not change.

Where a pack's commits end is found from a sample of 2,048 index entries,
looked at from the front of the pack. A pack that does not start with a run of
commits, as one written by `git fast-import` does not, is left to the scan, as
is any pack or run under 8,192 objects. Every commit in the run is read, also
those the tips do not reach.

Release build, first page after opening (which is where the scan runs):

| Repository | Before | After |
| --- | ---: | ---: |
| git.git, 79,849 commits | 315–342 ms | 62–68 ms |
| bun, 17,581 of 72,882 packed commits reached | 86–90 ms | 63–67 ms |
| Chromium with its commit-graph ignored, 1,792,921 commits | 7.3–9.3 s | 1.48 s |
| Generated history from `git fast-import`, 102,001 commits | 218–237 ms | 210–218 ms |

Through the store, on a clone that borrows git.git's objects: first page 280 →
60 ms, index in state 355 → 140 ms.

## Stash candidates ruled out by shape (2026-11-22)

A commit with two or three parents may be a stash, and without a commit-graph
each one's message was read to tell: 59 of the 72 ms of git.git's index build,
for its 20,000 merges. A stash's second parent is its index, one commit on the
first parent alone, and a third holds the untracked files and has no parent.
The walk passes those parents anyway, so `StashShapes` rules a merge out as it
goes and only a commit of that shape has its message read. The commit-graph
check this replaces did the same from the graph's tables.

git.git's index build takes 17 ms. A merge whose message reads like a stash's
is no longer taken for one where there is no commit-graph.

## Index from the topology's rows, graph read front to back (2026-11-22)

Two parts of the whole-history build repeated work it already had:

- The date-ordered topology holds each parent as a row. The build turned
  every commit into IDs, pushed those, and found each parent's row again by
  ID. `HistoryIndex::from_rows` now takes the tables as they are, each parent
  mapped to its place in the order; only the IDs are sorted for lookup. Walks
  with an author filter, without merges or of merges only build as before.
- A commit-graph lists commits in the order of their IDs, so following parents
  through it read a record, the row table and an ID at random for every
  commit: 255 ns each. `graph_scan` reads the records front to back into one
  compact array on the decode threads, follows parents through that array
  alone, and copies the IDs last, again on several threads. Rows are still
  numbered as they are met, which keeps a commit near its parents for the
  ordering pass (numbering them in the graph's order made that pass six times
  slower).

Release build, first index of Chromium at `HEAD`, 1,792,921 commits:

| Step | Before | After |
| --- | ---: | ---: |
| Whole build | 0.90 s | 0.22 s |
| Scan of the commit-graph | 450 ms | 130 ms |
| Parents found by ID | 270 ms | none |

## Pages from tips far apart take the topology (2026-11-22)

With a commit-graph a page is walked lazily, which starts at once from one tip
or from tips near each other. Before its first commit that walk counts the
children of every commit above the lowest tip, about a microsecond each. On
Chromium's all-branches view, nine tips of which one is old, that took 1.85 s,
while the whole graph is ordered in a tenth of it. A page now takes the header
topology when the depth between its tips, by their generations in the graph, is
more than 4,096 commits and more than an eighth of the deepest tip's. The index
build shares that topology through the cache, as it does without a
commit-graph, and the cache keeps it (about 40 bytes a commit) while those are
the tips.

| Chromium, all branches, 1,922,916 commits | Before | After |
| --- | ---: | ---: |
| First page | 1.84–1.97 s | 0.30 s |
| Index after it | 0.29–0.32 s | 0.12 s |

## Range reader stores last longer beside large pack indexes (2026-11-23)

Range reads go through an object store of their own, re-opened every 64 blocks
to release the pack pages they map. gix now reads a pack index from end to end
when a store first loads it, and a new store's lookups map the index again. On
Chromium, with 1 GB of pack index, that made re-opening cost more than reading:
44 ms before the first block and about 69 ms at every 64th, against 1.3 ms for
a block. A store now reads 64 blocks and one more for every megabyte of pack
index beside it, alternates included, which is 1,037 blocks here and still 64
for a repository whose pack indexes stay below a megabyte.

| Chromium, range reads of 256 rows | Before | After |
| --- | ---: | ---: |
| 200 blocks | 597 ms | 314 ms |
| 4,000 blocks | 10.9 s | 5.0 s |
| Peak resident memory over 4,000 blocks | 958 MiB | 1,183 MiB |

The first block still waits 43-47 ms for its store. Reading the first blocks
through the store everything else uses removes that wait and was measured, but
it leaves the index pages of those lookups mapped for as long as the repository
is open: 1,874 MiB at the peak of the same 4,000 blocks.

## Plain rows step without a transition (2026-11-23)

The graph is laid out by replaying every row of the index. Most rows are plain:
one lane arrives, the commit has one parent, no branch head sits on it and
nobody paints it. Such a row only moves its lane on to the parent, yet the walk
built the same transition record for it as for a merge. `GraphWalk::plain_step`
now does the move alone, and the build and the replay up to a window ask it
first. `a_plain_row_takes_the_transition_of_the_general_path` and
`plain_rows_build_the_graph_the_general_path_builds` compare it with the
general path over mixed histories.

| Chromium, graph layout after the index | Before | After |
| --- | ---: | ---: |
| `HEAD`, 1,792,921 rows | 178-190 ms | 50-51 ms |
| All branches, 1,922,916 rows | 206-212 ms | 88-95 ms |

## File history from the changed-path filters (2026-12-24)

A file's history was `git log --follow`. It compares the trees of every commit,
whatever the commit-graph holds, because the path it looks for may change on the
way. Git 2.56 also looks for renames between each merge and its parents on every
such walk; 2.98 made that `--follow=merges`.

[The walk](../crates/gitcomet-git-gix/src/repo/log/follow.rs) runs in process
and visits commits in Git's order, equal and odd committer times included. The
path is fixed between two renames, so the commit-graph's
[changed-path filters](../crates/gitcomet-git-gix/src/repo/log/changed_paths.rs)
rule out most commits. The rest cost two lookups by name, split over the decode
threads. Each lookup remembers what a tree held for every directory on the path,
since most commits leave all but one of them alone.

Where a commit adds the name, `git log --follow -n1` at that commit says what it
was renamed or copied from. Git compares the file with every file of the parent
for that: 5-25 ms in most repositories and seconds in Linux. The first page waits
100 ms for the answer. After that it ends there with a cursor, and the store asks
for the rest as it does for any long history.

Git reads the whole history itself where commits are not as recorded (shallow
clones, replacements, grafts), where trees are missing, for submodules and
directories, and after any failure of the walk.

Times for all rows, summed over files sampled from every path a repository ever
had. Each pair is `git log --follow` before and the walk now, on two cores of a
2.1 GHz Xeon with a warm disk cache, Git 2.98.0 and a release build with thin LTO.

| Repository (files) | No commit-graph | Commit-graph | With filters |
| --- | ---: | ---: | ---: |
| ripgrep (120) | 5.7 → 4.5 s | 2.8 → 2.7 s | 2.8 → 1.6 s |
| tmux (60) | 14.6 → 12.7 s | 10.1 → 9.2 s | 10.8 → 1.6 s |
| cargo (60) | 24.0 → 18.0 s | 10.3 → 8.4 s | 11.1 → 2.5 s |
| libgit2 (60) | 21.9 → 18.3 s | 13.0 → 11.6 s | 12.7 → 6.3 s |
| git.git (24) | 78.2 → 53.5 s | 47.9 → 36.5 s | 49.6 → 3.6 s |

Without filters part of the gain comes from the second core: the walk uses up to
1.6 times the processor time of `git log`, and on a busy machine it can be slower.

Single files, first 200 rows / all rows. Medians of three runs on git.git and
means of two on Linux (1,529,207 commits):

| File | Before | Commit-graph | With filters |
| --- | ---: | ---: | ---: |
| git.git `refs/reftable-backend.c` | 2.1 / 2.1 s | 0.35 / 1.4 s | 0.14 / 0.30 s |
| git.git `t/t4013-diff-various.sh` | 3.1 / 3.1 s | 2.1 / 2.1 s | 0.24 / 0.24 s |
| git.git `builtin/log.c` | 0.53 / 1.9 s | 0.40 / 1.1 s | 0.05 / 0.16 s |
| git.git `Makefile` | 0.15 / 1.3 s | 0.16 / 1.0 s | 0.04 / 0.21 s |
| Linux `include/linux/rsc_table.h` | 36 / 36 s | 1.2 / 24 s | 0.2 / 5.0 s |
| Linux `kernel/sched/core.c` | 2.0 / 20 s | 1.0 / 9.3 s | 0.2 / 2.1 s |
| Linux `mm/zswap.c` | 4.4 / 27 s | 2.3 / 10 s | 0.4 / 3.9 s |
| Linux `MAINTAINERS` | 0.18 / 14 s | 0.13 / 7.2 s | 0.09 / 2.1 s |
| Linux `drivers/gpu/drm/amd/display/dc/core/dc.c` | 3.5 / 31 s | 2.1 / 18 s | 0.2 / 3.8 s |

What is left with filters is mostly Git's look for renames.

The rows are the same in all of these, and for every path of ripgrep and jq and
several hundred more elsewhere. Git 2.56.0 and 2.56.1 alone gave other rows for
12 of 240 files, because they follow a name into each parent of a merge.
[Tests](../crates/gitcomet-git-gix/tests/integration/log/file_history.rs) compare
the walk with Git over a mixed history, with each kind of graph.
