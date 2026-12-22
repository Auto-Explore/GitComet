# Appearance and push options

In **Global Settings → Appearance**, choose **Compact**, **Comfortable** or **Spacious**
density. Comfortable is the default. Each step adds space around controls and
increases button, menu and list-row targets for pointer and trackpad use;
Spacious continues the same step further again. Density changes spacing only —
font sizes are a separate setting. Staging actions and the commit composer keep
their existing positions.

Right-click menus and submenus follow the same density and UI scale. At
100% scale they are at least 280 px wide when there is room. They shrink
to fit smaller windows. A rounded highlight marks the active row. Delete
and remove actions use red icons with regular text. Keyboard hints and
submenu arrows align on the right.

Font sizes are saved separately and apply immediately across open windows:

| Setting | Default | Range | Applies to |
| --- | --- | --- | --- |
| UI Font size | 14 px | 10–24 px | Interface text, preserving heading and label proportions |
| Editor Font size | 14 px | 8–32 px | File editors, diffs, merge resolution, the commit message box, the reword editor and terminal text |
| Markdown preview size | 16 px | 10–32 px | Rendered Markdown, preserving heading proportions |

A commit's message in Commit details uses the editor font family at the UI font size.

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
branches outside GitComet, the next successful tracking check updates
an inactive tab's label to match its pull or push mark. Without current
tracking information, the previous label can remain until you select the tab.

To name a group in one workspace, right-click the header or press Shift+F10
and choose **Rename group**. This opens the name field in **Global Settings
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

### Pull and push marks on tabs

A tab shows a mark in place of the repository initials when its current
branch and its upstream differ.

| Mark | Meaning |
| --- | --- |
| **↓N**, amber | N commits to pull. |
| **↑N**, green | N commits to push. |
| **↓↑** | Commits wait on both sides. |

Counts above 99 show as **99+**. Hover the tab to see the branch, its
upstream and the counts in each direction. GitComet stops counting at
100,000 commits per direction and shows that count as a lower bound.
A branch that is up to date, a detached HEAD and a branch without an
upstream keep the initials. While a tab shows its loading spinner or its
missing-folder warning, that takes the mark's place.

Every tab is marked, selected or not. The selected tab is open and keeps
its own mark current. GitComet reads each other restored tab once when the
window opens, without opening its repository. It reads them again when the
window becomes active, at most every five seconds, and when you click
**Refresh**. A commit made in a terminal or by another tool then shows up.

These reads use the branches already on disk and never contact a remote.
New commits on the remote appear after a fetch, or on their own with
[automatic fetch](automatic-fetch.md). A grey mark is last-known
information that [may be out of date](automatic-fetch.md#status-and-authentication).

A tab whose folder is no longer on disk shows a warning triangle, also
before you select it. Hover the tab to see the path. The same rereads clear
the warning once the folder is back, and a selected tab then opens.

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

### Adding a worktree

Right-click a branch and choose **Open in new worktree**. **Create new branch**
starts checked. Enter a new branch name in the first field and choose its
starting point under **Start from**. **Add** requires a valid new branch name
even if you have already chosen a folder.

GitComet suggests a folder beside the current checkout. For a checkout at
`/code/Comet` and a starting branch of `feature/login`, the suggestion is
`/code/Comet-feature-login`. Typing `fix/session` changes the suggestion to
`/code/Comet-fix-session`. The branch name keeps its slashes.

To check out an existing branch, uncheck **Create new branch**. The folder
then follows **Checkout branch**. If that branch is already checked out,
**Open worktree** takes you there. Editing the folder, clearing it or choosing
one with **Browse** stops automatic updates until you reopen the dialog.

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

## Repository tab context menu

In both the tab menu and the repository picker, **Open repository location**
appears just above **Repository Settings** and opens the checkout in your
file manager.

Right-click a repository tab and open **Move**. Choose **Move to new window**
or select another workspace. GitComet lists the other workspaces in order of
most recent use.

## Clipboard notifications

Copy actions show a notification in the window where you used the menu,
button or keyboard shortcut. The message identifies what you copied,
such as a branch name, relative path or terminal selection. When you copy
a commit, stash or recorded submodule SHA, the notification shows the first
eight characters and the clipboard holds the full ID.

In the Files sidebar, Copy and Cut report how many items you put on the
clipboard. Pressing Escape to cancel a cut leaves the items available to
paste as copies.

## History context menu

Right-click a history row or its badges to open the commit menu. Local branches,
remote branches and tags appear in shaded groups above the commit actions.
Expand a group to see its actions. Only one group opens at a time.
Sidebar menus show actions for the selected branch or tag.

An arrow at the right edge opens a submenu. Hover briefly or click to open
it. The submenu stays alongside its parent when there is room. In a narrow
window, use the back row to return.

### Compare, rebase and merge

Choose **Compare** on a commit, branch or tag to mark it or compare it
with the working tree. Once you have a mark you can clear it here, compare
another revision with it or compare from the merge base.

On a commit, **Rebase** offers regular and interactive rebase when the
commit is not HEAD. **Merge** offers the default and no-fast-forward
modes. On another branch, **Merge** also includes **Squash into current**.
The history action **Squash N commits** stays on the main menu because it
rewrites the selected commits.

### Copy commit messages

**Copy commit message** copies the clicked commit's whole message. Right-click
one of several selected commits and it becomes **Copy N commit messages**: the
messages are copied oldest first, with a blank line between them.

If you start another copy of commit changes or messages in any GitComet
window, it cancels the earlier request. If you copy something else while
GitComet reads a commit, GitComet keeps the newer clipboard contents.

### Export

In history or file history, open **Export** to save changes as a patch.
**Patch** asks for a folder and writes the clicked commit to
`commit-<short SHA>.patch`. To save a series, select two or more commits
in history, right-click one of them and choose **Patch multiple commits**.
Choose a name for the single `.patch` file. The series includes only those
commits, with ancestors first and each author and message preserved.
Skipped commits can contain changes the selected commits depend on, so
check the result when applying the series. Merge commits and empty commits
cannot be exported. A failed export leaves the destination unchanged.

**Export → Copy changes to clipboard** copies the clicked commit's file
paths, line ranges and added and removed lines. A merge is compared with
its first parent. A renamed file, a mode change or a binary change can
appear without any text lines. GitComet confirms the copy with a
notification. Empty or truncated results leave your clipboard unchanged.

### Reset

In the history, file history and reflog menus, choose **Reset** and then
**Reset soft**, **Reset mixed** or **Reset hard**. The red icons indicate
that each mode moves HEAD. Hard reset can also discard working tree changes.
Each opens the reset dialog for the commit you clicked. Check the target
and mode before confirming.

### Keyboard

Use Up and Down to navigate, Right to open and Left to go back. Enter or
Space activates the selected row. Escape closes one submenu at a time,
then closes the main menu and returns focus.

## Folding sidebar sections

Each section of the Branches tab folds: Worktrees, Local Branches, Remote
Branches, Submodules, git-annex, Stashes, Tags and the sections extensions
add. Click a section's header to fold it down to that one row, and again to
unfold it. The chevron after the title and item count points right when
the section is folded and down when it is open.

The count appears once the list loads. For example, **Local Branches 5**
counts the five branches, excluding their folders. A section in which an
extension hides rows shows no count.

An empty Worktrees, Local Branches, Remote Branches, Submodules, Stashes or
Tags section shows its header alone, counting 0. Add to it from the header's
menu, which a right-click or **⋮** opens: **Add worktree**, **Add branch**,
**Add remote**, **Add submodule**, **Stash changes** or **Create tag on
HEAD**.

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

## Sorting worktrees

Click the **Sort** icon in the **Worktrees** header to choose an order.
The icon stays visible when the section is folded and in the minimized
sidebar’s Worktrees popover.

- **Git order** follows Git’s listing and is the default.
- **Last activity** puts the newest or oldest worktree first. Worktrees
  with no known activity always come last.
- **Branch** and **Folder** sort names A–Z or Z–A, ignoring case. Branch
  order uses the folder name for a detached worktree.

The current worktree moves with the rest and keeps its stripe. GitComet
remembers the choice across restarts and applies it to the sidebar in
every repository and window.

## Hiding and ordering sidebar sections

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

Use the arrows beside a section to move it up or down. This also works for
sections added by extensions in an open repository. The order applies to the
**Branches** tab and the minimized sidebar in every repository and window.
GitComet remembers it across restarts.

**Reset order** restores Worktrees, Local Branches, Remote Branches,
Submodules, git-annex, Stashes and Tags to their original order. Each
extension's sections return to their default positions. A section that
replaces a built-in section always occupies that section's position.

## Stashes, submodules and tags in the sidebar

A stash shows its title, the branch it came from (such as **· main**) and
its age. Hover the row to see its base commit.

A submodule shows any state label immediately after its name, followed by
its parent folder and branch. An amber label says how a first-level
submodule's checkout stands against the recorded commit: **· 2 ahead**,
**· 1 behind** or **· 2 ahead, 1 behind** counts commits, and **· changes**
means uncommitted changes to tracked files inside. A checkout that moved and
has changes shows both, such as **· 1 behind, changes**. **· head mismatch** means
the checkout moved but its commits are not there to count. A red warning
marks a conflict or a missing entry in `.gitmodules`.

A label beside a warning sign stays when the pane is narrow: the folder and
branch go first, then the name is shortened. An unloaded submodule keeps its
hexagon and has a dimmed name. The short SHA at the right shows the
checked-out commit when available, otherwise the recorded commit. Hover for
the recorded commit, the counts and the URL. The submodule's menus show the
same label.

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

**Create branch from stash** follows the selected stash even if a newer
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
open. A worktree row shows the folder path and keeps **Remove worktree**
at the bottom. When a branch is checked out, **Local branch** shows its
name and opens a submenu with actions such as **Compare** and **Rename branch**.
If the checkout changes, the menu closes. In the worktree picker you can
right-click the same row again to see the new branch.

When you hover over a row or reach it with the keyboard, a chevron
replaces its icon. It points right for a closed row and down for an open row.

Each detail fits on one line. Long paths and branch names shorten with an
ellipsis. Dates have their own line so the commit ID stays readable.
When space is tight, **Tracks** and **uncommitted** disappear to keep the
counts visible. Hover the arrows to read the full upstream and counts.

| Row | Details |
| --- | --- |
| Worktree | **Folder missing** when it is gone, its folder with a copy button, its branch's upstream with ↓ and ↑ counts, uncommitted changes by kind, last activity when known, and **Open in new tab** or **Remove worktree** |
| Local branch | Its upstream with ↓ and ↑ counts, the worktree it is checked out in, and **Checkout** or **Open worktree** |
| Remote branch | Its remote, the current branch it is the upstream of, and **Checkout** |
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

## Pushing to a remote’s default branch

A warning triangle replaces the up arrow on **Push** when your current
branch tracks the remote’s default branch under a different name. Hover
over **Push** to see the warning along with the usual push details.

For example, if the default on `team` is `release/stable`, GitComet warns
when `feat/login` tracks `team/release/stable`. A local `release/stable`
tracking that same branch needs no warning.

GitComet reads the default Git has recorded locally for that remote, in
this case `refs/remotes/team/HEAD`. The indicator updates when you change
the upstream or run `git remote set-head` outside GitComet.
If the local tracking ref goes missing, the triangle still identifies
the configured upstream. If Git has no default recorded, pushes work
as usual.

Before pushing, check the source and destination in the confirmation.
This also applies to **Push branch**, **Push up to here**, pushes with tags,
and the destination you choose when setting an upstream and pushing for
the first time. Setting an upstream without pushing needs no confirmation.
**Force push with lease** includes the warning in its existing dialog.
If the destination changes while a confirmation is open, GitComet stops
the push. It also checks again on retry in case the destination became
the default while you were signing in. Review the destination and start
the push again if GitComet reports a change.

A confirmed push publishes the branch tip you approved. If the branch has
new commits by then, GitComet stops and asks you to open Push again. A push
that needs no confirmation publishes the tip the branch has when it runs.

**Commit & Push** and **Amend & Push** ask before creating a commit.
Cancel keeps your message, staged changes and any unshelved submodule
changes in place. If you also record the submodule in its parent, one
dialog lists each default branch that needs confirmation. Cancel stops
both commits. On approval GitComet pushes the submodule first, then its
parent. Each repository uses its own warning setting.

If a hook or another Git operation changes a confirmed destination after
the commit, GitComet leaves the commit local. Check the upstream before
pushing again.

To turn off the triangle and these confirmations for this clone, clear
**Warn before pushing to the default branch** in
[Repository Settings → General](repository-settings.md#general).
The force-push dialog still appears.

## Push with tags

The Push dropdown has two additional actions:

- **Push with annotated tags** pushes the current branch and missing annotated
  tags reachable from it (`--follow-tags`). Lightweight tags are excluded.
- **Push with all tags** pushes the current branch and all local tags, including
  lightweight tags and tags outside that branch (`--tags`).

Both actions become available when GitComet loads the destination remote.
If the branch has an upstream, that remote must still be configured. You can
push a new branch before its remote tracking ref exists. When git-annex
handles pushes on an [adjusted branch](git-annex.md#adjusted-branches),
check out the base branch to push with tags.

Both show a background preview of new tags for the selected destination.
The count excludes up-to-date tags. Hover to see up to 20 new tag names and
up to 20 conflicting tag names. GitComet checks all push URLs and counts each
tag name once.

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

## Push a branch or part of one

Right-click another local branch and choose **Update or push** → **Push
branch**. For a branch checked out in another worktree, you can also
right-click that worktree and open **Local branch** first. GitComet pushes
the committed tip to the configured upstream. Staged and unstaged changes
stay in the worktree. The command palette's **Push Branch** opens a branch
picker.

The arrow in each menu row points from the source to the destination.
For a branch without an upstream, **Push branch** opens a dialog. Choose
the remote and remote branch, then select **Push** to publish the branch
and save its upstream. Cancel to leave both branches unchanged. The
checks below run against the destination you choose there.
If saving fails, the commits are already on the remote. Use **Set upstream
branch** to finish linking the branch. If a previously configured upstream
has disappeared, use **Change upstream branch** to switch or unlink it.

A branch that tracks a local branch or a URL has no upstream GitComet can
push to. Use **Change upstream branch** to pick a remote branch first.
When the remote's fetch mapping leaves the branch out, such as in a
single-branch clone, GitComet has no tracking ref to compare. The push
then succeeds only if the remote has no branch of that name yet.

To publish only part of the current branch, right-click one of its commits in
the history and choose **Push up to here**. GitComet pushes that commit and
its ancestors and keeps newer commits local, so you can finish them before
anyone sees them. Merge commits work too. The entry is disabled on an
[adjusted git-annex branch](git-annex.md#adjusted-branches).

Both pushes refuse to drop commits. When the loaded history shows that a
commit is already published or that the remote has commits the push would
drop, the menu explains why the action is disabled. GitComet checks ancestry
again before pushing, even when only part of the history has loaded. This
check uses the parents recorded in each commit because local replacements
and grafts stay in your repository.
If the branch, upstream or push destinations change, reopen the menu.
GitComet reads them again right before it pushes. A git-annex adjusted
branch is never pushed this way.
If the remote branch has moved since your last fetch, fetch again and
integrate its changes before retrying. Git runs `pre-push` hooks, including
Git LFS uploads.

If Git is configured with `push.recurseSubmodules=only`, it skips the
parent repository. GitComet asks you to change that setting before
publishing a branch.

## Unpushed submodule commits

Before a push, GitComet checks the commits it would publish for submodule
commits that the submodule's remote does not have. A commit counts as pushed
when a remote-tracking branch in the submodule contains it, or a tag
containing it is on one of the submodule's remotes at the same commit. A
local tag alone does not count, because it may never have been pushed, and
neither does a tag on a remote GitComet cannot ask. If any are missing, the
push stops before Git runs and a prompt names the submodules and commits:

- **Push `<submodule>` first** pushes the submodule branch that contains
  the commit to its upstream, even from a detached checkout, then runs your
  push again. If that fails, your push does not run.
- **Push anyway** runs your push as asked without the check. A sign-in
  prompt for that push keeps the choice; cancelling the sign-in ends it.

**Push branch** checks the branch you chose. **Push up to here** checks
only through the selected commit. The check also runs for Push, Push after
commit, the first push of a branch, force pushes, pushes with tags and the
push at the end of a Git Flow command. Only first-level submodules whose
checkouts are initialized are checked. For a branch checked out in another
worktree, the check and the submodule push run there, because each worktree
has its own submodule checkouts. If that worktree cannot be opened, the push
stops. If the check itself fails, the push goes ahead.

## Submodule checkouts

GitComet keeps a first-level submodule's checkout on the commit its parent
records when a discard or another command moves that commit. Deeper
submodules are left to Git.

### Discarding a submodule change

Discard a submodule's row in the unstaged list and GitComet restores its
pointer as `git checkout -- <file>` restores a file. A moved checkout goes
back to the staged pointer, keeping what is staged. A staged pointer change
alone goes back to HEAD's pointer.

The staged list also offers **Discard changes** for a submodule. There it
drops the staged pointer too: the pointer goes back to HEAD's, even when the
checkout has moved again since.

Either way, the submodule is checked out at the restored commit. A submodule
that is not loaded only gets its pointer back and stays unloaded; use
**Load submodule** to check it out. Conflicted submodules cannot be
discarded.

If the checkout could lose work, the discard stops before anything changes
and a prompt names the submodules. Work at risk is uncommitted changes to
tracked files, or a checked-out commit no branch or tag contains. A
submodule whose status or refs cannot be read counts as at risk.

- **Stash and check out** stashes the submodule's changes first.
- **Branch and check out** first saves a commit no branch holds on a new
  `gitcomet/kept-<commit>` branch.
- **Leave checkout as is** discards the other changes and leaves the
  submodule where it is.

If the checkout fails after a stash, the stashed changes go back into the
submodule. If one submodule cannot be restored, a notice says why, and the
other submodules still move.

### Updating to the recorded commit

Right-click a first-level submodule whose checkout moved and choose
**Update to recorded commit**, or press **Use recorded** in its details. The
update is guarded like a discard, with **Stash and update**, **Branch and
update** or **Keep work and update** in place of the discard's answers and no
**Leave checkout as is**. A nested submodule offers **Check out recorded commit** instead, which
loads it again at the recorded commit.

### Following moved pointers

After a checkout (Create branch and checkout too), pull, merge, hard reset,
or stash apply, pop or branch, GitComet checks out each submodule whose
recorded commit moved, if it matched the old commit. A submodule with
uncommitted changes stays where it is, and a notice says so. To turn this off, clear **Move submodules to their new commits**
under **Global Settings → Change tracking**. GitComet skips it when Git's
`submodule.recurse` is set, since Git then moves submodules itself.

## Who a commit is from

Under the commit message, the commit form and the **Commit Changes** dialog show
the author Git will record. A long name or email is cut in the middle, so the
domain stays readable; the tooltip then has all of it. The tooltip also names
the committer when that is someone else.

- With **Amend previous commit** on, and while a cherry-pick is stopped, it
  shows the author Git keeps from that commit.
- **Set user.name and user.email to commit** means Git would refuse to commit.
  The tooltip has Git's reason.
- It follows commits, checkouts and configuration changes. Edits to
  `~/.gitconfig` and included files show when you return to the window or switch
  to the tab.
- An extension that chooses the commit identity itself, through
  `set_commit_identity_resolver`, replaces Git's answer, so there is no line.

## Committing past submodule changes

A commit does not record uncommitted changes inside a submodule. When a
first-level submodule has uncommitted changes to tracked files, **Commit**,
**Commit & Push** and the command palette's **Commit** first ask what to do
with them:

- **Shelve and commit** stashes those changes in each submodule as
  "Shelved while committing `<repository>`: `<subject>`", then commits.
- **Leave and commit** commits and leaves the changes as they are.

The stash runs as part of the commit, so if it fails nothing is committed.
If the commit fails, the shelved changes go back into the submodules,
unstaged. Retrying after a sign-in shelves them again. If they cannot go
back, an error names the submodules whose stash still holds them.
Untracked files stay where they are. An amend does not ask. The answer applies to the tab that asked; if another
tab is active by then, nothing is committed.

## Committing in a submodule tab

When the worktree a submodule is checked out in is open in another tab, the
submodule tab's commit form shows **Record in `<parent>`** under the commit
message, on by default. While it is on, a commit in the submodule tab, the
command palette's **Commit** included, is also recorded in the parent:

- The box under it holds the parent commit's message. Left empty, it is
  "Update `<path>`: `<subject>`", as its placeholder shows. What you type
  stays with that tab until the commit that used it succeeds.
- The parent commit holds the submodule only (`git commit --only <path>`).
  Files staged in the parent stay staged, and the form says how many.
- The parent commit uses the identity configured for the parent and the
  commit's **Skip Git hooks** choice.

With **Commit & Push**, the submodule is pushed first and the parent only
after it. So the parent never publishes a submodule commit others cannot
fetch. If the submodule push stops, **Pushing `<submodule>` stopped** shows
Git's output and offers:

- **Keep local**: both commits stay unpushed.
- **Pull with merge**: pulls the submodule, then pushes both again.
- **Pull with rebase**: pulls the submodule by rebase, amends the parent's
  commit to the rebased submodule commit, then pushes both again. If the
  parent has new commits since, nothing is amended.

A push the [unpushed submodule commits](#unpushed-submodule-commits) check
stops waits for that prompt's answer.

Only the nearest parent records the commit, and one such commit runs at a
time: while one is recorded and pushed, a commit in a submodule tab is not
recorded and the form says why. An amend is never recorded. Closing either
tab, or cancelling a sign-in the commit waits on, ends the recording.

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
