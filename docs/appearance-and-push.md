# Appearance and push options

In **Global Settings → Appearance**, choose **Compact**, **Comfortable** or **Spacious**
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

UI scale is per window. **Default UI scale** in Global Settings → General is the scale
new windows open at. In a main window, zoom it on its own with Ctrl/Cmd +, - and
0, Ctrl/Cmd + scroll, or the zoom button in its status bar; Ctrl/Cmd 0 or the
menu's **Reset Zoom** returns it to the default. The external diff window and
extension pop-outs follow their main window's zoom. A window's own zoom lasts
until it closes; only the default is saved.

Window title bars are the one exception to all three. A title bar shares its row
with the operating system's own window controls, which do not resize, so the
bar, its buttons and the repository tabs hold a single size at every density,
font size and UI scale. The Global Settings window, the external diff window and
extension pop-outs have the same fixed bar, and on macOS the traffic lights are
centred on it. The window frame's resize border is not part of this and still
follows the UI scale.

## Repository tabs

**Global Settings → Appearance → Interface → Group worktree tabs** is on by
default. Each window groups its open worktrees by repository. A single
checkout keeps its usual tab, even if it is a linked worktree. Separate
clones stay separate.

Submodule tabs use a hexagon with the submodule’s initials. The same badge
appears in Home, the repository picker and Workspaces, even if the
parent checkout is closed. Smaller icons in the sidebar, file lists,
diffs and menus use the hexagon without letters. GitComet checks Git’s index
to tell a submodule from an unrelated repository inside another folder.

On Home, long submodule paths show the parent folders at the end so
you can tell checkouts with the same name apart. Hover over the path to
see the full checkout location.

With grouping on, submodule tabs follow their parent worktree in the
same window. If GitComet has already listed the checkout in **Submodules**,
the tab opens in place. Otherwise it moves beside the parent as soon as
Git confirms the link, even when you open the child first or restore a
workspace. A nested submodule follows its nearest open parent. A single
worktree with submodules still has no group header.

When you select a worktree or one of its submodules, a single outline
surrounds the worktree and all its visible submodules. The active
checkout’s name appears in bold. You can still select or close each tab
separately. In flat mode, only the active tab gets the outline.

The active hexagon matches the checked-out commit in the submodule’s Git log.
If that commit is outside the loaded log, the hexagon uses the submodule’s
worktree color. The initials switch to a contrasting color when needed.
Other hexagons in the selected group use a softer shade of their parent
worktree’s color. On restore, GitComet uses the known open branches
until a worktree loads the full list of checkouts.

Hover over a submodule tab to see its checkout path and any known branch
or detached HEAD details.

The group header uses the repository name by default. Each worktree tab shows its
current branch, or the folder name when HEAD is detached or the branch
is unknown. Hover over a tab to see the checkout path. If you switch
branches outside GitComet, an inactive tab can keep its previous label
until you select it, just like its worktree row in the sidebar.

To name a group in one workspace, right-click the header or press Shift+F10
and choose **Rename group…**. This opens the name field in **Global Settings
→ Workspaces → Tab groups**. Enter a name and press Enter or click **Save**.
Choose **Reset** to follow the [repository name](repository-settings.md) again.

The name stays with the workspace when you close tabs or switch to flat
tabs. You can still edit it in Workspaces. The header appears again when
you open two or more worktrees together with grouping enabled.

Click the header to collapse the group. The header and **Workspaces → Tab
groups** count all tabs in the group, including attached submodules.
If a submodule is active, its worktree and any open parents stay visible
beside it. Switching to another worktree in the group brings that tab
into view. Click the header again
to show all the tabs. With the header focused, Enter or Space also toggles
the group. Each window remembers its collapsed groups until the group
breaks up or the window closes.

Drag a header to move the whole group. Drag a worktree tab to rearrange
it among its siblings. Dragging a parent moves its submodules with it.
You can rearrange submodules that share a parent. A standalone tab can
move between groups.

To close a group, open the header menu with a right-click or Shift+F10
and choose **Close group**. Middle-clicking the header opens the same
confirmation. Check the names and paths, including hidden submodules.
Long submodule paths show the end of the path so you can compare their
parent folders. Hover over a shortened path to see it in full.
Scroll through a long list with the scrollbar, the mouse wheel or Page Up
and Page Down. Cancel or press Escape to keep the tabs open.

GitComet checks for running terminal commands, Git operations and
extension warnings before closing the tabs. The worktrees and local
changes stay on disk. Closing or moving a single tab leaves its
submodules open in the original window. Reopening their parent in that
window brings them back together.

Turn the switch off to return to a flat strip in every window. Submodules
keep their hexagons and you can drag any tab freely. Grouping leaves
the saved tab order intact. If you drag tabs to rearrange them, the
new order becomes the saved order.

## Font fallbacks

GitComet can display several scripts in the same name, commit message, or line
of code. It tries the selected UI or editor font first, then your fallback fonts
in order, then the bundled Plex Sans Arabic, Plex Math, and Noto Sans CJK
faces, followed by the operating system's fallback fonts.

Open **Global Settings → Appearance → Typography → Fallback fonts** to search and add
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

**Global Settings → Diff → Render comments as italic** draws code comments, documentation
comments included, in italics wherever GitComet highlights code. Comments are
upright by default. Both styles use regular weight, like the rest of the code.
The diff viewer and merge tool cog menus and the command palette's
**Toggle Italic Comments** all change the same setting.
Changes apply immediately across open windows and are saved across restarts.

## Git log graph

**Global Settings → Git Log → Show graph gradient** controls the lane-colored fade beside
the graph. It is on by default. Changes apply immediately across open windows
and are saved across restarts. Turning it off keeps the graph, commit color
borders, branch colors, and history mode intact.

When on, the gradient follows each window's effective theme. Theme authors can
adjust or disable it with [`graph_fade_opacity`](themes.md#graph-gradient).

GitComet gives checked-out branches and detached worktrees first choice of
lane colours. It spreads their colours across the palette so you can tell
them apart even in a repository with hundreds of branches. Switching
between worktrees can move a branch to the leftmost lane without changing
its colour. Local and remote branches of the same name share a colour.

When several branches point to one commit, each branch badge in the log
keeps its own colour. The commit dot keeps the same colour whichever
worktree is active. Selecting any of those branches in the sidebar gives
its icon the colour of that dot.
A detached worktree uses the checked-out commit ID in place of a branch
name. Colours can repeat when the palette fills up. Highlighting a
commit still follows its lane even when another lane has the same colour.

With **Settings → Git Log → Highlight selected commit lane** enabled,
selecting a merge also highlights each direct parent and the line to it.
Lines from other merges into the same parent stay dim. Selecting an
ordinary commit highlights only its own lane.

The sidebar names each worktree after its checked-out branch. The worktree
icon and the badge beside its local branch match the lane colour in the
log. Both fade when you highlight another lane. The top bar’s worktree
and branch icons follow the current worktree’s lane.

Inactive branch and tag icons stay grey. When you select a row, its icon
and the arrow that replaces it on hover or keyboard focus match the commit
colour in the log. The current local branch keeps its accent colour on both
the check mark and the arrow. Stash icons and the Upstream badge keep their
lane colours and fade with the log.

The same stripe that marks HEAD in the log runs down the left edge of
the current worktree and its expanded details. It stays visible when
you select another row. The current worktree’s arrow keeps the icon’s
colour on hover and keyboard focus. While GitComet removes a worktree,
a spinner takes the place of its icon and arrow.

The folder name follows the branch name unless it repeats it. A detached
worktree uses the folder as its name and shows **· detached**. A missing
worktree shows **· folder missing**. The row ends with uncommitted changes,
push and pull arrows and the time since the worktree was last used. Open the
worktree's details to move these below its name. Hover **Last activity** to
see the full date and time.

When you open a linked worktree in a new tab, the Git log takes keyboard
focus and scrolls to the worktree’s uncommitted changes. For a clean
worktree it shows the checked-out commit. Lane highlighting follows the
same selection. If the checked-out commit is hidden, GitComet can clear
the branch focus or author filter or widen the history view. If the
commit is already visible, the filters stay in place. Scrolling by hand
or selecting another row cancels a jump while Git is still loading.

### Rows in a narrow sidebar

Items in the Branches tab stay on one line. As you narrow the sidebar,
folder and branch notes shorten and then disappear. State labels disappear
as a whole before the name shortens. The commit icon still marks a detached
worktree and a warning triangle marks a missing folder or a submodule problem.
The current worktree keeps its worktree icon even with a detached HEAD.
Hover it to see the full state.

| Row | What gives way first, in order | What happens in less space |
| --- | --- | --- |
| Worktree with details closed | Folder, state label, name | The change counts combine into a total. The arrows disappear next, then the total. |
| Branch | Name | The worktree badge shrinks to its icon, which keeps its menu and folder tooltip. The icon disappears before the arrows. |
| Stash | Branch, title | The age stays at the right. |
| Submodule | Branch, parent folder, state label, name | The short SHA stays at the right. |
| Tag | Name | The age or date stays at the right. |

Branch, tag and worktree names shorten in the middle when at least three
letters fit on each side of the ellipsis. For example,
`feat/keyboard-navigation-for-collapsed-sidebar-sections` becomes
`feat/keyboard-na…ebar-sections`. With less space, the ellipsis moves to the
end. Hover the row to read the full name.

A branch icon marks a local branch and a cloud marks a remote branch.
The sidebar heading, section headers, pinned items and list share one
background. In the built-in themes, the tabs sit on a darker strip and
the active tab has an outline. The selected row and its open details
share the Git log's selection background.

The active repository tab’s initials match the current worktree icon.
The other tabs in its group show a faded version of each worktree’s
lane colour, even before you visit those tabs. Inactive tabs outside
the group stay grey. In flat mode, all inactive tabs stay grey.

Commits on no remote branch have dashed lanes and hollow dots. Commits on a
remote branch have solid dots.

### Push and pull counts on branch pills

A local branch shows an arrow and a count when it has commits to push or pull,
on its pill in the log and on its sidebar row. Hover either to read the same
state in words. Log pills show counts above 99 as 99+. The sidebar shows
the full number.

| Branch state | Log pill |
| --- | --- |
| Ahead of its upstream | Green ↑ and the commits to push |
| Behind its upstream | Orange ↓ and the commits to pull |
| Diverged from its upstream | Both arrows and counts |
| No upstream, with commits on no remote branch | Grey ↑ and those commits |
| Upstream branch deleted on the remote | A faint crossed-out cloud |
| In sync, or nothing to push | The computer or cloud icon |

A repository with no remote shows no counts. A local branch on the same commit
as a remote branch of the same name shows as in sync.

In the sidebar, branch rows and collapsed worktrees show grey arrows and
counts. Expand a worktree to see **green ↑** for commits to push and
**orange ↓** for commits to pull. Beside **No upstream**, the green ↑ counts
commits that are on no remote branch.

When a branch has no upstream and all its commits are on remote branches,
the sidebar shows a struck-through cloud in place of ↑.

### Badges in Commit details

The Commit details panel uses neutral badges for branches, tags and stashes
on the displayed commit. A remote branch appears once if it points to that
commit, even if several local branches track it. Use the sidebar or the
toolbar to check upstream status.

The card shows up to four refs at first. Select **+N** to see the rest.
Long lists scroll inside the card. Select **Show less** to return to the
first four refs. The arrow on a branch or stash badge opens its actions.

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
unfold it. The chevron after the title and item count points right when
the section is folded and down when it is open.

The count appears once the list loads. For example, **Local Branches 5**
counts the five branches, excluding their folders. A section in which an
extension hides rows shows no count.

Clicking a folded header opens the section and scrolls to its rows in one
step, even when the header is stuck to the top or bottom of the list. If the
section is already open, clicking its stuck header scrolls to its rows and
leaves it open.

Opening or folding a section or branch folder updates all linked worktrees,
including those in other windows. GitComet remembers the layout when you
reopen the repository. The sidebar requests the Submodules, Stashes and
Tags lists when you unfold those sections or search across them. Search
looks inside folded sections too. Within results, click a header or
press Space to fold it temporarily. Changing the query or stepping through
matches reopens the results. Clearing the search restores saved folds.
The menu commands to expand or collapse all folders still update the
repository's saved layout.

On the **Branches** tab, the locate button beside Search selects the current
worktree, even with a detached HEAD. It clears the search, unfolds Worktrees
and moves keyboard focus to that row. The log shows the worktree’s changes
or, for a clean worktree, its HEAD commit.

The minimized sidebar's section popovers show the rows of folded sections.
The locate buttons unfold the section that holds the item they scroll to.

## Hiding sidebar sections

While the pointer is on a section's header, a **⋮** button shows at the
header's right end. It opens the section's menu, the one a right-click on the
header opens, and it stays while that menu is open. The title and the count do
not move.

The last entry of each section menu, such as **Hide Worktrees** or **Hide
Tags**, hides that section in every repository and window. This also works for
sections added by extensions. Hiding a section removes its header, rows and
minimized sidebar icon and excludes it from sidebar search.

The sidebar stops requesting a hidden section’s list. Other views can still
load the data they need. For example, the stash picker can load stashes and
branch rows still show worktree badges. Pinned branches stay visible when
you hide Local Branches or Remote Branches.

GitComet distinguishes remotes whose names include slashes. For example,
`team/alice / main` is the branch `main` on the remote `team/alice`. If an
older pin could refer to two different branches, GitComet hides that pin.
Pin the branch you want from its remote’s section.

**Settings → Sidebar** lists the sections with a switch each. Turn a switch on
to show its section again, or off to hide it. When every section is hidden,
the sidebar says so and offers a button that opens that page.

## Stashes, submodules and tags in the sidebar

A stash shows its title, the branch it came from (such as **· main**) and
its age. Hover the row to see its base commit.

A submodule shows any state label immediately after its name, followed by
its parent folder and branch. An amber **· head mismatch** means the checked-out
commit differs from the recorded commit. A red warning marks a conflict or a
missing entry in `.gitmodules`. An unloaded submodule keeps its hexagon and
has a dimmed name. The short SHA at the right shows the checked-out commit
when available, otherwise the recorded commit. Hover for the recorded commit
and URL.

The **Open submodule** and **Remove submodule** pickers put the folder’s
initials inside the hexagon. Look for the plain hexagon in the Files tree, changed
files, diff headings and the commands that open a submodule. Files inside
a submodule keep their usual file icons.

Hover a worktree, branch, stash, submodule or tag to see **⋮** at the right.
The button opens the same menu as a right-click. It replaces the time or
SHA and stays visible while the menu or details are open. Branch rows reserve
this space beside the worktree badge so the badge stays put.

Right-click the **Stashes** header to stash changes, apply, pop or drop a
stash, or reload the list. Right-click a stash to apply, pop, branch from,
compare, copy or drop it. If a refresh changes which stash occupies that
slot, GitComet closes the menu or drop confirmation. A picker with actionable
rows also closes if the list changes. Select the stash again to continue.

**Create branch from stash…** follows the selected stash even if a newer
stash changes its number while you name the branch. If GitComet can no
longer identify the stash, it closes the prompt. GitComet runs
`git stash branch` to check out a new branch at the stash’s base commit.
GitComet applies the stash by commit ID, then checks the stash list again
before dropping it. If a checkout hook or another Git client moves the
stash during the operation, GitComet leaves it in the list and warns you.

Right-click the **Tags** header to tag HEAD, fetch tags from a remote or prune
local tags. Fetching tags never moves a local tag that differs from the
remote's.

Selecting a stash shows **Stash details**. **Stashed files** includes new files
that were untracked when saved. The **Stash** pill opens the stash's actions.
If several entries reference the same commit, each gets a separate menu
labeled with its number, such as `stash@{1}`.

### Stash selected changes

Click **Stash** in the toolbar to start with all changes checked. To start
with specific files, select them in the changes panel, right-click the
selection and choose **Stash selected changes**.

In **Create stash**, enter a name and review the files. The dialog follows
your **Change tracking** setting. Untracked files appear under **Unstaged**
or in a separate **Untracked** section above it. Each list starts with the
panel's grouping and sort order. You can change them in the dialog without
changing the panel. If a file appears in both **Staged** and **Unstaged**,
check both rows to include all its edits.

Click a tracked text file to choose hunks or individual changed lines in the
diff. The row shows how many lines you picked. The dialog flags overlapping
edits that must move together. Untracked files are stashed whole.

If files change while the dialog is open, GitComet flags the affected files.
Click **Refresh** to reload the list and diff. This keeps the stash name and
your choices on unchanged files. Changed and newly listed files start
unchecked. You can also uncheck the affected files and stash the rest
without refreshing. If HEAD moves, you must refresh and select the changes
again.

Click **Stash** to save the checked changes and remove them locally. Unchecked
edits stay in place. If you later apply the stash while the same file still
has local edits, Git can refuse to overwrite them.

## Rows that extensions add

Each row an extension adds fits on one line. The icon and name come first,
followed by a note such as **· Stopped · Claude Code · ~/git/app**. As the
sidebar narrows, the note shortens and then disappears before the name
shortens.

Marks and buttons the extension puts after the name, such as a pull request
number, stay whole at the right, and go once the name is at its shortest. A
time in the row ends it in the short form other rows use, such as **5m**.
While the pointer is on a row that has a menu, a **⋮** button takes the place
of the time, or shows at the row's end if it has none.

On a built-in row an extension's note follows the name and any state label.
In **feature · merged · folder**, the folder disappears before **merged**.
The extension note disappears before the state label. On a branch row,
extension marks sit between the push and pull counts and the worktree badge.
They disappear before the counts.

## Item details in the sidebar

Click a worktree, branch, stash, submodule or tag to open its details. Click
the row again to fold them. For items with a history entry, opening the row
or clicking inside its details also reveals the item in the history. A
double-click still runs the row's action, such as checking out a branch or
applying a stash.

In the focused Branches list, use **Up** and **Down** to move between rows.
**Space** toggles details without changing the Git log selection. **Enter**
on a worktree, branch, stash or tag moves focus to its row in the Git log.
On a loaded submodule, **Enter** opens its own Git log at the checked-out
commit. It leaves unloaded submodules alone. See
[Sidebar navigation](shortcuts.md#sidebar-navigation) for the other keys.

Several rows can stay open at once. Each open item shares a background with
its details. Hovering an open item highlights just its top line.
Right-click the top line or anywhere in the details to open the row’s menu
at the pointer. The part you clicked stays highlighted while the menu is
open. For a worktree with a local branch, the menu includes that branch’s
actions.

When you hover over a row or reach it with the keyboard, a chevron
replaces its icon. It points right for a closed row and down for an open row.

Each detail fits on one line. Long paths and branch names shorten with an
ellipsis. Dates have their own line so the commit ID stays readable.
When space is tight, **Tracks** and **uncommitted** disappear to keep the
counts visible. Hover the arrows to read the full upstream and counts.

| Row | Details |
| --- | --- |
| Worktree | **Folder missing** when it is gone, its folder with a copy button, its branch's upstream with ↓ and ↑ counts, uncommitted changes by kind, last activity when known, and **Open in new tab** or **Remove worktree…** |
| Local branch | Its upstream with ↓ and ↑ counts, the worktree it is checked out in, and **Checkout** or **Open worktree** |
| Remote branch | Its remote, the current branch it is the upstream of, and **Checkout…** |
| Stash | Its `stash@{n}` and commit with a copy button, the full date, the branch it was made on, and **Apply** and **Pop** |
| Submodule | Its state, its recorded commit with a copy button, the checked-out commit and its branch or **Detached**, and whichever of **Open**, **Load** and **Use recorded** apply |
| Tag | Its commit with a copy button, and the full date |

Each button runs a command from the row's menu. Hover a button to see its
full command name. For example, **Use recorded** runs **Check out recorded
commit**. Hover **Folder missing** or **Checked out ≠ recorded** for an
explanation.

- The full date follows the date format and timezone in Settings.
- Details hold no commit message or author: the commit details pane shows
  those for the selected row.
- A search shows the details of open rows it matches. A folded section hides
  them until it opens.
- Linked worktrees in the same window share open details. Each tab shows the
  status and actions for its own checkout. A pinned branch opens separately
  from its copy in the tree. Closing the window clears open details.
- The minimized sidebar's section popovers open no details, and neither does
  a row held at the top or bottom edge of the list.

## Push with tags

The Push dropdown has two additional actions:

- **Push with annotated tags** pushes the current branch and missing annotated
  tags reachable from it (`--follow-tags`). Lightweight tags are excluded.
- **Push with all tags** pushes the current branch and all local tags, including
  lightweight tags and tags outside that branch (`--tags`).

Both actions become available when GitComet loads the destination remote.
If the branch has an upstream, that remote must still be configured. You can
push a new branch before its remote tracking ref exists.

The background preview counts new tags for the selected destination and
lists conflicting tags separately. Hover for tag names or choose **View tags
to push…** to search the full list. Multiple push URLs are checked and tag
names are counted once.

Previews use a cancellable Git dry run without hooks, signing or authentication
dialogs. If a preview needs credentials or cannot reach the remote, it shows
**Preview unavailable** and you can still push. The real push uses normal
authentication, hooks and signing, and keeps the chosen tag option when setting
an upstream or retrying authentication. The option applies to that push only.

If the selected remote disappears or its URLs change while you are setting an
upstream, select a destination again. GitComet checks the current branch, its
tip and the configured push URLs before running the tag push, including on an
authentication retry. Reopen **Push** if these have changed. A repository that
reopens during a conversion needs a new request.

Tags on the remote can change after a preview. GitComet leaves conflicting
tags untouched.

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
