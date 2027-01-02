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

## Requirements and limits

- Git must be installed in the distribution. Git LFS and git-annex must be
  installed there too for repositories that use them.
- GitComet's credential and rebase helpers are shell scripts. Git reaches them
  through the distribution's `/mnt/c` mount, so Windows interop is not needed.
  The default drive mount (`/mnt/<drive>`) must be enabled.
- Native file watching stays off for these repositories, as before. The change
  list refreshes when you click **Refresh** and when GitComet regains focus.
- Status runs in the distribution. History, diffs and blame still read the
  repository through the share, which is slower than inside the distribution
  but correct.
- Windows treats a backslash in a Linux filename as a directory separator.
  If two changed paths differ only in separator spelling, GitComet reports
  the collision. Use Git inside WSL to resolve it. Paths containing literal
  backslashes still have limited support outside the change list.
- Paths are translated only when they are absolute. Relative paths, refspecs
  and URLs are passed as they are, and so are names inside the repository,
  which may look like a Windows path. A path in another distribution is
  refused, because Git in one distribution cannot open files from another.

Manual checks for this feature are in [WSL testing](wslg-testing.md).
