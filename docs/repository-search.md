# Repository Search

**Search Repositories** finds commits by message or hash across many
repositories at once. The history find bar searches one repository; this
panel searches every repository in its scope and lists the hits together.

Open it from **Search repositories** in the app menu (**View → Search
Repositories** in the macOS menu bar), from **Search Repositories** in the
command palette, or press `Cmd-Option-G` on macOS and `Ctrl-Alt-G` on
Windows and Linux. It needs no open repository.

## Searching

Type text from a commit message or the start of a commit hash. The search
starts when you stop typing, or when you press `Enter` or **Search**.

- Text matches the commit's subject or body, ignoring case.
- 1 to 64 hex digits also match commits whose hash starts with them, as well
  as messages that contain them.
- The text is one line of at most 512 bytes.

**Dates** narrows the search to commits made today, in the last 7 or 30
days, or between custom dates typed as `YYYY-MM-DD`. Days start at local
midnight, and a custom end date includes that whole day. An end date before
the start date is refused before anything runs.

**Search in** picks the repositories:

- **Open tabs**: the repositories open in this window.
- **All repositories**: open tabs, every saved workspace's repositories, and
  the pinned and recent repositories Home lists.
- **Choose…**: a checklist of the same repositories.

Each repository's local and remote-tracking branches are searched. Tags and
stashes are not. Linked worktrees of the same repository are searched once.

## Results

Hits are listed newest first with their subject, repository, author, time
and short hash, under a line such as “Commits: 14 · Matching repositories: 3”.
Results appear as each repository finishes; **Stop** ends a search early and
keeps what it found.

Select a hit to preview it without leaving the panel: its message, the files
it changed against its first parent, and one file's patch. Choose another
file to see its patch.

**Locate commit** opens or activates the hit's repository tab and reveals the
commit in its history, widening the history to all branches when needed.
**Back** right after that reopens the search with its results.

## Failures and limits

A repository whose folder is missing, that fails, or that takes longer than
60 seconds is listed below the summary with its reason. **Retry** searches
those repositories again; the other results stay.

- Three repositories are searched at a time.
- At most 2,000 hits are kept, and at most 12 MiB of output is read from one
  repository. When either limit or a repository's own limit cuts results,
  the panel says “Partial results. Narrow the search.”
- A hash search reads the newest 50,000 commits of each repository.

The search only reads: it never fetches, never asks for credentials and never
writes a ref or `FETCH_HEAD`. Stopping a search or starting a new one ends
the Git processes still running. A repository that is not open is opened
only for its search and released when it finishes.
