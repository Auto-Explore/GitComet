# Git Activity

Git activity shows the output of Git hooks, Git LFS transfers and git-annex commands while an operation runs, and keeps it afterwards.

## Opening automatically

**Global Settings → Git activity → Open Git activity automatically** chooses when the
window opens without being asked for:

| Choice | Behavior |
| --- | --- |
| **When an operation starts** (default) | Opens as soon as an operation runs a Git hook, transfers LFS or annex content, or runs an LFS or annex command. |
| **When an operation fails** | Progress stays in a notice. The window opens when the operation fails, times out, or completes with a failed hook, in place of that operation's failure notice. |
| **Never** | Progress and results stay in notices. |

In every mode, the notices' **Open** and **View output** buttons and the activity
button in the status bar open the window. While another dialog is open, or after
the repository's activity was minimized, the window stays closed and the notice
offers it instead. A Git error that happens after every hook passed is reported
as an error notice in every mode.
