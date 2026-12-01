# Appearance and push options

In **Settings → Appearance**, choose **Compact**, **Comfortable** or **Spacious**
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

UI scale is per window. **Default UI scale** in Settings → General is the scale
new windows open at. In a main window, zoom it on its own with Ctrl/Cmd +, - and
0, Ctrl/Cmd + scroll, or the zoom button in its status bar; Ctrl/Cmd 0 or the
menu's **Reset Zoom** returns it to the default. Extension pop-outs follow their
main window's zoom. A window's own zoom lasts until it closes; only the default
is saved.

Window title bars are the one exception to all three. A title bar shares its row
with the operating system's own window controls, which do not resize, so the
bar, its buttons and the repository tabs hold a single size at every density,
font size and UI scale. This applies to the Settings window's header too, and on
macOS the traffic lights are centred on that same fixed bar. The window frame's
resize border is not part of this and still follows the UI scale.


## Font fallbacks

GitComet can display several scripts in the same name, commit message, or line
of code. It tries the selected UI or editor font first, then your fallback fonts
in order, then the bundled Plex Sans Arabic, Plex Math, and Noto Sans CJK
faces, followed by the operating system's fallback fonts.

Open **Settings → Appearance → Typography → Fallback fonts** to search and add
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

## Git log graph

**Settings → Git Log → Show graph gradient** controls the lane-colored fade beside
the graph. It is on by default. Changes apply immediately across open windows
and are saved across restarts. Turning it off keeps the graph, commit color
borders, branch colors, and history mode intact.

When on, the gradient follows each window's effective theme. Theme authors can
adjust or disable it with [`graph_fade_opacity`](themes.md#graph-gradient).

## History context menu

Right-click anywhere on a history row, including its branch and tag badges, to
open the same menu. It includes commit actions and named groups for each local
branch, remote branch and tag on that commit. Expand a group to act on that ref;
only one group opens at a time. Sidebar ref menus remain specific to their ref.

Use Up/Down to navigate, Right to expand, Left to collapse, Enter/Space to
activate and Escape to close and return focus.

## Push with tags

The Push dropdown has two additional actions:

- **Push with annotated tags** pushes the current branch and missing annotated
  tags reachable from it (`--follow-tags`). Lightweight tags are excluded.
- **Push with all tags** pushes the current branch and all local tags, including
  lightweight tags and tags outside that branch (`--tags`).

Both show a background preview of new tags for the selected destination.
Up-to-date tags are excluded from the count; conflicting tags are listed
separately. Hover for tag names or choose **View tags to push…** to search the
full list. Multiple push URLs are checked and tag names are counted once.

Previews use a cancellable Git dry run without hooks, signing or authentication
dialogs. If a preview needs credentials or cannot reach the remote, it shows
**Preview unavailable** and you can still push. The real push uses normal
authentication, hooks and signing, and keeps the chosen tag option when setting
an upstream or retrying authentication. The option applies to that push only.

The remote can change after a preview. Conflicting tags are not force-updated.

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
