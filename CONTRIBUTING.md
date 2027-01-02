## Contributing

<!-- gitcomet-cla:start -->
### Contributor License Agreement

GitComet's open-source edition is licensed under AGPL-3.0-only. AutoExplore Oy also plans a paid proprietary GitComet Pro edition.

Before we merge a contribution, its rights holders must have accepted the applicable Contributor License Agreement (CLA), or AutoExplore must have verified equivalent permission under another agreement. Contributors retain ownership of their work. The CLA permits AutoExplore Oy to include their contributions in proprietary GitComet products without royalty payments while also licensing those contributions under the project's license at submission. The full agreement governs; this paragraph is a summary.

Read the [Individual CLA](CLA.md). Company-owned contributions use the separate [Entity CLA](CLA-ENTITY.md) and the authorization process below.

#### CLA signing instructions

After opening a pull request, follow the CLA Assistant comment to read and accept the Individual CLA using your GitHub account. Provide your full legal name and a contact email address. Sign only after you have read the agreement and obtained any necessary employer permission.

For an unchanged agreement, returning signers normally do not need to sign again. An agreement change may require renewed acceptance.

The acceptance record identifies the agreement version that was accepted. The text shown during signing is the agreement you accept; the repository copy must be kept consistent with it.

For company-owned work, have an authorized representative complete the Entity CLA and send it privately to info@gitcomet.dev. Include the company's legal name, the relevant GitHub usernames, and the contribution references. Do not sign the individual agreement as a substitute for obtaining the rights holder's authorization.

Contributors under eighteen should contact info@gitcomet.dev with a parent or guardian to arrange the signing process before contributing.

#### Third-party material and employer-owned contributions

Identify copied or adapted third-party code, documentation, images, and other material in the pull request. Include its source, copyright notices, license, and the affected files. A CLA cannot grant rights you do not hold, and it does not automatically change a dependency's license.

Do not submit employer-owned or other third-party-owned material as if you personally own it. Obtain the necessary permission and contact info@gitcomet.dev to resolve the appropriate agreement before the contribution is merged.

Preserve the actual authors and co-authors of contributions. Ask maintainers for help with an unrecognized GitHub account or an incorrectly attributed commit; do not remove attribution to make the check pass.

Questions about contribution permissions or signing records: info@gitcomet.dev. Do not include private signing details in public issue comments.
<!-- gitcomet-cla:end -->

### AI tools

You may use AI tools for your contribution. The [AI policy](AI_POLICY.md) sets what that requires, starting with your own review of every line before you submit it.

### Workspace layout

See [Architecture](docs/architecture.md) for dependency boundaries, state flow,
repository lifetimes, and document ownership.

- `crates/gitcomet-base`: product identity (`identity`), per-user directories (`platform::dirs`), platform detection, file utilities, text search options, panic containment (`panic`), operation traces and work counters. No Git domain types; core re-exports these modules at their `gitcomet_core::` paths.
- `crates/gitcomet-text`: text foundations without GPUI itself: rope and text model, tab expansion, instrumented LRU caches, syntax token kinds, date and time formatting, and cached path display. The UI kit re-exports `rope` and `text_model`.
- `crates/gitcomet-syntax`: tree-sitter syntax highlighting without GPUI: language detection, the bundled grammars and queries, prepared documents parsed off the UI thread, live documents for editors, injections, occurrences and pairs. Renderers style its token kinds through a `SyntaxPalette`.
- `crates/gitcomet-conflict-resolver`: the conflict resolver's model without GPUI: marker parsing, two- and three-way row projections, navigation, provenance, resolution and autosolve summaries, and word highlights. Rendering and styled-text caches stay in the UI host.
- `crates/gitcomet-markdown`: the markdown preview model without GPUI: parsing, HTML and table flattening, inline spans, heading anchors, code-fence languages, row wrapping and scrollbar marker buckets. Rendering and row styling stay in the UI host.
- `crates/gitcomet-core`: domain types, Git service contracts, merge algorithm, conflict session, text utils.
- `crates/gitcomet-git-gix`: `gix`/gitoxide backend implementation.
- `crates/gitcomet-state`: MVU state store, reducers, effects, conflict session management.
- `crates/gitcomet-fs-watch`: native macOS filesystem watcher support used by the state store, plus Windows test support.
- `crates/gitcomet-http`: the HTTP client behind GPUI's `HttpClient`: reqwest on its own tokio runtime, with no GitComet dependency so downstream products share it.
- `crates/gitcomet-diagrams`: offline Mermaid recognition and rendering, independent of GPUI.
- `crates/gitcomet-fonts`: bundled font assets shared by diagram rendering and the UI kit.
- `crates/gitcomet-test-startup`: raises the file descriptor limit before `main` in every test binary that uses the core test support, as `AppLaunch` does for the app.
- `crates/gitcomet-tree-sitter-alloc`: installs the allocator hooks used by tree-sitter, and has the allocator with which the UI tests measure memory.
- `crates/gitcomet-perf`: performance measurement records (sidecars) written by benchmarks and probes, and the `perf_budget_report` binary that checks them against budgets.
- `crates/gitcomet-ui-kit`: GPUI foundations reusable without the app: runtime policy (`ui_runtime`, installed live by the app at launch, deterministic otherwise), appearance, UI scale, themes, fonts, interaction primitives, keyboard focus order (`focus_order`), text inputs, tooltips, icons, client-side window chrome (frame, title-bar geometry and drag, resize edges, window controls), and components (buttons, pickers, menus, settings rows, navigation tabs, interstitials). Builds on `gitcomet-base`, with no dependency on core, state, the application, or the UI host.
- `crates/gitcomet-ui-terminal`: the embedded terminal widget: an alacritty backend on a PTY and the GPUI viewport that paints it, selects text and forwards input. Terminal tabs, sessions, shutdown prompts and preferences stay in the UI host.
- `crates/gitcomet-ui-media`: image and diagram previews: device-pixel image inspection with tiled resampling, SVG rasterization with the bundled fonts, asynchronous diagram surfaces and the shared source/rendered toggle. The host supplies inputs, opens the menus the toolbars request and saves sampling preferences.
- `crates/gitcomet-extension-api`: the contract for compiled-in extensions: contributions (repository views, status items, settings pages, commands, key bindings, menu entries, assets, entry gates, close guards, abort hooks, a Git credential provider, a repository source), weak window and repository handles, and per-extension session/workspace storage. Depends on core, state, and the UI kit, never on the UI host.
- `crates/gitcomet-ui-gpui`: the GitComet window: views, panes, panels (focused diff/merge windows, conflict resolver, word diff); `UiLaunch` opens the browser window and hosts extensions (`view/extension_host.rs`). With none registered it installs nothing.
- `crates/gitcomet-app`: process launch (`AppLaunch`): identity install, crash reporting, CLI (clap), browser-instance broker, difftool/mergetool/setup/uninstall modes. GUI dependencies are optional (`ui-gpui` feature).
- `crates/gitcomet`: the executable: allocator, platform resources, packaging, and instrumentation binaries.
- `crates/gitcomet-extension-example` and `crates/gitcomet-extension-example-app`: a neutral example product built only on public upstream interfaces, with an extension registering most kinds of contribution; the UI host's tests run it (`view/tests/extensions.rs`), and CI builds the product in its own context.

Product names, identifiers, and links come from `gitcomet_core::identity`, never
from string literals: `scripts/ci/identity_literals.py` fails on new ones.

Declare dependencies for workspace members in the root `[workspace.dependencies]`
table and inherit them with `workspace = true`, including build, development and
target-specific dependencies. Keep optional flags and features needed by a
particular member in that member's manifest.

### Getting started

Linux prerequisites:

- Install the C toolchain, Clang, `pkg-config`, and the UI development libraries. On Ubuntu (tested on 26.04):

  ```bash
  sudo apt install build-essential clang pkg-config \
    libfontconfig1-dev libfreetype6-dev libxkbcommon-dev libxkbcommon-x11-dev
  ```

  The `-dev` packages pull in their runtime libraries (`libfontconfig1`, `libxkbcommon0`, `libxkbcommon-x11-0`) and `libxcb1-dev`. On other distributions, install the equivalent packages (for example `sudo dnf install clang` on Fedora or `sudo pacman -S clang` on Arch).
- Install mold 3.0.0 and its `ld.mold` alias on your `PATH`. The repository installer downloads checksum-pinned upstream binaries for x86_64 and ARM64 Linux:

  ```bash
  python3 scripts/install-mold.py --bin-dir "$HOME/.local/bin"
  export PATH="$HOME/.local/bin:$PATH"
  mold --version
  ```

Cargo uses `scripts/linux/mold-linker.sh` to select mold through Clang for all Linux build profiles, including tests, coverage, and profiling. CI and Linux releases use the same pinned installer. See the [mold 3.0.0 release](https://github.com/rui314/mold/releases/tag/v3.0.0) for upstream binaries and source installation on other architectures.

To verify the linker after building, run `readelf -p .comment target/debug/gitcomet`; it should include `mold 3.0.0`. To temporarily use the system linker on x86_64 Linux, run `CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=cc cargo build` (use `CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER` on ARM64).

Windows prerequisites (Windows 10/11):

- Install Visual Studio 2022 (Community or Build Tools).
- Install the `Desktop development with C++` workload.
- Ensure both MSVC tools and Windows 10/11 SDK components are installed.
- This repo configures Cargo to use `scripts/windows/windows-lld-linker.cmd` for x64 and ARM64 Windows builds. The wrapper uses the active Rust toolchain's bundled `rust-lld` linker and discovers the MSVC and Windows SDK libraries, so `cargo build` works from a regular PowerShell/CMD shell. No separate LLVM installation is needed; the Visual Studio components above are still required.
- GPUI's build script compiles its shaders with the Windows SDK's `fxc.exe`. If it cannot find the compiler, set `GPUI_FXC_PATH` to the full path of `fxc.exe`.

macOS prerequisites:

- Install the full Xcode, open it once, and select it with `sudo xcode-select --switch /Applications/Xcode.app/Contents/Developer`. GPUI's build script compiles its shaders with Xcode's Metal compiler, which the standalone Command Line Tools leave out.
- Xcode 26 installs that compiler separately. If `xcrun --sdk macosx metal --version` fails, run `xcodebuild -downloadComponent MetalToolchain`.

The default build includes the GPUI app and the gix backend:

```bash
cargo build --locked
```

To build the command-line app without GPUI:

```bash
cargo build --locked -p gitcomet --no-default-features --features gix
```

Run (opens the repo passed as the first arg, or falls back to the current directory):

```bash
cargo run --locked -p gitcomet --bin gitcomet -- /path/to/repo
```

### Testing

Run the [component gallery and usage audit](docs/component-gallery.md) to
compare live controls across themes and trace overrides to their callers.

```bash
cargo run --locked -p gitcomet-ui-gpui --features component-gallery --example component-gallery
```

The [CI runner](scripts/ci/run.py) separates package feature contexts and runs
GPUI suites in their libtest process. Use the Python and `cargo-nextest` versions
in [CI setup](.github/actions/ci-setup/action.yml); its nextest installer is
[install-nextest.py](scripts/ci/install-nextest.py).
Install Git LFS and initialize the syntax fixture submodule before running tests:

```bash
git lfs version
git submodule update --init fixtures/syntax_test
```

The [native CI workflow](.github/workflows/cross-platform-tests.yml) lists
platform prerequisites and the separate git-annex test lane.
Compile and run the workspace tests, including the UI, with:

```bash
python3 scripts/ci/run.py compile --context workspace
python3 scripts/ci/run.py test --context workspace
python3 scripts/ci/run.py doc --context workspace
```

Use `--context core`, `diagrams`, `state`, `backend`, `app`, `app-gui`, or `ui` for a focused
run. The `app` context disables GUI features; `app-gui` covers browser startup,
terminal detachment, and the browser-instance broker in the application crates.
Run the same commands with
`--context example` to check the downstream extension product in its separate
feature context. Recompile a context after changing its code.

To check for tests that depend on execution order, run the full workspace
repeatedly with Rust's seeded shuffle.

```bash
python3 scripts/dev/shuffled_tests.py --workspace --runs 10
python3 scripts/dev/shuffled_tests.py --workspace --seed 12345
```

The first command picks a fresh 64-bit seed for every run. Use the printed
seed in the second command to replay one run. With both `--seed` and `--runs`,
the seed increments after each pass. Omit `--workspace` to test only Cargo's
default members. Each test binary shuffles its tests with the usual
parallelism, so thread scheduling can still vary. Cargo runs the binaries
and doctests in its usual order. Each binary gets a fresh temporary directory
for fixtures and caches. The runner sets `RUSTC_BOOTSTRAP=1` only for test
executables to enable libtest's experimental shuffle on the pinned toolchain. It
stops on the first failure and saves each run's output under
`target/shuffled-tests/`. Keep the machine awake during long runs. Windows
standby can trigger Git command timeouts.

Put tests that use Git and fixture scripts alone in
[`git_tool_contracts`](crates/gitcomet-core/tests/git_tool_contracts.rs).
Both `core` and `workspace` run them. Tests that launch GitComet belong in
[`crates/gitcomet/tests`](crates/gitcomet/tests) so CI exercises both app builds.

The Linux display checks need Git support for `difftool.guiDefault` and
`mergetool.guiDefault`. To reproduce them, compile `workspace` followed by `app`
and run `python3 scripts/ci/run.py display`. The last app build supplies the
executable. Combined CI runs `display --display-target git` with `core` and
`app` in the headless job and `display --display-target ui` with `workspace`
in the native Ubuntu job.

Large unit-test suites use private child modules. Tests move with the code they
test, including into a new crate: use [inventory.py](scripts/ci/inventory.py) to
snapshot the compiled harnesses before and after the change, then compare names
and ignore flags modulo the documented module-prefix mapping. Record intentional
additions or replacements separately from mechanical moves; retain the existing
GPUI process isolation.

The backend's `test-support` feature exposes test Git environments and mergetool
consent overrides. In-tree tests enable it through dev dependencies; external test
harnesses must opt in. Normal app builds leave it disabled. See the
[profiling guide](scripts/profiling/README.md#backend-measurements) for probe builds.

Formatting, Clippy, dependency boundaries, grammar symbols and the licence list (matching CI's package contexts):

```bash
cargo fmt --all --check
cargo clippy --locked -p gitcomet-core -p gitcomet-diagrams -p gitcomet-state -p gitcomet-git-gix -p gitcomet-test-startup -p gitcomet-tree-sitter-alloc -p difftastic -- -D warnings
cargo clippy --locked -p gitcomet -p gitcomet-app --no-default-features --features gix -- -D warnings
cargo clippy --locked -p gitcomet-http -p gitcomet-ui-kit -p gitcomet-extension-api -p gitcomet-extension-example -p gitcomet-ui-gpui -p gitcomet-app -- -D warnings
python3 scripts/ci/boundaries.py
python3 scripts/ci/grammar_symbols.py
bash scripts/generate-open-source-licenses.sh --check
```

After a dependency change, run `scripts/generate-open-source-licenses.sh` to refresh the open-source licence list the app shows.

### Measuring test coverage
Before pushing, `python3 scripts/dev/preflight.py` runs the quick checks in under a minute: formatting, source layout, identity literals, the structural scorecard, documentation links, the licence list and crate boundaries. The [scorecard](scripts/ci/scorecard.py) holds counts such as long functions and glob imports at their recorded values; when a change lowers one, run `python3 scripts/ci/scorecard.py check --write`.


Run coverage from the checkout with the native test prerequisites above, the
repository's pinned nextest, and the `genhtml` command from the LCOV package.

```bash
rustup component add llvm-tools-preview
cargo install --locked cargo-llvm-cov
python3 scripts/ci/install-nextest.py --bin-dir "${CARGO_HOME:-$HOME/.cargo}/bin"
bash scripts/coverage.sh
```

The terminal and `target/llvm-cov/summary.md` show covered lines, measurable
lines and their percentage, overall and by crate. Open
`target/llvm-cov/html/index.html` to inspect individual missed lines.
`target/llvm-cov/lcov.info` records one for a line reached by any test and zero
for a missed line. All three reports use the same counts. Coverage builds use
checkout-relative source paths even when your Rust flags remap the checkout or
an individual crate. Cargo keeps the instrumented builds in
`target/source-coverage-build/` and reuses them when the available CPU count changes.

The denominator is the union of LLVM-mapped Rust source lines under
`crates/*/src` in the GUI and headless `gitcomet` binaries, built for the host
with the `ci-test` profile and without the Rust test harness.
The numerator comes from the `workspace`, `app-gui` and `example` unit and
integration test contexts, with the same nextest and GPUI harnesses as native
CI. A line present in several configurations counts once. This excludes
test-only modules (including inline tests), vendored dependencies, examples,
and code available only on other platforms or through optional features outside
those two builds. Doctests run separately in native CI.

The [Source coverage workflow](.github/workflows/source-coverage.yml) runs on
Ubuntu 24.04 on pushes to `main` and can be started manually. It requires
git-annex, Git LFS and the syntax corpus for their integration tests. It fetches
the full history and sets `GITCOMET_REQUIRE_MERGE_HISTORY=1` so the merge
extraction regression must find a non-trivial case. Its job
summary shows the counts and its coverage artifact includes the HTML and LCOV
reports. The latest run's test logs, including any runtime skip reasons, are
in `target/source-coverage-diagnostics/`. CI uploads these logs in the
`gitcomet-linux-source-coverage-diagnostics` artifact even when tests fail.
See [Code Coverage Formats, Viewers, and Rust Tooling](docs/code-coverage.md)
for the comparison of tools and formats.

### Release packaging

macOS packaging is handled by:

```bash
scripts/package-macos.sh --version 0.2.0 --arch arm64 --release
scripts/package-macos.sh --version 0.2.0 --arch x86_64 --release
```

Use `--skip-dmg` when running in restricted/sandboxed environments where `hdiutil create` is unavailable.

The release workflow `.github/workflows/build-release-artifacts.yml` builds and publishes:

- Windows: portable ZIP + MSI
- Linux: tar.gz + AppImage + .deb + .rpm
- macOS: DMG + tar.gz for `arm64` and `x86_64`
- Homebrew cask asset: `gitcomet.rb` (generated from macOS DMG artifacts and Linux AppImages plus their SHA256 values)

### Homebrew deployment

To push `Casks/gitcomet.rb` into a Homebrew tap repo automatically on release:

1. Create a tap repository (default expected name: `OWNER/homebrew-gitcomet`).
2. In this repo, configure:
   - secret `HOMEBREW_TAP_TOKEN`: GitHub token with `contents:write` access to the tap repository.
   - variable `HOMEBREW_TAP_REPO`: tap repository in `OWNER/REPO` form.
   - optional variable `HOMEBREW_TAP_BRANCH`: target branch (default `main`).
3. Run `.github/workflows/release-manual-main.yml` with `draft=false`.

This release flow will:

- build and upload release artifacts
- publish the GitHub release
- call `.github/workflows/deploy-homebrew-tap.yml` to update `Casks/gitcomet.rb` in the tap repo
- call `.github/workflows/deploy-aur.yml` to update `gitcomet-bin` in the AUR

You can also run `.github/workflows/deploy-homebrew-tap.yml` manually for backfills or dry-runs.

### Linux packages

`scripts/package-linux.sh` builds the release artifacts from one staged payload. The `.deb`, `.rpm` and AppImage include the binary, desktop entry, all five icon sizes, licence files and README. The tarball preserves its historical layout for third-party packagers: only the binary, README, `LICENSE-AGPL-3.0` and `NOTICE`. Package metadata lives in `packaging/linux/`: `debian-control.in` for the `.deb`, `gitcomet.spec` for the `.rpm`, and `PKGBUILD.in` for the AUR's `gitcomet-bin`.

Linked libraries are declared automatically by `dpkg-shlibdeps` and rpm AutoReq, and explicitly in `PKGBUILD.in`. Libraries the app loads at runtime (Vulkan, EGL, Wayland) are declared by hand. `scripts/check-linux-runtime-deps.sh` runs in CI and on every release build, and fails when the binary's libraries or its glibc baseline drift from those declarations. Update all three package templates when the runtime dependencies change. Arch requires `libglvnd` for EGL and offers `vulkan-icd-loader` as an optional dependency; `wayland` is optional because X11 is the fallback.

The `deb_revision` and `rpm_release` inputs of `.github/workflows/release-manual-main.yml` set the package revision (the `1` in `1.2.3-1`). Raise them when rebuilding packages for an existing version through a manual dispatch of `.github/workflows/build-release-artifacts.yml`.

The RPM supports Fedora 42 and newer.

The release workflow publishes `gitcomet-bin` after the GitHub release is public. `.github/workflows/deploy-aur.yml` can also be dispatched for backfills or with `dry_run: true` to verify sources and preview the generated PKGBUILD and `.SRCINFO` without pushing. It uses the existing `AUR_PRIVATE_SSH_KEY` and `AUR_PRIVATE_SSH_KEY_PASSPHRASE` secrets. `AUR_GIT_REPOSITORY` defaults to `ssh://aur@aur.archlinux.org/gitcomet-bin.git`; an existing `gitcomet.git` URL is redirected to `gitcomet-bin.git`. `AUR_GIT_BRANCH` defaults to `master`.

`scripts/update-aur.sh` renders the template with checksums of both release tarballs and the tagged source archive, which supplies the desktop entry and icons. Arch's `aarch64` uses the `linux-arm64` release artifact. New versions start at `pkgrel=1`; metadata changes for the same version increment `pkgrel`, while identical reruns leave it unchanged. Release candidates use `1.2.3rc.1` as the Arch version and retain `1.2.3-rc.1` in download URLs. Run `scripts/test-aur-packaging.sh` as a non-root user on Arch to verify metadata, source checksums, and the full payload for both architectures.
