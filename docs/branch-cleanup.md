# Clean up branches

Open **Clean up branches** from the Pull menu, a Local or Remote section menu,
a remote or a remote branch. The command palette also finds it under *prune*.

The dialog lists local branches you might no longer need. A checkbox means
GitComet could verify that the branch and its worktree are safe to remove.
**There is no force option in bulk cleanup.**

## Why a branch appears

| Reason | What GitComet found |
| --- | --- |
| Remote branch deleted | A pruning fetch or remote deletion in GitComet recorded the removal of this branch's upstream. |
| Upstream missing locally | The tracking ref is missing. **Fetch and prune** can check the remote. Until then, the branch stays. |
| Merged into main | A protected branch, in this example `main`, contains the branch tip. |
| No commits for 6 months | The most recent commit is older than 183 days. |

GitComet protects the branches checked out here and in the main worktree,
local branches that other branches track, and Git Flow bases in local and
shared settings. Finish any paused Git Flow operation before cleanup.

Each remote's default branch and local branches tracking it stay protected.
Opening the dialog reads local remote HEAD records without contacting the
server. If a record is missing or points to a missing branch, cleanup stops.
Fetch that remote and run `git remote set-head <remote> --auto` to refresh
its local record. Refresh it also if the default changed on the server.

**Fetch and prune** fetches the configured remotes eligible for Fetch All,
prunes stale remote-tracking refs even if automatic pruning is off, and
reloads the list. When GitComet unlinks a deleted upstream it records the
local branch, tip and upstream in the repository configuration. Observing
a new upstream or a restored tracking ref retires the record.

## What protects commits

GitComet must verify that a local branch outside the list or a tag still
contains the commit. It checks the original commit history. Symbolic aliases,
other cleanup candidates, remote-tracking refs and detached worktrees cannot
serve as that copy. A squash merge creates a different commit, so the
original branch may still have commits that need to be kept.

GitComet also checks the previous tips stored in the branch reflog, the
linked worktree's HEAD reflog and its ORIG_HEAD. An earlier commit outside
the current tip's history can be the last record of work before a reset
or rebase. Cleanup keeps the branch if it finds one, cannot read a log or
would need to check more than 10,000 entries in a log.

Branches with unique commits or an unknown count stay disabled. Only a
confirmed remote deletion with no commits at risk and no linked worktree
starts checked. Review the list before choosing **Delete branches**.

## Linked worktrees

Checking a branch with a linked worktree also selects the folder shown in
the row. The delete button counts both branches and worktrees. Stop edits
and builds in those folders first. Both the branch and its worktree stay
if the worktree has any of the following.

- Staged or unstaged changes, untracked files, or **ignored files** such as
  `.env` and build output.
- A loaded submodule, a lock, or a Git operation in progress.
- A tracked path for which the attributes name a Git filter. Git can run the
  filter during the final status check, after GitComet has inspected the
  files. `-filter` switches filters off and is fine.
- Private refs, worktree-specific settings, a draft commit message or
  unexpected files in Git's directory for this worktree.
- A checkout pointing to the branch through a symbolic alias.
- A missing, unreadable, overlapping or ambiguous checkout.
- A directory that cannot be removed safely, such as a mount point.
- A tracked file that cannot be recovered from Git's object database.

GitComet checks the registered folder and its branch, compares the index
with the committed tree, and checks file contents directly. A clean Git
status alone is insufficient. Index flags can hide edits. Checkout filters
and line-ending conversions can also produce files whose bytes differ from
the committed version. Those files keep the worktree.

## While cleanup runs

GitComet locks the branch and the ref preserving its commits, then rechecks
the selection. It asks Git to remove a verified worktree without force and
with filesystem monitoring disabled for that command. It then checks the
branch again before deleting it. A change to the tip, reason or checkout
keeps the branch, as does losing the other copy. Avoid editing a selected
folder while Git removes it. Git's ref locks cannot prevent writes by other
programs to files in the folder.

**Stop** lets the current removal finish and keeps the remaining branches.
A failed worktree removal can leave part of the folder behind. A worktree
can also be removed successfully and a later check can keep its branch.

The result names what was removed, what stayed and why. It includes the
commit ID of each deleted branch, so you can recreate it with
`git branch <name> <commit>`. The success message stays until dismissed.
For a partial result, open **Show** to see the commit IDs.
