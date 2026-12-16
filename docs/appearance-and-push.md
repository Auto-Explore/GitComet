# Appearance and push options

In **Settings → Appearance**, choose **Compact**, **Comfortable** or **Spacious**
density. Comfortable is the default. Each step adds space around controls and
increases button, menu and list-row targets for pointer and trackpad use;
Spacious continues the same step further again. Density changes spacing only —
font sizes are a separate setting. Staging actions and the commit composer keep
their existing positions.

Font sizes are saved separately and apply immediately across open windows:

| Setting | Default | Range | Applies to |
| --- | --- | --- | --- |
| UI Font size | 14 px | 10–24 px | Interface text, preserving heading and label proportions |
| Editor Font size | 14 px | 8–32 px | File editors, diffs, merge resolution and terminal text |
| Markdown preview size | 16 px | 10–32 px | Rendered Markdown, preserving heading proportions |

Use the minus/plus buttons or type a whole-number value. Reset affects only that
font size. UI scale remains a separate multiplier for the whole window.

UI scale is per window. **Default UI scale** in Settings → General is the scale
new windows open at. In a main window, zoom it on its own with Ctrl/Cmd +, - and
0, Ctrl/Cmd + scroll, or the zoom button in its status bar; Ctrl/Cmd 0 or the
menu's **Reset Zoom** returns it to the default. Extension pop-outs follow their
main window's zoom. A window's own zoom lasts until it closes; only the default
is saved.

Window title bars are the one exception to all three. A title bar shares its row
with the operating system's own window controls, which do not resize, so the
bar, its buttons and the repository tabs hold a single size at every density,
font size and UI scale. This applies to the Settings window's header too, and on
macOS the traffic lights are centred on that same fixed bar. The window frame's
resize border is not part of this and still follows the UI scale.


## Font fallbacks

GitComet can display several scripts in the same name, commit message, or line
of code. It tries the selected UI or editor font first, then your fallback fonts
in order, then the bundled Plex Sans Arabic, Plex Math, and Noto Sans CJK
faces, followed by the operating system's fallback fonts.

Open **Settings → Appearance → Typography → Fallback fonts** to search and add
fonts, move a font up or down, or remove it. Changes apply in open windows and
are saved across restarts. An unavailable font stays in the list and is used
again when you install it.

Chinese, Japanese, and Korean names work offline. For characters shared
across languages, GitComet picks the bundled regional face for the first
Chinese, Japanese, or Korean language in your system preferences. It uses
Simplified Chinese when none is set. To choose another form, move the
**Noto Sans CJK** family with your preferred regional suffix to the top of
your fallback list. Choose **JP** for Japan, **KR** for Korea, **SC** for
Simplified Chinese, **TC** for Taiwan, or **HK** for Hong Kong.

Use **Install fonts** to find additional Noto families. Restart GitComet after
installing a font. [Noto font downloads](https://fonts.google.com/noto)

- **Linux** can install fonts with its font manager or package manager.
- **Windows** can install downloaded fonts or supplemental language fonts in
  **Settings → Personalization → Fonts**.
  [Microsoft font installation guide](https://support.microsoft.com/en-us/windows/experience/personalization/manage-fonts-in-windows)
- **macOS** can install or download fonts with **Font Book**.
  [Apple font installation guide](https://support.apple.com/guide/font-book/fntbk1000/mac)

## Comment style

**Settings → Diff → Render comments as italic** draws code comments, documentation
comments included, in italics wherever GitComet highlights code. Comments are
upright by default. Both styles use regular weight, like the rest of the code.
The diff viewer and merge tool cog menus and the command palette's
**Toggle Italic Comments** all change the same setting.
Changes apply immediately across open windows and are saved across restarts.

## Git log graph

**Settings → Git Log → Show graph gradient** controls the lane-colored fade beside
the graph. It is on by default. Changes apply immediately across open windows
and are saved across restarts. Turning it off keeps the graph, commit color
borders, branch colors, and history mode intact.

When on, the gradient follows each window's effective theme. Theme authors can
adjust or disable it with [`graph_fade_opacity`](themes.md#graph-gradient).

GitComet picks a lane colour from the branch name. Switching worktrees can
move a branch to the leftmost lane without changing its colour. Local and
remote branches of the same name share a colour.

When several branches point to one commit, each badge keeps its branch’s
colour. The commit dot keeps the same colour whichever worktree is active.
A detached worktree gets its badge and changes row colour from the checked-out
commit ID. Colours can repeat when the palette fills up. Highlighting a
commit still follows its lane even when another lane has the same colour.

A worktree row in the sidebar is one line, named by the branch it has checked
out. Its folder follows the name only when the folder is not named after that
branch. The dot before the name is the branch's lane colour, the same colour
as its lane in the log; the current worktree has a check in that colour
instead, a detached one the commit icon and a missing one a warning. The check
and the top bar's worktree and branch icons share that colour, and fade with
the current worktree’s lane when you highlight another lane. The row ends with
its status: **detached** or **folder missing** when that applies, the number
of uncommitted changes, the branch's arrows and how long ago the worktree was
last used.

### Rows in a narrow sidebar

Every row of the Branches tab stays one line at any sidebar width. When a row
is short of room its parts give way in a fixed order, and what ends the row
keeps its width and its place, so the ends of a section's rows line up.

| Row | Shortens first, in order | Gives way once the name is at its shortest | Always stays |
| --- | --- | --- | --- |
| Worktree | The folder, then the name | Detached or missing, the changes, the arrows | The time |
| Branch | The name, down to about ten letters | The worktree badge, then the arrows | |
| Stash | The branch it was made on, then the title | | The age |
| Submodule | The branch, then the folder, then the name | The status | The SHA |
| Tag | The name | | The age |

A part that gives way shortens with an ellipsis, and is left out once only a
few letters of it would fit. Branch, tag and worktree names are cut in the
middle, since branches often share their first words and differ at the end:
`feat/keyboard-navigation-for-collapsed-sidebar-sections` becomes
`feat/keyboard-na…ebar-sections`. A cut name keeps at least three letters at
each end; with less room than that it is cut at the end instead, so its start
stays readable. Hover a row to read all of it.

A name is not cut below that while the row still shows status. In a sidebar
too narrow for both, the status in the third column gives way instead, a step
at a time:

- A branch's worktree badge folds to its icon. The icon opens the same menu,
  and its tooltip names the folder.
- A worktree's **detached** or **folder missing** goes first, since the row's
  icon says the same. Then its changes fold to one total, such as ✎ 5 for one
  modified, three added and one deleted file. Then its arrows go, then the
  total.
- A submodule's status, such as **Head mismatch**, is left out; the colours of
  its icon and its SHA still show it.

The time or the SHA at the end of a row always stays.

A selected branch icon uses its lane colour. The rows keep the theme’s usual
selection colour. Other unselected branch rows keep their grey icons.

The active repository tab’s initials match the current worktree icon.
Inactive tabs show a faded version of their own worktree colour.

Commits on no remote branch have dashed lanes and hollow dots. Commits on a
remote branch have solid dots.

### Push and pull counts on branch pills

A local branch shows an arrow and a count when it has commits to push or pull,
on its pill in the log and on its sidebar row. Hover either to read the same
state in words. Counts above 99 show as 99+.

| Branch state | Shows |
| --- | --- |
| Ahead of its upstream | Green ↑ and the commits to push |
| Behind its upstream | Orange ↓ and the commits to pull |
| Diverged from its upstream | Both arrows and counts |
| No upstream, with commits on no remote branch | Grey ↑ and those commits |
| Upstream branch deleted on the remote | A faint crossed-out cloud |
| In sync, or nothing to push | The computer or cloud icon |

A repository with no remote shows no counts. A local branch on the same commit
as a remote branch of the same name shows as in sync. A worktree row in the
sidebar shows its branch's arrows too.

In the sidebar, a branch with no upstream whose commits are all on a remote
shows a struck-through cloud where the ↑ would be.

## History context menu

Right-click anywhere on a history row, including its branch and tag badges, to
open the same menu. It includes commit actions and named groups for each local
branch, remote branch and tag on that commit. Expand a group to act on that ref;
only one group opens at a time. Sidebar ref menus remain specific to their ref.

Use Up/Down to navigate, Right to expand, Left to collapse, Enter/Space to
activate and Escape to close and return focus.

## Folding sidebar sections

Each section of the Branches tab folds: Worktrees, Local Branches, Remote
Branches, Submodules, git-annex, Stashes, Tags and the sections extensions
add. Click a section's header to fold it down to that one row, and again to
unfold it. The chevron before the title points right when the section is
folded and down when it is open.

After the title the header shows how many items the section holds, such as
**Worktrees 5** or **Tags 212**, once its list is loaded. Branch folders are
not counted, only branches. A section in which an extension hides rows shows
no count.

A header stuck to the top or bottom of the list, away from its rows, scrolls
to its section when clicked instead of folding it.

Folded sections are remembered per repository, and shared by its worktrees as
folded branch folders are. A folded Submodules, Stashes or Tags section does
not load its list until it is unfolded. Search looks inside folded sections
too, and loads their lists while it does. The minimized sidebar's section
popovers show a section's rows whether or not it is folded. The locate
buttons unfold the section that holds the item they scroll to.

## Hiding sidebar sections

While the pointer is on a section's header, a **⋮** button shows at the
header's right end. It opens the section's menu, the one a right-click on the
header opens, and it stays while that menu is open. The title and the count do
not move.

The last entry of every section menu hides the section: **Hide Worktrees**,
**Hide Tags** and so on. A section an extension adds has the same entry. A
hidden section is gone from the Branches tab of every repository and every
window: it has no header and no rows, the minimized sidebar has no icon for
it, search does not look in it, and its list is not loaded. Branch rows still
show their worktree badges when Worktrees is hidden, and pinned branches stay
when Local Branches or Remote Branches is hidden.

**Settings → Sidebar** lists the sections with a switch each. Turn a switch on
to show its section again, or off to hide it. When every section is hidden,
the sidebar says so and offers a button that opens that page.

## Stashes, submodules and tags in the sidebar

Stash and submodule rows are one line, as worktree rows are. After its name a
stash shows the branch it was made on, and its age ends the row. A submodule
shows its folder and its branch after its name. Its status, when it has one to
flag, and the short SHA of its checked-out commit end the row; the SHA is in
the warning colour when it differs from the recorded one. Hover a row for the
rest, such as a stash's base commit or a submodule's recorded commit and URL.

While the pointer is on a worktree, stash, submodule or tag row, an actions
button takes the place of the time, or of a submodule's SHA, at the row's end.
It opens the menu that a right-click on the row opens, and it stays while that
menu or the row's details are open. Nothing else in the row moves.

Right-click the **Stashes** header to stash changes, apply, pop or drop a
stash, or reload the list. Right-click a stash to apply, pop, branch from,
compare, copy or drop it. **Create branch from stash…** runs `git stash
branch`: the branch starts at the commit the stash was made on and is checked
out with the stash applied, and the stash is dropped once it applies cleanly.

Right-click the **Tags** header to tag HEAD, fetch tags from a remote or prune
local tags. Fetching tags never moves a local tag that differs from the
remote's.

Selecting a stash shows **Stash details**, with a **Stash** pill whose menu
holds the stash's actions.

## Rows that extensions add

Rows an extension adds to the sidebar are one line, like the built-in rows:
an icon, a name, then the row's detail as a note after a "·", such as
**Stopped · Claude Code · ~/git/app**. Short of room, the note is cut with an
ellipsis, then left out, before the name loses a letter.

Marks and buttons the extension puts after the name, such as a pull request
number, stay whole at the right, and go once the name is at its shortest. A
time in the row ends it in the short form other rows use, such as **5m**.
While the pointer is on a row that has a menu, a **⋮** button takes the place
of the time, or shows at the row's end if it has none.

What an extension adds to a built-in row follows the same rules. Its note
comes right after the row's name, such as **feature · merged · folder**: the
row's own notes after it give way first, then the note, before the name is
cut. Its marks come after the row's own status and go before it. On a branch
row they sit after the push and pull counts and before the worktree badge.

## Item details in the sidebar

Click a worktree, branch, stash, submodule or tag row to open its details
under it. The click still selects the row and shows its commit or worktree in
the history, as before. Click the row again to fold the details. A click in
the details selects the row again and folds nothing. A double-click still runs
the row's action, such as checking out a branch or applying a stash.

Details open one by one and stay open until you fold them, so several can be
open at once and opening one never moves another row you are pointing at.
While the pointer is on a row that has details, an arrow shows at its left: it
points right when the details are closed and down when they are open.

Each detail is one line. A long path or branch name is cut with an ellipsis
when the sidebar is narrow; dates, states and button labels always show whole.

| Row | Details |
| --- | --- |
| Worktree | **Folder missing** when it is gone, its folder with a copy button, its branch's upstream with ↑ and ↓ counts, its uncommitted changes by kind, and **Open in new tab**, or **Remove worktree…** for a missing folder |
| Local branch | Its upstream with ↑ and ↓ counts, the worktree it is checked out in, and **Checkout** or **Open worktree** |
| Remote branch | Its remote, the current branch it is the upstream of, and **Checkout…** |
| Stash | Its `stash@{n}` and commit with a copy button, the full date, the branch it was made on, and **Apply** and **Pop** |
| Submodule | Its state, its recorded commit with a copy button, the commit and branch it has checked out, and whichever of **Open**, **Load** and **Use recorded** apply |
| Tag | Its commit with a copy button, and the full date |

The buttons run the same commands as the row's menu entries, which their
tooltips name; **Use recorded** is **Check out recorded commit**. Hover a short
state such as **Folder missing** or **Checked out ≠ recorded** to read what it
means.

- The full date follows the date format and timezone in Settings.
- Details hold no commit message or author: the commit details pane shows
  those for the selected row.
- A search shows the details of open rows it matches. A folded section hides
  them until it opens.
- Details stay open per window and repository while the app runs. A pinned
  branch opens apart from its copy in the tree.
- The minimized sidebar's section popovers open no details, and neither does
  a row held at the top or bottom edge of the list.

## Push with tags

The Push dropdown has two additional actions:

- **Push with annotated tags** pushes the current branch and missing annotated
  tags reachable from it (`--follow-tags`). Lightweight tags are excluded.
- **Push with all tags** pushes the current branch and all local tags, including
  lightweight tags and tags outside that branch (`--tags`).

Both show a background preview of new tags for the selected destination.
Up-to-date tags are excluded from the count; conflicting tags are listed
separately. Hover for tag names or choose **View tags to push…** to search the
full list. Multiple push URLs are checked and tag names are counted once.

Previews use a cancellable Git dry run without hooks, signing or authentication
dialogs. If a preview needs credentials or cannot reach the remote, it shows
**Preview unavailable** and you can still push. The real push uses normal
authentication, hooks and signing, and keeps the chosen tag option when setting
an upstream or retrying authentication. The option applies to that push only.

The remote can change after a preview. Conflicting tags are not force-updated.

## Skip Git hooks

Open the commit button's options menu and turn on **Skip Git hooks** (`H`) to
commit with `--no-verify`. Git then skips the repository's `pre-commit` and
`commit-msg` hooks; other hooks, such as `prepare-commit-msg` and
`post-commit`, still run. With **Push after commit** on, that push also skips
the `pre-push` hook. While the option is on, the commit button says so, for
example **Commit without Hooks** or **Amend without Hooks and Push Safely**.

The option stays on for later commits until you turn it off. It belongs to the
window and is never saved, so a new window always runs hooks. Pushes from the
toolbar's Push menu always run hooks.

Git LFS uploads objects from its own `pre-push` hook. When a push after commit
skips a `pre-push` hook Git would run, and the commits it publishes contain LFS
pointers, GitComet first runs `git lfs push <remote> <commit>` itself, as that
hook would. It checks the commits rather than the LFS settings or
`.gitattributes`, so a global `git lfs install` alone never triggers it, and it
reads pointers as git-lfs does, CRLF line endings included. Commits the
remote's default branch already has, such as a merged `main`, are not checked
again. Missing content stops the push. The Git push publishes that captured
commit, even if the branch moved during the upload. Upstream tracking is
configured after a successful push and follows `branch.autoSetupRebase`, as
`git push --set-upstream` does. If it cannot be saved, the push still succeeds,
and its summary and output say so. On an adjusted git-annex branch, git-annex
performs the push and the hooks run as usual.
