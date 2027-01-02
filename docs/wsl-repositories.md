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
- An extension that [signs Git in](architecture.md#signing-git-in-from-an-extension)
  signs in the distribution's Git too.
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

## Linux agent

When you open a WSL repository, GitComet automatically starts its bundled
agent in that distribution. Hover over **WSL** in the status bar to see the
distribution and the current repository’s live monitoring status. A green
dot indicates a connected watcher. If the agent is unavailable, you can
still run Git and refresh manually. WSLg is optional.

The Windows app carries the Linux executable. Every session loads a fresh
copy into memory using the distribution's existing `/usr/bin/python3` in
isolated mode. The agent needs a compatible CPU and Linux runtime, Python
with `os.memfd_create` and descriptor-based execution, and a kernel policy
that permits running such files. GitComet never installs an agent, modifies
Python, downloads packages or changes the distribution's security settings.
No Windows drive mount is needed for agent startup.

Updates and rollbacks take effect when the new Windows app starts. Already
running versions keep their own helpers. The launcher checks the image
length and SHA-256, then checks the agent's build ID, protocol, CPU and
supported operations before sending the repository path.

Each watched repository gets a Linux monitor. A reader starts on demand
and keeps a gix repository open for repeated reads. If two requests overlap,
GitComet can start one additional reader per repository handle. This uses
extra memory but lets a refresh run alongside blame. Further simultaneous
requests use the local fallback when both readers are busy. Closing the
handle stops both readers. Each process uses `wsl.exe --exec` and its own
pipe so blame cannot block notifications. The monitor reports which
parts of the repository changed, without individual filenames. Separately
watched linked panes still rely on activation refresh.

Protocol 4 keeps the greeting, repository open and ready confirmation in
JSON. Requests, watch events and ordinary reply data use Bitcode through
Serde. Blame sends repeated metadata once with an index and text for each
line. The client restores the same annotations used by local repositories.

Each frame carries up to 32 MiB. Read replies can span four frames and
both endpoints buffer the complete message. The agent returns `Unavailable`
for oversized replies so the client can fall back to its local backend.
Blame tables also limit the number of lines to one million and account
for historical paths copied per line when reconstructing annotations.

If startup fails, GitComet falls back to the usual reads and refresh behavior.
After a working monitor disconnects it tries again after 1, 2 and 4 seconds.
If it still cannot reconnect, it retries every 60 seconds while the
repository stays open. After 30 seconds of continuous coverage, the next
disconnect gets all three quick retries again.
A custom **Linux Git** path skips agent startup. History, file diffs and
writes keep their existing routes.
SSH transport is outside this feature.

### Developer builds

The [protocol module](../crates/gitcomet-core/src/agent/protocol/mod.rs)
owns serialization for both endpoints. To change the binary format, replace
`protocol/codec.rs` and its private helpers. Keep the public request and
reply types and byte framing unchanged unless the operation itself changes.
For incompatible changes bump `PROTOCOL` and refresh the version and framed
empty-status request and reply in `protocol/smoke.json`. The
`packaging_smoke_vectors_match_the_current_codec` test checks the bytes
against the Rust implementation. The release script sends them through
the bundled agent without needing a Python implementation of the codec.

For a local Windows build, run `cargo build` as usual. Cargo builds the
agent from this checkout using the default WSL distribution’s Linux Rust
toolchain and the [Linux build dependencies](../README.md). It keeps the
build output in `target/wsl-agent-build` on Windows. The first build can
take a few minutes. The installed Windows app needs no Rust toolchain.
If WSL or the Linux build tools are unavailable, the build warns and the
app keeps the standard WSL Git route.

The [release pipeline](wsl-agent-delivery-plan.md) builds the Linux agent
on a Linux runner and checks its architecture, revision and protocol before
embedding it in the matching Windows executable.

To run the Windows integration tests, set `GITCOMET_WSL_TEST_ROOT` to
a writable WSL share directory. The tests create temporary repositories,
check live refresh and blame across index and HEAD changes, and read
250,000 annotations followed by a small reply on the same connection.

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
- Without the agent, native file watching stays off. The change
  list refreshes when you click **Refresh** and when GitComet regains focus.
- Status runs in the distribution. History and diffs still read the
  repository through the share, as does blame when the agent is unavailable.
- **Move to Trash** uses the distribution's own Trash
  (`$XDG_DATA_HOME/Trash`, by default `~/.local/share/Trash`), because the
  Recycle Bin takes nothing from the WSL share. Linux file managers can
  restore from it, and Undo in the Files sidebar works as elsewhere.
- Windows treats a backslash in a Linux filename as a directory separator.
  If two changed paths differ only in separator spelling, GitComet reports
  the collision. Use Git inside WSL to resolve it. Blame through the agent
  and working-tree text diffs preserve the literal name. Other Windows-side
  reads can still be ambiguous.
- Windows cannot represent Linux names containing invalid UTF-8. GitComet
  reports a status error if such a name hides a staged change, a conflict
  or all worktree changes. If other worktree changes are visible, their
  list can omit unrepresentable unstaged files. Check `git status` in WSL
  for the complete list.
- Paths are translated only when they are absolute. Relative paths, refspecs
  and URLs are passed as they are, and so are names inside the repository,
  which may look like a Windows path. A path in another distribution is
  refused, because Git in one distribution cannot open files from another.

Manual checks for this feature are in [WSL testing](wslg-testing.md).
