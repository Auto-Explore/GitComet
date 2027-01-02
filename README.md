
# <img alt="GitComet logo" src="assets/gitcomet_logo.svg" width="26" /> GitComet

[![Build Status](https://github.com/Auto-Explore/GitComet/actions/workflows/rust.yml/badge.svg?branch=main)](https://github.com/Auto-Explore/GitComet/actions/workflows/rust.yml)
[![Discord](https://img.shields.io/badge/Discord-Join%20chat-5865F2?logo=discord&logoColor=white)](https://discord.gg/2ufDGP8RnA)
[![Website](https://img.shields.io/badge/Website-gitcomet.dev-0A66C2?logo=googlechrome&logoColor=white)](https://gitcomet.dev)
[![AutoExplore](https://img.shields.io/badge/AutoExplore-autoexplore.ai-0B7A75?logo=safari&logoColor=white)](https://autoexplore.ai)
[![license](https://img.shields.io/github/license/Auto-Explore/gitcomet.svg)](LICENSE-AGPL-3.0)
[![latest](https://img.shields.io/github/v/release/Auto-Explore/gitcomet.svg)](https://github.com/Auto-Explore/gitcomet/releases/latest)
[![downloads](https://img.shields.io/github/downloads/Auto-Explore/gitcomet/total)](https://github.com/Auto-Explore/gitcomet/releases)

**Fastest Open Source Git GUI**

GitComet is built for teams that want fast Git operations with local-first privacy, familiar workflows, and open source freedom.

Available for Linux, Windows, and macOS on x86-64 and ARM64. Linux supports Wayland, X11, and WSLg.

[Documentation](https://docs.gitcomet.dev/) · [Features](https://gitcomet.dev/features/) · [GitComet Pro](https://gitcomet.dev/pro/)

![GitComet 0.3.6: create a branch, review each change, stage it and commit](assets/gitcomet-0.3.6.gif)

### Download

Download the latest Open Source binaries/installers from [GitHub Releases](https://github.com/Auto-Explore/GitComet/releases), or see [all installation options](https://gitcomet.dev/download/). Windows installers are signed, and the macOS disk image is notarized.

Bought a GitComet Pro license? [Download the separate Pro client from your account](https://pro.gitcomet.dev/app/downloads). It installs beside the free edition.

<details>
<summary>Windows</summary>

Download the latest Windows installer or portable binary from [GitHub Releases](https://github.com/Auto-Explore/GitComet/releases).

Install from the Microsoft Store:

<a href="https://apps.microsoft.com/detail/XPFD182V1H793R?referrer=appbadge&mode=full" target="_blank"  rel="noopener noreferrer">
  <img src="https://get.microsoft.com/images/en-us%20dark.svg" width="200"/>
</a>

</details>

<details>
<summary>Homebrew (macOS / Linux)</summary>

App and `gitcomet` command from tap:

```bash
brew install --cask gitcomet
```

On Linux, the cask installs the AppImage build. If your system cannot launch AppImages, use the APT repo, the RPM, the release tarball, or the `.deb` instead.

</details>

<details>
<summary>AUR (Arch Linux)</summary>

The [`gitcomet-bin`](https://aur.archlinux.org/packages/gitcomet-bin) package repackages the release tarballs for x86_64 and aarch64 and is updated by the release workflow:

```bash
git clone https://aur.archlinux.org/gitcomet-bin.git
cd gitcomet-bin && makepkg -si
```

</details>

<details>
<summary>GURU (Gentoo Linux)</summary>

```bash
emerge --ask dev-vcs/gitcomet
```

</details>

<details>
<summary>Nix / NixOS</summary>

Run without installing:

```bash
nix run nixpkgs#gitcomet
```

Install for your user:

```bash
nix profile install nixpkgs#gitcomet
```

On NixOS, add `gitcomet` to `environment.systemPackages` in `/etc/nixos/configuration.nix` and apply it with `sudo nixos-rebuild switch`. See the [Nixpkgs package](https://search.nixos.org/packages?channel=unstable&show=gitcomet).

</details>

<details>
<summary>apt (Debian/Ubuntu)</summary>

```bash
curl -fsSL https://apt.gitcomet.dev/gitcomet-archive-keyring.gpg | sudo tee /usr/share/keyrings/gitcomet-archive-keyring.gpg >/dev/null
curl -fsSL https://apt.gitcomet.dev/gitcomet.sources | sudo tee /etc/apt/sources.list.d/gitcomet.sources >/dev/null
sudo apt update
sudo apt install gitcomet
```

If you install a Linux tarball or Homebrew binary on Debian, Ubuntu, or WSLg instead of the official `apt` package, install the GUI runtime libraries separately. GitComet uses Fontconfig to discover fonts, draws with Vulkan, or EGL when Vulkan is unavailable, and uses the Wayland libraries in Wayland sessions:

```bash
sudo apt install libfontconfig1 libxcb1 libxkbcommon0 libxkbcommon-x11-0 libvulkan1 libegl1 libwayland-client0 libwayland-egl1
```

</details>

<details>
<summary>RPM (Fedora)</summary>

Download the `.rpm` for your architecture from [GitHub Releases](https://github.com/Auto-Explore/GitComet/releases) and install it:

```bash
sudo dnf install ./gitcomet-<version>-1.x86_64.rpm
```

The RPM supports Fedora 42 and newer. It needs glibc 2.35 or newer, so RHEL 9 and its rebuilds (glibc 2.34) cannot install it.

</details>

### Requirements

GitComet requires a local Git installation of `2.53` or newer. With an older Git, GitComet shows a notice asking you to update, and features that need newer Git (such as repository maintenance) are turned off.

GitComet is built for macOS 13 (Ventura) or later. Our source review found no incompatible API calls in the GitComet and GPUI release paths reviewed. Runtime compatibility on macOS 13 and 14 remains unverified. Automated tests run on macOS 15 and 26.

### GitComet User Survey

We’re running this short survey to better understand how people use our Git GUI client in their daily work. Your feedback will help us improve the product and prioritize the features that matter most.

https://docs.google.com/forms/d/e/1FAIpQLSd8DKIl222UomSXrpv1q9rWodRlBSQo9pJDD62GbZEANTgD1A/viewform?usp=dialog

### Why GitComet

GitComet started from frustration with existing tools on huge codebases like Chromium. We could not find a product that stays responsive and functional when browsing large repositories and file diffs.

### Editions

#### Open Source

- **Price**: €0 forever
- **Usage**: Free for personal and commercial use
- **Privacy**: No account or cloud upload required; works with private repositories
- **Includes**:
  - Full local-first desktop workflow
  - Git remotes, [branch-scoped Pull](docs/pull.md), push, staging, commits
  - [Fast-forward a branch without switching to it](docs/pull.md#updating-a-branch-without-checking-it-out) or [push a branch or part of one](docs/appearance-and-push.md#push-a-branch-or-part-of-one)
  - Configurable automatic background fetch across open workspaces ([docs](docs/automatic-fetch.md))
  - Pull and push marks on every repository tab, selected or not ([docs](docs/appearance-and-push.md#pull-and-push-marks-on-tabs))
  - Worktrees, branching, and full history, without agent checkpoints and other tool refs ([docs](docs/hidden-refs.md))
  - Git Flow: set up, start, finish, update and integrate branches, with Undo, on repositories git-flow AVH or git-flow-next set up ([docs](docs/git-flow.md))
  - Bare repository browsing and conversion ([docs](docs/bare-repositories.md))
  - Multi-repository workspaces and windows with [custom repository names](docs/repository-settings.md)
  - Inline and side-by-side diffs, line-level staging, and [Difftastic](docs/difftastic.md)
  - [Image diffs](docs/file-management.md#image-previews) with side-by-side, swipe and transparency views, zoom, pan and a checkerboard grid
  - [Three-way merge tool](docs/merge-tool.md) with an editable result, for `git mergetool` too
  - Interactive rebase, cherry-pick, blame, stashes, and submodules
  - Built-in editor, embedded terminal, and custom themes
  - Git LFS: file status, content downloads, locks and tracking ([docs](docs/git-lfs.md))
  - git-annex: content get/drop/copy/move, special remotes, adjusted branches ([docs](docs/git-annex.md))
  - Readable diffs of encrypted and filtered files through Git's textconv, for git-crypt and transcrypt ([docs](docs/filtered-files.md))

#### GitComet Pro

[![GitComet Pro connects coding agents, AI providers, and cloud and self-hosted Git forges](assets/gitcomet_pro.png)](https://gitcomet.dev/pro/)

GitComet Pro is available now as a separate desktop app for Linux, macOS, and Windows. Every license includes everything in Open Source, plus:

- Pull request review, comments, approval, and merging on GitHub, GitLab, Azure DevOps, Bitbucket, Gitea, and Forgejo, with capabilities depending on the forge
- Cloud and self-hosted forge connections, with several accounts at once
- Coding agent sessions in History: Claude Code, Codex, OpenCode, and Copilot CLI
- Optional AI for commit messages, explanations, change notes, and pull request descriptions, using your own provider or a local model
- Projects and per-project Git identity

| License | Price | Details |
| --- | --- | --- |
| Personal | €4 / month | Billed annually, plus VAT where applicable. For your own personal or commercial work, on up to five computers. |
| Organization | €4 / user / month | Billed annually, plus VAT where applicable. Minimum 2 seats. Includes team management and Single Sign-On (SSO) support. |

Forge credentials stay in your operating system's keychain, and pull requests, comments, and merges go directly from your desktop to the forge. The Pro service handles your account and license. AI is optional and sends requests to the provider you choose.

[Compare plans and buy a license](https://gitcomet.dev/pro/#pricing). After purchase, [download and install the Pro client](https://pro.gitcomet.dev/app/downloads), then choose **Connect this machine** and approve the displayed code in your browser. See the [Pro getting started guide](https://docs.gitcomet.dev/gitcomet-pro/getting-started/) for installation and activation.

### Build from source

On Linux, install Clang and mold first; see [developer setup](CONTRIBUTING.md#getting-started).

```bash
cargo build -p gitcomet --features ui-gpui,gix
cargo run -p gitcomet --features ui-gpui,gix -- /path/to/repo
```

### Contributing

Developer setup, workspace layout, testing, and coverage docs live in `CONTRIBUTING.md`.

### Using as a Git difftool / mergetool

GitComet can be used as a standalone diff and merge tool invoked by `git difftool` and `git mergetool`. It supports both headless (algorithm-only) and GUI (interactive GPUI window) modes.

#### Setup / uninstall (recommended)

```bash
# Configure Git globally to use GitComet for both difftool + mergetool
gitcomet setup

# Remove GitComet integration safely
gitcomet uninstall
```

- Use `--local` to target only the current repository instead of global config.
- Use `--dry-run` to print the commands before applying changes.
- **Set up** and **Remove** under **Global Settings → Diff** do the same without a terminal.

This setup registers both headless and GUI variants with `guiDefault=auto`, so Git chooses GUI when display is available and falls back to headless otherwise.
When GitComet runs from an AppImage, `setup` gives Git the path of the AppImage file, or of a `gitcomet` link on your `PATH` that leads to it.
`setup`/`uninstall` are designed to be idempotent.

<details>
<summary>Show detailed setup/uninstall behavior and manual commands</summary>

Built-in `setup` writes these Git config entries:

```bash
GITCOMET_BIN="/absolute/path/to/gitcomet"

# Headless tool: algorithm-only merge/diff for CI, scripts, and no-display environments
git config --global merge.tool gitcomet
git config --global mergetool.gitcomet.cmd \
  "'$GITCOMET_BIN' mergetool --base \"\$BASE\" --local \"\$LOCAL\" --remote \"\$REMOTE\" --merged \"\$MERGED\""
git config --global mergetool.trustExitCode true
git config --global mergetool.gitcomet.trustExitCode true
git config --global mergetool.prompt false

git config --global diff.tool gitcomet
git config --global difftool.gitcomet.cmd \
  "'$GITCOMET_BIN' difftool --local \"\$LOCAL\" --remote \"\$REMOTE\" --path \"\$MERGED\""
git config --global difftool.trustExitCode true
git config --global difftool.gitcomet.trustExitCode true
git config --global difftool.prompt false

# GUI tool: opens focused GPUI windows for interactive diff/merge
git config --global merge.guitool gitcomet-gui
git config --global mergetool.gitcomet-gui.cmd \
  "'$GITCOMET_BIN' mergetool --gui --base \"\$BASE\" --local \"\$LOCAL\" --remote \"\$REMOTE\" --merged \"\$MERGED\""
git config --global mergetool.gitcomet-gui.trustExitCode true

git config --global diff.guitool gitcomet-gui
git config --global difftool.gitcomet-gui.cmd \
  "'$GITCOMET_BIN' difftool --gui --local \"\$LOCAL\" --remote \"\$REMOTE\" --path \"\$MERGED\""
git config --global difftool.gitcomet-gui.trustExitCode true

# Auto-select GUI tool when DISPLAY is available, headless otherwise
git config --global mergetool.guiDefault auto
git config --global difftool.guiDefault auto
```

Built-in `setup` stores previous user values for shared generic keys under `gitcomet.backup.*` (when needed).  
Built-in `uninstall` restores those backups only when the key still has the setup-managed value. If the user changed a setting after setup, uninstall preserves that user-edited value and then removes GitComet-specific keys.

</details>

#### CLI modes

**Browser (default):**

```bash
gitcomet [path] [--foreground]
```

On Unix, release builds relaunch the browser in a separate session when standard input is a terminal. Debug builds stay attached by default. For a detached launch, the command returns success once its first native window opens (including a first-run dialog), or an existing browser accepts the request. Startup diagnostics remain visible. Failure before that acknowledgement returns exit code 2; startup times out after 60 seconds and stops the launched process group. If the detached copy cannot be started at all (for example, no writable socket directory), the browser runs in the foreground instead. The command does not wait for repository loading, onboarding completion, or eventual window closure.

Pass `--foreground` (or set `GITCOMET_FOREGROUND=1`) to keep a newly started browser attached for continuous diagnostics or to wait for completion in a script. A script launched from a terminal can inherit terminal input and detach too; use `gitcomet --foreground "$repo"` to wait for a browser that the script starts. Requests forwarded to an existing browser still return after it accepts the request. Finder, `open`, and launches without terminal input do not use automatic terminal detachment. Focused difftool and mergetool modes continue to wait and report their final exit status.

`GITCOMET_FOREGROUND` accepts `1`/`true` and `0`/`false` (case-insensitive). An empty or unset value uses the build default: attached with debug assertions enabled, automatic detachment otherwise. Set `GITCOMET_FOREGROUND=0` to opt into detachment in a debug build. Other values are errors; `--foreground` overrides the environment.

Products built on the library opt into terminal detachment with `AppLaunch::run_cli()` or `App::run()`. Existing `AppLaunch::run()` and `run_with_args()` calls do not automatically detach. Use `run_cli()` at a process entry point whose configuration can be recreated when its executable restarts.

CLI requests to an existing browser are forwarded before preparation hooks or extension registration. A new browser performs that preparation once in its own process. Startup diagnostics use the caller's standard error; a helper started before readiness can retain that stream after the launcher returns.

**Difftool:**

```bash
gitcomet difftool --local <path> --remote <path> [--path <display_name>] [--label-left <label>] [--label-right <label>]
gitcomet difftool <local> <remote>
```

Also reads `LOCAL`/`REMOTE` from environment as a fallback when invoked by Git.

**Mergetool:**

```bash
gitcomet mergetool --local <path> --remote <path> --merged <path> [--base <path>] [--label-local <label>] [--label-remote <label>] [--label-base <label>]
gitcomet mergetool <base> <remote> <local> <merged>
```

Also reads `LOCAL`/`REMOTE`/`MERGED`/`BASE` from environment. Base is optional for add/add conflicts.
Paths without names have the order that Perforce passes them in (`%b %1 %2 %r`). An empty `<base>` stands for none.

Add `--gui` to resolve the conflict at `--merged` interactively. Relative paths
start in the directory where you run the command. In a Git repository, the
target must stay inside its worktree and cannot pass through a symlink or Git
metadata.
With `--auto` (alias `--auto-merge`) as well, the window only opens for what
cannot be resolved without a choice. Use `--marker-size`, `--conflict-style` and
`--diff-algorithm` only for headless merges. The Git setup commands above work
with existing Git merge and diff preferences.

`git mergetool` runs this command once for every file. The files of a repository
open one after another in the same window, and each command waits until its own
file is saved or closed. A program that starts several commands at once finds all
of its files in the window's list. Files that are in no repository share one
window too. Another merge into a file that is still in the list, but of other
versions, opens in a window of its own. Set `GITCOMET_FOREGROUND=1` to open a
window for one command alone, in its own process.

The focused editor stays open if it cannot write or delete the file. **Retry**
checks the original file again. **Save As** exports a new copy and leaves the
conflict unresolved. If another program changed the file, export your
edits before reopening the conflict.

Both modes refuse a symbolic link as the output file and write only the final
result. Replacing an existing file preserves its permissions and leaves other
hard links on the original contents.

#### Other version control systems

Both modes also merge files that are in no Git repository, so GitComet can be
the merge tool of other version control systems. It needs Git installed all the
same. A new file gets the encoding and line endings of the local version, or
UTF-8 when another version has characters that this encoding lacks.

With `--gui`, a file anywhere below the folder of a Git repository counts as a
conflict of that repository.

**Jujutsu.** Add this to the file that `jj config edit --user` opens. Then
`jj resolve` opens one conflict after another, until you close one without
saving it:

```toml
[ui]
merge-editor = "gitcomet"

[merge-tools.gitcomet]
merge-args = ["mergetool", "--gui", "--base", "$base", "--local", "$left", "--remote", "$right", "--merged", "$output"]
```

**Perforce.** Under **Merge** in the preferences of P4V, choose GitComet as
**Other application** with the arguments `mergetool --gui %b %1 %2 %r`.

**Subversion.** Set `merge-tool-cmd` in `~/.subversion/config` to a script like
this one, and choose `m` when `svn` asks about a conflict:

```sh
#!/bin/sh
exec gitcomet mergetool --gui "$1" "$2" "$3" "$4"
```

#### Compatibility

KDiff3 and Meld invocation forms are supported (`--L1/--L2/--L3`, `-o/--output/--out`, `--base`, positional arguments), so GitComet can be a drop-in replacement. Add `--gui` to such a command line to open the window.

### Commit signature verification

Verification is disabled by default because it can slow down the Git log. Enable **Global Settings → Git log → Verify commit signatures** to show verification badges.

GitComet shows verification badges on signed commits. Git performs the check, using `gpg` for GPG and X.509 signatures and `ssh-keygen` for SSH signatures, so badges need those programs and the signers' public keys. **Global Settings → Executables** shows which programs GitComet found.

To install GnuPG, trust GitHub's signing key, and configure SSH allowed signers, see the [commit signature guide](docs/commit-signatures.md).

### Difftastic

Choose **Global Settings → Diff → Diff Engine** to make Difftastic the default, or use the diff viewer's cog for a temporary override. Both Split and Inline layouts support it. See [Difftastic](docs/difftastic.md) for partial staging and fallbacks.

### Themes

GitComet supports built-in themes and user-provided custom themes.

Built-in themes are embedded in the GitComet binary. Custom themes are loaded from JSON bundle files in your per-user themes directory, which GitComet creates on startup.

The full theme guide, including file locations, schema details, example bundles, and override behavior, now lives in [THEMES.md](docs/themes.md).

### Crash logs

GitComet keeps local crash reports and recent session diagnostics in:

- Linux: `$XDG_STATE_HOME/gitcomet/crashes/` (fallback: `~/.local/state/gitcomet/crashes/`)
- macOS: `~/Library/Logs/gitcomet/crashes/`
- Windows: `%LOCALAPPDATA%\gitcomet\crashes\` (fallback: `%APPDATA%\gitcomet\crashes\`)

GitComet offers a report on the next launch after it records a fatal Rust panic
or finds an operating-system crash record for the exact previous session. The
notification shows the observed crash time or the time the OS logged the event. The
prefilled GitHub issue can include the app version, environment, and confirmed
failure details. Windows reports include the faulting module and its offset
when the matching event provides them. A Rust panic observation in the local
file can include the original location and backtrace. Review it before adding
it to your report.

For an unfinished session, GitComet looks for native crash evidence once.
It checks macOS DiagnosticReports, the Windows Application event log, or a
supported Linux systemd-coredump journal. A late or unavailable OS record can
leave a crash unconfirmed. External stops and recovered panics leave no startup
prompt. Check `latest-session.log` for the latest local diagnostic and attach
it manually when it helps describe a hang or other failure. Review diagnostics
before sharing them.

Each confirmed session has its own `session-in-progress-*.v1.json` file. Opening
the issue page preserves the report. Use **Dismiss** after reviewing it to clear
that incident.

### Prior work and ideas inspired by:

SourceTree, GitKraken, Zed, GPUI, KDiff3, Meld, Github Desktop, Git, Gix, Rust, Smol, and many more.

This project has been created with the help of AI tools, including OpenAI Codex and Claude Code. The [AI policy](AI_POLICY.md) sets how contributors use them.

### Star History

[![Star History Chart](https://api.star-history.com/svg?repos=Auto-Explore/gitcomet&type=Date)](https://star-history.com/#Auto-Explore/gitcomet&Date)

### License

GitComet is licensed under the GNU Affero General Public License Version 3
(AGPL-3.0-only). See `LICENSE-AGPL-3.0`.

Copyright (C) 2026 AutoExplore Oy  
Contact: info@autoexplore.ai
