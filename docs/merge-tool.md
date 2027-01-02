# Merge tool

A text file with conflicts opens in the merge tool: **Local** on the left, an editable **Result** in the middle and **Remote** on the right. A connector joins every change of a side with its place in the Result. The main window and the window that [`git mergetool`](#git-mergetool) or [another program](#other-version-control-systems) opens show the same tool. A binary file, or one that a side deleted, offers a choice between whole versions instead.

The [shortcuts](shortcuts.md#merge-tool-shortcuts) list every key.

## Deciding changes

What only one side changed, and what both changed alike, is in the Result when the file opens. The header counts these changes, and each can be undone beside it. A conflict stays open until something is decided about both of its sides. Until then the Result shows its base text on a red row tagged **Base**.

| Control | Effect |
| --- | --- |
| Arrow | Puts its side into the Result. On a conflict, the second arrow adds the other side below the first. |
| `Ctrl`/`Cmd`-click on an arrow | Uses this side of a conflict and leaves out the other one. |
| × | Leaves its side out. |
| Undo arrow | Takes a decision back. The tooltip says how the change was decided. |
| **Take all** above a side | Uses that side for every conflict that is left. |
| Right-click on a change | Uses the base, one side, or both in either order. Also splits, joins and aligns. |

Green rows were added, blue ones changed and gray ones removed. A red row is an open conflict.

Typing in a conflict decides it. Undo and redo go through typed text and decisions in the order they were made.

### Simple conflicts

**Merge simple** resolves the conflicts where the sides changed different words, with the edits of both. The menu beside it has two more rules: use Local where only whitespace differs, and keep the entries of both sides where each added some to a list such as a changelog. No rule runs by itself, because it can hide a real difference. The tooltip of a resolved conflict names its rule, and one undo takes back the whole step.

### Splitting, joining and aligning

- **Split selection into own conflict** decides the selected lines of a conflict on their own.
- **Join with previous** and **Join with next** make one conflict of two, with the lines between them.
- **Align selected lines…** helps where the comparison pairs the wrong lines. Choose it for lines in Local, Base or Remote, and then for the lines of another text that belong beside them.

What was decided about other changes stays.

## Finding conflicts

`F3` and `F2` go to the next and the previous conflict, and with `Shift` they skip the resolved ones. The number of open conflicts in the header opens a list of them that can be searched. The marker map beside the panes shows where the changes are in the whole file, and pointing at a mark names its conflict.

A decision leads to the next open conflict. **Auto-advance to next unresolved after pick** in the settings cog turns that off.

## The base text

**Base** in the header opens the version both sides started from. For a single change, the **Base** button on its row opens a card with its base text to copy or use. A file that both sides added has no base.

## Layouts and settings

The width of the window decides how the texts are arranged, until the layout button says otherwise.

| Layout | Panes |
| --- | --- |
| Three columns | Local, Result and Remote, with Base above them. |
| Result below | Local and Remote with Base between them, and the Result below. |
| One column | The Result alone. Every open conflict is a card with both sides, and Base adds the base text to it. |

Drag a border to give a pane more room, and double-click it to put it back. The layout, the borders and the open Base pane are remembered.

The texts scroll together and show the same place of the file. **Scroll sync** in Global Settings → **Diff** can limit this to one direction, or let every text scroll on its own. A conflict that you go to always comes into view in all of them.

The settings cog has the options of the diff viewer under the same names, from collapsed context and word wrap to blame and the marker map. Three of them work a little differently here:

- Whitespace and case options only hide the marks of changes that do nothing else. A conflict always keeps its mark, and the merge stays the same.
- **Blame** covers Local and Remote.
- [Difftastic](difftastic.md) decides which words are highlighted. The merge itself always goes line by line.

**Compare two versions** opens any two of Base, Local, Remote and Result in the diff viewer. `Escape` leads back to the merge.

## Saving

| Button | Effect |
| --- | --- |
| **Save** | Writes the file at any time, in the main window. Open conflicts are written with conflict markers, never as their base text. |
| **Save & stage** | Writes and stages the file once no conflict is left, in the main window. Then the next file with conflicts opens. |
| **Save & close**, **Save & next** | Writes the file once no conflict is left, in the window of `git mergetool` or another program. The window then closes or goes on to the next file. |

After the last conflict, **Save & stage** opens another changed file, or closes the diff. It stays on the file when **Global Settings → Change tracking → Automatically open the next file when the current one has no changes left** is off.

`Ctrl-S`/`Cmd-S` does the furthest of these that the merge is ready for. Choosing another file keeps an unsaved merge with its decisions and undo steps. **Reset conflict markers** opens every conflict again, and **Reload from disk…** reads the file anew.

A file that was resolved in part in another editor, or saved early, opens with the text it has. The conflicts it still marks are open, and everything else is as the file says. Conflict markers are as long as `conflict-marker-size` in `.gitattributes` asks for, or longer where a line of the file looks like one. When the merge itself changes that size, the ones that Git left still have the size from before. GitComet knows both.

Git leaves some files without a merge: those with NUL bytes, such as UTF-16, and those with `-merge`, `binary` or a merge driver in `.gitattributes`. They keep the version of Local and have no markers. The merge tool compares their texts all the same, and opens their conflicts for as long as the file says nothing but what Local does.

## Git mergetool

`gitcomet setup`, or **Set up** under **Global Settings → Diff**, makes `git mergetool` open GitComet. The [README](../README.md#using-as-a-git-difftool--mergetool) describes the commands.

Git starts a merge tool once for every file and waits for its answer. GitComet opens all of them in one window with a list of the files. After a file is saved, the window waits up to five seconds for Git to ask for the next one, and closes when none comes. Closing a file without saving tells Git that it is not resolved. Git then puts the file back as it was and asks whether to go on. A client that starts several files at once finds them all in the list, where they can be resolved in any order.

If Git stops waiting, for example after `Ctrl-C` in its terminal, unsaved work stays open and can still be saved. In a file that is not on screen, it keeps its place in the list.

## Other version control systems

Jujutsu, Perforce and Subversion can open GitComet for files that are in no Git repository. The [README](../README.md#other-version-control-systems) has their settings. An empty or missing result opens with every conflict undecided, and closing it without saving leaves the conflict to the other program. All such files share one window, which closes after the last of them. There is no blame, because nobody knows who wrote the lines.

## Long files

The conflicts that a long file marks are on screen before its versions are compared. Meanwhile the header says **Comparing both sides…**, and what is decided or typed stays. A million lines per side take about a second.

A version longer than 8 MiB gets simpler syntax highlighting. A line above the texts says so.

Versions with more than 6,000,000 lines together are not compared. The header then says **Conflicts only**: the tool shows what the file marks, without the changes that Git merged and without blame. If Git did not merge such a file either, the choice is between its whole versions.
