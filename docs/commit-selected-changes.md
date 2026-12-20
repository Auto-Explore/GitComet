# Commit selected changes

Commit exactly the files, hunks or lines you tick, in one step. Anything else
you had staged stays staged. GitComet never writes to the working folder
while it does this.

## Switch modes

The commit form has a switch above the message:

- **Staged changes** commits the staging area as it is. This is the default.
- **Selected changes** commits only what you tick in a checklist.

The choice is saved and applies to every repository and window.

In Selected mode the commit button reads **Commit Selected…**,
**Amend with Selected…** or, with push, **Commit Selected & Push…**. Click it
to open **Commit selected changes**. You can also open it from the command
palette (**Commit Selected Changes…**) or by right-clicking files in the
changes panel and choosing **Commit selected changes…**. Those two work in
either mode.

## Pick the changes

The dialog is the same checklist as
[Create stash](appearance-and-push.md#stash-selected-changes). It starts with
the commit message from the form, and every staged change is already ticked,
so committing at once gives the same commit as Staged mode would.

- Tick a file to commit its current content from the working folder. A
  deleted file is committed as a removal. A renamed file takes its old path
  with it.
- Untracked files are listed and can be ticked. They are committed whole.
- Click a tracked text file to pick hunks or single lines in its diff. Its
  checkbox then shows a partial state, and the row says how many lines you
  picked.
- Files handled by Git LFS or another filter are added through Git, so the
  filter runs. Like stashing, they can only be ticked as whole files.
- Submodule pointer changes are not listed. Commit them in Staged mode.

If files change while the dialog is open, GitComet flags the affected files,
as it does for a stash. If anything you ticked changed before the commit
starts, nothing is committed and GitComet says
"Files changed. Review your selection."

## What happens

**Commit** records the ticked changes on top of the current commit.
**Amend** adds them to the last commit. Hooks, signing, the skip-hooks
choice and **Push after commit** work as in Staged mode. Hooks see only the
ticked changes.

After the commit, each ticked path's entry in the staging area becomes the
committed version, read back from the new commit so changes a hook made are
kept. Other staged entries are left alone.

For a file where you picked only some lines, the lines you left out are still
in the working folder. They show as unstaged changes afterwards, so nothing
is lost.

If the commit was created but the staging area could not be updated,
GitComet says "Commit created. The staging area could not be updated.
Refresh." It never runs the commit a second time.

## When it is off

Bare repositories have no working folder, so the commit form is off there in
both modes. During a merge, rebase, cherry-pick or revert, and while any file is
conflicted, the commit form uses Staged mode and says why. The switch, the
palette command and the menu item are disabled with the same reason until the
operation is finished.

A linked worktree open in its own tab works like any other repository: the
commit goes to its branch and only its own staging area is updated.

Another Git process holding the staging area lock makes the commit stop
before it starts. Try again once that process is done.
