# Repository settings

Choose **Repository Settings** in the application menu to edit the active repository. The command appears directly below **Global Settings**. With no active repository, the repository command is disabled.

To edit a different checkout, open **Global Settings → Workspaces**, select a workspace, and click the repository row or its cog. The list shows each checkout’s name and path in tab order. You can also right-click a tab or a repository in the picker and choose **Repository Settings**. This works for open, pinned, and recently closed repositories.

Repository Settings opens in a separate window. Its title shows the full path of the checkout you’re editing. You can edit settings for checkouts in saved workspaces without opening them. If a checkout is unavailable, restore access to the folder and return to **Global Settings → Workspaces** to refresh the list.

Use the sidebar to switch between **General**, **Git Flow** and **Links**. Searching or switching sections keeps your drafts. Each section saves its own changes.

## General

Enter a **Repository name** and press Enter or click **Save**. Clear the field and save to return to the folder name.

Home and the repository picker show the new name alongside the checkout path. Search by either the display name or the original folder. The picker’s **Name (A–Z)** order uses display names. **Path (A–Z)** still sorts by checkout path.

The name belongs to the local clone. All workspaces and linked worktrees that use it share the name. For example, if you name the main checkout `Comet`, a linked checkout in `Comet-feature` appears as **Comet · Comet-feature**. Another clone of the same remote keeps its own name.

To give a [worktree tab group](appearance-and-push.md#repository-tabs) a different name in one workspace, use **Global Settings → Workspaces → Tab groups**. The repository name still appears in Home, the picker and other workspaces.

GitComet stores this preference on your computer. Renaming a repository leaves the folder, Git configuration, remotes, and workspace titles unchanged. You can still see the checkout path by hovering over its tab.

## Git Flow

After the first commit, choose a preset, review the base branches and branch types, and click **Set up**. If the clone already uses Git Flow, edit its settings or choose **Presets** to preview a different set of branches. Click **Save** to apply your changes. **Revert** reloads the saved settings.

Git Flow writes the clone’s Git configuration. Linked worktrees share these settings. **Use the team's settings** and **Save to .gitflow** use the file in the checkout shown in the window title. Save or revert your edits before using either action. If GitComet can’t read the file, you can still edit the clone’s settings. Fix the file and reopen the Git Flow section to share settings again.

See [Git Flow setup](git-flow.md#set-up-and-settings) for presets, branch creation and [trusting paths in .gitflow](git-flow.md#gitflow-and-trust).

## Links

Issue numbers in commit messages already open on the site that hosts the repository, as [Links in commit messages](appearance-and-push.md#links-in-commit-messages) describes. Add a link here for a tracker somewhere else, such as Jira:

1. In **Prefix**, enter what your messages write before the number, such as `ABC-`. Capitals and spaces count.
2. In **Address**, enter the issue’s web address with `{id}` where the number goes, such as `https://example.com/browse/ABC-{id}`.
3. Press Enter or click **Add**. The link is saved right away.

To remove a link, hover over its row and click the cross. To change one, remove it and add it again.

A link for `#` or `!` replaces the hosting site’s address for that sign. GitComet stores the links on your computer. All workspaces and linked worktrees that use the clone share them.
