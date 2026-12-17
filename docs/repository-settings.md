# Repository settings

Open **Settings → Workspaces**, select a workspace, and click the cog on a repository row. The list shows each checkout’s name and path in tab order. You can also right-click a repository tab and choose **Repository Settings…**.

Repository Settings opens in a separate window. You can edit names in saved workspaces without opening them. If a checkout is unavailable, restore access to the folder and return to Workspace Settings to refresh the list.

Enter a **Display name** and press Enter or click **Save**. Clear the field and save to return to the folder name.

The name belongs to the local clone. All workspaces and linked worktrees that use it share the name. For example, if you name the main checkout `Comet`, a linked checkout in `Comet-feature` appears as **Comet · Comet-feature**. Another clone of the same remote keeps its own name.

GitComet stores this preference on your computer. Renaming a repository leaves the folder, Git configuration, remotes, and workspace titles unchanged. You can still see the checkout path by hovering over its tab.
