# WSL agent verification, 2026-12-21

Tested revision `8da01d03b` on Windows with Ubuntu-26.04, WSL 2 x86_64.
The debug desktop executable embedded the development Linux image
(25,527,392 bytes). Tests used disposable repositories, an isolated
Windows session file and a local bare remote. The distribution started
stopped. Timings below use a running distribution.

## Findings at the tested revision

The [blame follow-up](#blame-follow-up) revisits findings 2 and 3.

1. **Path collision.** Commit separate files named `foo/bar` and
   `foo\bar` in Linux. Append one line to the former and two to the
   latter. Linux Git and a direct agent request distinguish both.
   Windows status returned 19 unstaged entries for 20 changes. Stats
   with supplied status showed one addition for both lookups. A full
   scan showed two for both. Blame for the literal backslash returned
   the nested file's line even though the diff showed the literal file.
   Explicit staging of the literal path staged the intended file in this
   test. Preserve Linux path identity through status, maps and RPC before
   relying on these results. Windows PathBuf equality and separator
   replacement both need attention.
2. **Blame on deep history.** Commit a 250,000-line text file once and
   then change only a different file for 10,001 commits. Direct agent
   blame at HEAD still used a full core after 73 seconds and was stopped.
   Linux Git porcelain blame took about 181 ms including launch, with
   output discarded. The Windows reader waits about 30 seconds before
   falling back. The direct measurement bypassed that deadline. Profile
   history traversal and avoid retrying expensive work over the share.
3. **Large replies.** Blaming that file at the root commit ended the agent
   with InvalidData in 728 ms. A 34 MiB single-line untracked file did
   the same for working-tree blame. The protocol limits each JSON frame
   to 32 MiB. A 25,000-line successful reply already used 5.64 MB.
   Return an explicit size error or stream bounded chunks and keep the
   session available for subsequent requests.
4. **Cancellation race.** In ten warm requests for 1,000 changed paths,
   cancellation was signalled at about 30 ms. Three returned success
   at 35–39 ms and seven reported cancellation. Worker::call checks
   before waiting, then accepts a reply without another check. Recheck
   cancellation on receipt if cancelled work must never reach callers.
   No stale response was observed on the following request.
5. **Non-UTF-8 paths.** One untracked Linux name containing byte FF
   caused Windows status to fail for the repository. Linux Git still
   listed it. This affects the routed status path outside agent RPC.
6. **Watch recovery is finite.** Killing just the watcher produced new
   processes in 1.27, 2.19 and 4.23 s. After a fourth loss there was
   no watcher after 6 s. The retry loop has a lifetime budget per
   monitor. Consider resetting it after stable operation.

## Desktop performance

Elapsed seconds from process launch to the built-in active_repo_ready
event. Three runs per configuration in alternating order, with agent
choice forced by environment. Each run used the same checkout. First
interactive events across the 18 starts took 0.47–0.80 s. Readiness
includes status and history. It does not measure completing every
background operation or clicking through the interface.

| Generated files | Modified | Agent off, runs | Agent on, runs | Median off → on |
|---:|---:|---|---|---|
| 40 | 40 | 1.79, 1.85, 2.03 | 2.80, 2.05, 2.30 | 1.85 → 2.30 s |
| 10,000 | 1,000 | 4.22, 3.88, 4.06 | 2.44, 3.06, 2.59 | 4.06 → 2.59 s |
| 100,000 | 1,000 | 14.96, 11.62, 12.91 | 3.12, 2.74, 3.19 | 12.91 → 3.12 s |

These are synthetic local measurements. The small repository got slower.
The largest also had 10,002 commits and a large file. A separate Windows
backend run took 280 ms to open it and 273 ms for status. After an
interrupted first request, stats took 554 ms, then 35–38 ms warm.
Blame of a three-line file took 296 ms then 15 ms.

## Agent throughput

Each generated file started with three lines. Replace the middle line
and append another, then check every result for two additions and one
deletion. Files were split into directories of 100. Direct timings
include Windows Python framing, pipe transport, parsing and validation
on a persistent connection. They exclude app scheduling. Linux Git
numstat comparisons covered the initial 40 and 1,000 edit cases.

| Changes in 100,000 files | Supplied paths | Including discovery | Linux reader RSS after scans |
|---:|---:|---:|---:|
| 1,000 | 9.9 ms | 96 ms | 41 MiB |
| 10,000 | 65 ms | 161 ms | 42 MiB |
| 50,000 | 317 ms | 389 ms | 138 MiB |
| 100,000 | 641 ms | 679 ms | 246 MiB |

Medians of ten scans for 1,000 edits and three scans for each larger
batch. The final reply was 8,200,036 bytes. Windows backend status at
100,000 edits took 581 ms. Stats completed in 1.28 s. Cancel requests
at 500 and 350 ms returned Cancelled at 564 and 353 ms. Fresh requests
then returned all 100,000 entries in 1.06 and 0.93 s.

## Functional checks

- The Windows backend exercised history details, branches, checkout,
  diffs, stage, unstage, stash create/apply/drop, commit, tag, worktree
  listing, discard, push, fetch and fast-forward pull with local Git.
  The app store cloned a WSL share source. Immediate and mid-clone
  aborts removed new directories and preserved a pre-existing empty one.
- A persistent reader followed repeated edits, index changes and commits.
  HEAD, staged and unstaged blame returned their respective contents.
  Eight concurrent readers across four roots passed 80 blame checks.
- Tested Unicode and spaces, case variants, brackets, colon, trailing
  period and space, tab, newline, long paths, binary, CRLF, chmod,
  symlink, rename, delete, untracked, unborn, bare and conflicted states.
  The conflict appeared only in unstaged status, without line counts.
  Bare status was empty and line stats reported BareUnsupported.
- Large and linked worktrees reported full watch coverage. Deep edits,
  500-file bursts, renames, staging, branch creation and deletion of
  files produced events in 110–369 ms including the writer launch.
  Ignored files produced no event in two seconds. AppStore observed
  external creation and staging. Killing both helpers and editing again
  led to replacement processes. Force-quitting the isolated debug app
  left no agents when checked 800 ms later.
- Invalid CPU, oversized payload, incorrect digest, truncated image,
  wrong protocol, missing and relative roots and a non-repository
  failed startup. A missing helper still allowed desktop readiness.
  Malformed, truncated and oversized input frames closed the read
  session. The isolated Linux HOME and TMPDIR remained empty.

## Repeatable coverage and limits

Use the [Windows live test instructions](wsl-repositories.md) to run
the persistent-session, launch interruption and AppStore refresh checks.
Performance, workflow and failure-injection measurements above used
separate temporary harnesses. The new session test keeps one agent alive
across changes in HEAD, the index and working-tree content.

Windows denied interactive automation for GitComet. Desktop measurements
used real processes with startup probes. Dialogs, credential prompts,
interactive rebase, terminal, signing, LFS, annex, submodules, external
servers, other kernels and architectures, forced distribution shutdown
and signed upgrade tests remain unverified in this run.

## Blame follow-up

The long traversal in the development image came from the debug-only
consistency check in `gix-blame` 0.21.0. It tokenizes two entire blobs
and compares lines before checking for an unchanged parent blob. The
same work happens in the native Windows backend. On a 250,000-line file
with 30 subsequent unrelated commits, changing only this dependency's
debug assertions reduced native Windows development time from 5.21 s
to 85 ms. The workspace now applies this setting to development builds
of both clients and retains the checks in the CI test profile.

The release backend already omits that check. Three fresh Linux release
processes on a warm filesystem took 164, 159 and 157 ms to attribute
250,000 lines at HEAD across 10,001 unrelated commits. Each attributed
every line to the original commit. These measurements exclude RPC.
The old release agent reached its single-frame size limit in 576 ms
on the same HEAD request and exited before returning any annotations.

Protocol 3 returned the 56,388,901-byte JSON reply in two frames. The
Windows backend took 1.08 s for the first request including agent startup
and 882 ms for a second request. A separate direct Windows RPC check
verified all 250,000 line texts and commit IDs twice, with a successful
100-line request in between. The two large calls took 892 and 863 ms.
These times include transfer and decoding, and exclude UI rendering.

The Linux agent also returned a single 34 MiB uncommitted line intact.
A 129 MiB line exceeded the new 128 MiB message ceiling and produced
`Unavailable`. A subsequent small request succeeded on the same pipe
in both cases. Both endpoints still buffer a whole serialized reply.

## Protocol 4 follow-up

The [binary codec](../crates/gitcomet-core/src/agent/protocol/codec.rs)
sent the same synthetic 250,000-line case in one frame of 6,003,557
bytes including framing, about 89% smaller than the protocol 3 JSON.
The test repository had 10,001 subsequent unrelated commits. Each direct
Windows RPC run checked every line's text and commit ID twice, with a
100-line request between the two large replies. Each backend call checked
the number of lines and every commit ID.

Five runs after compilation finished gave the following Windows backend
times with a running Ubuntu-26.04 distribution and a bundled release agent.
The first request includes starting a fresh reader. Each run also exercised
the direct connection before the backend, so the file cache could be warm.

| Request | Times in ms | Median |
|---|---|---|
| First | 534, 478, 493, 496, 557 | 496 ms |
| Second | 187, 183, 209, 184, 331 | 187 ms |

During the desktop build, three additional runs took 1.38–1.87 seconds
for the first request and 392–886 ms for the second. These measurements
exclude rendering. The earlier protocol 3 timings were single observations.

The Linux CI-profile agent also returned a single 34 MiB line correctly
and reported a 129 MiB line as unavailable. Both were followed by successful
stats calls on the same connection. The Windows debug executable passed
the embedded release-agent manifest check.
