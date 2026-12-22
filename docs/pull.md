# Pull

Pull integrates one upstream branch and, by default, fetches only that branch; Fetch All updates the configured remote refs and performs optional pruning.

## Branch selection

The Pull modes need the checked-out branch's upstream to be a fetched branch on a
named remote. A branch without an upstream, such as one that was never pushed,
cannot use them, even when the remote has a branch of the same name; set its
upstream first, or use [Pull from remote branch…](#pulling-another-branch). After
**Create new**, push the branch before pulling it. URL and
`.` upstreams cannot be pulled from the toolbar, menu, or command palette. When
Pull is unavailable, its tooltip and palette entry say why.

Pull reads the checked-out branch's current `branch.<name>.remote` and
`branch.<name>.merge` configuration when it starts. It passes that repository and,
unless [fetching every branch](#fetching-every-branch) is on, the full source ref
explicitly to Git, so the local and upstream branch names may differ.

Pull from remote branch… and Pull into current use their selected repository and
`refs/heads/<branch>`. None of the three performs a preliminary Fetch All or
pruning fetch, and all disable pruning even when Git's configuration enables it. Deleted upstreams fail without
retargeting the branch or removing its upstream configuration. Use Fetch All, or
[fetching every branch](#fetching-every-branch), to refresh other branches; only
Fetch All prunes stale tracking refs.

Git's tag settings still apply, including `remote.<name>.tagOpt=--no-tags` or
`--tags`. An explicit tag setting can transfer additional data. Pull does not
delete local tags.

Incomplete or ambiguous upstream configuration and detached HEAD fail before
fetching.

The selected merge, rebase, or fast-forward strategy is preserved. Adjusted
git-annex branches retain their configured git-annex routing; see
[Git Annex](git-annex.md).

## Pulling another branch

**Pull from remote branch…** in the Pull menu opens a searchable list of the
fetched remote branches. Picking one merges it into the checked-out branch without
checking it out, fast-forwarding when possible. **Pull into current** on a
branch's sidebar menu does the same for that branch. Both need a checked-out
branch; neither needs an upstream.

## Updating a branch without checking it out

Right-click a different local branch and open **Update or push “dev”**
(the name follows your selection). Both updates apply to the selected branch.
**Pull into current** instead brings that branch into your current worktree.

- **Fast-forward to upstream** uses the upstream tip from the last fetch.
- **Fetch and fast-forward** fetches only that upstream branch, using the
  remote's fetch mapping. It leaves tags, other branches and `FETCH_HEAD`
  alone. The mapping must identify a single remote-tracking ref that no
  other upstream shares. You can try this even if the last fetch showed
  divergent histories or the tracking ref was pruned. GitComet checks
  whether the newly fetched tip contains your local commits. The remote
  has to list that exact branch. A tag or a branch whose name only ends
  the same way is never fetched in its place.
- **Set upstream branch** lets you select a remote branch or configure a
  new one without pushing. **Change upstream branch** lets you switch or
  unlink an existing upstream, even if its remote branch was deleted.

The palette's **Fetch and Fast-Forward Branch** asks which branch to update.

If another worktree has the selected branch checked out, the menu and picker
show its path. GitComet runs a fast-forward-only merge there to update the
branch, index and files together. Commit or stash local changes there first,
including untracked files, and finish any Git operation in progress. If more
than one worktree has the branch checked out, switch the other worktrees to
different branches first.

Your current worktree stays as it is. You can keep editing during the
fetch. If the target worktree has changes when the fetch finishes, GitComet
stops before updating its files. One sign-in covers the fetch and any content
the merge downloads, such as Git LFS files.

Submodules in the target worktree follow their new commits as they do after
a pull there, unless you turned that setting off. GitComet reports an error
if Git leaves the branch behind.

If no worktree has the branch checked out, GitComet moves only the branch
reference. This also works for the HEAD branch of a bare repository.

An update needs an upstream. If the local branch already contains the
upstream's commits, its tip stays put. If the branches have diverged, merge
or rebase in the target worktree. If the branch tip, upstream or checkout
changed, reopen the menu and try again. GitComet checks the target again
after fetching. **Stop** during the fetch also cancels the update that
would follow it.

On a git-annex adjusted branch these updates are refused, like every other
merge through plain Git.

## Fetching every branch

**Pull fetches every branch of the remote** in Global Settings › Remotes is off by
default. When it is on, every Pull mode passes only the upstream's remote to Git,
not the source ref. Git then fetches every ref the remote's fetch refspecs map,
as `git pull` does, and still integrates only `branch.<name>.merge`. Pull from
remote branch… and Pull into current always fetch only the selected branch.

## Progress and cancellation

Pull shows a progress card immediately, including its repository and branch
context, elapsed time, the last progress phase Git reported, and the latest output
line. Percentages describe individual Git phases, not the whole Pull. Silent work
shows a spinner without an estimated percentage.

**Details** opens the current operation in [Git activity](git-activity.md), where the command
wraps for reading and can be copied. The displayed command includes the actual
Git arguments with URL credentials masked; authentication environment variables
are excluded. Captured output and the completed operation remain available from
the activity button in the status bar, within the existing history and output
limits.

**Stop** cancels the active Git operation through its process group. It is
available in the progress card and details. Each Pull keeps its own progress card
when hooks or large-file transfers run, including its repository and branch context.
Cancellation does not undo work Git has already completed; inspect the repository
state before continuing.

## Timeouts

Git commands time out after 300 seconds without output or progress. Set
`GITCOMET_GIT_COMMAND_TIMEOUT_SECS` in the environment used to launch the app to
override this inactivity limit. Output, Git Trace2 activity, and LFS progress keep
an active command alive; the elapsed-time display does not. A transfer can run
longer than the limit while it continues making progress.

Timeouts are reported separately from cancellation and ordinary Git failures.
Error details retain the command, inactivity reason, and captured output. Git
activity retains the last reported phase and output for diagnosis. A stalled
transport, credential helper, hook, or large-file transfer can still cause a
timeout even when only one branch is pulled. Pull does not retry with a broader
fetch.
