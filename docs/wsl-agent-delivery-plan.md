# Shipping the WSL agent with GitComet

**Status** — Implemented on the delivery branch as an opt-in feature. The selected path is in-memory launch. See [setup and local builds](wsl-repositories.md#experimental-linux-agent). Packaged upgrade and rollback testing on both Windows architectures remains a release gate.

The sections below record the design, alternatives and validation targets. The initial Ubuntu x86-64 experiment with a stripped development image measured 128 ms median and 202 ms p95 over 30 warm-distribution launches through the in-memory loader. Direct execution from a Windows mount measured 321 ms median and 386 ms p95. These measurements include startup to the prototype greeting, exclude cold distribution boot and do not predict end-to-end UI latency.

## Release contract

Ship the Windows application and its Linux helper as one release. Each running Windows process owns the exact helper it was built with. A patch to the helper ships through the normal Windows update, even when the RPC protocol stays unchanged.

- Opening a WSL repository requires no setup in Linux. Never install packages, create a service, change shell profiles or write an agent executable, cache, version file, log or launcher into the distribution. This includes home directories, the checkout, `/tmp` and `/dev/shm`.
- The helper runs as the distribution’s configured user. It needs no elevation, listening port, network download or Windows interop. Existing repository operations retain their usual Git and filesystem behavior.
- An unsupported machine keeps the current WSL Git route. Opening a repository, reading changes and manual refresh must still work without the helper.
- A Windows update, rollback or portable build can coexist with another running version. There is no shared “current agent” pointer and no remote patcher.
- Keep this change limited to line counts, blame and the primary repository watcher. History, file diffs, SSH, writes and separately leased linked worktrees are follow-ups.

## Starting point

[The current launcher](../crates/gitcomet-core/src/agent.rs) reads `GITCOMET_WSL_AGENT` as a Linux path. [The read worker](../crates/gitcomet-git-gix/src/repo/agent.rs) reuses one child per repository handle. [The watch client](../crates/gitcomet-state/src/store/repo_monitor/agent.rs) runs independently, so a long blame cannot delay changes. [The agent](../crates/gitcomet-agent/src/main.rs) binds a process to one repository and sends a protocol greeting.

Initial Windows-to-Ubuntu testing proved repeated reads and app-store refresh after file creation and staging with a manually supplied file. The delivery integration test repeats those checks with the embedded agent. The original timing fixture was about 17 MiB. Actual size depends on the build. Each checkout can start two processes and transfers the image once per process.

## 1. Prove a launch method with no Linux installation

Start with two small experiments against the same helper and repository. Select one production path before building the packaging and UI integration.

| Candidate | What the Windows host does | What to establish |
| --- | --- | --- |
| In-memory launch, preferred for mount independence | Stream the embedded Linux image over stdin to a fixed bootstrap run by an existing system interpreter. The bootstrap launches the image from an anonymous Linux file descriptor. | Measure transfer time and resident memory. Verify that the distribution already supports the necessary interpreter functions and executable anonymous files. |
| Direct launch from Windows, comparison candidate | Keep an immutable, verified Linux executable on the Windows side. Resolve its Linux-visible path using the distribution’s mount configuration and invoke it with WSL. | Measure cold and warm starts, Windows file locks during upgrades, custom mounts, execution permissions and availability in packaged Windows apps. |

The first candidate avoids drive mounts. The second avoids streaming the full image for each process and does not need Python. Windows drive mounting [can be disabled or relocated](https://learn.microsoft.com/en-us/windows/wsl/wsl-config#automount-settings). Neither candidate should write a temporary Linux executable.

### In-memory experiment

1. Launch a fixed system Python path through `wsl.exe -d <distro> --cd / --exec` in isolated mode with site initialization and bytecode writes disabled. Pass only fixed bootstrap code. Keep repository paths and user data out of executable text.
2. Check the existing interpreter for [anonymous file support](https://docs.python.org/3/library/os.html#os.memfd_create) and descriptor-based execution. Treat missing capabilities and [kernel execution restrictions](https://www.kernel.org/doc/html/latest/userspace-api/mfd_noexec.html) as unavailable. Never change host policy or ask the user to install a dependency.
3. Before sending the image, exchange a small, bounded bootstrap greeting with the platform architecture and loader revision. Reject unexpected bytes, incompatible CPUs and unsupported loader revisions. Use the existing background process abstraction and a cancellable deadline covering the whole startup.
4. Send a fixed-size header containing image length and SHA-256, then exactly that many bytes. Use a separate image size limit established from release builds. The existing 32 MiB JSON frame limit applies to RPC only. Never encode the ELF file as JSON or base64.
5. The loader reads precisely the declared length, checks the digest and executes the anonymous image. Preserve standard streams. Send no RPC before the agent greeting. Keep stderr separate, bounded and drained. Never log image bytes, environment contents or repository data.
6. Verify that the Linux process exits and the anonymous image is released after normal close, transport failure, startup cancellation and forced Windows process termination. Measure the effect of many open tabs on memory.

### Decision gate

Measure both paths on the same hosts. Prefer in-memory delivery if availability and resource costs meet the budgets below. If the Windows-backed executable is materially faster or covers more target systems, choose it with a Windows-only, digest-keyed location and atomic publication. Never mutate a file a running app may still use. An unsupported launch falls back to existing GitComet behavior. Avoid maintaining two launch mechanisms unless measurements justify both.

## 2. Build and bind the agent to each Windows release

Change [the release workflow](../.github/workflows/build-release-artifacts.yml) and the Windows build inputs.

1. Build `gitcomet-agent` with `cargo build --locked --release -p gitcomet-agent` from the exact release commit on native x86-64 and ARM64 Linux runners. Reuse the Linux jobs’ compatible build environment or add dedicated parallel agent jobs. Keep Windows signing credentials out of these jobs.
2. Strip release images, inspect ELF architecture and dynamic library requirements, and run a smoke test against the final bytes. Check the oldest supported distribution and CPU baseline. Do not promise support for other libc families without testing.
3. Produce an internal manifest per image with target architecture, source commit, product version, agent build ID, loader revision, RPC major/minor, image length and SHA-256. Derive build ID from immutable build inputs. Keep the final image digest separate to avoid a self-referential hash.
4. Hand off artifacts within the same workflow run. Match x86-64 Windows to x86-64 Linux and ARM64 Windows to ARM64 Linux. Validate target, commit, size and digest before compiling Windows. Fail release builds on missing or mismatched inputs. Test x64 emulation on ARM64 and fall back when the available image cannot run.
5. Embed the image and manifest in the Windows executable before signing. Pin the bytes for the lifetime of the running process. Ensure Cargo tracks changes to both inputs, including a different image at the same path. Linux agent builds must never embed themselves. A local developer build without an image should still compile and exercise the existing fallback.
6. Verify the signed executable in the portable ZIP, MSI and Store packaging paths. Confirm that the release actually contains the intended payload, measure package growth and check the existing signing and release automation. No external download URL is required.

The signed Windows distribution establishes image provenance. The digest detects a bad build handoff or corrupted transfer. It does not authenticate a remote host.

## 3. Make versioning and patching predictable

Keep three independent identifiers. The **image digest** identifies the exact bytes, the **loader revision** describes how those bytes start, and the **RPC version** describes messages after startup.

| Scenario | Expected behavior |
| --- | --- |
| Patch changes only the agent implementation | New app starts the new image even if the RPC version is identical. |
| A new optional RPC is added | Negotiate the capability before sending it. Keep the previous operation available. |
| A required field or message meaning changes | Bump the RPC major and refuse incompatible sessions before repository reads. |
| App A remains open while B starts | A retains its original sessions and can create new A sessions. B starts its own image. |
| User rolls back from B to A | A starts its own embedded image without uninstalling or downgrading anything in Linux. |
| Patch must take effect immediately | Use the Windows update and restart flow. An already-running process retains its original code until restarted. |
| Image, architecture or greeting is invalid | Stop the child and use the existing fallback. Never fetch another executable automatically. |

Introduce a structured agent greeting containing build ID, protocol version, architecture and capabilities. Check it against the host manifest before declaring the reader or watcher ready. Open the repository only after a successful greeting and a validated open request. Keep the Linux root as a data field bound to the selected distribution. Do not allow arbitrary command execution through RPC.

## 4. Integrate with repository and process lifetimes

- **Core** — Replace the path-only launcher with a launch description and a shared session-start routine. Keep availability checks cheap and free of process creation. Perform transfer and handshake on a worker thread. Give startup, request execution and shutdown separate timeouts. Close and reap children on every failure path.
- **Reads** — Preserve cancellation and fallback for line counts and blame. Discard a cancelled or malformed stream so no late reply can satisfy the next request. Avoid blocking a refresh behind another long operation.
- **Watcher** — Preserve subscriptions, ignore rules and debouncing. Only publish full coverage after native registration succeeds. Reconcile changes made during setup or disconnection with one refresh. On disconnect, mark coverage unavailable immediately and retain focus refresh.
- **Recovery** — Distinguish unsupported capabilities from transient disconnects. Avoid repeatedly launching a known-incompatible image. Retry transient failures with bounded backoff while a repository is active. Cancel retries on close. Test a stopped distribution and a restart while a tab is open.
- **Resource control** — Start reads lazily. Keep the two existing processes during the experiment. If repeated delivery dominates, first measure one process per checkout with independent read and event channels. A distribution-wide broker should require evidence that sharing across repositories is worth the isolation and lifecycle complexity.
- **Settings** — Roll out behind a Windows-side opt-in. Show active, starting or unavailable with a short reason. Preserve the existing custom Linux Git behavior. Keep the manual Linux-path override for development only and never overwrite or delete a user-provided executable.

## 5. Verify the update contract

Extend [the session tests](../crates/gitcomet-agent/tests/session.rs) with the following checks.

| Test | Required observation |
| --- | --- |
| Clean Ubuntu distribution | Open a repository without a preinstalled helper. Blame and line counts use the bundled agent. A Linux edit and external stage update the corresponding UI lists. |
| Cleanliness | Compare the test user’s home, checkout, temporary directories and service configuration before, during and after launch. Include a crash. Separate fixture changes and normal Git behavior from deployment writes. No agent artifacts remain. |
| A → B → A | Use two different images with the same RPC version and distinct build IDs. Keep A running while B opens the same repository. Check both greetings, then restart A. |
| Compatibility and corruption | Exercise a truncated image, altered byte, wrong architecture, incompatible greeting, unsupported capability and an interrupted transfer. No bad image is accepted. |
| Missing prerequisites | Test absent Python, restricted anonymous execution, custom or disabled mounts and disabled interop. Confirm safe fallback without repeated prompts or installs. |
| Isolation | Open two distributions with identical Linux paths, linked worktrees, Unicode and spaces. Ensure replies and events reach only their own repository lifetime. |
| Shutdown | Close tabs, cancel during upload, kill the app and stop a disposable test distribution. Verify no orphan helpers, stale watch coverage or blocked worker threads. |
| Packaged desktop | Exercise the actual Windows app from portable and installed builds, including an upgrade while the old process runs. Verify UI refresh, manual fallback and a user-selected Linux Git. |

**Proposed performance gates** — Report median and p95 over at least 30 runs. Separate stopped-distribution boot, image delivery, agent readiness, watch registration and first data. Compare against both the existing share route and the manually launched agent. Target under 500 ms added p95 startup on a running distribution, under 50 ms p95 for repeated 40-file line counts and under one second p95 from a single edit to a visible change on the reference fixture. Record memory, transferred bytes and process counts with 1, 5 and 20 open tabs. Treat these as proposed targets until the experiment establishes a baseline.

## Delivery sequence

1. **Feasibility PR** — Compare both launch paths, prove no Linux installation and publish measurements. Keep the feature off by default.
2. **Packaging PR** — Build verified Linux artifacts and embed the selected payload in Windows builds. Exercise missing-image and stale-build failures in CI.
3. **Runtime PR** — Connect the versioned handshake, read worker, watcher, recovery and diagnostics. Pass the A/B coexistence and rollback tests.
4. **Rollout PR** — Run packaged desktop and upgrade tests, document prerequisites and fallback, then decide whether to enable by default. Keep the established WSL Git path available.

Each PR needs human review under the [project AI policy](../AI_POLICY.md). The release decision depends on verified cleanup, rollback, desktop behavior and measured latency.
