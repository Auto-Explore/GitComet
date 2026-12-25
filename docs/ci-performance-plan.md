# GitComet CI Performance Plan

Reduce total runner-minutes and time to a green build while keeping full coverage on one `macos-15-intel` runner.

## Resume here

[Pull request 925](https://github.com/Auto-Explore/GitComet/pull/925) landed the first round on `dev` on December 19 as `b7ebd869c`.
The second round is on branch `component-gallery`, on top of that commit.
Use `git worktree list` and `git status -sb` to locate the checkout. List the round's code commits with `git log --oneline origin/dev..HEAD -- scripts/ci/cache.py scripts/ci/run.py`.
Leave the original checkout and its separate dependency changes alone.
Resume at the first open item with its prerequisites available. Each completed item needs a verified change or a recorded decision based on measurements.

### Checkpoint, December 19

The first round holds single-lane dispatch, binary verification, the two cache layers, manual build experiments, Git test fixtures and the shared GPUI window constructor.
It also holds the stash-picker and syntax-cache test changes, typed resizing and the type-erased click handler.
The second round is not on the default branch yet. It drops the Windows CMD smoke build, adds the `runner-temp` trial, caches the vendored crates and raises the GPUI process limit.
Every open item needs hosted runners. A pull request cannot show a cache gain, because only default-branch pushes save caches. Compare default-branch runs.

Start with [the local test prerequisites](../CONTRIBUTING.md#testing).
Keep baseline reports under `target/profiling/ci-baseline` and candidate reports in separate directories set by `GITCOMET_CI_REPORT_DIR`.
These are local build outputs. Regenerate missing baselines from the base revision in a clean checkout with the same toolchain.
Compile, execute and run doctests for `workspace` before doing the same for `app-gui`. The two builds can replace the same application executable.

The local Linux x86-64 baseline used Rust 1.100.1, nextest 0.9.152, ten build jobs and four test threads per harness.
All 13,967 active workspace tests passed with 78 ignored. All 576 GUI application tests and both doctest commands passed.
Workspace compilation took 364.2 seconds and execution took 567.6 seconds. GUI application compilation took 84.6 seconds and execution took 14.3 seconds.
The machine was shared. Use these results for local comparison only.

## Baseline and objectives

Across 21 successful Intel jobs sampled December 15–18, 2026, the median job took 75m 39s.
The two compile and inventory steps together took a median 50m 22s. Test execution took 18m 56s.
Eight jobs [restored compiled dependencies](https://github.com/Auto-Explore/GitComet/actions/runs/50345773347/job/155309835911) and took a median 61m.
Thirteen [restored sources alone](https://github.com/Auto-Explore/GitComet/actions/runs/50321264716/job/155225241561) and took a median 78m 40s.
The revisions and runner images differed, so the gap is observational.

Across nine successful first attempts, the [full workflow](https://github.com/Auto-Explore/GitComet/actions/runs/50287985018) took a median 76m 43s and used 456m 52s of runner time.
Intel finished last five times and Windows four times.
The first milestone is an Intel median of 60 minutes or less, at least 10% fewer total runner-minutes and a shorter workflow.
Keep the [reporting tool's](../scripts/ci/report.py) 30-minute Intel target as the longer-term goal.

## Implementation checklist

### Measure and reuse builds

- [x] Allow manual single-lane runs of [Cross-Platform Tests](../.github/workflows/cross-platform-tests.yml). Preserve the full required matrix. Keep experiments read-only on shared caches.
- [x] Include auxiliary executables in inventory fingerprints and reject changed binaries before reuse.
- [x] Separate download, extraction, compilation, inventory, execution, packing and upload timings.
- [x] Split the cache into shared OS sources and compatible compiled dependencies. Use Zstandard, preserve Git hardlinks and timestamps, validate manifests and archive paths, and support either layer missing. Align Fedora's restore path and compression with Ubuntu.
- [x] Retain the newest compatible bundle for up to two Intel runner images. Budget 1,064 MiB each, 1,408 MiB per Windows architecture and 64 MiB for audit. Budget 800 MiB for the Linux and macOS source layers and 1,196 MiB for the Windows one. Verify actual sizes within 8.2 GB. Retire only superseded validation caches. Keep compiler, image, target, linker, flags, feature and profile compatibility. Hosted sizes remain part of the rollout checks below.
- [x] Trace why an exact Intel hit still rebuilt `gpui-ce`. Cache the vendored crates and the font assets one of them embeds, with pinned file times and a content digest. Exclude credentials, the rest of the workspace and results.
- [ ] Measure the Intel and Windows bundle sizes with the pinned units, using `cache-packing`. A bundle over its budget fails the job that packs it. Without them Intel packed 699 MiB of its 1,064, and they added 113 MiB on Linux.
- [x] Trial `opt-level = 0` for `gitcomet-state`, `gitcomet-git-gix` and `gitcomet-ui-media` in `ci-test`. Preserve release, benchmark and runtime-sensitive settings. The initial local pair used 24% less compiler CPU but only 2% less elapsed build time.

The Linux cache round trip used empty directories at the original absolute paths.
The source and compiled layers were 573 and 826 MiB respectively, rounded up. Together they unpacked in 15.6 seconds.
Cargo reported all 1,114 external workspace artifacts and all 1,079 GUI application artifacts fresh.
Both inventories matched the baseline. Moving Cargo home invalidated the external artifacts, so the compiled key includes the build and Cargo home paths.
The proposed maximum with both Intel images and the audit reserve is 7,804 MiB of the 7,820 MiB allowance. Check the [cache diagnostics](windows-test-runtime.md) and repository storage to verify retention during image rollouts.

The [first default-branch run](https://github.com/Auto-Explore/GitComet/actions/runs/50488517505) in the new format packed 699 MiB of compiled units on Intel, 1,044 MiB on Windows x64 and 1,024 MiB on Windows arm64.
The source layers were 545 MiB on macOS, 546 MiB on Linux and 940 MiB on Windows.
Every family shared one 640 MiB source budget, so the Windows x64 job failed while packing. Each family now has its own.

The budgets share the allowance equally. Each bundle's expected size is its measured size, plus 113 MiB on the compiled bundles for the pinned units.
With two Intel copies those sizes total 5,949 MiB, which leaves 1,807 MiB for seven bundles. Each budget is the expected size plus about 250 MiB.
That is 22% of room on the largest bundle and 47% on the smallest. After the old-format caches were retired, the repository held 3,838 MiB of these bundles and 718 MiB of CodeQL caches.

Use the manual `build-experiment` options `fingerprints`, `reduced-optimization` and `cache-packing` on a single lane.
Record the image, SHA, cache hit types and phase timings.

On the [Intel job with an exact compiled hit](https://github.com/Auto-Explore/GitComet/actions/runs/50345773347/job/155309835911), Cargo reported 1,003 of 1,009 registry artifacts and 33 of 42 Git artifacts fresh, and none of the 91 vendored artifacts.
The external crates that rebuilt were `metal`, `core-graphics2`, `core-video` and seven `gpui-ce` crates. Each depends on `vendor/block`, directly or through another of them.
The vendored crates and those ten took about 1,600 of the build's 7,128 CPU seconds.

Cargo treats a path package as changed when one of its files is newer than its last build, and a checkout gives every file the current time.
In a scratch checkout, re-creating the checkout made Cargo rebuild a vendored crate because a file "has changed", and its dependents because "the dependency was rebuilt".
With every file and directory under `vendor/` set to one fixed time, 185 of 187 units stayed fresh. The other two were `gitcomet-fonts` and `mermaid-rs-renderer`, which embeds it.
A fixed time also hides an edit: after a same-size change Cargo still reported the unit fresh. A restore therefore reuses the pinned units only when a digest of their sources matches the bundle's.

A local Linux round trip pinned, compiled and packed, then deleted the checkout and its build directory, checked out again, restored and compiled.
Cargo reported all 1,112 external and all 91 pinned artifacts fresh and rebuilt only the 76 workspace artifacts.
With one vendored file edited at the same size, the restore left out all 46 pinned packages and restored the other 706.
The pinned units added 113 MiB to the compiled bundle, which was 888 MiB. The hosted saving is unmeasured.

One Linux pair with the same restored external dependencies took 159.5 and 50.5 seconds to compile and inventory the two contexts.
The reduced-optimization trial took 137.5 and 47.4 seconds. Combined child-process CPU time fell from 1,408 to 921 seconds.
The test names and ignore flags matched. Keep the trial manual until repeated build and execution measurements on hosted lanes support promotion.

### Remove repeated test work

- [x] Reuse one Git history snapshot per checkpoint, batch unobserved fixture writes and group compatible revision queries. Set identity and signing defaults directly in fresh fixture configs. Preserve independent worktrees, mutation checkpoints, hooks, failure cases and seeded histories.
- [x] Extract repeated GPUI test window construction into a concrete helper. Keep independent application state and the single GPUI harness.
- [x] Remove redundant draws in the long syntax-cache test while checking all 768 transitions, both rendered sides and cache bounds.
- [x] Decided against batching the four syntax grammar audits by exact name. The measurements below show no wall-time gain.
- [x] Synchronize the stash-picker test with the actual store revision and rendered result. Preserve the existing failure deadline.
- [x] Remove the Windows CMD smoke context, an owner decision on December 19. See the measurement below.
- [x] Give the full GPUI test process the 900 seconds Windows already had on every host. See the Intel failures below.
- [ ] Measure `ci-throughput` with eight nextest threads and four Git-heavy slots, keeping GPUI separate. Compare Intel and both Windows architectures independently.
- [ ] Trial Windows test fixtures beside the checkout with the manual `runner-temp` experiment. Compare a single Windows lane against its baseline before changing normal CI.

On Linux, tracing successful Git launches in the two seeded history tests gave 2,305 before and 1,214 after.
All 360 Git log snapshots matched and all 91 branch updates remained. The interrupted release test dropped from 1,278 to 1,166 launches.
Across the 238 status tests, launches fell from 4,341 to 3,745. The full backend integration run passed all 1,154 active tests with five previously ignored.
Three alternating, single-threaded runs of those 241 tests without tracing had a median of 20.4 seconds before and 16.9 seconds after.

The shared test window constructor replaced 1,487 matching calls. With dependencies built, one Linux rebuild of the GPUI harness took 70.0 seconds after the change and 75.9 seconds before.
Code attributed to `add_window_view` fell from 13.28 to 2.95 MiB. All 5,705 test names and ignore flags matched. All 100 focused tests passed.
Full-suite candidate measurements are still pending.

The stash-picker test replaced a snapshot copied while the startup stash load could still be in flight.
When the store barrier reduced that load's completion first, the copy restored the in-flight flag and the picker's refresh stayed pending.
Forcing that ordering locally on Linux reproduced the same timeout three times out of three.
The test now waits for a real empty load and checks the refreshed revision, entry and drawn picker row. Removing the picker's refresh request makes it time out.

Each of the long syntax-cache test's 768 views rendered the whole window seven times, at about 11 ms a frame.
Three renders come from the diff's own updates. The test added a settle poll's draw after the frame `show` had just drawn, and a separate draw right before the colour check's own draw.
The test now drains that work first, falls back to the drawing poll only when it is not settled, and drops the extra draw. No view needed the fallback.
Three alternating local runs took a median 47.9 seconds before and 34.1 seconds after. Removing the recolouring of rows cached before a syntax document arrived still fails the test at the first view.

The Windows CMD smoke step compiled a third application configuration to run one test, `help_flag_exits_zero`, from CMD.
On the hosted Windows x64 lane that compile took 229 seconds and the test 0.1 seconds.
The workspace and GUI application steps still run the same test from Bash on both Windows lanes.

Hosted Windows keeps `%TEMP%` on the system disk, `C:`, while the checkout is on `D:`, so every Git fixture repository is created on the system disk.
On the hosted Windows x64 lane the 1,066 Git integration tests averaged 2.0 seconds each, against 0.35 seconds on Ubuntu.
The `runner-temp` experiment points `TMP`, `TEMP` and `TMPDIR` at a directory under `RUNNER_TEMP` for test execution only. Its effect is unmeasured.

The runner's limit for the single GPUI test process was 600 seconds on macOS and Linux. On Intel that process took 474 seconds in two default-branch runs on December 18.
It hit the limit in a third default-branch run that day, and again on December 19 in a pull request run. There, 5,101 of 5,694 tests had passed, none had failed and the long syntax-cache test had finished.
The job's own time limit still bounds a hang.

The four grammar audits each compile the same grammar queries in their own nextest process.
Three local runs used a median 9.06 CPU seconds as four processes and 2.27 in one. Wall time stayed at 2.28 seconds either way, because nextest runs the four in parallel.
Saving under seven CPU seconds does not justify exact-name selectors in the runner's batch partition. Pure batches also run only on Windows by default.

### Reduce production code generation

- [x] Trial one concrete UI click registration path. Check pointer and keyboard behavior, event order, allocation cost and frame time.
- [x] Trial typed `F32x4` resizing. Verify all filters, alpha handling, edges and tiles against the original implementation.
- [x] Decided against extracting GPUI-independent raster processing into an internal `gitcomet-image` crate. After typed resizing the media library builds in about two seconds, leaving no phase a split could cut by 10%.

The image resampler called the untyped `Resizer::resize`, which dispatches on pixel type at run time.
That compiled `fast_image_resize`'s generic resizing for every pixel type into `gitcomet-ui-media`, although the resampler only passes `F32x4`. It now builds typed views and calls `resize_typed`.
With dependencies fresh, the media library's `ci-test` build fell from 16.5 to 1.9 seconds and from 51 to 7.7 CPU seconds. Its test target fell from 15.7 to 4.1 seconds and from 63 to 20 CPU seconds.
A digest of 144 tiles produced identical pixels before and after. It covered all three smooth filters, eight output sizes, edge, interior and single-pixel tiles, varied alpha and the split path for large regions. That probe also ran in 0.35 seconds instead of 0.40, and all 76 media tests pass.

`on_click` was generic over its handler, so each call site compiled its own copy of the six listeners it registers and their bookkeeping.
The handler is now unsized into the `Rc` the listeners already shared, and the listeners compile once per element type. The handler stays inside the one `Rc` allocation it had before, the listeners register in the same order, and a click adds one indirect call.
In the GPUI test binary, click code fell from 61,765 functions and 6.37 MiB to 3,239 functions and 0.52 MiB, and the binary shrank from 148.9 to 143.2 MiB.
Three alternating local builds of the GPUI test target took 68.1–70.2 seconds and 116.6–125.4 CPU seconds before, and 65.2–69.8 seconds and 107.3–125.5 CPU seconds after.
The ranges overlap, so the build-time gain is within local noise. The smaller binary is the measured result. Frame time was not measured.
All 697 UI kit tests and all 5,677 active GPUI tests pass, with the same 28 ignored.

### Verify and promote

- [x] Run helper tests, formatting, Clippy, dependency boundaries, grammar symbols, licenses and the full Linux test contexts. Compare inventories using `report.py coverage` and inspect runtime exclusions. Run ten watcher-stress repetitions.
- [x] Run workflow lint with `actionlint`. It does not check the composite actions under `.github/actions`; only hosted runs cover those.
- [ ] Compare cold, source-only, prefix and exact restores on hosted runners. Record failures and incomplete runs separately. Validate both the cache allowance and repository-wide storage.
- [ ] Follow the [runtime measurement policy](windows-test-runtime.md) for each scheduling change. Require six successful local samples in two sessions and five hosted samples across at least two jobs per affected lane. Require a 10% median execution improvement, at most 5% p95 regression, no peak-RSS regression and zero failures.
- [ ] Compare full workflow wall time and total runner-minutes. Keep the existing platform, feature, benchmark, Linux display smoke, prerequisite and doctest coverage. Obtain human review before publishing or pushing changes under the [AI policy](../AI_POLICY.md).

On `79bde7bfe` all 155 CI helper tests passed, with one Windows-only test skipped. Formatting, the three Clippy contexts, dependency boundaries, grammar symbols and the licence check passed.
The workspace inventory held 14,045 tests with 78 ignored, and all 13,967 active tests passed. All 576 GUI application tests and both doctest commands passed.
`report.py coverage` against the base revision's reports found no missing, newly ignored or added tests in either context. Ten watcher-stress repetitions each passed all 74 watcher tests. The runner rejected no prerequisite skips; runtime exclusions were not inspected beyond that check.
On the second round, `actionlint` 1.7.12 with the flags CI uses reported nothing, and all 211 CI helper tests passed with two platform skips.

The [first hosted run](https://github.com/Auto-Explore/GitComet/actions/runs/50479378066) of the pull request started every lane from empty caches. The branch had changed the cache format, and the default branch held none in the new one.
The table compares it with a [default-branch run](https://github.com/Auto-Explore/GitComet/actions/runs/50367869308) of the base revision, in seconds. Each cell is one run.

| Lane | Workspace compile, before | After | GPUI test process, before | After |
| --- | --- | --- | --- | --- |
| Ubuntu x64 | 1,196 | 1,026 | 464 | 324 |
| macOS arm64 | 1,574 | 1,309 | 402 | 335 |
| Windows x64 | 1,852 | 1,677 | 515 | 442 |
| Fedora | 928 | 1,125 | 361 | 435 |
| Intel macOS | 2,550 | 3,082 | 474 | over 600 |

Fedora and Intel were slower in both phases in that run, by about 20% on Fedora. The runner killed Intel's GPUI process at its 600-second limit, so that figure is a lower bound. The before runs restored dependency sources and the after run did not. The compile step excludes that download.

### Further compile-time candidates

On the four-core runners the build keeps the cores busy: an average of 3.9 on Ubuntu and 3.8 on Intel. Splitting crates would not shorten it there. Only less work does.
Intel needs 2.6 times the CPU time of macOS arm64 for the same build, 9,656 seconds against 3,746, so it is the lane to cut.

- [ ] Build the GUI application step against the workspace step's libraries. See the feature mismatch below.
- [x] Remove the whole-`gpui-ce` build dependency of `gpui_ce_render` in the gpui-ce fork. The official GPUI, which GitComet uses since December 2026, has no such dependency. See the duplicate builds below.
- [ ] Decide whether the vendored crates' own tests run on every lane. Compiling `mermaid-rs-renderer`'s 335 tests took 91 CPU seconds on Ubuntu x64 and 216 to 421 on Intel. They run in under a second.
- [ ] Cross-compile the Intel test binaries on an Apple Silicon runner only if Intel misses the 60-minute first milestone above. Intel would download those binaries and only run the tests.

The GUI application step selects only the two application packages, so the test-only features the workspace step enabled are off.
`gitcomet-base` and `gitcomet-core` lose `benchmarks`, ten crates lose `test-support` and `gpui-ce` loses its test features, so every library above them compiles again.
That step compiled for 180 seconds on Ubuntu x64, 190 on macOS arm64, 312 on Windows x64 and 334 on Intel, to run 576 tests in 21 to 90 seconds.
Selecting the workspace's packages with `ui-gpui` added leaves three packages different: the two applications and `process-wrap`, which `gitcomet-core` also uses. The GUI tests would then run against libraries built with test features.

`gpui_ce_render` lists `gpui-ce` as a build dependency, for a dozen geometry types its shader build script shares with the library.
Cargo therefore compiles `gpui-ce` twice in one workspace build, once for that script. The second copy took 73 CPU seconds on Ubuntu x64 and 198 on Intel.
Of the crates in its dependency tree, 221 on Ubuntu and 232 on Intel also compiled twice, for 382 of 4,002 CPU seconds and 950 of 9,656.
That is an upper bound. Some of them, such as `syn`, would compile for build scripts and procedural macros anyway.
