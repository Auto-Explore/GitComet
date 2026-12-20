# Nested Repositories

A folder often holds several projects that each keep their own Git history,
such as services checked out side by side inside a parent repository. Git
shows each of them in the parent as one untracked folder. GitComet finds them
and offers to open them as tabs.

## When GitComet looks

After a repository opens, GitComet scans its working folder once in the
background. If it finds repositories it can offer, a notice says how many it
found, such as “3 repositories found inside commerce-suite”, with these
choices:

- **Choose** opens a checklist of the repositories, shown by their path inside
  the parent. Every row starts checked. **Open** adds each checked repository
  as a tab beside the parent, which stays active.
- **Not now** hides the notice until the next scan.
- **Don’t ask again for this repository** turns the scan after opening off for
  this repository and its linked worktrees.

To scan again at any time, run **Scan for Nested Repositories** from the
command palette, or choose **Scan for nested repositories** in a repository
tab’s context menu. A scan you ask for always runs and always reports, even
when it finds nothing.

Nothing on disk changes: no submodule is set up, no Git configuration is
edited and no folder moves.

## Tabs

With grouped tabs, a repository that the parent's latest scan found sits
right after the parent in the tab strip, like a submodule. The parent tab
shows how many such tabs are grouped under it, such as “3 sub”; submodules
are not counted. The grouping is worked out from the scan while the window is
open, so nothing new is saved, and linked worktrees keep grouping with their
own repository. Choose flat tabs to turn the grouping off.

## What counts

A folder is a repository when it contains a `.git` entry, either a directory
or the small file a linked worktree or submodule checkout uses. The scan:

- goes at most four folder levels deep, where a direct child is level one;
- reads at most 4,000 folders, then stops and says “Scan stopped after 4,000
  folders. Some repositories may be missing.”;
- never follows symbolic links;
- skips hidden folders, whose names start with a dot, and build and package
  folders: `node_modules`, `target`, `dist`, `build`, `out`, `vendor`, `Pods`,
  `venv`, `__pycache__`, `coverage`, `DerivedData` and `tmp`;
- does not look inside a repository it found;
- skips folders it cannot read.

The checklist leaves out the parent’s registered submodules, which have their
own sidebar section, its linked worktrees, and repositories already open in
the window.

## Limits

- Bare repositories have no working folder, so they are not scanned, and a
  bare repository inside the folder has no `.git` entry and is not found.
- On Windows, repositories on a WSL share (`\\wsl$\…` or `\\wsl.localhost\…`)
  are not scanned after opening, because walking those folders is slow. The
  command still scans them.
- Closing or reloading the repository cancels a running scan.
