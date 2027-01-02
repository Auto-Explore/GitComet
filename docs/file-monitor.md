# Git File Monitor

GitComet switches off Git's file monitor for commands that read a repository, including background fetch. Commands that write the checkout's index keep your setting. GitComet leaves your Git configuration unchanged.

## What the setting does

Git can ask a file monitor which files changed, which saves it from checking every file in a large working tree. `core.fsmonitor=true` uses Git's built-in monitor and `false` disables it. The setting can also name a program that Git starts.

A repository's own `.git/config` can hold that setting. A repository you received as a folder or an archive could therefore name any program, and Git would start it as you.

## When GitComet switches it off

| Work | File monitor |
|---|---|
| Status, diffs, Blame, history, comparisons and previews | Off |
| Fetch, including automatic fetch | Off |
| Discard untracked files (`git clean`) | Off |
| Stage, unstage, discard tracked changes, commit, checkout, stash, merge, rebase, pull | As you configured it |

With the monitor off, Git checks the files itself. This can take longer in a large working tree, including when GitComet checks a submodule for local changes.

Git drops the monitor's cached data when it writes the index with the monitor off. To avoid a full scan on your next command, GitComet keeps your setting for index writes. This includes the replacement index prepared for a selective stash and checks that can refresh the index during an edit.

Your monitor keeps working in the terminal and in other tools.

## What Git still runs

GitComet also passes the setting to clean and process filters it starts for status and diffs. This covers Git commands run by tools such as Git LFS that inherit the setting. Helpers can change or ignore their environment.

Git can still run other programs named in the repository's config.

- **Filters and text conversion** when a diff opens, and filters for Blame of the working file, staging and checkouts. The file list skips these filters. See [Encrypted and filtered files](filtered-files.md#commands-and-temporary-files).
- **Hooks** during commits, checkouts, merges, rebases and pushes.
- **The SSH command and credential helpers** when Git contacts a remote.

Review the config of a repository from a source you do not trust before you work in it.
