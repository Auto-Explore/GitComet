# Git Flow

GitComet sets up, starts, finishes, updates and integrates Git Flow branches itself, on repositories git-flow AVH, git-flow-next or Sourcetree set up, with nothing to install.

## Recognizing a Git Flow repository

A repository uses Git Flow once `gitflow.version`, `gitflow.branch.master` or `gitflow.prefix.feature` is set in its Git configuration. With `gitflow.version` set, GitComet reads git-flow-next's keys; otherwise it reads git-flow AVH's keys and maps them onto the same branch types. Where the two key sets disagree, git-flow-next's keys win, as in git-flow-next.

A **Git Flow** badge then appears in the action bar after the branch badge. On a topic branch it names the type, and the version for releases and hotfixes, such as **Feature** or **Release 1.4**. The badge opens the next-action menu: the recommended action first, then every other action available, then a **Start** entry for each type and **Git Flow settings**.

| You are on | Recommended |
| --- | --- |
| A paused command | Continue, then Abort |
| A topic branch Git Flow finishes | Finish, then Update from its parent |
| A topic branch that stays open, such as `support/1.x` | Update from its parent |
| A type's start point, such as `develop` | Start each type that starts there |
| Another base branch, such as `main` | Start each type that starts there, such as hotfix |
| Anything else | Start feature |

`Cmd-Option-F` on macOS and `Shift-Alt-F` on Windows and Linux open the same menu, as in Sourcetree. Bare repositories show the badge, but every Git Flow action needs a working tree.

## Set up and settings

Open **[Repository Settings](repository-settings.md) → Git Flow**. After the first commit, **Set up Git Flow** in the Local Branches menu or command palette opens the same section. Choose a preset and click **Set up** after reviewing the branches. GitComet suggests the first of `production`, `main` and `master` that exists locally or on the remote as the production branch.

- **Classic**: `main` and `develop`, with feature, bugfix, release, hotfix and support types.
- **GitHub flow**: `main` and feature.
- **GitLab flow**: `production`, `staging` and `main`, with feature and hotfix.
- **From .gitflow**: the team's [shared settings](#gitflow-and-trust), first and selected when the file exists.
- **Custom**: an empty type table.

You can edit base branches and branch types, including the prefix, parent, start point, merge method, tag, tag prefix and new-worktree default. A field that stops the save is marked until it is fixed. Saving creates a missing base branch from its remote copy, or `develop` from the production branch, and refuses when the production branch exists nowhere.

Each base branch and each type is one row. The line under the types reads the row you are editing back as a sentence, such as "A release branch starts from develop and merges into main when finished, with a tag." A type whose **Finish by** is **Never** takes no tag: **Create tag** is unavailable, and its saved value is kept.

Saving writes git-flow-next's keys. When the setup has the classic shape, it also writes git-flow AVH's branch and prefix keys, so Sourcetree, git-flow AVH and git-flow-next keep working on the clone. A repository only AVH set up stays untouched until its settings are saved here.

Once Git Flow is set up, **Git Flow settings** in the Local Branches and Git Flow menus opens this section. Click **Save** to apply edits. The section lists problems such as missing base branches or inconsistent AVH keys. Use **Update git-flow AVH's keys** to make them match. A type whose name is not a valid branch name, or has a `/`, is left out and listed there, since its hooks are named after it.

## Start

Start is in the badge's menu, the palette (**Start Branch**), a type's folder menu such as `feature/`, and a row of type pills in the Create branch dialog that carries the typed name over. The dialog takes the type, the start point, the name and **Start in a new worktree**, the fields in the order Create branch uses.

- The full name is the prefix and the name; typed spaces become hyphens.
- The start point is a branch, tag or commit. When a local branch and tag share a name, the branch wins. Use `refs/tags/<name>` to select the tag or `refs/heads/<name>` to select the branch.
- Finish or abort an active Git operation before starting a branch in the same worktree.
- Releases and hotfixes suggest the next version from the highest version tag, where `1.0` counts as `1.0.0`. A hotfix gets the next patch version (`1.0.1`), a release the next minor version written like that tag (`1.1`, or `1.1.0` after `1.0.0`).
- A second open release or hotfix asks first, unless `gitflow.multi-hotfix` allows hotfixes.
- A branch only the remote has is offered for checkout instead.
- A start branch strictly behind its remote copy gets a ticked **Fast-forward `<branch>` first**. A diverged branch is never moved.

Start creates the branch, checks it out and records `gitflow.branch.<branch>.base`, as git-flow AVH does.

### Worktrees

**Start in a new worktree** starts ticked for a type whose `worktree` key is set. The path comes from `gitflow.worktreePath`, by default `../{{ repo }}-worktrees/{{ branch }}`, with `{{ repo }}`, `{{ branch }}`, `{{ branchName }}` and `{{ topicType }}` expanded. A leading `~` is the home folder and a relative path starts at the main worktree. The worktree is marked with `gitflow.worktree.<branch>.managed` and opens in a tab.

## Every command's shape

Start, Finish, Update and Integrate share these checks.

1. Opening the dialog fetches from the Git Flow remote (`gitflow.origin`, usually `origin`). GitComet uses the usual sign-in prompt and records the fetch in the command log. You can edit the options while it runs.
2. GitComet reads the refreshed branches, tags and worktrees. It lists the steps and explains anything that prevents the plan from running, such as an unfinished merge or uncommitted changes in a required worktree.
3. Before enabling the action, GitComet checks the selected merges, squashes and rebases for conflicts. Changing the merge method or the branches involved updates the checks.
4. If GitComet finds a risk, choose **Review warnings**. **Cancel** closes the dialog so you can resolve the problem and reopen it. The fetched refs stay up to date. No Git Flow steps have run. **Proceed anyway** starts the plan you reviewed. If the checks find no risks, use the usual command button.
5. GitComet reads the repository again before running the plan. If a branch the plan depends on has moved, GitComet stops and asks you to reopen the dialog. Start, Finish and Update run the configured [hooks](#hooks-and-filters).

GitComet fetches the relevant branches, including a topic's recorded base when applicable. Start also checks the configured topic prefixes for newly published names. Selecting a source outside the previous fetch or switching from a type with fetching disabled can trigger another fetch. A prefix pattern for branch names GitComet hasn't seen yet may refresh similarly named branches. This fetch never prunes remote-tracking branches. Set `gitflow.<type>.<command>.fetch = false` to skip fetching. Without the configured remote, remote checks, push and remote delete are also unavailable.

### Reviewing warnings

The conflict preview follows the planned fast-forwards and merges in order. For example, a hotfix may merge cleanly into `main` and then conflict when its new tag is merged into `develop`. The warning identifies the step, the branches and the affected files Git reports. A rebase preview checks individual commits and names the first one that conflicts. A later step that depends on a conflict resolution stays unverified.

GitComet also checks the following risks.

- If a fetch or preview fails, the warning explains what GitComet couldn't verify. A failed fetch leaves the plan using locally available refs. Check the command log for the fetch error.
- Skipping a fast-forward leaves remote changes out of the plan. **Pushing that branch could overwrite remote commits.** Fast-forward it first or turn off Push.
- A fast-forward updates any checkout of that branch. Commit or stash all changes there, including untracked files, and finish any active Git operation first.
- Start checks that a new worktree's folder is empty or doesn't exist. Choose a different path if it already contains files.
- Rebasing a published branch can rewrite commits that other people use.
- Removing a worktree deletes its files. Abort won't recreate it.

The preview uses temporary Git objects. It leaves local branches, tags, the index and working files alone. It can't predict custom merge drivers, hook or signing failures, remote permissions or changes made after the fetch. If Git pauses, follow [Conflicts](#conflicts) in the worktree where the command is running.

## Finish

**Finish `<type>` "`<name>`"** is in the branch's menu, on its history label, in the badge's menu and in the palette as **Finish Current Branch**. The branch does not need to be checked out.

A branch finishes into its type's parent. A feature, bugfix or hotfix whose recorded base is an existing local branch finishes into that base instead, as in git-flow AVH; the update branches are then skipped.

You can finish a hotfix from its own worktree. If another worktree has `main` checked out, the dialog shows its path. Finish switches to that tab or opens it for you. If the target is free and the topic has its own linked worktree, Finish uses the main worktree. Resolve any conflicts and choose **Continue** or **Abort** in the tab where the merge runs.

| Step | What happens |
| --- | --- |
| Fast-forward | Each stale target or update branch moves to the remote commit the dialog showed, when ticked |
| Rebase | The branch is rebased onto the target, when **Rebase onto `<target>` first** is ticked |
| Merge | The target takes the branch by the chosen method |
| Tag | Releases and hotfixes tag the target with an annotated tag |
| Update branches | `develop` takes the tag, or the target when there is no tag; a hotfix also merges into open release branches |
| Worktree | Remove the topic's linked worktree if selected, or detach its HEAD if deleting only the local branch |
| Delete | Check out the landing branch and delete the local topic branch and its keys if selected |
| Push | One atomic push of the target, the update branches, the new tag and the remote delete |

`nobackmerge` makes `develop` take the branch itself, and `gitflow.release.finish.nodevelopmerge` skips `develop`. Merges into update branches always make a merge commit.

### Merge method

| Method | Git |
| --- | --- |
| Merge commit | `merge --no-ff` |
| Merge unless single commit | Fast-forward a branch with exactly one new commit, otherwise `--no-ff` |
| Fast-forward | `merge --ff` |
| Fast-forward only | `merge --ff-only`, refused when it can't |
| Squash | `merge --squash`, then one commit |

The default comes from the settings, first match wins:

1. `finish.squash`, `finish.merge = squash` or the type's `upstreamStrategy = squash`: Squash.
2. `finish.ff-only`: Fast-forward only.
3. `finish.no-ff`: Merge commit.
4. `finish.ff` set to true: Fast-forward.
5. Releases and hotfixes: Merge commit.
6. Other types: Merge unless single commit.

Rebase first starts ticked with `finish.rebase`, `finish.merge = rebase` or `upstreamStrategy = rebase`. It is refused while the branch is checked out in its own worktree.

### Options

- **Tag name** and **Tag message**: the tag prefix and the name, and `finish.message`, `finish.messagefile` or the tag name. `finish.notag` unticks the tag.
- **Sign the tag**: `finish.sign` with `finish.signingkey`, otherwise Git's `tag.gpgSign` decides.
- **Merge into `<base>`** and **Also merge into `<release>`**: one box per update branch.
- **Delete local branch `<branch>`** starts ticked unless `finish.keep` or `finish.keeplocal` is set.
- **Remove worktree at `<path>`** is available for a clean, idle linked worktree with no untracked files. It starts ticked when Git Flow created the worktree and local deletion is on by default. You can keep either the branch or the worktree, keep both, or remove both. Removing only the worktree keeps the branch and its recorded base. Removing a worktree also closes its tab.
- **Also delete `<remote>/<branch>`**: shown only for a published branch. It starts unticked, then remembers the last choice for the repository and branch type. No setting ticks it.
- **Push to `<remote>` afterwards**: `finish.push`.
- Under **More options**, the merge or squash message and the update message, with `finish.mergemessage` and `finish.updatemessage` templates, and **Skip commit hooks** from `finish.noverify`. An empty squash message commits Git's, which lists the squashed commits.

### What stops a finish

Finish checks both the worktree where the merge runs and the topic's own worktree. Commit or stash tracked changes and complete any merge, rebase, cherry-pick or revert in progress first. If another worktree holds an additional update branch, untick that update or free the branch. A tag with the chosen name must already point where Finish would put it.

The remote copies, as the dialog's fetch read them, decide the rest:

- The branch behind or diverged is refused, with **Pull** offered; a branch ahead gets a note.
- A target or update branch strictly behind gets a ticked **Fast-forward `<branch>`, then finish**.
- A diverged target or update branch is refused.

An already-merged topic can still finish under **Fast-forward only**. GitComet runs the selected tag, update and cleanup steps. Before deleting the topic or removing its worktree, GitComet checks that the destination still contains the topic or the recorded squash commit. If the destination was reset, GitComet keeps the topic and tells you which branches to check.

### The summary and Undo

After a finish, a toast lists the steps it ran. A finish that pushed nothing and removed no worktree offers **Undo** on the toast, and the palette offers **Undo Finish** while it applies.

Undo restores the branches the finish moved and recreates a deleted topic in one transaction, which also updates a checked-out branch's files. It restores the recreated branch's recorded base and managed-worktree setting. It deletes a tag only if the tag object still matches the one Git Flow created. Replacing the annotation or signature keeps the new tag safe. The topic stays in its own worktree if it is still checked out there. Otherwise GitComet checks it out here. Undo leaves hook effects in place.

Undo is withheld once a branch the finish moved has moved again, or once another Git Flow command ran in this worktree. If Undo stops partway through, fix the reported problem and choose **Undo Finish** again to finish restoring the repository. GitComet keeps the recovery record until that completes.

## Conflicts

A conflicting merge, rebase or squash pauses the command. Git's own operation stays in progress and the conflict tools work as for any merge. The action bar shows **FINISHING `<branch>`** with **Abort** and **Continue** instead of the plain merge banner, and Rebase Continue, Rebase Abort and Merge Abort act on the paused command. A merge, rebase or cherry-pick that is not the command's own, such as one started after the command paused at its push or failed a step, keeps Git's own controls beside the Git Flow ones.

- **Continue** commits the merge, continues the rebase or commits the squash, then runs the remaining steps. A step whose work is already done is skipped. When a hook or signing failure leaves a staged merge, fix the reported problem and choose **Continue** to commit it.
- For a squash conflict, resolve and stage the files, then use **Continue** to commit. A manual squash commit lacks a merge parent. If GitComet cannot verify the result, it keeps the topic branch. Review the destination, then use **Abort** on the clean destination to keep the manual commit and stop the flow.
- **Abort** checks that the active operation belongs to this flow, stops that operation, puts back every branch the command moved that is still where it left it, and deletes the tag it created. If the topic is checked out in another worktree, it stays there and the worktree handling the merge stays on the branch where it paused. Otherwise GitComet checks out the topic here. A conflict pauses the command before the push. If an abort stops part-way, choose **Abort** again to finish restoring the local changes.
- **Retry push** replaces Continue when every local step is done and only the push failed. It checks the local branch tips and tag object against the recorded results. A change to any of them stops the retry. Only the refs in the plan are published, even with `push.followTags` enabled. A push stopped for [unpushed submodule commits](appearance-and-push.md#unpushed-submodule-commits) pauses here too, and the prompt's answers retry it. Replacing remote commits requires a plan that warned you about that branch before you chose to proceed. If the connection dropped, check the remote before retrying or aborting. Abort only restores local changes.

Each worktree runs one Git Flow command at a time. GitComet saves progress in that worktree's Git directory. Discarding an unreadable record leaves the branches as they are and preserves other tools' state files.

## Update and integrate

**Update from `<parent>`**, in a topic branch's menus and as **Update From Parent** in the palette, brings in the parent's new commits by merge or rebase. This also works for long-lived topics such as `support/1.x`. The default is `gitflow.<type>.update.downstreamStrategy`, then the type's `downstreamStrategy`, then merge. Before rebasing a published branch, the dialog warns that its next push may require a force push.

**Integrate into `<parent>`**, on a base branch with a parent such as GitLab flow's `main` → `staging` → `production`, and **Integrate Into Parent** in the palette, merges the base branch into its parent with a merge commit. It tags the parent when given a name, updates every base branch under the parent that auto-updates, the integrated one included, lands back on the base branch and pushes when asked. It never deletes a branch.

Both run Finish's checks and pause, continue and abort the same way.

## Rename and delete

The ordinary **Rename branch** moves a branch's `gitflow.branch.<branch>.base` and `gitflow.worktree.<branch>.managed` keys to the new name, and **Delete branch** removes them.

## Hooks and filters

Start, Finish and Update run `pre-flow-<type>-<command>` and `post-flow-<type>-<command>` from `gitflow.path.hooks`, else `core.hooksPath`, else the hooks folder of the common Git directory. A missing or non-executable script is skipped.

- Arguments follow git-flow AVH: start and update get name, remote, branch and base; finish gets name, remote and branch.
- The environment follows git-flow-next: `BRANCH`, `BRANCH_NAME`, `BRANCH_TYPE`, `BASE_BRANCH`, `ORIGIN`, `VERSION`, and `EXIT_CODE` for post-hooks.
- A failing pre-hook stops the command before anything changes. A post-hook runs once the local steps are done, before the push, so a retried push doesn't run it again. If a step fails and the command ends without pausing, it runs with `EXIT_CODE=1`. Its own exit code is ignored. Abort runs no hooks.
- On Windows, scripts run through Git for Windows' `sh`.

Filters run when the dialog reads its facts, and each may replace one value:

- `filter-flow-<type>-start-version`: the version Start suggests.
- `filter-flow-release-finish-version`: the version a release's tag is named after.
- `filter-flow-<type>-finish-tag-message`: the tag message.

Empty output keeps the original. A failing filter stops the command. Closing a dialog cancels its filters. Stopping a running command cancels its hooks. Scripts use the Git command timeout for periods without progress.

Push, Checkout and Delete are plain Git actions in GitComet, so `publish`, `track` and `delete` hooks don't run.

## `.gitflow` and trust

`.gitflow` is a Git configuration file at the repository root, committed so a team shares one setup. **Repository Settings → Git Flow** compares your clone with the file in the selected checkout. Save or revert any edits before importing or exporting.

- **Use the team's settings** copies the file's keys into the clone and removes shared keys the file no longer has. The editor refreshes with the imported settings.
- **Save to .gitflow** writes the clone's shared keys to the file, for you to commit.

Only an allowlist of keys is copied: the branch structure, the per-command boolean options, `merge`, `mergemessage` and `updatemessage`.

The path-valued keys `gitflow.path.hooks`, `gitflow.worktreePath`, `*.messagefile` and `*.signingkey` need **Use paths from .gitflow** ticked. That box lists each path and warns that hooks are scripts from the repository. Ticking it sets `gitflow.shared.trustHooks` in the clone.

With `gitflow.shared.autoInit = true` in your Git configuration, a clone without Git Flow settings copies the file when it opens. Path-valued keys still need trust.

## Working alongside Sourcetree and the command-line tools

A repository set up by GitComet in the classic shape keeps both key sets, so `git flow` from git-flow AVH, git-flow-next and Sourcetree work on the same clone. Start records the same base key AVH reads.

GitComet can continue a finish paused by git-flow-next or git-flow AVH. **Continue** reads git-flow-next's `gitflow/state/merge.json` or AVH's `.gitflow/MERGE_BASE` in the worktree's Git directory. It checks the recorded parent and the active Git operation, uses the saved progress, and removes only the state file it takes over.

This recovery stays local even if `finish.push` is enabled. Review the result and push separately if you want to publish it. The remote topic branch stays in place.

Abort gives up such a finish without moving branches. GitComet keeps its own record and never writes `merge.json`, so the command-line tools don't apply their defaults to a GitComet finish.

Only a state file marks a paused finish. A plain conflicting merge of `feature/x` into `develop` is an ordinary merge.

## Differences from the other tools

`scripts/dev/compare_git_flow.py` runs the same scenarios with git-flow AVH 1.12.3, git-flow-next and GitComet's engine and lists every difference in branches, tags and history shape. GitComet's histories match git-flow AVH's, which Sourcetree runs, except where this list says.

- **Merge method.** GitComet keeps AVH's defaults: a merge commit unless a feature has one commit, and merge commits for releases and hotfixes. git-flow-next fast-forwards when it can. The preview shows the outcome.
- **What `develop` takes.** After a release or hotfix, `develop` takes the tag, as in AVH, so `git describe` works there. git-flow-next merges `main` into `develop`.
- **Hotfix and an open release.** A hotfix also merges into each open release branch, so the release doesn't lose the fix. AVH 1.12.3 and git-flow-next skip it.
- **Merge messages name the destination.** Git leaves out "into main" for `main` and `master`; GitComet always writes it.
- **Squash message.** Git's list of the squashed commits, as in AVH. git-flow-next writes "Squashed commit of branch '`<branch>`'".
- **Tag message.** Without a tag-message filter, AVH appends the tag name to the message. GitComet keeps the message as typed.
- **Remote branch deletion** only when you tick it; see [Options](#options). AVH and git-flow-next delete it by default.
- GitComet [fetches before previewing the plan](#every-commands-shape) and sends the selected changes in one push.
- **No Force delete.** GitComet deletes a squashed branch itself after its own squash succeeded.
- **Undo finish** has no counterpart in the other tools.
- **Hooks** for publish, track and delete don't run; see [Hooks and filters](#hooks-and-filters).
- **Paths from `.gitflow`** need your trust; see [`.gitflow` and trust](#gitflow-and-trust).
