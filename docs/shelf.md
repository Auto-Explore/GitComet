# Shelf

The shelf sets changes aside as plain patches, apart from `git stash`. An
entry keeps the files you choose, staged, unstaged or untracked, with a name,
the branch you were on and the commit it was made from. Unshelving applies
the patches back, all of them or only the files you pick.

Use the shelf when a stash is too coarse: to park a few files while you
commit the rest, to keep an experiment around without a commit, or to move a
change to another branch.

## Shelving

Open **Shelve Changes** from the command palette, the **Stashes** section's
menu or, once it shows, the **Shelf** section's menu. The dialog lists every changed file,
all checked. Name the entry, uncheck what should stay, and press **Shelve**.

- **Keep local changes** shelves copies and leaves the working folder alone.
  Without it, the shelved files go back to `HEAD`: modified and deleted files
  are restored, added and untracked files are removed, and a rename's new
  path is removed while its old path comes back.
- The index changes with the working folder: a shelved file is neither staged
  nor changed afterwards. Files you left unchecked keep their staged and
  unstaged parts.

Shelving refuses to start, and says why, when:

- the repository has no commit yet;
- a merge, rebase, cherry-pick or revert is in progress;
- a checked file has conflicts;
- a checked file goes through a clean or smudge filter, such as Git LFS or
  git-crypt, whose patch would hold the filtered content;
- a checked file has staged lines that were changed again afterwards. The
  shelf saves the version in the folder, so the staged one would be lost.
  Commit or unstage it first, or use **Keep local changes**, which takes
  nothing away;
- a checked file is staged for deletion but still in the folder, or a checked
  rename's old name is in use again;
- `HEAD` moved after the dialog opened.

Each patch is written and read back before any file is touched. If writing
fails, the working folder is left as it was.

## The Shelf section

The sidebar's **Shelf** section appears once something is on the shelf. It
lists entries newest first, with the branch they came from, the number of
files and their age. Click an entry to open it.
Right-click it for **Unshelve**, **Unshelve and keep entry** and **Delete**.
The section can be moved and hidden like the others, and it follows the
branch search.

The entry dialog shows each file's patch. Uncheck files to unshelve only the
rest; the whole entry stays on the shelf after a partial unshelve. **Keep
entry on the shelf** leaves it in place after a full unshelve too, so it can
be applied again.

## Unshelving

Unshelving applies the patches with `git apply`. When a plain apply fails,
because the files changed since, it falls back to a three-way apply using the
file versions each patch records. Files that still conflict are left with
conflict markers, as after a merge, and the entry stays on the shelf: resolve
them in the usual way and delete the entry when you are done.

An entry is removed only after every file applied cleanly and **Keep entry**
was off.

## Where entries live

Entries are kept inside the repository's Git folder, in a `-shelf` folder
named after the app, one folder per entry. Linked worktrees share their main
repository's shelf, so an entry shelved in one worktree can be unshelved in
another. Each entry holds a small description file, a file list and one
`.patch` file per file, which `git apply` can also read by hand.

A bare repository has no working folder, so it has no Shelf section and
Shelve Changes is unavailable there.

The shelf is not shared through a remote: pushing, pulling and cloning leave
it behind.
