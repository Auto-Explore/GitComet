# History indexing memory analysis and optimizations

The SHA-256 feature enlarged temporary traversal state even when opening a
SHA-1 repository. Profiling confirmed the cause and identified allocation
lifetimes we could shorten without changing gix's traversal or history order.

## Why the peak increased

The initial Chromium benchmark indexed 1,922,916 commits. Its median indexing
peak RSS rose from **677.3 MiB** to **813.8 MiB**. The finished application's
packed history index remained **59.1 MiB**.

Compiling gix with both hash algorithms changes its owned `ObjectId` from a
single-variant, 20-byte value to a tagged enum capable of holding 32 bytes.
These sizes were measured against the actual baseline and candidate artifacts:

| In-memory type | SHA-1 feature only | Both features |
| --- | ---: | ---: |
| `gix::ObjectId` | 20 bytes | 33 bytes |
| Traversal state entry `(ObjectId, WalkFlags)` | 21 bytes | 34 bytes |
| In-degree entry `(ObjectId, i32)` | 24 bytes | 40 bytes |
| Traversal `commit::Info`, including inline parent storage | 80 bytes | 112 bytes |

The locked `gix-traverse` 0.62.0 topo walker retains two `gix-hashtable` maps:
one for state flags and one for in-degrees. At this repository size, each
`hashbrown` table has **4,194,304 buckets**. Capacity rounds up to a power of
two and reserves 12.5% empty slots, so the previous capacity threshold is
1,835,008 entries. Bucket padding and spare capacity amplify the larger key.

Heaptrack attributed these allocations at peak:

| Allocation | SHA-1 feature only | Both features | Increase |
| --- | ---: | ---: | ---: |
| State map | 88 MiB | 140 MiB | 52 MiB |
| In-degree map | 100 MiB | 164 MiB | 64 MiB |
| Both maps | 188 MiB | 304 MiB | **116 MiB** |

The calculation includes one control byte per bucket, apart from a negligible
tail: `(21 + 1) * 2^22` versus `(34 + 1) * 2^22`, and `(24 + 1) * 2^22`
versus `(40 + 1) * 2^22`. The in-degree entry grows by 16 bytes because of
alignment, although the ID itself grows by 13.

Total requested live heap at the original profiled peak increased from
**321.0 MiB to 437.1 MiB**. Nearly the entire heap increase is accounted for
by those maps. Queues were only about 0.25/0.34 MiB at that peak. RSS also
includes resident file mappings and allocator overhead, so its 136.5 MiB
increase need not equal the 116 MiB change in requested heap. The benchmark
uses `/proc/self/status` `VmHWM`; it measures peak resident mappings, rather
than unique physical pages or retained index size.

This comparison used files-based refs. The native reftable cache was not
loaded. SHA-1 digests in the finished index still occupy 20 packed bytes.

## Changes made

1. **Release the finished walk before subsequent work.** The two traversal
   maps and its commit-graph mapping now drop before stash classification
   and index sorting/parent resolution.
2. **Defer stash classification.** The builder temporarily records candidate
   row numbers for commits with two or three parents. After traversal, an
   in-place filter checks their existing packed parent IDs and commit messages.
   This prevents the walker from overlapping with a second commit-graph
   mapping and message-reading object storage. The graph opens lazily only
   when a candidate needs it. Author-filtered walks reuse messages already
   decoded during filtering. Cancellation and the existing stash heuristic
   are preserved.
3. **Stream reftable refs.** Iteration starts at the requested prefix using
   `BTreeMap::range`, then merges borrowed common/worktree streams with
   `itertools`. It no longer constructs a set of copied names and a complete
   intermediate vector of attached references. Routing keeps the streams
   disjoint and preserves Git's order.
4. **Remove redundant reference allocations and lookups.** Object refs attach
   directly from their record. The wrapper only copies an original name when
   following a files-backed symbolic ref could replace it. Symbolic chains
   use `SmallVec` for their bounded visited-name list, and ordinary object
   resolution avoids copying names into that list.

These changes retain gix's walker, standard collections, and existing parsing
crates. `itertools` and `smallvec` were already in the workspace dependency
graph. There is no new custom sort, hash table, merge algorithm, or unsafe code.

## Measurements after optimization

Five alternating baseline/final runs against the same source Chromium repo:

| Build | Index peak RSS, median | Peak range | Finished index |
| --- | ---: | ---: | ---: |
| SHA-1-only baseline | 676.6 MiB | 676.1–677.9 MiB | 59.1 MiB |
| Optimized, both hashes | **640.5 MiB** | **638.9–671.9 MiB** | 59.1 MiB |

The agreed 10% peak-RSS regression threshold is met on this input. The
optimized median is about 21% below the initial dual-hash implementation and
5% below the repeated SHA-1-only baseline. gix's maps still consume 304 MiB;
the improvement comes from reducing overlapping lifetimes, rather than
removing the cost of the wider representation.

The optimized heap profile peaks at **393.0 MiB**, down from 437.1 MiB.
Sorting scratch no longer overlaps the traversal maps. Requested peak heap
is still about 72 MiB above the SHA-1-only build's 321.0 MiB, despite the
lower peak RSS. Further reducing the map entries would require changing
gix's traversal storage; its current API fixes the key type to `ObjectId`.
The complete benchmark's allocation count also fell from 22,117,903 to
22,039,404 after removing redundant reference-name copies (baseline:
22,039,366). These counts include the later full history scan.

A separate three-pair comparison isolated the phase changes with SHA-256
enabled on both sides. The intermediate build already dropped the walk before
sorting, but still classified stashes during traversal:

| Build | Index time, median | Time range | Peak RSS, median |
| --- | ---: | ---: | ---: |
| Intermediate, early drop only | 5.164 s | 5.072–5.249 s | 785.5 MiB |
| Final | 5.040 s | 4.980–5.121 s | 639.9 MiB |

These are local samples, not an isolated-machine CPU regression guarantee.
Other host workloads ran during measurement. In the earlier five-pair sweep,
wall-time medians were 4.816 s for SHA-1-only and 5.702 s for the final build,
with first runs around 7.5 s. All raw times are retained; the memory result
does not establish zero runtime cost from enabling SHA-256.

The reference benchmark compared the pre-optimization reader and final reader
in fresh processes, three runs each. Reported values are medians:

| Operation | Before | After |
| --- | ---: | ---: |
| One branch among 39,249 Chromium tags | 1.224 ms | **0.013 ms** |
| Enumerate and collect 50,001 branches | 44.823 ms | **15.788 ms** |
| Peel 39,249 Chromium tags | 331.329 ms | 304.408 ms |
| Warm HEAD, Chromium reftable copy | 10.58 µs | 10.30 µs |

Warm HEAD loops spawned zero Git commands. Cold table loading and retained
table-cache size were essentially unchanged; these changes target iteration
and temporary copies.

## Verification and reproduction

- The complete backend suite passed, including both object formats, ref
  storage variants, linked worktrees, history ordering, and stash behavior.
- Core history-index tests passed, including new checks for deferred filtering
  with 20/32-byte IDs, external parents, parent order, and cancellation.
- Ref tests compare merged worktree enumeration with Git and cover prefix
  boundaries, dangling refs, and cancellation after creating an iterator.
- The stash regression now also covers author filtering, which excludes
  some parent rows from the index.
- Workspace Clippy completed with existing warnings. No CI jobs were added.

Evidence is under the ignored `tmp/sha256-reftable-verification/` directory:
`index-heap-{baseline,candidate,optimized}*`, `type-sizes-*`,
`index-repeat-results.json`, `index-phases-repeat-results.json`,
`ref-repeat-results.json`, and `performance-*-tests.log`.

`measure_index.py` runs the existing ignored history benchmark and stops its
process after the `phase=indexed` measurement, before range reads/full scan.
Those measurement runs are not counted as completed test runs. Full benchmark
runs and heap profiles are retained separately. The original Chromium
repository was read only throughout.
