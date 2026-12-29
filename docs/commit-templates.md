# Commit templates

When Git's `commit.template` names a file, the commit box starts with its text. So does the Commit Changes dialog. The first line goes to the Summary and the rest to the Description.

Set it for one repository, or for all of them with `--global`:

```sh
git config commit.template .gitmessage
git config --global commit.template ~/.gitmessage
```

A relative path starts at the root of the worktree.

## What fills the box

The template appears when you open or switch to a repository with no message in progress, and again after each commit. When you check out another branch or change the file, the box follows as long as you have not written in it. GitComet reads the file again with the rest of the repository's state, such as after an action or when you return to the window.

What you write is never replaced by a template. If you clear the box, it stays clear until you commit, switch tabs, turn Amend on and off again, or the template's text changes. The text changes when you edit the file, or when a checkout gives a placeholder another value.

Commit stays off while the box holds only the template, as Git refuses to commit an untouched one.

Amend shows the last commit's message instead. A merge or a staged revert brings its own message, in the box and in the dialog.

## Branch and ticket

GitComet fills in two placeholders:

| Placeholder | Becomes | On `feat/ABC-123-login` |
| --- | --- | --- |
| `{branch}` | The checked-out branch's name | `feat/ABC-123-login` |
| `{ticket}` | The first ticket key in that name, or else its first number of two or more digits | `ABC-123` |

A placeholder with nothing to fill in is removed, along with a following `: ` or space. This happens to `{ticket}` when the branch names no ticket, and to both while HEAD is detached.

These are GitComet's own. Git in a terminal shows them as written.

## Comments

Lines that start with Git's comment character, `#` unless `core.commentChar` says otherwise, are left out, as Git leaves them out of the commit. With `core.commentChar=auto` Git keeps them, so they stay.

## When a template is ignored

The box starts empty if the file is missing, is larger than 64 KiB or is not UTF-8 text. GitComet writes the reason to its standard error output rather than interrupting you, since a template set for all repositories can be missing in one.
