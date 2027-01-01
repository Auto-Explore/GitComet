# Git File Monitor

GitComet never starts the file monitor set in `core.fsmonitor` while you view a repository or while it works in the background. Commands that change the index keep your setting.

## What the setting does

Git can ask a file monitor which files changed, which saves it from checking every file in a large working tree. `core.fsmonitor=true` uses Git's built-in monitor. Any other value names a program that Git starts.

A repository's own `.git/config` can hold that setting. A repository you received as a folder or an archive could therefore name any program, and Git would start it as you.

## When GitComet switches it off

| Work | File monitor |
|---|---|
| Status, diffs, Blame, history, comparisons and previews | Off |
| Fetch, including automatic fetch | Off |
| Stage, unstage, discard, commit, checkout, stash, merge, rebase, pull | As you configured it |

With the monitor off, Git checks the files itself and gives the same answer. Those commands take longer in a very large working tree.

The commands in the last row, and a few checks that are part of them, keep your setting for two reasons. They rewrite the index, and Git drops the monitor's data from an index it writes with the monitor off. They also run the repository's hooks and filters already.

Your monitor keeps working in the terminal and in other tools.

## What Git still runs

This covers the file monitor only. Git runs other programs that a repository's config can name:

- **Filters and text conversion** when a diff opens. See [Encrypted and filtered files](filtered-files.md#commands-and-temporary-files).
- **Hooks** during commits, checkouts, merges, rebases and pushes.
- **The SSH command and credential helpers** when Git contacts a remote.

Review the config of a repository from a source you do not trust before you work in it.
