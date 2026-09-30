SHA-256 and reftable repository support — revised implementation plan

Reviewed against GitComet commit `102f8076b3d043aa6e0ff90454bd0b197631c771`,
the locked gix 0.88.0 sources, Git 2.50.0 source, and local Git 2.55.0 probes
on 2026-09-29. The implementation is now present on `feat/git_extension_formats`.
See [implementation and verification results](sha256-reftable-verification.md),
including the measured SHA-256 memory cost and subsequent optimizations that
bring indexing peak RSS back below the original baseline on the benchmark input.

Keep the two-part delivery: land SHA-256 support independently, then build
reftable support on it. Preserve the agreed constraints: a native read-only
reader, no third-party reftable crate, no production CLI snapshot of the ref
database, Git-owned reftable writes, dedicated integration tests in existing
test jobs, and one-off local format sweeps.

The existing call-site inventory is useful. The largest changes needed are
contracts for writes, preservation of symbolic refs, revision parsing, and the
verification oracle. Do not start the broad call-site migration before these
contracts and a reader prototype pass their tests.

| Priority | Finding | Required plan change |
| --- | --- | --- |
| P1 | Current gix deletion checks the observed raw target and does not dereference. Plain `git update-ref` deletion follows a symbolic ref and can delete its target. | Specify expected values and dereference behavior in the write API; test symbolic deletion and concurrent changes. |
| P1 | Converting every symbolic reference to `Target::Object` discards information used by `hash_reference_identity`. Retargeting a symref between refs at the same OID would stop changing that fingerprint. | Keep raw target, resolved OID, and peeled OID distinct; expose a read-only facade rather than unrestricted synthetic gix references. |
| P1 | Splitting revision text at `:`, `~`, `^`, or `@{` does not define a safe parser for dates, message searches, index syntax, and combinations. | Recognize a small complete grammar; send unsupported syntax unchanged to the existing Git command runner. |
| P1 | The proposed reflog oracle uses commit dates, and the decoder omits Git's empty-reflog existence markers. | Verify reflog dates and identities separately, filter existence markers before applying limits, and retain raw log fixtures. |
| P2 | A 32-entry cache does not bound bytes, and reading entire tables also retains potentially large compressed reflogs. | Add byte accounting, cancellation, a large-table policy, and early cold/warm measurements. |
| P2 | `head_state()` includes the OID; using all of it as the conditional-config key would invalidate on ordinary commits and detached-HEAD movement. | Key branch-dependent config freshness on symbolic branch identity only. This does not fix the accepted gix includeIf limitation. |
| P2 | The local sweeps omit `gitcomet-core`, despite identifying format-dependent tests there. Skipped integration tests could also make coverage appear stronger than it is. | Include core in the sweeps; report capability skips and require actual execution on supported test environments. |

The write distinction is observable with both ref formats: create a symbolic
`refs/heads/alias` pointing to `refs/heads/probe`, then submit
`delete refs/heads/alias` without `no-deref`. Git deletes `probe` and leaves the
symbolic alias dangling. Current gix `Reference::delete()` instead builds a
non-dereferencing deletion with `MustExistAndMatch(self.inner.target)`.
See [Git's update-ref contract](https://git-scm.com/docs/git-update-ref) and
the current deletion callers in
[porcelain.rs](../crates/gitcomet-git-gix/src/repo/porcelain.rs),
[tags.rs](../crates/gitcomet-git-gix/src/repo/tags.rs), and
[remotes.rs](../crates/gitcomet-git-gix/src/repo/remotes.rs).

The intended support matrix remains:

| Object format | Ref format | Acceptance |
| --- | --- | --- |
| SHA-1 | files | Existing behavior and performance preserved |
| SHA-256 | files | Part A acceptance suite |
| SHA-1 | reftable | Part B acceptance suite |
| SHA-256 | reftable | The same Part B suite, explicitly parameterized |

“Support” covers open, status, history, diffs, staging, commits, branches, tags,
stash, reflogs, worktrees, submodules, and operation-state handling, subject to
the previously accepted limitations listed below. Do not describe this as
unqualified parity with every Git repository extension.

1. **Part A: enable SHA-256 and fix the application assumptions.**

   Add `sha256` beside `sha1` in the workspace gix features and update the
   lockfile without an unrelated dependency upgrade. Confirm the resolved
   feature graph and compilation. Preserve SHA-1 as the default. Treat
   `ObjectId` size growth as a measured build property, not an API guarantee.

   Keep the six product changes from the original plan:

   - Replace the single empty-tree constant with the two constants,
     `empty_tree_id_like`, and `is_empty_tree_id`; migrate the reducer, labels,
     layout, and commit-stat callers. Use the full oldest commit ID, including
     `index.commit_id(oldest)` in the indexed path. Document that the helper
     takes a complete OID; do not silently infer a format from an arbitrary
     abbreviated revision or a branch name.
   - Use the repository's null OID for synthesized uncommitted blame.
   - Pass the repository OID width, obtained from a complete displayed commit
     ID where available, into commit-message link scanning. Keep whole-token
     checks so a rejected 64-character checksum does not become a linked
     40-character prefix. A missing-context fallback remains 40.
   - Accept 40 or 64 hexadecimal characters in permalink full-ID detection.
   - Change the reveal hint to “or the full id”.
   - Derive the signature-buffer capacity from the repository hash width if
     touching that code; this is not a correctness dependency.

   The proposed SHA-256 empty-tree ID is correct:
   `6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321`.
   Verify both constants independently against `git hash-object -t tree
   --stdin`, with empty input, in explicitly initialized repositories. Also
   compare the backend value with `gix::ObjectId::empty_tree(repo.object_hash())`.

   Add `tests/sha256_integration.rs` using the existing isolated Git command
   environment. Use explicit `--object-format=sha256 --ref-format=files` and
   an explicit initial branch, rather than relying on process defaults.
   Cover the original open/status/stage/unstage/commit, loose/commit-graph/pack
   history, root comparison, diff, blame, branch, shallow-clone, and same-format
   submodule cases. Add unborn and detached HEAD, merge parents, and actual
   SHA-256 stash/operation-state checks so these advertised capabilities have
   permanent coverage beyond the local sweep. Split these into focused tests
   sharing a fixture helper instead of one stateful test with many assertions.

   Keep the core/UI helper tests. In the root comparison test, use a nonempty
   root commit and exercise both file-list and text-diff paths; do not rely on
   an empty commit having materialized the empty tree in the object database.

2. **Part A: acceptance and performance.**

   Run the targeted SHA-256 tests and affected core, backend, state, and UI
   suites. Run the SHA-256 sweep specified in step 10, including core. Fix
   product failures with permanent format-specific cases and make test-only
   assumptions format-aware. Fixed SHA-1 unit fixtures need not all become
   generated fixtures.

   Compare the same large SHA-1 repository using pinned baseline and candidate
   commits, the same toolchain/profile, and separate fresh processes. Record
   `size_of::<gix::ObjectId>()`, history-index construction seconds, phase RSS,
   peak MiB, and range-read timings. Compilation time is a separate metric
   from index construction time. Use at least three comparable runs and keep
   individual measurements as well as the median.

   The existing benchmark is in
   [log_integration/snapshot_refresh.rs](../crates/gitcomet-git-gix/tests/log_integration/snapshot_refresh.rs),
   under `indexed_history_large_repository_benchmark`. Pin the Chromium input
   state and record commit/ref counts. Preserve the agreed merge checkpoint:
   if repeatable peak-memory growth exceeds approximately 10%, report the raw
   data and discuss it before merging. Do not assume the feature toggle is
   necessarily the only possible mitigation.

3. **Part B foundation: contracts, fixture factory, and format detection.**

   Add a crate-level `refs` module, also usable by `ignore.rs`. Suggested
   separation remains `files`, `revision`, `state`, `write`, and
   `reftable/{bytes,table,log,stack}`. Do not impose a 900-line target on the
   parser, validation, routing, and cache implementation.

   Distinguish these operations in the internal API:

   | Operation | Contract |
   | --- | --- |
   | `find_exact(name)` | Exact byte-preserving reference lookup; raw direct or symbolic target; missing is distinct from unreadable/corrupt. |
   | `head_state()` | Preserve symbolic target and resolved OID separately; an unborn target is distinct from a missing/corrupt HEAD. |
   | `head_oid()` / `head_branch()` | Convenience methods over that state with documented symbolic-chain semantics. |
   | `iter(namespace)` | Read-only entries retaining names and raw targets. Default `all` excludes root refs to preserve current gix behavior; root enumeration is explicit. |
   | `resolve_object(spec)` | Resolve one object, preserving ambiguity/error semantics; callers explicitly peel to a commit/tree where required. |
   | `reflog(name, limit)` | Exact-ref log entries, newest update first; merge deletions and remove existence markers before applying the limit. |
   | `operation_state()` / root-ref reads | Combine actual ref storage with Git's operation files; absence must never mask a read error in mutation guards. |
   | `apply_edits(edits)` | Separate write interface containing expected raw values and explicit dereference behavior. |

   Keep reference names and symbolic targets as `BStr`/`BString` or gix's
   byte-preserving name types internally. Valid Git ref names are not required
   to be UTF-8. Convert for display only at existing application boundaries.

   A read entry needs the equivalent of:

   ```rust
   struct RefEntry {
       name: FullName,
       target: RefTarget, // Direct(ObjectId) or Symbolic(FullName)
       resolved: Option<ObjectId>,
       peeled: Option<ObjectId>,
   }
   ```

   A private synthetic gix reference may help reuse object peeling and
   config-related utilities, but do not make it the authoritative record or
   expose its write methods through the facade. Fingerprints must include the
   raw symbolic target and resolved OID. Test changing a symbolic target
   between two refs pointing to the same object.

   Preserve lazy streaming in files mode. Prove the iterator/platform lifetimes
   in a small compiling adapter before moving large call sites; a files
   iterator borrows its platform as well as the repository.

   Detect `extensions.refStorage` from repository-format configuration with
   explicit source/precedence rules. Test absent, `files`, `reftable`, unknown
   values, linked worktrees, and misleading global/environment overrides.
   Unknown formats must fail clearly instead of falling through to files.
   Use `repo.common_dir()` and `repo.git_dir()` as resolved by gix. Keep the
   accepted requirement to reopen after external format migration.

   Resolve the Git capability policy here, before write migration. The
   documented baseline is Git 2.50; today's Settings version check is advisory,
   not a backend open gate. A separate 2.45 threshold does not cover the whole
   planned write protocol. Reuse the selected executable/runtime information
   and validate the required commands against Git 2.50 and current Git; avoid
   spawning `git --version` on every view. Unsupported executable errors must
   be actionable and must not depend on opening Settings first.

   Create a shared fixture factory with explicit object/ref format, initial
   branch, identity, configuration isolation, and deterministic fixture dates.
   Run each files/reftable twin under the same object format. Compare exact
   IDs only where the fixture objects are deliberately identical; across hash
   formats, or nondeterministic backend-created commits, compare graph and
   operation semantics instead. Do not mutate global process environment from
   parallel Rust tests to pin dates.

4. **Part B reader: validate tables and logs against independent fixtures.**

   Keep safe checked parsing, whole-table reads as the initial implementation,
   no persistent file handles, and `flate2`/`crc32fast`. Add those as direct
   workspace/crate dependencies without unrelated lockfile changes. Verify
   the resolved compression features rather than assuming transitive presence
   determines the effective backend.

   For tables, cover v1 SHA-1, v2 `sha1`, and v2 `s256`; reject hash-format
   mismatches and unsupported versions. Validate header/footer agreement,
   footer CRC, offsets and section boundaries, block lengths, restart tables,
   sorted unique keys, prefix lengths, varint overflow, and update-index bounds.
   Include empty tables, log-only tables, unaligned multi-block tables,
   non-power-of-two alignment, and final blocks with omitted padding. Account
   for the file header in first-block lengths and offsets. Index/object blocks
   may remain unused for lookup, but their presence and legal sizes must not
   confuse the section scanner. Footer CRC does not checksum ref-block payloads;
   arbitrary flipped bytes can remain structurally valid.

   For logs, require bounded inflation to the declared inflated block size,
   complete zlib streams, and checked consumed-input accounting. Do not align
   log blocks using the table's ref-block alignment. Merge by raw ref name and
   update index, with the newest table deciding duplicate keys and tombstones.
   Distinguish a deletion record from an update whose OIDs are zero.

   Git uses an update with both old and new OIDs zero as an empty-reflog
   existence marker. Suppress it from displayed entries and selector counting.
   This behavior exists in the inspected Git 2.50.0
   [`yield_log_record`](https://github.com/git/git/blob/16bd9f20a403117f2e0d9bcda6c6e621d3763e77/refs/reftable-backend.c#L2123).

   Keep the proposed signed-HHMM conversion: Git 2.50.0's
   [`fill_reftable_log_record`](https://github.com/git/git/blob/16bd9f20a403117f2e0d9bcda6c6e621d3763e77/refs/reftable-backend.c#L289)
   stores `+0530` as 530, despite the published format document describing
   minutes. Test Git-produced positive and negative non-hour offsets. Preserve
   raw message bytes in decoding; strip at most the expected terminal newline
   at the gix-log/application boundary, with empty/no-newline fixtures too.

   Use the test encoder for deliberate malformed records, but do not make it
   the sole oracle for the decoder. Include small checked-in Git-produced
   binary fixtures with provenance, generator commands, and expected records.
   Exercise these fixtures without requiring a reftable-capable Git executable.
   Keep all-offset truncation and deterministic mutation tests bounded to small
   fixtures. Assert no panic/hang/unbounded allocation, not that every bit flip
   must be detected as corruption.

   Return contextual parse errors with table path, offset, and cause. Do not
   translate parse, permission, missing-object, or symbol-cycle errors into
   an empty branch list or unborn HEAD. Add cancellation checks between files,
   blocks, and long merges, including cold-cache loads.

5. **Part B stack: routing, snapshots, cache, and an early performance gate.**

   Treat each captured `tables.list` as an immutable stack generation. Read
   its table files, retry missing tables against a fresh list, and return a
   distinct transient-change error after a bounded retry budget. An unchanged
   list referring to a missing table is a damaged stack, not an empty one.
   A complete older generation is a valid snapshot; do not require it to stay
   the latest generation throughout a read. Validate table-list entries before
   joining them to paths: no absolute paths, separators, or parent traversal.

   Define and test initial empty-stack/missing-list behavior against Git.
   Preserve the original distinction between an expected common stack and an
   absent optional linked-worktree stack, while ensuring a missing HEAD in an
   initialized worktree is not silently called unborn.

   Routing must cover all of the following:

   - Main-worktree root refs and shared refs in the common stack.
   - A linked worktree's root refs and `refs/worktree/`, `refs/bisect/`, and
     `refs/rewritten/` in its private stack, without falling back to main's
     per-worktree refs when a private name is missing.
   - Explicit `main-worktree/...` and `worktrees/<id>/...` reference syntax,
     including symbolic resolution that crosses from private HEAD to a shared
     branch. See [Git's worktree ref rules](https://git-scm.com/docs/git-worktree#_refs).
   - File-backed `FETCH_HEAD` and `MERGE_HEAD`, including multiple entries where
     the consuming operation requires them. The table root-ref abstraction
     must not imply that these are ordinary single-OID table records.

   Keep immutable `Arc` snapshots, short cache locks, and I/O/decompression
   outside locks. Reuse tables by their immutable names within a repository
   generation; key the cache with normalized stack identity and object format,
   and handle repository replacement/reopen explicitly. Prevent a slower old
   load from replacing a newer cached generation. Reuse one view through each
   logical read, including the fingerprint and subsequent iteration.

   A common/private pair consists of separately published stacks. State that
   consistency guarantee explicitly; do not promise a globally atomic snapshot
   across stacks, index, config, worktree files, or later CLI commands. Writes
   must verify expectations through Git instead of trusting read snapshots.

   Retain the entry-count cap only alongside a resident-byte budget covering
   raw buffers, parsed refs, merged structures, and decoded logs. Do not inflate
   logs for HEAD/branch reads. Specify what happens to a table too large for the
   cache; eviction alone does not bound the transient allocation from `fs::read`.
   Start with measured whole-file reads, and use safe bounded reads of required
   sections for oversized tables if the memory/latency budget requires it.

   Before migrating the application, measure cold HEAD/open, warm HEAD lookup,
   branch/tag enumeration, a limited reflog read, one commit, and compaction on
   a large ref set and a long-log fixture. Record bytes read, bytes retained,
   tables/blocks decoded, elapsed time, and process count. If scanning all log
   blocks for a limited reflog read is too costly, use the log index or cache
   the relevant blocks; do not assume a no-spawn path is automatically cheap.

6. **Part B writes: preserve existing mutation semantics.**

   Define expected values such as `Absent`, `Direct(oid)`, and
   `Symbolic(target)`. Preserve gix writes in files mode. In reftable mode use
   the existing executable selection, environment, cancellation, tracing, and
   error handling around `git update-ref --stdin -z`.

   Use `create` for must-not-exist creation. Use explicit `no-deref` behavior
   for deleting the named reference and expected raw targets for symbolic
   deletion, with the corresponding `symref-*` commands supported by the
   chosen baseline. Use full repository-width OIDs. Include reflog messages and
   creation/deletion policy. Preserve the generic committer fallback for the
   metadata operations that currently use it, scoped to that child command;
   do not invent an identity for user commits or persist one in config.

   Define which batches are atomic and which callers retain best-effort cleanup
   semantics. For an atomic batch, a single failed expected-value check must
   prevent all its edits; do not accidentally enable partial-success behavior.
   Keep config cleanup after successful branch deletion. Report failures without
   partially updating application caches, and obtain a fresh view after success.

   Test existing/missing refs, concurrent move/deletion/symref retargeting,
   symbolic aliases, no configured email, detached/unborn HEAD, lock failures,
   branch-in-use protection across worktrees, and failed multi-edit transactions.
   Use deterministic interleaving for race tests. Verify both the intended ref
   and the unaffected target after symbolic deletion.

7. **Part B revisions: keep native fast paths deliberately small.**

   Separate exact lookup from Git's short-name lookup precedence. Resolve
   symrefs with cycle detection and a Git-compatible bounded depth; keep
   dangling entries distinguishable even when a display iterator omits them.
   Test ambiguous tag/branch names, hex-looking ref names, and ambiguous OID
   prefixes. Only treat a full hexadecimal ID as complete when its width
   matches the repository's primary object format.

   Recognize a complete initial grammar covering HEAD/`@`, supported ref names,
   full OIDs, unambiguous abbreviated OIDs, numeric reflog selectors, supported
   ancestry/peeling operators, and tree-path lookup. Rewrite only the resolved
   base and delegate object traversal to gix. Preserve the original bytes of
   unsupported expressions and pass the entire expression unchanged to
   `git rev-parse --verify --quiet --end-of-options` using an argument, not a
   shell command. Never use fallback to conceal a corrupt native stack.

   Add a table of supported expressions and equivalence tests for `HEAD~2`,
   `HEAD^2`, `tag^{commit}`, `tag^{tree}`, `tag^{}`, `stash@{1}`, `@{0}`,
   paths with colons, index forms such as `:0:path`, date selectors containing
   colons, `@{u}`, `@{-1}`, and message searches. Unsupported grammar may use
   the allowed CLI fallback; hot HEAD/diff paths must remain native. Validate
   the returned OID and the object kind/existence needed by each caller.

8. **Part B integration: migrate in dependency order.**

   Add the syntax guard before migration and keep a reviewed, shrinking
   allowlist keyed by file and enclosing symbol, not brittle line numbers.
   Cover raw ref fields, free-function calls, method calls, and filesystem ref
   probes where practical. A `syn` visitor is a regression aid, not proof that
   a call is safe: it lacks receiver types and cannot see gix's internal HEAD
   reads. Maintain the upstream call audit alongside runtime integration tests.

   Use these reviewable groups; split further when needed, keeping every commit
   compiling and its existing tests green:

   | Order | Migrate | Required acceptance cases |
   | --- | --- | --- |
   | 1 | HEAD ID/branch and operation state together: `history`, `git_ops`, `porcelain`, log walk | Normal/unborn/detached HEAD; resolved single cherry-pick and revert; unstage-all preserves the operation; worktree branch protection. |
   | 2 | HEAD-dependent diff/blame, index fallback, status, submodule-status setup | Staged diff old side; committed blame; clean/dirty/untracked/conflicted status; staged rename; missing index; gitlink without `.gitmodules`. |
   | 3 | Branch/ref lookup, tags/remotes, namespace fingerprints, all-branches history | Direct/symbolic/dangling refs; custom namespaces; non-commit refs; symref retarget at unchanged OID; externally changed refs while the backend remains open. |
   | 4 | Reflog consumers and revision callers | Stash list/show/apply/pop/drop; HEAD reflog; deletion/existence markers; native and fallback revision expression matrix. |
   | 5 | Remaining create/delete/prune writes through the tested write layer | Exact mutation tests from step 6; branch rename and config cleanup; tag deletion; remote-tracking prune. |
   | 6 | Submodule callers including `ignore.rs`, config freshness, watcher policy | Real reftable child repository; mixed parent/child ref formats; main/linked worktree watch roots; external tag/ref updates. |
   | 7 | Guard cleanup, reword/rebase shell snippets, complete operation flows | Merge, single and sequenced cherry-pick/revert, rebase continue/skip/abort, resolved-conflict guards, and the REBASE_HEAD/done fallback. |

   Keep the original detailed symbol inventory as the migration checklist:
   `gix_head_id_or_none`; HEAD branch consumers; direct status collectors;
   `index_or_load_from_head_or_empty`; loose local-branch collection;
   `ref_namespace_fingerprint`/`hash_reference_identity`; remotes/tag lookups;
   all-branch tips; stash and HEAD logs; every revision caller; all native
   ref writes; operation-state and root-ref probes; `submodules()` consumers;
   `ConfigRepo`; monitor policy; and reword-plan snippets. Recompute locations
   from symbols when implementing; the original paths mostly live under
   `src/repo/`, not directly under `src/`.

   Do not key `ConfigRepo` on resolved HEAD OID. Its branch-sensitive key is
   the symbolic branch identity, with detached state represented consistently;
   ordinary commits on a branch and movement while detached must preserve
   existing cache behavior. Resolving the real branch for invalidation still
   leaves the accepted includeIf evaluation limitation described below.

   For watcher correctness, conservatively classify common and private
   `reftable` changes as relevant ref/tag changes initially. Test creation,
   replacement, deletion, compaction, and updates from another process. Coalesce
   reloads using existing monitor behavior; measure reload cost because ordinary
   branch/reflog updates share storage with tags.

9. **Independent reader verification and regression policy.**

   Compare refs against `git for-each-ref --include-root-refs`, with explicit
   namespace/root filtering and NUL-separated fields. Retain nested annotated
   tags and tags targeting trees/blobs. The proposed `%(*objectname)` oracle
   fully peeled the nested-tag fixture on the probed Git 2.55.0; also verify
   behavior on the supported baseline, using `rev-parse <ref>^{}` where a
   separate full-peel assertion is helpful.

   Replace `%ct %cd` in the reflog oracle. They report the referenced commit's
   committer time, not the reflog update time. A local probe with a commit at
   `1700000000 +0000` and a later ref update at `1800000000 +0530` returned the
   former from `%ct/%cd` and the latter in `%gD` with `--date=raw`. Use `%H`,
   `%gD`, `%gn`, `%ge`, and `%gs` for Git-visible fields, with unambiguous
   delimiters. Compare old/new OIDs, exact messages, and fields not exposed
   directly by this command against saved raw files-backend logs or known
   fixture records. Include updates to the same old commit at different times
   and offsets; do not pin every reflog update to its commit's timestamp.
   See [Git's pretty-format field definitions](https://git-scm.com/docs/pretty-formats).

   Retain the 3,000-ref cross-check, small/large block sizes, restart interval 3,
   disabled auto-compaction writes, cross-table deletes, and explicit
   compaction. Add a non-power-of-two block size, no-UTF-8-assumption fixture,
   empty-log markers, and baseline/current-Git fixture provenance. Test symbol
   cycles, bounded chains, missing stacks, and mismatched hashes explicitly.

   Keep a bounded concurrent-writer test, plus deterministic fault injection
   that removes a table between list capture and read. Assert each individual
   stack view is consistent, retries are bounded, and a new view eventually
   observes committed changes. Do not demand that successive API calls during
   a writer race describe the same instant.

   Tests may skip only after a specific unsupported-capability probe on older
   developer Git versions, with the reason/version visible. Do not skip on
   arbitrary init/command failures. Existing supported CI/test environments
   must actually execute the matrix; checked-in reader fixtures always run.
   Report executed and skipped cases in the PR. This needs no new CI job.

   For each behavior fix, demonstrate the focused regression on the parent
   when practical. New module/API tests cannot always compile on the parent;
   use a backend-level reproducer or document that limitation instead of
   claiming a red run. Keep meaningful output for the PR, without requiring
   a full workspace test run for every mechanical migration commit.

10. **Final validation and release evidence.**

    Run the affected tests throughout, then the original combined checks:

    ```text
    cargo test -p gitcomet-core -p gitcomet-git-gix -p gitcomet-state
    cargo test -p gitcomet-ui-gpui
    cargo clippy --workspace --all-targets
    ```

    Before the local sweeps, replace test assertions about pseudo-ref file
    existence with semantic Git ref checks where appropriate. Keep explicit
    file checks for actual operation files such as MERGE_HEAD where that is
    the property under test. Run each sweep as its own process:

    ```text
    GIT_DEFAULT_HASH=sha256 cargo test -p gitcomet-core -p gitcomet-git-gix -p gitcomet -p gitcomet-state
    GIT_DEFAULT_REF_FORMAT=reftable cargo test -p gitcomet-core -p gitcomet-git-gix -p gitcomet -p gitcomet-state
    GIT_DEFAULT_HASH=sha256 GIT_DEFAULT_REF_FORMAT=reftable cargo test -p gitcomet-core -p gitcomet-git-gix -p gitcomet -p gitcomet-state
    ```

    These defaults affect compatible Git invocations, not necessarily
    `gix::init`, pre-existing fixtures, or explicit-format initializers. The
    permanent test matrix must therefore initialize all four combinations
    explicitly. Treat the sweep as additional bug discovery, not evidence
    that every existing test exercised every format. Exercise format-sensitive
    UI integration cases explicitly as well.

    Repeat the Part A measurements and compare a files repository with a
    disposable equivalent migrated to reftable. Do not migrate the user's
    source repository. Measure branch/tag listing, history-tip collection,
    cold/warm HEAD, limited reflog reads, refresh after one write, and refresh
    after compaction separately from history-index construction.

    Run the real app against all four combinations, including the issue's
    minimal SHA-256 repro, and check the original UI checklist plus detached/
    unborn HEAD, external ref updates, linked worktrees, and continue/abort of
    a conflicted operation. Use the available XWayland workflow for screenshots.
    Verify byte/path and compaction behavior through existing platform test
    jobs or available one-off Windows/macOS runs; state any platform not run.

    Merge evidence consists of actual matrix results, focused regression
    output, capability skips, benchmark measurements, and UI screenshots.
    Part A can merge independently. Part B is complete only after all required
    consumers have migrated and the guard allowlist contains reviewed permanent
    exceptions, including the administrative-directory recognition probe.

The accepted limitations remain unchanged: gix configuration reads may miss
branch-conditional includes because gix opens against the placeholder HEAD;
gix object reads ignore replacement refs stored in reftable; external ref-format
migration requires reopening; and `.gitmodules` present only in the HEAD tree
is treated as absent. Keep these visible in release/support documentation with
their consequences. Cache invalidation alone does not resolve the first one.

Out of scope remains format selection in the Init UI, `compatObjectFormat`
interoperability, new CI jobs for global-default sweeps, and native reftable
writes. The closed upstream
[gitoxide reftable experiment](https://github.com/GitoxideLabs/gitoxide/pull/2452)
does not supply a swappable backend for the locked gix version; do not make
delivery depend on it reopening.
