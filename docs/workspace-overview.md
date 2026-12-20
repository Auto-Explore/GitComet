# Workspace Overview

The workspace overview shows the sync state of every repository in a window's
workspace on one screen, and fetches them all in one action.

## Opening it

- **Workspace overview** in the app menu.
- **Overview** in the workspace picker, which the workspace name in the title
  bar opens. While repositories are behind or ahead it reads, for example,
  "Overview · 2 to sync".
- **Workspace Overview** and **Fetch All Repositories in Workspace** in the command palette.

The entries are off, with a reason, while the window has no repository open.

## Rows

There is one row per repository tab, in tab order. Each row shows:

- The repository's name and its current branch.
- Commits behind (↓) and ahead (↑) of the branch's upstream, or "in sync".
- How many files have uncommitted changes.
- The last fetch: what it changed, such as "2 updated, 1 new branch, 1 pruned,
  3 tags", or "Up to date", and how long ago. A fetch by automatic fetch shows
  only its time. "Not fetched this session" means the counts are as old as the
  last fetch before GitComet started.

Where counts do not apply, the row says why instead:

| State | Meaning |
| --- | --- |
| detached | HEAD is not on a branch. |
| no commits | The branch has no commits yet. |
| no upstream | The branch tracks no remote branch. |
| fetch failed | The last fetch failed. The reason is in the ⓘ tooltip. |
| cannot read | The folder is missing or Git could not read it. The reason is in the tooltip. |

The order button switches between tab order and **Needs attention first**:
failed rows, then rows behind, then rows ahead, then rows with uncommitted
files.

The arrow keys move the selection, Home and End jump to the ends, and Enter or a
click opens the repository's tab.

## Row actions

- **Fetch** fetches that repository. While **Fetch all** runs, it joins the
  batch.
- **Pull** pulls with fast-forward only. It needs the tab to be open: a tab that
  is parked or has not been opened yet says "Open this repository first."
- **Set upstream** opens the upstream picker for the current branch.

## Fetch all

**Fetch all** fetches every repository in the window, two at a time, and the
footer counts them as they finish: "Fetching 3 of 8". **Cancel** skips the
repositories not yet started. Fetches already running finish. A new batch
cannot start until they do.

When the batch ends, a toast and the footer show totals such as
"8 fetched · 3 updated · 1 failed · 2 skipped". One failure does not stop the
batch.

Fetch all only updates remote-tracking branches and tags. It never pulls,
merges or rebases.

Worktrees that share a Git directory are fetched once.

A tab whose repository is open fetches exactly as **Fetch all** in its own
toolbar does: with its progress, its credential prompt and the same
coordination with [automatic fetch](automatic-fetch.md). Only one credential
prompt shows at a time, and a dismissed prompt fails only that repository.

A tab that is parked by the [resource budget](repository-resource-budget.md),
or not opened yet, is fetched in the background without waking it, as
automatic fetch does. That fetch never prompts. If it needs a sign-in, its
row says the fetch failed. Open the tab and fetch it there to sign in.

## Reading parked tabs

Opening the overview refreshes every row. An open tab reloads its tracking as
usual. A parked or unopened tab is read through a temporary handle, two at a
time, for its tracking and its uncommitted files. Its full load is never
started. A tab is read again after the overview fetches it. What a read finds
also updates the [marks on the
tab](appearance-and-push.md#pull-and-push-marks-on-tabs).

## Home

On Home, each workspace open in a window shows its counts, such as
"2 to sync · 1 modified". A workspace that is not open shows what it showed when
it was last open in this session. Nothing is read for it.
