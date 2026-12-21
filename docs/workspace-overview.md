# Workspace Synchronizer

Workspace Synchronizer lets you fetch repositories in the current window or review and fast-forward their local branches together.

Click the workspace name in the title bar and choose **Synchronizer**. You can
also choose **Workspace Synchronizer** in the app menu or command palette. The
picker shows how many tabs are ahead or behind. The commands require at least
one repository tab.

## Choose what to update

- **Fetch all** starts immediately. It uses each repository's configured fetch
  mappings and pruning settings without pulling or checking out files. Custom
  mappings can update local refs. Pruning can remove missing upstreams. The
  command palette also offers **Fetch All Repositories in Workspace**.
- **Update all branches…** fetches branch information and opens a review. This
  fetch does not prune refs or fetch tags. The preview leaves local branches,
  upstream settings and working files untouched.

Both actions include tabs [parked by the resource budget](repository-resource-budget.md)
and tabs you have yet to open. The branch review groups tabs that share a Git
directory and includes every local branch, even branches checked out in linked
worktrees **outside the workspace**. GitComet does not scan other saved workspaces.

## Review and fast-forward

1. Choose **Update all branches…**. Expand a repository to see local branches,
   their upstreams, worktree paths and the outcome of each check.
2. Review the checked rows. GitComet selects tracked branches that can advance
   directly to the fetched commit. Clear individual checkboxes or use the
   repository and header checkboxes to change the selection in bulk.
3. For a branch without an upstream, check **Set upstream and fast-forward**
   only if you want to track the suggested branch. GitComet offers this choice
   when it can verify a single same-name match across all remotes and a safe
   fast-forward. Bulk selection never opts into a suggested upstream.
4. Check the footer for how many worktrees and upstreams will change. Choose
   **Fast-forward** with the displayed branch count. GitComet rechecks the
   local branch, its remote-tracking ref and any affected worktrees before
   each update. It uses the commit you reviewed. Run another preview to pick
   up commits pushed to the server since the last fetch.
5. Review the results. **Open worktree** opens the listed checkout.
   **Open repository** opens the repository on its current branch. Neither
   action retries the update or switches branches. After resolving a problem,
   choose **Preview again** in the results, or go **Back** to start a new review.

A fast-forward moves a branch to a later commit that contains its entire
history. GitComet updates inactive branches without checking them out. For a
checked-out branch it also updates files in every checkout of that branch.
Unrelated staged, unstaged and untracked changes stay in place. GitComet
doesn't stash changes, create merge commits, rebase or push.

A skipped branch leaves other eligible branches in the queue. **Cancel** skips
pending work and lets updates already writing files finish. Completed changes
stay in place. **Close** or Esc hides the dialog. Reopen it to see progress or
the review. Starting a new fetch from the palette replaces a closed, idle review.

## Understand a result

| Result | What to do |
| --- | --- |
| Up to date | The local and fetched commits match. |
| Ahead | The local branch already contains the fetched commits. Review your local commits before pushing. |
| Diverged | Both sides have commits. Open the repository or worktree to decide how to integrate them. |
| Skipped | Read the reason on the row. Hover for the full text. Resolve overlapping edits, finish an in-progress Git operation or check the upstream, then preview again. |
| Not selected | The branch was left out of the confirmed selection. |
| Updated · upstream not set | The branch advanced. Open its repository to finish configuring tracking for this branch. |
| Recovery required | Open the worktree and inspect the files. Preview again to see the recovery options. |

GitComet skips branches when it cannot verify a fresh remote tip, when a tip
or checkout has changed since review, or when incoming files could overwrite
local work. Unsaved changes in a GitComet editor in any affected worktree
cause the entire branch to be skipped. Save them before confirming. Detached
and unborn checkouts have no branch tip to advance.

Open sparse checkouts and worktrees with incoming changes to populated
submodules to update them manually. Use [git-annex](git-annex.md) for adjusted
branches, their active base branches and the git-annex metadata branch.

### Recover an interrupted update

For a checked-out branch, GitComet records the expected state before it writes
files. If an interruption leaves that record behind, the next preview checks
the affected repository before offering further updates. Select **Recover
worktree** to bring files into line with the current branch tip. This can
restore the original files or finish the update, depending on whether the
branch advanced.

If later edits prevent safe recovery, open the worktree and repair it manually.
Choose **Clear after manual repair** only when you have checked the files and
index. Clearing the record changes no files. Both recovery actions require
individual selection.

## Read the repository list

Each tab shows its current branch, commits behind and ahead, uncommitted file
count and last fetch. A tooltip explains fetch and read failures. **Not
fetched this session** means the counts come from earlier local tracking
information. Switch **Tab order** to **Needs attention first** to see failed
rows first, then those behind, ahead or modified.

Click a row to open the tab. **Fetch** refreshes a single repository.
[**Pull**](pull.md) uses fast-forward only and requires an open tab.
**Set upstream** opens the upstream picker.

Use Up and Down to move, Home and End to jump, and Enter to open the selected
row. During review, Left and Right collapse and expand the repository. Space
toggles the selected row.

## Fetch progress and sign-in

GitComet fetches up to two repositories at a time. Linked tabs share fetch
results. A failure in one repository leaves the others running. **Fetch all**
uses the normal credential prompt for open repositories and coordinates with
[automatic fetch](automatic-fetch.md). Parked and unopened tabs use temporary
handles without prompting. If a fetch needs credentials, open that repository,
sign in with **Fetch**, then start a new review.

The workspace picker and Home use refreshed tab counts. A closed workspace
keeps its last counts for the session until you reopen it.
