# File management and Documents

The Files sidebar operates on the working tree. Historical views are revision
previews; the only change they make is **Restore to this commit**. File operations
do not stage changes.

## Deleting files from the changes list

Right-click a file in Staged, Unstaged, or Untracked and choose **Delete file**.
If the file belongs to a selection, the menu shows the selected count. Review the
paths and choose **Move to Trash**. Cancel keeps the files and the selection.

This removes the working copy and keeps any staged content in the index. For
example, deleting a partially staged file leaves the staged edits in place and
shows an unstaged deletion. Use Undo in the Files sidebar to restore the working
copy. Folders, submodules, unresolved conflicts, and missing files cannot be
deleted through this action.

**Discard changes** has a red icon because it can permanently remove local
edits. The same color marks discard actions for selections, folders, unsaved
edits, lines, and hunks.

## Restoring files to a commit

Right-click a file or folder at a commit and choose **Restore to this commit**.
The entry is in the commit's file list, in Files while it shows a commit, and in
File history. In the commit's file list it covers the selected files, or the
folder's listed files. In Files, a folder covers everything the commit has in it.

The files get the content they have in that commit. Tracked files the commit does
not have are removed, and untracked files in a folder are kept. In File history,
a file renamed since comes back under the name it had, beside the renamed file.
Nothing is staged or committed, so you can review the result, stage part of it or
discard it.

The confirmation lists the files that would be deleted and the files whose
unstaged changes would be lost. If that list has grown by the time you confirm,
nothing is restored. Files marked `assume-unchanged` or `skip-worktree` are
always listed, because Git does not report edits in them. Conflicted files and
submodules cannot be restored this way.

## Explorer

Click a file to preview it. Click a folder or its chevron to expand or collapse it
while preserving the file selection. Ctrl/Cmd-click toggles selection; Shift-click
selects a range, including folders, without toggling expansion. Right-clicking an
item in the selection preserves the selection. Keyboard focus is independent of
selection.

The context menu provides New File, New Folder, Cut, Copy, Paste, Duplicate,
Rename, Add to .gitignore, Trash, and Delete permanently. Creation and rename use
inline entry with Enter to accept and Escape to cancel. Root menus provide
creation and paste. Tracked files cannot be added to .gitignore through this menu;
directory rules cover untracked contents and future files without changing the
index.

| Action with explorer focus | macOS | Windows / Linux |
| --- | --- | --- |
| Copy / Cut / Paste | Cmd-C / Cmd-X / Cmd-V | Ctrl-C / Ctrl-X / Ctrl-V |
| Move previously copied files here | Cmd-Option-V | Cut, then Paste |
| Duplicate | Cmd-D | Ctrl-D |
| Select all visible rows | Cmd-A | Ctrl-A |
| Rename | F2 | F2 |
| Toggle the focused folder | Enter or Space | Enter or Space |
| Preview the focused file | Enter | Enter |
| Move focus and selection | Up / Down / Home / End | Up / Down / Home / End |
| Extend selection | Shift + navigation | Shift + navigation |
| Move focus without changing selection | Cmd + navigation | Ctrl + navigation |
| Expand / collapse or navigate folders | Right / Left | Right / Left |
| Undo / Redo file operation | Cmd-Z / Cmd-Shift-Z | Ctrl-Z / Ctrl-Shift-Z or Ctrl-Y |
| Trash / permanent deletion | Delete / Shift-Delete | Delete / Shift-Delete |
| Cancel inline entry, pending cut, or transfer | Escape | Escape |

These bindings are scoped to explorer focus. Text editing and terminal bindings
remain available in their respective controls. Hidden files are visible by
default, ignored files are hidden, and `.git` stays hidden. The Hidden and Ignored
buttons change visibility. Explicit search can load ignored subtrees in the
background. Opening a hidden or ignored file explicitly reveals it.

In search results, a folder opens or closes with Space, Enter or a click.
Those changes only affect the current results. Stepping through matches
or changing the search opens the folders again. Clearing the search brings
back the folder layout you had before searching.

Copy and Cut use the selected items, falling back to the focused item when nothing
is selected. Paste uses the focused folder, the focused file's parent, or the
repository root. Clicking empty explorer space focuses the root. This lets you
select files, click a destination folder, and copy/paste without losing the selection.
Context-menu commands use the clicked location. Native file clipboard contents
from other applications can also be pasted.

Copy/paste uses saved disk contents. Pending cut items and descendants of cut
folders are muted and marked until completed or cancelled. A folder receives
items inside it; a file targets its parent; empty explorer space targets the
repository root. During internal or external dragging, the destination folder and
its visible descendants are highlighted together. Hovering expands folders and
scrolls near viewport edges.

Internal dragging moves by default; Ctrl on Windows/Linux or Option on macOS
selects Copy. Incoming desktop file drops copy by default; Shift requests Move.
Desktop clipboard payloads must contain native files, not plain text paths.
Copying into the same folder or duplicating creates `name copy.ext`, followed by
numbered variants. A move to the current location does nothing. Other collisions
offer Keep Both, Replace, Skip, or Cancel; directory collisions also offer Merge.

## Closing during a delete

Closing a window, deleting its workspace or quitting while a delete is running
opens a dialog instead. It lists each file or folder being moved to Trash or
deleted permanently, and each worktree being removed. Closing a window lists
that window's deletes. Quitting also lists deletes in other windows and
worktree removals still running after their windows closed.

| Row shows | Meaning |
| --- | --- |
| Spinner | The delete is still running. |
| Check mark | It finished. |
| Warning icon and **failed** | It did not complete. |
| Warning icon and **stopped** | It was cancelled before it completed. |

**Cancel** or Escape calls off the close. Running deletes carry on, except file
deletes you have already stopped. The dialog stays open after the last delete
ends, and nothing closes until you choose.

While a delete is running, the red button reads **Close anyway**, **Quit
anyway** or **Delete anyway**. It stops the running file deletes, reads
**Stopping…** until they have stopped, and then closes. The worktree removal
Git is running cannot be stopped, so the close does not wait for it. Removals
run one at a time. When the app quits, it drops removals that have not
started. This also applies if closing the last window quits the app.

Once nothing is running, the button reads **Close window**, **Quit** or
**Delete workspace**. The close then goes on to its other checks, such as
unsaved edits. If another delete starts during those checks, the app asks
about it before closing.

## Documents

The bottom-bar Documents button is available without an open repository. It
opens a searchable picker above the button with unsaved and recent documents,
an Open File button for the system dialog, and Save All while anything is
unsaved. Typing an absolute or `~/` path offers to open that path directly.
Each recent entry can be removed from its row or its context menu. History
contains up to 50 normalized absolute paths, shared across windows and
persisted in the session file. Removing history never deletes files. Missing
entries remain removable and report an error when opened.

Opening a file discovers its owning repository, including nested repositories
and linked worktrees. GitComet prefers an existing tab in the current window,
then another window, and opens the repository when needed. The working-tree
explorer reveals the file. Files outside repositories open in the document
viewer. With a repository open, the viewer takes the main content area and the
sidebar, details pane and action bar stay visible; without one it fills the
content card. The viewer header shows the file name and a selectable absolute
path. Text has line numbers, syntax highlighting and a Wrap toggle (on by
default for prose such as Markdown), plus Edit, Discard, Save and Save As;
image and binary previews use the existing restrictions.

The viewer's close button, selecting a repository tab, or opening a file or
commit in the repository restores the repository canvas. Unsaved standalone
buffers remain available above recent documents even after history removal or
eviction. A multiple-file drop records every successful file and displays the
first one; later background replies cannot steal focus after another navigation.

## Image previews

Image files, image diffs, and image conflict previews support zoom and pan.
The bottom bar provides Fit, Actual size, zoom steps from 1% to 6400%, and sampling
controls. At 100%, one original image pixel occupies one physical screen pixel,
independently of the application's UI scale. Drag or scroll to pan; hold Ctrl or
Cmd while scrolling to zoom around the pointer. Double-click to fit.

Auto uses the selected smooth filter below 300% and nearest neighbor at 300%
and above. Smooth always uses Spline36, Robidoux, or Hann; Pixels always uses
nearest neighbor. At 100%, all modes preserve original pixels. The default is
Auto with Spline36. Sampling choices are shared across windows and repositories
and survive restart. SVG previews remain vector-rendered and have no raster
sampling selector. ICO files do not enlarge automatically in Fit mode.

SVG text uses system and bundled fonts. Filtered SVGs render as a whole before
tiling so shadows and offsets cross tile boundaries correctly. If that render
would exceed the 16 MiB raster limit, the bounded preview remains visible with
a detail-unavailable message; zooming out restores detailed rendering.

Comparison panes share zoom and pan by default, with their top-left source
coordinates aligned. Click Linked zoom & pan to inspect each pane independently:
each image gets its own zoom percentage, zoom menu, Fit, and Actual size controls
beneath it. Actual size sets zoom to 100%; Fit sizes the image to its pane.
Linking again uses the last image you adjusted. Opening another file resets to
Fit and Linked zoom & pan.
For animated GIF and WebP files, Pause to inspect freezes the displayed frame
and loads its original pixels; Resume returns to the bounded animation preview.
With reduced motion turned on, animations stay on one frame at full detail and
have no Pause control.
If the visible image exceeds the 64 MiB tile cache, central tiles retain full
detail and peripheral areas use the smaller preview. Reducing the pane size
allows the entire view to fit within that budget.

### Comparing two images

When both revisions have an image, the bottom bar offers three views.

| View | What you see | Controls |
| --- | --- | --- |
| **Side by side** | The old and new images in separate panes. This is the default. | Use **Linked zoom & pan** to switch between shared and independent controls. |
| **Swipe** | A (before) on the left of the divider and B (after) on the right. | Drag the divider to reveal more of either image. Left and Right move it by 2 percentage points. |
| **Transparency** | A blend of the two images. At 0% you see only A. At 100% you see only B, including its transparent areas. | Click or drag the slider. Left and Right change the share of B by 5 percentage points. |

Use Tab to focus the divider or slider. Home and End take it to either end.
Double-click to return to 50%. Opening a different file resets both positions.

Swipe and Transparency align the images at their top-left corners. Zoom, pan
and pause affect both images together. Fit uses the maximum width and height
across the two images. Swipe loads detail only for the visible part of each
image.

Added or deleted images and standalone files show one image. Conflict previews
keep their separate panes.

### Transparency grid

Turn on **Transparency grid** to see a checkerboard through transparent pixels
in raster images and SVGs. The grid works in all three views, standalone files
and conflict previews. Its squares stay the same size as you zoom. With the
grid off, SVGs have a white background.

GitComet remembers the comparison view and grid setting across windows,
repositories and restarts.

## Diagram previews

Mermaid files (`.mmd`, `.mermaid`) and Mermaid code blocks in Markdown previews
render as diagrams. A code block counts as Mermaid when its info string names
`mermaid` (also as `language-mermaid` or `{.mermaid}`), or when it has none and
its source reads as a Mermaid diagram.

- **Size**: a diagram in a Markdown preview shows at its full height at 100%.
  One taller than 320 px has a **Collapse diagram** bar under it that folds it
  to 320 px; **Show full diagram** opens it again. Collapsing a diagram whose top
  has scrolled out of view scrolls it back into view.
- **Preview | Code**: the toggle above each Markdown diagram switches between the
  diagram and its source. This choice and the collapse are kept for the session
  per diagram source, so a diagram opens the same way after scrolling away, an
  edit above it, or in another view of the same source.
- **Zoom**: Ctrl or Cmd while scrolling zooms around the pointer, from 50% to
  400%, one step per wheel notch or per 40 px of trackpad scrolling. Zooming
  pans inside a Markdown diagram and leaves its height alone. Double-click
  returns to 100%.
- **Pan**: drag the diagram, or use the scrollbars that appear along each edge
  the diagram runs past. A sideways swipe or Shift while scrolling pans
  horizontally; in a Mermaid file, plain scrolling pans vertically too, while in
  Markdown it scrolls the document. A diagram that fits its box stays inside it.

## Filesystem service and recovery

`gitcomet-core::filesystem` owns typed requests, cancellation, progress, per-item
results, path mappings, disk versions, and a session journal of 100 logical
operations. `gitcomet-state` submits work through a shared filesystem executor.
The process-wide filesystem lock also coordinates editor saves across windows.
Editors pause and drain outstanding saves before operations, then adopt successful
path mappings before saving resumes. Saving checks the disk version loaded by
the editor; newer external bytes require a conflict decision.

Transfers enumerate actual contents, preserve links and executable permissions,
and reject protected repository roots, Git metadata, nested repositories, and
submodule boundaries. Replacements retain the old destination before installing
new data. Cross-filesystem moves finish the copy before source removal.
Cancellation leaves completed items available to Undo. Undo and Redo verify
current contents, identities, and parent boundaries before reversing a step.
Conflicting later changes are preserved and the operation remains retryable.

Native Trash uses an exact restore receipt. A Trash error never triggers
permanent deletion. Permanent deletion requires confirmation and has no Undo.
Operations completed by another application are outside GitComet's journal.
For incoming local Linux file URLs, GitComet performs the move and acknowledges
the native transfer after completion; native completion alone does not remove
the source file.

Rollback storage uses `.gitcomet-operation-*` directories on the affected
filesystem. GitComet tries the temporary directory, the app state directory,
the repository's Git directory and the affected parent in that order. On
Linux, it checks mount IDs when available so Undo can restore files in a
bind-mounted worktree even when Trash is on a different mount.

Before moving retained data, `recovery.log` records both native paths with
percent-escaped native path bytes. Recovery data survives an interrupted
process or an unsuccessful rollback. Neither the log nor the renames are
synced to disk. After a power loss the log can include moves that never
finished. To recover manually, inspect the recorded paths and retain
conflicting current files before restoring parked items. GitComet does
not replay the session journal after restart.

## Verification and native acceptance

Filesystem tests cover recursive transfers, conflict decisions and merges,
permissions, links, native filenames, case-only renames, cancellation, protected
paths, later external changes, journal bounds, and interrupted batches. UI/state
tests cover selection and focus, clipboard ownership, document routing and
history, missing files, unsaved buffers, and autosave coordination during rename.

Run normal checks with:

```sh
cargo test --workspace --no-fail-fast
cargo test --workspace --all-features --no-fail-fast
cargo fmt --all --check
cargo fmt --manifest-path crates/gitcomet-filesystem-native/Cargo.toml --check
cargo clippy --workspace --all-targets --all-features
```

The native Trash tests are opt-in because they use the current user's
Trash. The cross-filesystem test uses `/dev/shm` on Linux when it is a distinct
filesystem:

```sh
cargo test -p gitcomet-core native_trash_restores_the_exact_entry -- --ignored
cargo test -p gitcomet-core native_worktree_trash -- --ignored
cargo test -p gitcomet-core cross_filesystem_move_and_its_undo_redo
```

To check a Linux bind mount with Bubblewrap, mount a temporary directory
over itself. The test creates a worktree under `/tmp` and a private Trash
under `TMPDIR`. The two directories have the same device number and distinct
mount IDs. The test moves the file to Trash and restores it with Undo.

```sh
scratch=$(mktemp -d /tmp/gitcomet-undo.XXXXXX)
bwrap --bind / / --dev /dev --bind "$scratch" "$scratch" --setenv TMPDIR "$scratch" \
  cargo test --locked --profile ci-test -p gitcomet-core --lib worktree_trash_preserves_undo_across
rmdir "$scratch"
```

Both GPUI dependencies use the same published commit. Platform implementation and
CI results are in [GPUI PR #16](https://github.com/Havunen/gpui-ce/pull/16).

The implementation was exercised against real Nautilus on an isolated X11
display: clipboard copy/cut in both directions, conflict cancellation, outbound
dragging, inbound file/folder drops, receiver-owned Move/Undo/Redo, and document
opening. Linux Trash restoration and cross-filesystem Move/Undo/Redo were also
exercised. GPUI's native CI runs cover Windows, macOS, Wayland, and X11 builds and
automated tests. Finder, Windows
Explorer, Dolphin, WSLg, and a real Wayland desktop still require their manual
acceptance passes; a successful build does not substitute for those transfers.

The September 10, 2026 workspace run passed 6,420 tests, with 16 ignored. The final
UI run against the published GPUI pin passed 3,617 tests, including the added
native move acknowledgement/Undo regression, with four ignored. The
all-features run reached 6,650 passes and 23 failures in the optional row benchmark
tests. An untouched checkout at `5d11e006` reproduced 22 of those failures; the
remaining prepared-conflict wrap-offset test passed in isolation. Workspace
Clippy passed with existing warnings. The strict Clippy commands used by the
repository's Rust CI passed. The broader all-targets/all-features `-D warnings`
command also encounters warnings in existing tests and benchmark code.

For each desktop, test both directions, multiple files and folders, Copy versus
Move, cancellation, clipboard replacement, conflicts, source removal exactly
once, and Trash restoration. Include hidden files, links, and unsaved editors.
