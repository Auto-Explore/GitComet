# Clean up branches

**Clean up branches…** lists the local branches that you may no longer need and
deletes the ones you check, with their worktrees. It is in the menus of the
Local and Remote sections, a remote, a remote branch and the Pull button, and in
the command palette, which also finds it by "prune".

## What is listed

Each row says why the branch is there. The first reason that holds is shown:

| Reason | Meaning |
| --- | --- |
| Remote branch deleted | The branch had an upstream, and the last fetch with pruning found that branch gone. |
| Merged into main | One of the branches that are never listed contains it. |
| No commits for 6 months | Its last commit is older than 183 days. |

These are never listed: each remote's default branch, the branches checked out
in this worktree and in the main one, and the Git Flow base branches.

The dialog reads what is known locally and never fetches by itself. **Fetch and
prune** fetches every remote, drops the remote branches that are gone whatever
the prune setting says, and reads the list again.

## What a deletion loses

A row says how many commits are only on that branch. A commit counts as safe when
a branch without a row, a remote branch, a tag or a worktree with a detached HEAD
has it too. Two listed branches that share commits both count them, since you may
delete both. A squash-merged branch keeps its count: the merge made a new commit.

Removing a worktree deletes its folder, and with it the files that Git ignores
there, such as `.env` or build output. Nothing brings these back.

Only a branch whose remote branch was deleted, that loses no commit and has no
worktree starts checked. These come first in the list.

## Worktrees

A branch checked out in a linked worktree goes together with that worktree; one
checkbox covers both. The row has no checkbox and says why when the worktree

- has changes, untracked files or loaded submodules,
- is locked or has a Git operation in progress,
- is missing or cannot be read, or
- is not the only one with the branch.

## While it runs

Every branch is checked again right before it is deleted. One that got new
commits, moved to another worktree or would now lose more than the dialog showed
is kept, and the others go on.

**Stop** keeps every branch whose deletion has not begun. A worktree removal
that has started runs to its end.

A message says what was deleted and what stayed, and names the last commit of
each deleted branch, so `git branch <name> <commit>` brings it back. It stays
until you close it when a deleted branch had commits of its own. When something
stayed, the commits are under **Show**.
