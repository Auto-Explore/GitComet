# GitComet WSL Testing

This guide covers the Linux build of GitComet running under WSLg and the
Windows build opening a repository on a WSL 2 share. For Linux tests, prefer
a repository on the distro filesystem, such as `~/src/repo`.

When both display sockets belong to WSLg, GitComet uses X11 for native window
management. Each window has one WSLg title bar. The repository tabs use the
full remaining row below it. A nested Wayland compositor or a forwarded X
display keeps the usual Linux backend selection.

To test WSLg's Wayland backend, launch with
`GITCOMET_DISABLE_LINUX_X11_FALLBACK=1 gitcomet`. This also disables automatic
fallback on a failed Wayland preflight. Wayland controls window positions.
GitComet can restore the size and provides its own title bar and resize edges
in this mode.

## Test Matrix

| Scenario | Expected result |
| --- | --- |
| Launch GitComet from a stock WSLg shell | The main window uses X11 and has one native title bar |
| Open enough repositories to fill the tab row | Tabs extend under the native buttons. There is no second set of controls or extra frame |
| Launch without GUI environment variables | Launch fails with a clear X11 / Wayland / WSLg message |
| Open a repo from the distro filesystem | Repo opens normally |
| Open a WSL 2 share in the Windows build | The change list refreshes on request and on window focus. [Smoke test](#windows-build-on-a-wsl-2-share) |
| Open a WSL 2 share with no `safe.directory` entry | It opens. The tab tooltip shows **WSL2 (*distribution*)**. [Git inside WSL](#git-inside-wsl-from-the-windows-build) |
| Status of a WSL 2 repository with an executable script and a symbolic link | Neither file is listed as modified |
| Commit in a WSL 2 repository with a `pre-commit` hook | The hook runs inside the distribution |
| Fetch a WSL 2 repository over HTTPS and over SSH | The distribution's credential helper and SSH keys are used. A prompt that GitComet answers still appears in GitComet |
| Interactive rebase in a WSL 2 repository | The plan applies, including rewording |
| Open the terminal for a WSL 2 repository | A shell in the distribution opens in the repository folder |
| Open a repository from a distribution that is stopped | The distribution starts and the repository opens after a short wait |
| Open a repository from a distribution that is not installed | Only that repository fails, with a message naming the distribution |
| Open a repo from `/mnt/c/...` | Best-effort behavior; note any slowdown or path issues |
| Trigger "Open Repository" | Native picker opens, or GitComet falls back to manual path entry |
| Open external URLs or file locations | Linux openers work via `xdg-open`, `gio open`, or `wslview` under WSL |
| Review changed files in an external window | Enter moves the keyboard to the diff and Escape returns it to the files |
| Move the main window and external diff, then reopen them | Each window returns to its own position in the saved workspace |
| Run `git difftool --gui` | Focused diff window opens |
| Run `git mergetool --gui` | Focused merge window opens |

## Windows build on a WSL 2 share

When GitComet opens a repository through `\\wsl.localhost\<distro>` or `\\wsl$\<distro>`, Windows does not reliably receive native file notifications for edits made inside WSL.

1. In a WSL 2 shell, create a disposable repository and print its Windows path.
   Use your home folder: `/tmp` is emptied when the distribution stops.

   ```bash
   watch_repo=$(mktemp -d ~/gitcomet-watch.XXXXXX)
   git init -q "$watch_repo"
   wslpath -w "$watch_repo"
   ```

   GitComet runs Git inside the distribution for this path, so it needs no
   `safe.directory` entry.

2. Open the printed path in the Windows build. Hover over **WSL** in the bottom bar.
   On a [supported distribution](wsl-repositories.md#linux-agent), check that the
   tooltip names your distribution and reports a connected agent. Switch to a
   Windows repository and check that the badge disappears, then switch back.
3. In the same shell, schedule a file creation and return to GitComet before it runs.

   ```bash
   (sleep 10 && touch "$watch_repo/manual-refresh.txt") &
   ```

   Keep GitComet focused. With a connected agent, `manual-refresh.txt` should
   appear automatically in **Unstaged** (**Untracked** in split view).
4. If the badge reports an unavailable agent, check for a crossed-out eye
   and a **Refresh** button. Click **Refresh** once. A single “Refreshing
   repository…” toast should appear, followed by the new file.
5. Wait at least five seconds after the last refresh. In the WSL shell, run
   `mv "$watch_repo/manual-refresh.txt" "$watch_repo/focus-refresh.txt"`.
6. Refocus GitComet. With either connection, the new name should replace
   the old one automatically. Only a manual refresh should show the toast.

The WSL share detection is in [`wsl.rs`](../crates/gitcomet-core/src/wsl.rs). The refresh controls are in
[`watch.rs`](../crates/gitcomet-state/src/model/watch.rs) and
[`status_view.rs`](../crates/gitcomet-ui-gpui/src/view/panels/layout/status_view.rs).

## Git inside WSL from the Windows build

GitComet runs Git for a repository on the WSL share inside its distribution
([details](wsl-repositories.md)). Use the repository from the smoke test above,
or create one in your home folder.

1. In the WSL shell, add an executable script, a symbolic link and a hook:

   ```bash
   cd "$watch_repo"
   printf '#!/bin/sh\necho hi\n' > run.sh && chmod +x run.sh && ln -s run.sh link
   git add -A && git commit -qm init
   printf '#!/bin/sh\ntouch hook-ran\n' > .git/hooks/pre-commit && chmod +x .git/hooks/pre-commit
   ```

2. Open the repository in the Windows build. Check that the tab tooltip shows
   **WSL2 (*distribution*)** and that neither `run.sh` nor `link` is listed as
   modified.
3. Edit `run.sh`, stage it and commit. Check that `hook-ran` appears as an
   untracked file: the hook ran inside the distribution.
4. Add a remote, then fetch over HTTPS and over SSH. Check that the
   distribution's credential helper and SSH agent are used.
5. Start an interactive rebase that rewords a commit. Check that the new
   message is applied.
6. Open the terminal panel. Check that it is a Linux shell in the repository
   folder.
7. In **Repository Settings → General**, set **Linux Git** to a path that does
   not exist and save. Fetch, and check that the error names that program.
   Clear the field and save again.
8. Run `wsl --terminate <distribution>`, then refresh. The repository should
   come back after a short wait. Open a copy of the share path with a
   distribution name that does not exist. Only that repository should fail,
   with a message naming the distribution.

## External diff keyboard focus

1. Open a repository with a commit that changes at least two files. Choose
   **Diff Panel: External Window** from the command palette.
2. Select the commit in History and press `Enter`. The diff opens as a preview.
   Press `Down` and check that the file list advances and the preview follows.
3. Press `Enter` on a file. The diff window should come forward. Press `Ctrl-F`
   and check that search opens in the diff.
4. Press `Escape` once to close search, then again to return to the file list.
   The same diff window should stay open. Repeat steps 2–4 without a mouse.
5. Minimize the diff, then press `Enter` in the file list. Check that the same
   window restores and receives the keyboard. Press `Escape` to return.
6. With the diff active, minimize the main window. Press `Escape` in the diff
   and check that the main window restores and the file list has focus.

## Window placement and pointer input

1. Drag the main window and diff by their native title bars to different parts
   of the desktop. Resize both by an edge and a corner. Click a file and
   select some text in the diff to check pointer alignment.
2. Close the diff, then reopen it by selecting another file. Check its position
   and size. Immediately try dragging and resizing it again.
3. Quit GitComet, reopen the same workspace and open the diff. Check both
   windows and repeat step 1. Repeat with a window against the top-left edge,
   with the main window maximized and after leaving fullscreen.
4. Take a screenshot with both windows restored. Check that the app fills the
   native frame with square corners. There should be one set of window
   buttons and no extra outline, rounded inset or shadow drawn by GitComet.
5. On Wayland, check that straight edges and corners still resize the window.
   Leave the position to the compositor.

GitComet restores X11 positions when it creates each window. Moving the
Windows RemoteApp proxy separately can leave WSLg routing pointer input to
the old location. Sessions saved with the previous Windows helper import
their old positions when the windows return to windowed mode.

## Keyboard integration

WSLg can ignore Linux activation requests between RemoteApp windows.
GitComet starts a small native foreground helper through WSL interop on the
first focus transfer. It is built from `crates/gitcomet-ui-gpui/src/view/wslg/focus.c`
and embedded in the Linux executable. It identifies windows by a temporary
unique title prefix, checks which window is in front and can restore a
minimized target. It never sets window geometry or runs PowerShell.

If keyboard switching fails, check `WSL_INTEROP` and that the distro can run
Windows executables. Source builds for x86-64 and ARM64 need Clang and the
Rust toolchain's `rust-lld` to include this helper. Without it, native Linux
focus handling still applies. Position restoration and resizing work
independently of interop.

## Host Setup

Run these commands in Windows PowerShell:

```powershell
wsl --install -d Ubuntu
wsl --update
wsl --shutdown
wsl -l -v
```

Expected:
- Your Linux distro is listed with `VERSION` = `2`.
- After `wsl --shutdown`, reopening the distro starts a fresh WSLg session.

## Distro Setup

Run these commands inside the WSL distro:

```bash
sudo apt update
sudo apt install -y git libxcb1 libxkbcommon0 libxkbcommon-x11-0 wslu
```

If you are building GitComet from source inside WSL, also install the development headers:

```bash
sudo apt install -y clang pkg-config libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev
```

If you are building from source, install the Rust toolchain normally for this repository before continuing.

## GUI Session Sanity Check

Still inside WSL, verify the session variables that GitComet uses to decide whether GPUI can launch:

```bash
echo "DISPLAY=$DISPLAY"
echo "WAYLAND_DISPLAY=$WAYLAND_DISPLAY"
echo "XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR"
```

Expected:
- `DISPLAY` may be set for X11-based sessions.
- `WAYLAND_DISPLAY` and `XDG_RUNTIME_DIR` should be set for Wayland-only WSLg sessions.
- If all three are empty, the positive launch tests should fail and the negative launch test below should match that behavior.

## Build GitComet

Use the Linux filesystem for the checkout when possible:

```bash
cd ~/src/GitComet3
cargo build -p gitcomet --features ui-gpui,gix
```

If your current checkout lives on the Windows filesystem, move or reclone it into the distro filesystem before running the WSLg tests.

The binary will be available at:

```bash
~/src/GitComet3/target/debug/gitcomet
```

## Main App Smoke Test

Create a disposable repository inside WSL and launch GitComet against it:

```bash
mkdir -p ~/src/wslg-smoke
cd ~/src/wslg-smoke
git init -b main
git config user.name "WSLg Test"
git config user.email "wslg-test@example.invalid"
printf "hello\n" > README.md
git add README.md
git commit -m "init"
~/src/GitComet3/target/debug/gitcomet ~/src/wslg-smoke
```

Verify:
- The main window opens.
- Keyboard and mouse input work.
- The repo loads without crashing.
- Closing and reopening the app from the same WSL shell continues to work.

## Repository Open Tests

From the running app:

1. Press `Ctrl-O`.
2. If the native folder picker opens, select `~/src/wslg-smoke` and confirm the repo loads.
3. If the native picker is unavailable in that WSLg session, confirm GitComet falls back to the manual repository path entry panel instead of failing silently.
4. Repeat with a repo stored under `/mnt/c/...` and note any behavioral differences.

The manual-entry fallback is part of the intended WSLg support because native pickers may not be available in every WSL desktop integration setup.

## External Opener Tests

Check which helpers are available:

```bash
which xdg-open || true
which gio || true
which wslview || true
```

From the app, trigger any action that opens a browser URL or reveals a file location.

Expected:
- `xdg-open` works when available.
- `gio open` works as a fallback when available.
- Under WSL, `wslview` from `wslu` is an acceptable fallback if the Linux desktop opener path is unavailable.

## Negative Launch Test

This validates the new launch guard and error message path.

Run GitComet with the GUI variables removed:

```bash
env -u DISPLAY -u WAYLAND_DISPLAY -u XDG_RUNTIME_DIR \
  ~/src/GitComet3/target/debug/gitcomet
```

Expected:
- GitComet exits immediately.
- The error mentions the missing GUI session and, under WSL detection, references WSLg / `WAYLAND_DISPLAY` or `DISPLAY`.

## Difftool Smoke Test

Configure the local repo to use the built GitComet binary, then open a GUI diff:

```bash
cd ~/src/wslg-smoke
~/src/GitComet3/target/debug/gitcomet setup --local
printf "second line\n" >> README.md
git difftool --gui -y HEAD -- README.md
```

Expected:
- Git starts the GitComet GUI difftool path.
- A focused diff window opens under WSLg.

## Mergetool Smoke Test

Create a simple conflict and run the GUI mergetool:

```bash
mkdir -p ~/src/wslg-merge-smoke
cd ~/src/wslg-merge-smoke
git init -b main
git config user.name "WSLg Test"
git config user.email "wslg-test@example.invalid"
printf "base\n" > conflict.txt
git add conflict.txt
git commit -m "base"
git checkout -b feature
printf "feature\n" > conflict.txt
git commit -am "feature change"
git checkout main
printf "main\n" > conflict.txt
git commit -am "main change"
~/src/GitComet3/target/debug/gitcomet setup --local
git merge feature || true
git mergetool --gui
```

Expected:
- Git detects the conflict.
- GitComet opens the focused GPUI merge window under WSLg.

## Troubleshooting

- If no window appears, rerun `wsl --update` and `wsl --shutdown` from PowerShell, then reopen the distro.
- If launch fails immediately, check `DISPLAY`, `WAYLAND_DISPLAY`, and `XDG_RUNTIME_DIR` in the WSL shell you launched from.
- If browser or file-manager actions fail, install `wslu` and verify `wslview` is present.
- If repo access is unreliable or slow, move the test repo from `/mnt/c/...` to `~/src/...`.
- If `Ctrl-O` does not show a native picker, the manual path entry fallback is the expected behavior, not a failure by itself.

## Record Results

When filing a regression or support note, include:
- Windows version
- WSL version output from `wsl -l -v`
- Distro name and version
- Values of `DISPLAY`, `WAYLAND_DISPLAY`, and `XDG_RUNTIME_DIR`
- Whether the repo lived under `~/...` or `/mnt/c/...`
- Whether `xdg-open`, `gio`, and `wslview` were present
- Which test case failed and the exact stderr output
