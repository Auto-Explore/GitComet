Performance plan for SHA-256 and reftable support
===============================================

Establish comparable release measurements, attribute the remaining costs, then
optimize one measured cause at a time. Measure allocations, peak memory, and
runtime separately, including the time until history is usable in the app.
Keep the existing four-format support and native read-only reftable reader;
Git continues to own writes. This work adds no CI jobs.

The [memory analysis](history-index-memory-analysis.md) provides the starting
evidence. On the 1,922,916-commit Chromium input, the optimized build reduced
median indexing peak RSS from the original dual-hash build's 813.8 MiB to
640.5 MiB. However, requested peak heap remains 393.0 MiB versus the SHA-1-only
baseline's 321.0 MiB. The two gix traversal maps still account for 304 MiB.
The packed index remains 59.1 MiB. Lower RSS has not eliminated the wider-key
heap cost.

Those runs used the test profile, and backend tests use the system allocator
while the app uses mimalloc. Their noisy timings cannot establish a release
runtime regression or improvement. The full benchmark allocation totals also
include reads after indexing. Address these measurement gaps first.

**1. Freeze controls and inputs.**

Keep the current staged implementation intact. Create isolated source snapshots
and separate Cargo target directories for three controls:

| Control | Purpose |
| --- | --- |
| B0: `102f8076b3d043aa6e0ff90454bd0b197631c771` | Original SHA-1-only baseline. |
| B1: B0 with only gix SHA-256 enabled and its lockfile change | Isolate the wider gix representation on the same SHA-1 input. |
| B2: current implementation, including lifetime and ref-iteration fixes | Baseline for every new optimization. |

B0/B1 comparisons use supported SHA-1/files repositories. B2 and each candidate
also run the four-format matrix. Do not compare different graph sizes or ref
sets: the existing Chromium benchmark copies have fewer reachable commits than
the source repository. Freeze matching disposable files/reftable copies before
comparing storage formats; keep the source Chromium repository read only.

Archive source revision, working-tree patch and added files, lockfile, enabled
features, toolchain, Git version, build flags/profile, allocator, driver version,
binary hashes, CPU, RAM, kernel, and host load. Fingerprint refs, HEAD, relevant
reflogs, shallow boundaries, configuration, commit graphs, and object packs;
include common and private worktree reftable stacks. Check inputs before and
after each pair, outside the timed region. Account for fingerprint reads when
describing filesystem-cache conditions.

Record build duration and binary size separately from runtime measurements,
distinguishing clean and incremental builds and keeping their cache conditions
consistent across controls.

**2. Extend the existing measurement harness.**

Reuse `scripts/profiling/benchmark-indexed-history.py`, the build/manifest
patterns in `local-performance.py`, and the existing ref-snapshot probe. Keep
fixture creation, parsing, and comparison helpers shared. Promote useful scratch
probes into the existing profiling tools rather than adding another framework.

Add a clean indexing-only completion mode and structured phase results. The
current scratch measurement terminates the full benchmark after indexing;
replace that with a successful, explicit exit and measure later reads separately.
Keep the full open-to-first-page scenario as well, so moving work into a later
phase cannot appear as an overall improvement.

| Run type | Build and allocator | Measurements |
| --- | --- | --- |
| Acceptance timing | Shipping release settings, plain mimalloc | Wall/CPU time, first-page latency, operation throughput, cancellation latency. |
| Allocation attribution | Same optimized code, existing `stats_alloc` pattern around mimalloc | Allocation/reallocation counts, allocated bytes, net live-byte changes at phase boundaries. |
| Detailed heap attribution | Symbolized optimized diagnostic build with system allocator | Heaptrack allocation stacks, requested live-heap peak, overlapping lifetimes. |
| App validation | Release app with mimalloc | First visible history, first-touch and warm scrolling, refresh latency, resident/retained memory. |

Do not assume heaptrack intercepts mimalloc's direct allocations; verify capture
coverage before interpreting any mimalloc trace. Label system-allocator heap
profiles as attribution evidence, not app-memory measurements. Reuse
`stats_alloc`, `rustfs-mimalloc`, and existing benchmark support without pulling
the UI crate into a backend-only probe or writing a custom allocator.

Instrument coarse phase boundaries: open/ref snapshot/tip discovery; topo setup;
walk and packed-index append; stash classification; sorting and parent resolution;
first visible range; warm ranges; cancellation and drop. Record decoded objects,
table parses, inflated log blocks, materialized log entries, and Git spawns where
these counters explain work. Keep counters behind test/benchmark features and
avoid per-row clocks, logging, or environment lookups in production.

Report peak heap, allocation traffic, retained index/cache bytes, RSS, and PSS
separately. On Linux, use mapping/private-page samples to explain resident memory.
Mark sampled peaks as sampled; allocator net deltas are not live-heap peaks, and
process-lifetime `VmHWM` cannot establish each phase's peak. Run indexing-only
probes in fresh processes for an unambiguous process high-water mark.

Build everything before measurement. Start with ten alternating A/B process pairs
after warm-up, without competing builds or tests, and retain every raw sample.
Use medians and paired deltas for indexing; collect enough repeated operations
for meaningful p95/p99 ref and UI latency estimates. If host noise obscures a
decision, repeat the whole batch. Distinguish a fresh process from cold storage;
use a controlled disposable environment for cold-storage runs rather than
globally dropping caches on the user's machine. `ci-bench` is not a substitute
for release performance measurements.

**3. Build a workload matrix with bounded cost.**

Use a small deterministic matrix across SHA-1/SHA-256 and files/reftable for
every candidate. Run expensive cases only for the subsystem being changed,
then repeat the representative large cases for the final candidate.

| Workload | Cases and purpose |
| --- | --- |
| History size/shape | 10k, 100k, and about 2M commits; linear and merge-heavy graphs; cases immediately below/above the observed 1,835,008-entry map capacity threshold. |
| Storage and queries | Commit graph present/absent, packed/loose objects, few/many tips, author filter, first-parent, shallow history, stash-heavy history, unusually large commit messages. |
| Ref distribution | One branch among many tags, 50k+ branches, tag peeling separately from enumeration, dangling symrefs, common/private linked-worktree refs. |
| Reflogs | 1k/100k/1M entries with a requested limit of 50; HEAD and a later-sorting ref; tombstones, expiry, and large messages. |
| Stack changes | One new table, deletion, compaction, 1/20/100+ tables, concurrent writer/reader, repeated refresh and cancellation. |
| Cache pressure | Multiple repositories, stacks near/above the estimated 128 MiB budget, eviction, and old snapshots held during refresh. |

Use Chromium for real SHA-1 history and deterministic synthetic graphs for
comparable SHA-256 coverage; changing an existing repository's object format is
not a benchmark setup step. Use disposable copies for graph removal, ref
migration, and writes. Preserve dates and graph topology across synthetic
variants, and compare semantic results rather than expecting equal cross-format
object IDs. Expand no-commit-graph runs gradually: previous large runs exceeded
2 GiB, so begin with medium inputs.

**4. Attribute costs before selecting changes.**

Use `perf` CPU profiles with the symbolized release build, heaptrack for the
system-allocator diagnostic run, and allocation sidecars for mimalloc. Use the
existing process-tree/strace/Git Trace2 capture only when investigating I/O,
subprocesses, or waits; tracing overhead excludes those runs from timing gates.

Produce a ranked table for each affected path: CPU share, allocated bytes/count,
live bytes at peak, retained bytes, and the phase where the cost occurs. Compare
warm HEAD, first ref, complete enumeration, tag peeling, and changed-stack
refresh independently. This prevents ODB peeling costs from being attributed to
the reader and exposes refresh spikes hidden by steady-state averages.

**5. Optimize in small, independently measurable changes.**

The following are concrete hypotheses from the current source. Land low-risk
allocation reductions first; investigate the larger gix change independently.
Retain a change only when its measured benefit justifies its complexity.

| Priority and code | Experiment | Evidence and correctness required |
| --- | --- | --- |
| Reflog allocations: `refs/reftable/log.rs` | Reuse decompression/key buffers using `flate2` and standard buffers; validate borrowed fields and allocate actor/email/message only for the requested ref. | Lower allocations on large preceding reflogs; identical malformed-input errors, cancellation, messages, timezone handling, and requested results. Avoid retaining a huge scratch buffer across unrelated requests. |
| Bounded reflog reads: `refs/reftable/stack.rs` | If full materialization dominates, lazily merge newest-first records with established iterator/heap primitives and stop after enough surviving entries. | Apply cross-table precedence, tombstones, and null-entry filtering before the limit. Taking 50 records from each table is not sufficient. Differential tests against Git, including deletions hiding recent entries. |
| Stack refresh and retained memory: `refs/reftable/stack.rs`, `table.rs` | Measure duplicate names/records in table maps and the merged map. Compare shared immutable storage or a single-table fast path; improve table-reuse lookup only if table-count scaling warrants it. | Measure cold load, one-ref update, compaction, old/new snapshot overlap, and actual versus estimated retention. Account for per-record `Arc` overhead before choosing it; preserve immutable snapshots and sorted prefix iteration. |
| Main history heap: gix topo storage | In an isolated dependency prototype, combine state flags and in-degree data into one existing hash map, removing duplicate keys. If still necessary, evaluate format-specific compact keys with dispatch once per walk. | Preserve distinct uninitialized/missing in-degree semantics, exclusions, date/topological ordering, shallow boundaries, first-parent behavior, and cancellation. Measure actual entry layout/capacity and both formats. Share traversal logic rather than cloning algorithms. |
| Remaining index/object reads: `repo/log/index.rs`, core `history_index.rs` | Use phase profiles to find redundant decoding, capacity slack, or scratch allocation still worth removing. | Test merge-heavy stash candidates, author-filtered external parents, and first-page latency. Keep packed IDs and current drop ordering; do not add a counting traversal or reserve the entire commit graph for a bounded query. |

The gix map prototype targets the largest measured heap allocation, but its
current public API fixes the key type. Prefer an upstream-supported change;
review any dependency patch explicitly before adopting it. Do not replace gix
with an application-local walker or silently vendor a fork. If this requires
disproportionate maintenance, document the residual cost and keep the proven
application-level gains.

For cache pressure, specifically test the current oversized-stack behavior:
an uncached stack can be reparsed on repeated HEAD requests. Choose a bounded
retention/lookup strategy only after measuring that case. Measure duplicate
concurrent loads and lock wait time before adding coordination; keep I/O outside
the cache mutex. The cache's retention budget does not bound in-flight snapshots
or whole-file reads.

Use standard collections and existing `itertools`, `SmallVec`, `lru`, `flate2`,
and `crc32fast` support. Add a new established crate only for a demonstrated gap.
Avoid custom hash tables, sorting, compression, allocators, or duplicate reader
implementations. Add indexed block seeking only if sequential scanning remains
a measured bottleneck, reusing the existing checked parser.

**6. Verify behavior and performance together.**

For each candidate, run focused core/history/ref tests and the paired benchmark
against B2 with matching profile, allocator, and input. Preserve Git as the
semantic oracle outside timed regions. Parser/merge changes must cover both
hashes, table versions, tombstones, symrefs, linked worktrees, malformed input,
concurrent compaction, and the supported Git versions. Keep guard tests against
accidental direct gix ref access and Git-spawn regressions.

Before accepting the final set, run the relevant backend/core/state suites,
affected UI tests, formatting, and Clippy. Add deterministic regression tests
for behavior and necessary work bounds, such as unchanged snapshots avoiding
table reparsing. Do not put noisy wall-time assertions in ordinary tests or
create tests that merely reproduce the implementation.

Use the existing indexed-history Criterion/frame tools and release app captures
to check open-to-first-page, first-touch and warm scrolling, external ref changes,
tag refresh, rapid repository/filter changes, cancellation, and repeated refresh
memory. Include a focused status/diff/stage/commit smoke across all four formats,
since those operations share the ref layer. Measure cancellation until obsolete
work releases its allocations, not just until the request is signaled.

**7. Apply explicit acceptance criteria and publish local evidence.**

Keep the agreed peak-RSS gate: report a repeatable increase above about 10%
against the SHA-1-only baseline before merging. Apply it to comparable runs;
do not compare old test-profile values directly with new release values.
Report requested heap and PSS alongside it so RSS improvements cannot conceal
continued allocation growth. Set the next heap-reduction target after the
allocator-matched release baseline is established.

Proposed additional local guardrails, to calibrate against measured noise:
accept a change for a reproducible primary benefit, with no repeatable increase
above 5% in critical-path median runtime or 10% in adequately sampled tail
latency. These are proposed evaluation criteria, not existing product SLOs.
Investigate smaller consistent regressions too; do not trade first-page or
refresh latency for a better isolated indexing number without reporting it.

Maintain these structural expectations: warm HEAD spawns no Git commands;
unchanged stacks reuse parsed tables; prefix enumeration avoids unrelated refs;
range reads do not rebuild history; limits produce correct surviving reflog
entries; repeated refresh/cancel cycles settle to bounded retention after
snapshots are released. Check p95/p99 stability as well as average throughput.

Archive raw paired samples, manifests, CPU/heap profiles, allocation sidecars,
correctness output, and the comparison report under a fresh ignored profiling
directory. Update `history-index-memory-analysis.md` with comparable results,
remaining costs, and exact reproduction commands. The final report should say
which optimizations were retained, what each saved, and any unresolved runtime
or memory tradeoff; no performance claim should rely on a single best run.
