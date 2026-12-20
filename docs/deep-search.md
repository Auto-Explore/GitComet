# Deep search

Deep search finds text across a repository in one query. It reads:

| Source | What is searched |
| --- | --- |
| Paths | The paths of the worktree's files |
| Messages | Commit messages: summaries and bodies |
| Contents | The current contents of the worktree's files |
| Changes | The lines commits added or removed, against their first parent |

Open it with `Cmd-Shift-F` on macOS or `Ctrl-Shift-F` elsewhere, or with **Deep search** in the command palette. It needs an open repository.

## Searching

Typing starts a search once typing pauses. That search reads paths, messages and contents. Contents are searched from two characters. Press Enter to also search commit changes, which read every commit's diff and take far longer. Enter also searches contents for a one-character query.

A finished search is narrowed, not repeated, when the query only grows: typing `need` after `nee` only reads the files and commits where `nee` matched. This holds for literal queries with the same options and scope. Regular expressions and whole-word queries always search again.

Each tab has its own search. Switching tabs shows the other tab's search, and coming back shows this one again.

### Options

- **Aa** matches case.
- **W** matches whole words only.
- **.\*** reads the query as a regular expression. Matches never span lines.

### Scope

- The source buttons pick what is read. Changes is off by default.
- **This worktree** or **All worktrees** chooses the checkouts. With All worktrees, every linked worktree's files are read too, and history covers every branch.
- **Filters** shows:
  - Include and Exclude globs, separated by commas. `*.rs` matches at any depth; `src/**` matches below `src`. A pattern with a `/` is anchored at the worktree root. Excluded folders are not entered.
  - **Untracked files** (on by default) and **Ignored files** (off by default).
  - **History of all branches**: messages and changes from every branch, not only those reachable from `HEAD`.
  - **Merge commits**: changes made by merges, against their first parent. Merges are skipped by default.

Binary files are skipped. A file with a UTF-16 byte order mark is decoded first.

## Results

Results stream in as they are found. Each file, commit, or file in a commit is a group, followed by its matching lines with the matches highlighted. The status line shows what is being read, how far along it is, and how many matches were found. The source counts next to it filter the list to one source; click a count again to show everything.

Up and Down, and Page Up and Page Down, move through the results. Enter or a click opens the selected one:

| Result | Opens |
| --- | --- |
| A path | The file |
| A line in a file | The file, scrolled to the line, with the query in the file's search bar |
| A commit message | The commit in the history |
| A changed line | The commit in the history and its change to that file, scrolled to the line |

A file in another worktree opens in that worktree's tab, which opens if needed.

With an empty query, the dialog lists the tab's recent searches. Enter or a click runs one again. A query joins the list when you press Enter or open one of its results. Each repository keeps its 50 most recent queries.

## Progress in the status bar

Escape or a click outside the dialog hides it. The search goes on. The bottom-left of the status bar shows its progress and match count, with a button that stops it. Clicking the progress brings the results back. After the search finishes, the status bar keeps showing the match count until another search replaces it or you clear the query in the dialog.

A running search keeps its tab's repository loaded: the [repository resource budget](repository-resource-budget.md) does not park it. Closing the tab stops the search.

## How it works

The search runs in the backend, on worker threads. The UI is not blocked:

- Paths and contents come from one walk of each worktree's index and untracked files. Files are read in parallel, in blocks, and results are put back in path order.
- A case-sensitive literal is matched with `memchr`'s substring search. Other queries compile to a byte regular expression.
- Messages and changes come from one walk of the commit graph, newest first. Changes diff each commit's tree against its first parent's. A blob is tested for the query before it is diffed, and blob results are shared across commits.
- Results come back in chunks with a shared text buffer, at most ten updates a second.

The [plan](deep-search-plan.md) records the design decisions.
