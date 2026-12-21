# Repositories inside WSL

The Windows build can open a repository stored inside a WSL 2 distribution,
such as `\\wsl.localhost\Ubuntu\home\me\repo` or `\\wsl$\Ubuntu\home\me\repo`.
For such a repository, GitComet runs Git **inside the distribution** with
`wsl.exe`, not Windows Git over the network share.

## What you get

- The repository opens without a "dubious ownership" error. You do not need a
  `safe.directory` entry for it.
- Fetch, pull, push, commit, rebase and hooks run with the distribution's own
  Git, configuration, credential helpers and SSH keys.
- Executable files and symbolic links are not reported as modified. Windows
  cannot see their Linux file modes, but Linux Git can.
- Status is fast. Windows Git took seconds on a few thousand files over the
  share, while Git inside the distribution took a tenth of a second.
- The repository tab's tooltip shows **WSL2 (*distribution*)**.
- The embedded terminal opens inside the distribution, in the repository
  folder.
- If a distribution is missing, only its repositories show an error. Other
  tabs are unaffected. A stopped distribution starts automatically. Its first
  command can take a few seconds.

## Choosing the Linux Git

By default GitComet runs `git` from the distribution's `PATH`. To use another
build for one repository, open **Repository Settings → General**, enter its
path under **Linux Git**, such as `/usr/local/bin/git`, and choose **Save**.
Commands started after saving use it. Leave the field empty to go back to
`git` from `PATH`.

GitComet checks the Git version once per distribution. If that Git is older
than GitComet supports, you see the same notice as for an old Windows Git,
naming the distribution.

## Experimental Linux agent

The [agent delivery plan](wsl-agent-delivery-plan.md) describes how future
Windows releases could run and update the helper without installing it in WSL.
The steps below apply to the current prototype.

The Windows app can run a matching Linux helper for uncommitted line counts,
blame and live updates. This is opt-in. Build the helper from the same
checkout inside each distribution you trust and want to use.

```sh
cargo build --locked --release -p gitcomet-agent
install -Dm755 target/release/gitcomet-agent "$HOME/.local/bin/gitcomet-agent"
```

In PowerShell, set the absolute Linux path before launching a fresh Windows
app from that shell. Replace `me` with your Linux user name.

```powershell
$env:GITCOMET_WSL_AGENT = '/home/me/.local/bin/gitcomet-agent'
cargo run --locked -p gitcomet
```

The same executable path is used in **every distribution** you open.
Choose a trusted location outside any checkout. To turn the experiment off,
remove the environment variable and restart the app.

Each watched repository gets a Linux monitor. A second process starts on
demand and keeps a gix repository open for repeated reads. Both use
`wsl.exe --exec` and framed JSON over standard pipes. They have separate
pipes so blame cannot block notifications. The monitor reports which
parts of the repository changed, without individual filenames. Separately
watched linked panes still rely on activation refresh.

If the helper is missing, exits or reports a different protocol version,
GitComet falls back to the usual reads and refresh behavior for the affected
session. Reopen the repository to retry. A custom **Linux Git** path skips
agent startup. History, file diffs and writes keep their existing routes.
There is no SSH transport or automatic installation.

To run the Windows integration test, also set `GITCOMET_WSL_TEST_ROOT` to
a writable WSL share directory. The test creates a temporary repository,
opens it in the app store, then creates and stages a file inside Linux.

```powershell
$env:GITCOMET_WSL_TEST_ROOT = '\\wsl.localhost\Ubuntu\home\me'
cargo test --locked -p gitcomet-agent --test session -- --include-ignored
```

## Requirements and limits

- Git must be installed in the distribution. Git LFS and git-annex must be
  installed there too for repositories that use them.
- GitComet's credential and rebase helpers are shell scripts. Git reaches them
  through the distribution's `/mnt/c` mount, so Windows interop is not needed.
  The default drive mount (`/mnt/<drive>`) must be enabled.
- Without the experimental agent, native file watching stays off. The change
  list refreshes when you click **Refresh** and when GitComet regains focus.
- Status runs in the distribution. History and diffs still read the
  repository through the share, as does blame by default.
- Paths are translated only when they are absolute. Relative paths, refspecs
  and URLs are passed as they are. A path in another distribution is refused,
  because Git in one distribution cannot open files from another.

Manual checks for this feature are in [WSL testing](wslg-testing.md).
