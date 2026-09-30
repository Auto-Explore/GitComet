# SHA-256 and reftable implementation verification

Implemented on `feat/git_extension_formats`, based on
`102f8076b3d043aa6e0ff90454bd0b197631c771`. Verification date: 2026-09-29.
Both object formats and both reference formats are supported by the backend.
No CI jobs were added. Changes are uncommitted; nothing was merged or published.

**Performance follow-up:** the initial SHA-256 build increased Chromium
history-index peak RSS from 677.3 MiB to 813.8 MiB. Profiling identified 116 MiB
of additional gix traversal-map allocations. Shortening allocation lifetimes
lowered the optimized median to **640.5 MiB** over five runs, meeting the agreed
10% peak-RSS threshold on this input. See the
[analysis, optimizations, and repeat measurements](history-index-memory-analysis.md)
for the remaining representation cost and timing limitations. Nothing was merged.

## Implementation

- Enabled gix's SHA-256 feature. Removed product assumptions about the empty
  tree, synthesized blame IDs, commit-message links, permalink lengths, and
  signature buffer sizing. Empty-tree selection validates a complete sibling
  ID and returns `None` for abbreviations or revision expressions.
- Added a storage-aware `refs` module and migrated HEAD, ref enumeration,
  reflogs, revision resolution, status, operation-state detection, index
  fallback, submodule discovery, config-cache invalidation, and ref mutations.
  A syntax-audit test prevents new raw gix reference APIs outside this module.
- Added a native, safe Rust reftable reader for v1/v2, both hashes, aligned and
  unaligned blocks, compressed logs, ref/log tombstones, symbolic refs, peeled
  values, root refs, and linked-worktree routing. Names preserve raw bytes.
  Corrupt input produces errors with the table path and byte offset.
- Kept files-storage operations on gix. Reftable mutations use the selected Git
  executable's `update-ref --stdin -z` transactions, with raw-target expected
  values and no-dereference semantics. Ref pruning batches are atomic; a stale
  expected value aborts every edit. Metadata writes work without user identity.
- Required Git **2.50** for reftable repositories because the symbolic-ref
  transaction protocol needs a newer baseline than initial reftable support.
  The selected executable is checked on open, not on each native read.
- Kept common revision expressions native and delegated uncommon grammar
  unchanged to `git rev-parse`. Fixed another gix limitation found by the sweep:
  SHA-256 abbreviations of 40 characters or fewer need an explicitly SHA-256
  prefix, including in files repositories.
- Watched reftable-directory changes for tag refresh. Preserved cherry-pick and
  revert state when unstaging resolved changes.

Each view captures a complete generation of each ref stack. Common and private
worktree stacks are captured separately; the view does not promise atomicity
with the index, worktree, config, or later Git commands. Immutable table buffers
are reused across generations; slow loads cannot overwrite newer cached views.
The cache uses directory identity and object format, with 32 entries and an
estimated 128 MiB resident-byte budget. Oversized stacks bypass the cache.
Whole-table reads still permit transient allocations larger than that budget;
the budget limits retained cache entries, not total process memory. Ref reads
do not inflate logs. Limited HEAD reflog reads stop before later ref names.

## Automated verification

| Check | Result |
| --- | --- |
| `cargo test -p gitcomet-core -p gitcomet-git-gix -p gitcomet-state --no-fail-fast` | 2,613 passed; 17 ignored |
| `cargo test -p gitcomet-ui-gpui --lib` | 4,326 passed; 13 ignored |
| SHA-256 sweep below | 2,391 passed; 9 ignored |
| Reftable sweep below | 2,391 passed; 9 ignored |
| Combined-format sweep below | 2,391 passed; 9 ignored |
| Dedicated SHA-256 / reftable integration / ref API guard | 3 / 7 / 2 passed |
| Native refs unit checks on Git 2.50.0 and 2.55.0 | 14 passed on each; benchmark ignored |
| Reftable integration on Git 2.50.0 | 7 passed |
| `cargo clippy --workspace --all-targets` | Passed; existing core/UI/status-test warnings remain |
| `cargo fmt --all -- --check`, `git diff --check` | Passed |
| `cargo build -p gitcomet` | Passed |

The one-off sweeps were:

```sh
GIT_DEFAULT_HASH=sha256 cargo test -p gitcomet-git-gix -p gitcomet -p gitcomet-state --no-fail-fast
GIT_DEFAULT_REF_FORMAT=reftable cargo test -p gitcomet-git-gix -p gitcomet -p gitcomet-state --no-fail-fast
GIT_DEFAULT_HASH=sha256 GIT_DEFAULT_REF_FORMAT=reftable cargo test -p gitcomet-git-gix -p gitcomet -p gitcomet-state --no-fail-fast
```

Dedicated tests use explicit formats, so the existing test jobs exercise the
feature without these environment variables. Git-dependent reftable tests skip
with an explanation when `git init --ref-format=reftable` is unavailable; binary
fixtures and parser-corruption tests remain runnable without that capability.

Coverage includes loose objects, commit graphs, packs, shallow/no-checkout
clones, root comparisons, staging/unstaging/commit, blame, tags including nested
annotated tags, branches, reflogs/stash drops, submodules, linked worktrees,
unborn/detached HEAD, and resolved cherry-picks. Reader checks include 3,000 refs
at block sizes 256/512/1000/4096/65536, both hashes, compaction, concurrent writers,
all-offset truncation, byte mutations, non-UTF-8 ref names, config provenance,
cache replacement/reuse, cancellation, signed HHMM offsets, empty reflog markers,
revision grammar, raw symbolic targets, lock failures, and a deterministic failed
atomic batch. Explicit worktree aliases also cross-check Git's symbolic-target
resolution in the calling repository's ref context.

The initial SHA-256 integration reproducer failed before feature enablement;
the initial reftable reproducer failed before HEAD/status migration. Raw red and
green logs were retained. One state test using a process-wide send-failure
counter failed during a parallel run, then passed alone and in the complete
rerun; all final sweeps passed. No product change was made for that transient
test failure.

## Performance

The measurements below record the initial implementation. The subsequent
[performance analysis](history-index-memory-analysis.md) includes the optimized
results, heap profiles, and faster streaming reference enumeration.

The ignored `indexed_history_large_repository_benchmark` ran against
`/home/sampo/chromium/src` with 1,922,916 indexed commits. Baseline and candidate
used the same test profile and input; the packed application index remained
59.1 MiB. Some candidate runs overlapped compilation, so elapsed times are raw
observations, not a controlled speed comparison. The original repository was
read only throughout.

| Build | Run | Index seconds | Index peak MiB | Full-scan peak MiB |
| --- | --- | ---: | ---: | ---: |
| Baseline, SHA-1 only | 0 | 6.334 | 677.5 | 870.3 |
| Baseline, SHA-1 only | 1 | 4.416 | 677.3 | 900.4 |
| Baseline, SHA-1 only | 2 | 4.615 | 676.7 | 870.3 |
| Candidate, both hashes | 0 | 4.695 | 815.4 | 890.0 |
| Candidate, both hashes | 1 | 5.828 | 813.8 | 890.0 |
| Candidate, both hashes | 2 | 6.778 | 813.8 | 888.5 |

For build time, `cargo test -p gitcomet-git-gix --test log_integration --no-run
--offline` rebuilt the workspace core/backend and test from separate baseline
and candidate checkouts with cached dependencies. Wall times were **14.509 s**
and **11.403 s** (Cargo reported 14.45 s and 11.35 s). These are warm dependency
rebuilds, not clean workspace builds or evidence of a compile-time improvement.

Files/reftable comparison used two disposable shared clones, migrating only the
reftable copy. Each had 39,249 tags and 1,820,508 reachable indexed commits. Both
received copies of the same source commit-graph chain before the matched run.

| Storage | Index seconds | Index peak MiB | Full scan seconds |
| --- | ---: | ---: | ---: |
| Files | 4.140 | 533.4 | 24.721 |
| Reftable | 4.255 | 560.9 | 24.663 |

Earlier runs without a local commit graph took 88.796 s / 2,092.4 MiB for files
and 97.057 s / 2,116.2 MiB for reftable. Those clones cannot be compared directly
with the source repository's timings or memory, because their ref sets and
commit-graph availability differed.

The ignored `reference_snapshot_benchmark` measured the native facade separately:

| Fixture | Cold HEAD | Warm HEAD mean | Branch enumeration | Peeled tags | HEAD log (limit 50) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Chromium files copy | 106.167 ms | 13.10 µs | 0.627 ms (1) | 490.547 ms (39,249) | 1.843 ms (1) |
| Chromium reftable copy | 101.950 ms | 19.15 µs | 7.585 ms (1) | 416.491 ms (39,249) | 0.012 ms (1) |
| 50,002-ref / 5,000-HEAD-log fixture | 49.471 ms | 10.63 µs | 46.241 ms (50,001) | 0.481 ms (0) | 2.736 ms (50) |

All warm HEAD loops spawned zero Git commands. The large-ref fixture's single
table occupied 1,652,794 bytes on disk and an estimated 21,353,551 bytes retained.
After one commit, refreshing HEAD took 20.636 ms and reused the old table while
loading the new one. After compaction it took 52.563 ms and loaded one new table.
The Chromium reftable copy retained an estimated 16,893,368 bytes for 1,352,810
table bytes. These measurements support whole-file reads for the tested sizes;
they do not establish a bound for arbitrarily large reflog tables.

## App verification

The built app opened SHA-256/files, SHA-1/reftable, and SHA-256/reftable fixtures
under XWayland and displayed their history, branches, tags, and status. Commit
details displayed SHA-256 IDs using the existing middle abbreviation.

Interaction checks used an isolated X11 display after desktop focus interfered
with automated input. In the combined-format fixture, the GUI staged a resolved
conflict, unstaged it while preserving `CHERRY_PICK_HEAD` and the cherry-pick
banner, staged it again, and committed successfully. The resulting ID was
`acbdaa55b685268d2bcbd462a2ff216267915aaf3c96d3a44136f2a8d964fa64`.
The GUI also created, renamed, and deleted a branch, created and listed a stash,
and compared all four commits including the root. Both the range's changed-file
list and the file diff showed the expected addition against the empty tree.
Screenshots and raw logs are stored locally under
`tmp/sha256-reftable-verification/`; this ignored evidence directory is not a CI
job or a production dependency.

## Accepted limitations

- gix's `includeIf onbranch:` evaluation still sees the placeholder HEAD in a
  reftable repository. Branch-name cache invalidation is fixed; Git CLI commands
  continue to evaluate their own config correctly.
- Replace refs held in reftable are not applied by gix object traversal.
- Changing ref storage while a repository is open requires reopening it.
- A `.gitmodules` file present only in the HEAD tree, absent from worktree and
  index, is treated as absent by the reftable submodule adapter.
- Native reftable writes, compatibility-object-format conversion, and format
  selection controls in the Init UI remain out of scope.
