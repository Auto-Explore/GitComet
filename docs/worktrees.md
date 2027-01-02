# Linked worktrees: compare, update and lock

A repository can have several working folders, each with its own branch
checked out. The original folder is the **main worktree**. The others are
**linked worktrees**, made with **Open in new worktree** or `git worktree add`.
All of them share one set of commits and branches.

Work in a linked worktree usually starts from the branch the main worktree has
checked out. As that branch moves on, the linked worktree falls behind it.
This has nothing to do with any remote, so GitComet compares the two directly
and can bring the main branch's commits into the linked worktree in one step.

For adding a worktree, see
[Adding a worktree](appearance-and-push.md#adding-a-worktree).

## Counts against the main worktree

Open a linked worktree's details in the sidebar (the chevron at the end of
its row). Next to its upstream line it shows, for example:

> 3 behind main · 2 ahead of main

**Behind** counts the commits the main worktree's branch has that the linked
worktree lacks. **Ahead** counts the linked worktree's own commits. The
tooltip says what the counts compare. They are not the upstream counts: a
branch can be level with its upstream and still be behind `main`.

GitComet works out the counts each time the worktree list loads. A count is
shown only while both heads are the ones it was worked out for. Counts are
not shown for a bare repository, which has no main worktree, a detached main
worktree, or a worktree whose folder is missing.

## Update from the main worktree

Right-click a linked worktree in the sidebar and choose **Update from main
worktree**. You can also run **Update Worktree from Main Worktree** from the
command palette in a linked worktree's own tab. The dialog shows:

- the main worktree's branch and how far apart the two are
- up to eight of the incoming commits
- why the update cannot run now, if it cannot
- three strategies, with the recommended one already selected:
  - **Fast-forward** moves the worktree's branch to the main branch. It is
    off when the worktree has commits of its own.
  - **Rebase** replays the worktree's own commits on top of the main branch.
    If the worktree's branch has an upstream, the dialog warns that rebasing
    rewrites commits that may already be pushed.
  - **Merge** makes a merge commit. Per-branch merge options are ignored, so
    a `branch.<name>.mergeoptions` setting cannot turn it into a squash.
- **Stash N uncommitted files first**, when the worktree has uncommitted
  changes. It starts checked.

Fast-forward is recommended when the worktree has no commits of its own.
Otherwise Rebase is recommended, or Merge when the branch has an upstream.

The update runs Git inside the linked worktree only. It never checks out,
resets or moves anything in the main worktree.

### When the update cannot run

The dialog says why and keeps **Update** off when:

- a merge, rebase, cherry-pick or revert is in progress in the worktree
- the worktree has unmerged files
- the worktree has the main worktree's branch checked out
- the worktree is already up to date

If either worktree's head moved after the dialog opened, the update refuses
and asks you to reopen the dialog.

Without stashing, Git refuses a merge or rebase that would overwrite
uncommitted files. Its own message is shown unchanged.

### Conflicts

If the merge or rebase stops on a conflict, GitComet opens the linked
worktree in its own tab. The conflict tools and **Continue** and **Abort**
take over there.

If the update succeeded but your stashed changes did not apply cleanly, they
stay in the stash list. GitComet never drops them; apply them from the
worktree's tab once you are ready.

## Compare with the main worktree

**Compare with main worktree** in the same menu opens the comparison view for
the two heads, from their merge base. It is the same view as
[Compare in History](appearance-and-push.md#history-context-menu).

## Lock a worktree

Git keeps a locked worktree's records when its folder is missing, so a
worktree on a removable drive or network share is not pruned while it is
away. Git also refuses to move or remove a locked worktree.

Right-click a linked worktree and choose **Lock worktree**. You can give an
optional reason, such as "on the USB drive". In the sidebar a locked row says
**locked**, and its details show the reason.

**Unlock worktree** in the same menu removes the lock. **Remove worktree**
stays off on a locked worktree until you unlock it.

From a linked worktree's own tab you can also run **Lock Worktree** and
**Unlock Worktree** from the command palette.

The main worktree cannot be locked.
