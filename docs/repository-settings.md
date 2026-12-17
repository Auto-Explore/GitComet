# Repository settings

Choose **Repository Settings** in the application menu to edit the active repository. The command appears directly below **Global Settings**. With no active repository, the repository command is disabled.

To edit a different checkout, open **Global Settings → Workspaces**, select a workspace, and click the cog on a repository row. The list shows each checkout’s name and path in tab order. You can also right-click a tab or a repository in the picker and choose **Repository Settings…**. This works for open, pinned, and recently closed repositories.

Repository Settings opens in a separate window. Its title shows the full path of the checkout you’re editing. You can edit names in saved workspaces without opening them. If a checkout is unavailable, restore access to the folder and return to Workspace Settings to refresh the list.

In **General**, enter a **Repository name** and press Enter or click **Save**. Clear the field and save to return to the folder name. The sidebar search filters repository settings. Searching keeps any unsaved name in place.

Home and the repository picker show the new name alongside the checkout path. Search by either the display name or the original folder. The picker’s **Name (A–Z)** order uses display names. **Path (A–Z)** still sorts by checkout path.

The name belongs to the local clone. All workspaces and linked worktrees that use it share the name. For example, if you name the main checkout `Comet`, a linked checkout in `Comet-feature` appears as **Comet · Comet-feature**. Another clone of the same remote keeps its own name.

GitComet stores this preference on your computer. Renaming a repository leaves the folder, Git configuration, remotes, and workspace titles unchanged. You can still see the checkout path by hovering over its tab.

## Git Flow

Select **Git Flow** below **General** in the sidebar. For an open repository, this page offers **Set up…** or **Settings…**. The [Git Flow editor](git-flow.md#set-up-and-settings) opens in the selected checkout’s window. If that window stays behind Repository Settings, choose **Show window** or switch to the workspace named in the Git Flow section. Those settings live in the clone’s Git configuration. Each worktree can have its own `.gitflow` file and paused operations.

If the checkout is closed, choose **Open workspace** to restore its saved workspace or **Open repository** to reopen a checkout from the picker. For an inactive tab, choose **Activate repository**. Return to Repository Settings once the checkout has loaded. If a read failed, choose **Refresh** to retry.

The checkout path on the Git Flow page tells you which worktree’s `.gitflow` the editor uses. If you have an unsaved name, save it or discard the draft before switching to another worktree.

Opening a repository can load shared settings from `.gitflow`. Editing the display name alone leaves Git Flow untouched.
