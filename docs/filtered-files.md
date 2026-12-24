# Encrypted and filtered files

GitComet shows a readable diff for files that Git stores in another form, such as files encrypted with [git-crypt](https://github.com/AGWA/git-crypt) or [transcrypt](https://github.com/elasticdog/transcrypt). It reads them as `git diff` does, through the `textconv` command of the file's diff driver.

## When a file is converted

A file is read through textconv when all of these hold:

- **A filter and a diff driver.** `.gitattributes` gives the path both, as `filter=git-crypt diff=git-crypt` does.
- **A textconv command.** Git config sets `diff.<driver>.textconv` for that driver.
- **A different result.** The command changes the bytes GitComet would show otherwise.

A filter that already stores readable text, such as nbstripout, fails the last test. Its files are shown, staged and blamed like any other file.

[Git LFS](git-lfs.md) and [git-annex](git-annex.md) files keep their own content view, whatever textconv is configured for them. A file with a diff driver but no filter shows its own text.

A locked git-crypt repository has no textconv configured, so its encrypted files show as binary.

## What GitComet shows

| Where | What |
| --- | --- |
| Diff pane | Both sides as textconv reads them, the text `git diff` prints. Stored versions pass through the smudge filter first. |
| Markdown and file previews | The same converted text. |
| External diff tool | Copies in checkout form, with Git's line endings and smudge filters. The viewer receives the file bytes without textconv. |
| Exported patches | The bytes Git stores, so the patch still applies. |

## What is unavailable

The rows of a converted diff are not the lines Git stores, so two features that address stored lines are off:

- **Line and hunk actions.** Stage, unstage or discard the file as a whole.
- **Blame annotations.** The **Blame** toggle is disabled, and its tooltip says why.

## Commands and temporary files

When preparing an external diff, GitComet checks the source of the active filter’s `smudge` and `process` commands. If a command comes from the repository and has no trusted alternative, GitComet stops before opening the viewer and shows how to approve the filter for that repository. Review the filter before granting consent. In a bare repository, each revision supplies its own `.gitattributes`.

For the diff pane, GitComet runs the commands your Git config names, as `git diff` would. GitComet switches off the [file monitor](file-monitor.md) for these reads. A stored version is converted once each time its diff is opened. The working file is converted again whenever the diff reloads.

The file list, the changed line counts and the text of a file without a textconv command skip filters that the repository's own config names. A file with such a filter can be listed as changed when only its timestamp is new. Git itself still runs these filters, such as when a diff opens, for Blame of the working file or when you stage. Filters in your user or system config always run.

Converted text is written to a private temporary file. GitComet deletes it when the diff that shows it closes, and does not write Git's `refs/notes/textconv` cache.
