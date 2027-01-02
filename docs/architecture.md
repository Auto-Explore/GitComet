# Architecture

GitComet separates Git contracts, application state, and GPUI presentation, with explicit owners for repository work and editable documents.

The [review verification notes](review-verification.md) link the regression tests and measurements behind these decisions.

## Crate boundaries

The [workspace layout](../CONTRIBUTING.md#workspace-layout) lists each crate's role. `gitcomet-base` holds product identity, per-user directories and instrumentation without Git domain types, so the UI kit builds on it rather than on core. `gitcomet-core` re-exports those modules and defines domain types and service contracts; `gitcomet-git-gix` implements those contracts using gix and Git subprocesses. `gitcomet-state` depends on core and receives its backend through the service traits. The GPUI host composes state, reusable UI components, and compiled-in extensions.

Products launch through [`AppLaunch`](../crates/gitcomet-app/src/lib.rs) or [`UiLaunch`](../crates/gitcomet-ui-gpui/src/app/launch.rs). Extensions use [`gitcomet-extension-api`](../crates/gitcomet-extension-api/src/lib.rs), including weak window and repository handles; its contract does not depend on the UI host. The [example product](../crates/gitcomet-extension-example-app) exercises these public interfaces in its own build context.

The extension [`Registry`](../crates/gitcomet-extension-api/src/registry.rs) validates key chords and optional context predicates with GPUI's parsers before keymap installation. Invalid contexts join the existing registration errors, preserving declaration order and reporting all registration problems together.

A [canvas overlay](../crates/gitcomet-ui-gpui/src/view/canvas_overlays.rs) replaces one repository's main slot with an extension's view, at most one per repository, while the action bar, sidebar, details, bottom panel and status bar stay. History or the selected repository view stays built behind it and is drawn again unchanged when the overlay hides; showing and hiding never emit `ViewChanged` or `MainViewChanged`. Anything that asks for the main canvas hides it: a view tab, including the one behind, navigation, Back, choosing a commit or file (the one shown included), or a document taking the slot. Background changes such as reloads never do.

Extension commands declare working-file access with `CommandDescriptor::requiring_working_tree()`. The default requirement permits repository-only and generic commands in bare mode. The host applies declared requirements in palettes, menus and deferred key-command dispatch, then rechecks the selected repository before invoking the handler. Backend guards also protect extensions that obtain an `Arc<dyn GitRepository>` directly. Extensions can place the mode indicator with `BuiltinBarItem::RepositoryMode`; its default location is `ActionBarStart`, beside `Worktree`, and it remains visible in extension repository views.

[Dependency checks](../scripts/ci/boundaries.py) enforce the layering across normal and build dependencies, and [a grammar check](../scripts/ci/grammar_symbols.py) fails when two linked crates define the same tree-sitter language. GPUI revisions and gix features are selected in the [workspace manifest](../Cargo.toml); local dependency patches and grammar changes are documented in [vendor/README.md](../vendor/README.md).

The [repository tab order](../crates/gitcomet-state/src/model/repo_tabs.rs) groups open checkouts by their shared Git directory. The first open tab for a repository determines the group's position. Cycling through tabs and choosing a neighbor after closing a tab use this order. The session keeps the original order in `AppState.repos` until a [drag changes the order](../crates/gitcomet-state/src/store/reducer/repo_tabs.rs).

Inactive tabs restored from a session use the [background repository lookup](../crates/gitcomet-ui-gpui/src/view/repository_names.rs) to find their Git directory and read the branch from a symbolic HEAD. A result only applies to the same tab lifetime and checkout path. Opening the checkout replaces this temporary identity with the live repository information. The tab strip prefers a live HEAD or a sibling's worktree listing over the restored branch.

Back and Forward follow repository tabs, view tabs, History steps and deliberate visits inside extension views on one timeline per window. Closing a repository removes its visits. Canvas overlays and standalone documents sit outside the timeline. [Window timeline](../crates/gitcomet-ui-gpui/src/view/nav_timeline.rs)

Holding or right-clicking Back or Forward lists the places it leads to. Each row names its repository, plus its view when that is an extension view. An extension that calls `Registrar::name_history_places` names History too. [Place names](../crates/gitcomet-ui-gpui/src/view/nav_timeline_host/menu.rs)

### History visits

Each window keeps a [diff position](../crates/gitcomet-ui-gpui/src/view/nav_timeline_host/diff_visits.rs) with the visit being left. Back, Forward and menu jumps resolve the saved file, side, line and offset against the [current layout](../crates/gitcomet-ui-gpui/src/view/panes/diff/file_place/viewport.rs). Independent split columns can keep different positions. Rendered Markdown preserves its document offset. A fresh selection starts normally. Dropping a visit also drops its position.

A stream first brings the saved section into the visible range, then restores its line once that section has rows. If a short final file shared the screen with the preceding file, the active file keeps its place below the top of the viewport. An expanded long diff reopens without expanding its neighbors. If the file list is still loading, the store checks the restored selection against the incoming list. A newer selection or a manual scroll takes priority. With the stream turned off, the window can request the file it last showed in the same list. Paths in a mutable working tree need a current list to confirm membership.

The window timeline and each repository’s built-in History keep at most 64 entries. A History visit names the root or an exact snapshot entry ID within that open repository’s lifetime. When History rewrites a step in place, such as when a Ctrl- or Cmd-click adds a commit to the selection, its visits follow the rewrite. A new visit after Back truncates the Forward branch. [History snapshots](../crates/gitcomet-state/src/model/navigation.rs)

Each menu row keeps its visit ID through renames and position changes. If that visit disappears before activation, the current selection stays in place.

A known rename within the repository preserves a working-directory preview or editor visit. Deleting the file or moving it outside the repository retires that visit, even if a different file later appears at the same path. Undoing that deletion or move brings the visit back. A visit to committed content still opens its recorded revision. [Filesystem changes](../crates/gitcomet-state/src/store/reducer/filesystem.rs)

Data an extension keeps with a History visit lives as long as the visit's History entry. It follows the step when History rewrites it in place. It goes when History drops the entry, and when the repository reloads or closes. [Visit data](../crates/gitcomet-ui-gpui/src/view/nav_timeline_host/history_visit_data.rs)

### Keeping extension data with History visits

Register a handler with `Registrar::history_visit_handler(local, HistoryVisitHandler::new(restore))`. Keep data with `window.update_history_visit(&repo, &contribution, data, cx)`, passing that handler's contribution ID. A contribution without a registered handler gets `HostError::Unsupported`. [Extension navigation API](../crates/gitcomet-extension-api/src/navigation.rs)

The data goes with the History entry the repository is on in the store's newest state, also while a view tab is in front. A later update from the same contribution replaces it.

The restore callback receives `(context, &data, window, cx)` only when Back, Forward or the history menu returns to that visit. It runs after the window shows the visit and state observers have run. A new visit restores nothing, such as choosing History's tab or a plain `window.navigate` to History.

History creates its own visits, so a new visit starts with no data. To tag every visit, watch the repository's `navigation.history_entry()` with `window.observe_selected`. Call `window.update_history_visit` on each change. Each restore first keeps the visit's own data again, over what such an observer kept on arrival.

### Migrating a repository view from `ViewNavigation`

Replace `RepositoryViewDescriptor::with_navigation(ViewNavigation::new(can_back, can_forward, back, forward))` with `with_places(PlaceHandler::new(restore))`. The window now owns the cursor, step direction and menu of visits. Give each destination a stable `Place::new(key, label)` and attach any data the owner needs with `with_data`. The host remembers the last place for each repository handle and view ID. [Extension navigation API](../crates/gitcomet-extension-api/src/navigation.rs)

- Call `window.update_place(&repo, &view, place, cx)` to name the initial root, or to refresh a known key's label and payload. The cursor and Forward entries stay in place. For a new key under preparation, the update travels with the request and becomes current only on acceptance. Use an explicit visit to change keys.
- Call `window.record_place(&repo, &view, place, cx)` when the user deliberately visits a place inside the view. A visible visit to a different key takes a step and can branch the timeline. An offscreen report updates where that view is for its repository.
- Call `window.navigate(&repo, ViewTarget::Extension(view), Some(place), cx)` to request a jump. `Ok(())` admits the request for preparation. The host commits the visit only after acceptance. History and registered views without a handler accept plain navigation with `None`. A named jump to either, or a jump to an unregistered view, returns `HostError::Unsupported`. Recording, updating and signaling availability also require a registered place handler.

The host can build the destination view offscreen. Its restore callback receives `(context, &place, restore, window, cx)` while the origin is still visible. Prepare any cached or loaded content there. Put changes to the displayed page in `restore.show(move |window, cx| ...)`. The host selects the accepted destination and invokes that closure once if the request is still current. A newer navigation or a closed repository can discard the closure.

For a delayed decision, retain the handle until the lookup resolves. For example, an owner whose cache returns an owned future and a prepared review can register this handler.

```rust
PlaceHandler::new(move |context, place, restore, _, cx| {
    let lookup = cache.load(context.repository, place.key.clone());
    cx.spawn(async move |_| {
        match lookup.await {
            Some(review) => restore.show(move |window, cx| review.display(window, cx)),
            None => restore.decline(),
        }
    }).detach();
})
```

`restore.decline()` rejects the destination. A directional step can continue to the next eligible visit. A rejected direct jump or menu choice leaves the origin in place. The host never selects a rejected destination or reselects the origin to undo a rejection. Dropping an undecided handle drops the sender and cancels that attempt. Keep `PlaceHandler::with_availability` cheap enough for menu and button queries. Its default is true. When the owner's data changes, `window.places_changed(&repo, &view, cx)` makes declined visits eligible for reconsideration.

The example product's Review view keeps the latest marked revision per repository handle and saves a snapshot with each visit. It can show either while offline. It declines a cache miss and signals when marking a revision reviewed makes it available. Pro will migrate separately. [Example place handler](../crates/gitcomet-extension-example/src/review/places.rs)

### Progress cards

An extension shows its own long work in the card the host draws for fetch and pull. [Progress card API](../crates/gitcomet-extension-api/src/progress.rs)

- **Open:** `WindowHost::progress(ProgressCardSpec { title, subtitle, stop })`. `stop` is the card's one button; the extension stops its work and closes the card. A Settings window answers `HostError::Unsupported`.
- **Update:** `ProgressCard::set(ProgressUpdate { phase, percent, detail })`. For `ProgressDetail::Transfer { done, total }` the host writes both byte counts as sizes and works out the speed.
- **End:** closing or dropping the handle removes the card. Report the outcome with an ordinary `toast`.

### Repository tab status

An extension says what it has going on in a repository on that repository's tab, so work in a background tab stays visible. [Tab status API](../crates/gitcomet-extension-api/src/annotations.rs)

- **Register:** `Registrar::repository_tab_decorator(id, RepositoryTabDecorator::new(signal, status))` marks the tab's leading edge, and `.trailing()` its trailing edge. The host asks `status` for every open repository; `None` leaves that edge as it is.
- **Draw:** a `RepositoryTabStatus` is an icon in a `SidebarTone`, which the tab reads from the window's theme. `pulsing()` fades it in and out, and its tooltip is a line ahead of the tab's own.
- **Leading edge:** the status takes the slot ahead of the name, in place of the pull and push mark and the badge. A tab keeps its busy spinner there while that shows.
- **Trailing edge:** the status follows the name and the tab's terminal glyph. The tab's content grows by the icon, so the name shortens where the strip is full. A hovered tab's close button covers it.
- **Update:** the host asks again only when the decorator's `SlotSignal` revision or the open repositories change. After the answer moves, bump the signal and invalidate `Slot::RepositoryTabs` in each window.

A repository that is missing on disk shows neither edge's status and keeps its warning and tooltip. Where several decorators of one edge answer for one repository, the one registered last wins; the two edges do not compete. The example product flags the tab of a repository marked reviewed. [Example tab status](../crates/gitcomet-extension-example/src/review.rs)

### Restarting into an installed build

An extension that installs a new build calls `WindowHost::request_restart(executable)` with the installed path. The application quits as it does for the user, with every close guard asked, and then starts that executable. Cancelling a guard's prompt cancels the restart.

### Stopping extension work before an abort

An extension with work running on a repository registers `Registrar::abort_hook(local, hook)`. The host calls each hook once the user confirms Abort for a paused merge, rebase, patch apply, cherry-pick or revert. Git Flow's Abort calls them only while its command holds Git's own paused operation. A hook stops its work and returns a task that ends once the work has stopped.

The confirmation stays open with its button busy while the host waits for those tasks, at most `ABORT_HOOK_WAIT`, and the abort runs when it closes itself. Closing or replacing the confirmation first cancels the abort; the host says so in a toast when one of its own prompts displaced it. A hook's task runs to its end either way, also after the host has stopped waiting for it. [Abort confirmation](../crates/gitcomet-ui-gpui/src/view/panels/popover/abort_wait.rs)

### Signing Git in from an extension

An extension that holds credentials for a Git host registers `Registrar::git_credential_provider(local, provider)`. At most one extension may. The host asks it before Git runs, on the thread that runs Git, so a command signs in on its first attempt. [Provided credentials](../crates/gitcomet-core/src/auth/provided.rs)

- **When it is asked:** before `clone`, `fetch`, `pull`, `push`, `ls-remote`, `submodule`, `lfs` and `annex`, background fetch included.
- **With the Git LFS filter:** also before a command that writes the working tree, such as `checkout`, `merge` or `stash pop`, which can download objects. A fresh clone's first checkout counts.
- **What counts as the filter:** a `process` command, or a `smudge` command with no `process` key. An empty `process` turns it off. The repository, the user or the whole machine may configure it, as Git for Windows does.
- **Otherwise:** no local command asks, including `worktree list` and the `reset` that unstages a file.
- **What it is told:** the repository's working directory, or the address a clone is about to read, and whether the operation was cancelled.
- **Cancelled:** Git does not start for an operation cancelled by the time the provider answers.
- **What it answers:** a `GitCredentialAnswer`. Each `ProvidedGitCredential` names the `http` or `https` address it is for, a user name, a secret and one sentence saying whose it is. An `unavailable` entry is one sentence about a credential the extension should have had and why it has none.
- **Overlapping addresses:** the one further down answers for its own, whatever order the extension lists them in.

A credential is passed in the environment of one Git command, so every program that command starts inherits it, hooks and filters included. Git offers it only for its own address and what lies under it, such as the repository's LFS endpoint. It is never written to a file, a remote URL or Git's configuration. For that address Git asks none of the user's own credential helpers, and they are not told to store it.

- **Rejected:** when the server refuses a provided credential in a command the user started, such as a fetch or a push, the command fails and the host opens its user name and password prompt for that credential's address.
- **Refused once:** the same command is not offered a login again for a repository address where the server refused it. Git LFS before 3.8 asks again after every refusal, and the command would never end.
- **Retry:** the typed login replaces only the provided credential whose address the prompt names, also where the extension no longer provides that credential. Other provided credentials still answer, and the user's own credential helpers are not asked.
- **Tag push preview:** the provided credential signs it in. It asks none of the user's own credential helpers, for any address, since they can open a dialog.
- **Background fetch:** it opens no prompt, and its error does not include the refused credential's sentence. **Fetch all** asks for the login, as [Automatic fetch](automatic-fetch.md) describes.
- **Commands that cannot prompt:** a command that only writes the working tree, such as `checkout`, has no prompt and takes no typed login. When its credential is refused it fails with that credential's sentence.
- **A clone's checkout:** when a clone fetches its repository and fails after that, as where a large file is refused or a `post-checkout` hook fails, it opens no prompt. Git keeps the repository, and a retry would clone into it again. The host opens that repository, and its notice says whether the files were checked out and what is left to do there. A repository with all its files has its submodules updated where the clone asked for that.
- **Failure text:** a failed command ends with each `unavailable` sentence, and with the sentence of each provided credential it used. The credential the prompt asks to replace is not named again.
- **Local failures:** nothing is added when Git refused for a local reason. Examples are a merge stopped by local changes, a checkout of an unknown path and a clone into a directory that is not empty.

### Listing repositories from an extension

An extension that knows of repositories elsewhere, such as an account's on a Git host, lists them on Home beside the user's own. [Repository source API](../crates/gitcomet-extension-api/src/repository_source.rs)

- **Register:** `Registrar::repository_source(local, RepositorySource::new(signal, listing))`. One extension may register a source, and a second one fails the registry's build.
- **Listing:** `listing` answers a `RepositoryListing`: a title, an optional header menu whose label names what is chosen now, and a body. The body is `Setup` with a message and steps, `Loading`, or `Repositories` with rows and an optional caption.
- **Row:** a `ListedRepository` has a name, an id that stays the same between listings and the address a clone is made from. It may add a note, a picture or icon, the path of its local clone and a menu.
- **Draw:** Home draws the listing as a third column. The search box filters its rows and setup steps by name and note, and the arrow keys walk all three columns as one run. Where three columns do not fit, the listed one goes under the other two.
- **Activate:** Enter or a click opens a row that has a path, and opens the Clone dialog with the row's address for one that has none. A row built with `ListedRepository::with_activation(action)` runs that action instead and shows its label in place of "Open" or "Clone", for an extension that has something to do before the clone or the opening. A setup step runs its action.
- **Menu:** a row's menu opens on right click, from the row's button and with Shift+F10. An entry that clones from another address calls `WindowHost::open_clone_dialog(address)`.
- **Update:** the host asks `listing` while it draws, and again only after the source's `SlotSignal` has moved. After the list changes, bump the signal and invalidate `Slot::Home` in each window.
- **Reading:** `listing` must not start work. Start reading in `RepositorySource::on_shown`. The host calls it, once the current update has ended, when Home's lists come into view and when their window becomes active again.
- **Not in view:** lists behind a document, a window gate or the screen shown while Git is looked for or missing. The host does not call `on_shown` for them.

Only a main window has a Clone dialog, so `open_clone_dialog` answers `HostError::Unsupported` in a Settings, focused diff or merge tool window. Open it in the main window instead, as [Reaching a main window from Settings](#reaching-a-main-window-from-settings) says. Nothing opens while the main window lets no repository in, as behind a window gate or without Git.

### Reaching a main window from Settings

A Settings window has no repository, no Clone dialog and no store. An extension's page there asks its host for the main window and works through that window's host. [Window host](../crates/gitcomet-extension-api/src/host.rs)

- **Find:** `WindowHost::main_window(cx)` answers the host of the main window the app routes its own commands to. That is the main window in front, else the one last worked in, else any open one. A main window answers itself.
- **Use:** the answered host does everything a main window's host does, such as `open_clone_dialog`, `dispatch` and `navigate`.
- **Show:** `WindowHost::activate(cx)` brings a host's window to the front once the current update ends.
- **None open:** `main_window` answers `HostError::WindowClosed`. `open_workspace` opens a main window from any host.

### Testing with FakeWindowHost

The extension API's `test-support` feature provides `FakeWindowHost`. Register the descriptor with `register_repository_view` and use a GPUI test window's ID to exercise preparation. After running pending GPUI tasks, `requests()` reports actual selections, declines and cancellations. Register canvas overlays with `register_canvas_overlay` to receive visibility callbacks, including `Dropped` when an overlay is forgotten or its repository closes. [Fake host](../crates/gitcomet-extension-api/src/fake_host.rs)

A progress card records `Progress`, each `ProgressSet` and one `ProgressClosed`, under the card's number.

`open_clone_dialog` records `OpenCloneDialog` with the address it was given. `open_workspace` records `OpenWorkspace` with its paths and answers the fake's own window. `main_window` records nothing. It answers the fake's own window until `set_main_window` names another host, or none for `HostError::WindowClosed`. `activate` records `Activate`.

Register History visit handlers with `register_history_visit_handler` before calling `update_history_visit`, which `requests()` then records. The fake keeps one History visit per repository. `history_visit_data` returns what a contribution last kept there, to hand to its handler's restore, until the repository closes.

## Git contracts and errors

[`GitBackend` and `GitRepository`](../crates/gitcomet-core/src/services.rs) are `Send + Sync` traits used through `Arc<dyn ...>`, including by downstream backend implementations. Required methods define the common behavior; optional capabilities have conservative defaults. The canonical cancellable read families accept an explicit token. Implementations that perform these reads preserve the token when delegating and check it before work and before returning success; optional absent/unsupported defaults retain their capability-specific behavior. `ConfiguredBackend` applies repository options and forwards backend-wide object-store release for maintenance.

The gix backend owns its repository handles and private [history cache](../crates/gitcomet-git-gix/src/repo/log/cache.rs). Cache keys, retention limits, canonical repository identity, and shared history data remain backend concerns.

[Blame](../crates/gitcomet-git-gix/src/repo/blame.rs) runs `git blame`, for a revision as for a file in the working tree, and a failure of Git is the blame's. A `blame.ignoreRevsFile` that is missing is left out, as one set for all repositories is missing from most. gix reads no list of revisions to ignore, so it is asked for a revision only where Git has no list to read either, in two cases, and believed only where its entries cover the file line for line: where `diff.renames=copies` asks to follow copied files, which Git's blame cannot do, and where a Git before 2.98 stops at the missing list. In a partial clone Git fetches the versions it lacks.

Repository mode comes from native Git's effective `--is-bare-repository` result. A shared bare configuration does not make a linked checkout bare. `RepositoryRequirement` expresses whether an operation needs a repository or a working tree, independently of its mutation classification. UI availability, state admission, queued execution and backend methods enforce the same distinction. Large-file requirements also depend on paths, diff targets and explicit force flags.

Bare conversion uses a read-only preview bound to the observed repository identity. Existing checkout repair updates local configuration; genuine conversion stages a native checkout beside the original root, then installs it under a durable recovery journal and cross-process operation lock. State quiesces affected repository work, retires old handles and reopens the main and linked repositories. Old backend handles fail with `RepositoryChanged`. [Bare repositories](bare-repositories.md) owns the user-facing behavior and supported layouts.

The [Git Flow engine](../crates/gitcomet-core/src/git_flow/run.rs) lives in core and works only through `GitRepository`. Each command is planned from the settings and locally read facts, and the run rebuilds that plan and stops before any change when it differs from the one the user confirmed. A per-worktree record in the worktree's Git directory, saved before the first step and after each, lets Continue, Abort and Undo work from what actually ran. [Git Flow](git-flow.md) owns the user-facing behavior.

Core [`Error`](../crates/gitcomet-core/src/error.rs) retains an `ErrorKind` for recovery decisions, with optional typed source and operation/path context. Backend and state wrappers preserve native I/O causes; recovery and cleanup errors retain independent failures together. Paths keep their native representation, and `GitFailure` retains raw stdout and stderr bytes. The shared error representation makes errors cheap to clone into state. Formatting includes diagnostic context; callers classify failures through `kind()`.

## State and repository work

[`AppStore`](../crates/gitcomet-state/src/store/mod.rs) processes messages on its worker and publishes `Arc<AppState>` snapshots. [`PreparedReduction`](../crates/gitcomet-state/src/store/reducer/prepared.rs) resolves the required time, paths, saved preferences, and selected-file Git/filesystem facts before the model write lock. Short read-lock sections capture the required inputs without retaining a full snapshot during those queries. Reducers consume the prepared facts, update the model, and return effects; the scheduler dispatches work and sends completion messages back through the store. A tab change and its ordered recent-repository promotions or removals share a [session update](../crates/gitcomet-state/src/session/repo_update.rs), including failed opens. The scheduler releases the state lock before computing the compact tab snapshot. The single session writer applies each update in order under the session file lock. Home and the repository picker send explicit Forget actions through the same worker. These remove only the recent entry so a pending promotion cannot bring it back or replace another window's tab list. Closing a window stops repository broadcasts immediately. Its worker finishes accepted tab changes without opening new backends. At exit, GitComet waits for live and retiring workers to enqueue their session updates, then drains the shared writer.

```text
UI or filesystem event → Msg → prepare inputs → reducer → AppState snapshot
                                                 |
                                                 → Effect → scheduler → Git/filesystem work
                                                                |
                                                                → completion Msg → worker
```

The [message classification](../crates/gitcomet-state/src/msg/class.rs) holds one row per message: whether it needs Git, how it moves the main view, whether it is a control message or a completion, and which facts it prepares. The worker's queue, the preparation step and the reducer's entry read that row. The table has no fallback, so a new message does not compile without one.

The [worker queue](../crates/gitcomet-state/src/store/worker_queue.rs) classifies each arrival once. A control can pass waiting completions up to the first ordering barrier. Writes, publication barriers and activation follow-ups preserve their position. The operation trace records the number of deferred commands with each received message. This count excludes unread channel entries. The queue retains control priority during sustained arrivals.

The public [`msg`](../crates/gitcomet-state/src/msg.rs) facade exposes typed effect families for persistence, control, status, references, and repository commands. Their [schedulers](../crates/gitcomet-state/src/store/effects.rs) select the existing executor pools. Background worktree scans, tab reads, history searches, persistence, and foreground loads retain separate scheduling needs; file-management mutations use the shared filesystem executor.

File-history and conflict loading have private feature owners on both sides of the effect boundary. Their [history reducer](../crates/gitcomet-state/src/store/reducer/file_history.rs) and [conflict reducer](../crates/gitcomet-state/src/store/reducer/conflict_load.rs) own feature transitions and completion handling. The matching [history scheduler](../crates/gitcomet-state/src/store/effects/file_history.rs) and [conflict scheduler](../crates/gitcomet-state/src/store/effects/conflict_load.rs) own executor payloads and reads. The central reducer and scheduler dispatch to these modules; request admission remains in the model owners described below.

Each file-history opening owns a cancellation token. Closing the pane, replacing its target or invalidating the history interrupts queued reads and running Git processes. The scheduler also links each read to its repository load epoch. A [`FileHistoryRequestId`](../crates/gitcomet-state/src/model/history.rs) identifies the first page and its continuation. A completion must still match the active request, path and expected page.

A file's rows come from [a walk in process](../crates/gitcomet-git-gix/src/repo/log/follow.rs) that gives those of `git log --follow` and lets the commit-graph's changed-path filters rule commits out. Where a commit adds the name, Git says what it was renamed from. Git reads the whole history where commits are not as recorded (a shallow clone, replacements, grafts), where trees are missing, and for submodules and directories.

The first page has one lookahead record. It ends early with a cursor if Git needs more than 100 ms to name the older file, so the rows above a rename do not wait for it. The continuation starts at the cursor's row and keeps the remaining results searchable while the pane is open. The backend retains only completed walks in a per-repository cache with limits of 16 entries, 50,000 commits and 16 MiB of estimated storage. [The estimate](../crates/gitcomet-git-gix/src/repo/log/cache.rs) includes spare vector capacity, strings and parent IDs. Large walks bypass the cache without truncating results.

Conflict loads issue a separate [`ConflictLoadRequestId`](../crates/gitcomet-state/src/model/diff.rs). The conflict owner begins each load and accepts only completions matching its current identity and path, so an earlier same-path load cannot replace a newer full conflict load with provisional content. The store holds what was read: the versions of the file and the plan of their merge. What was decided about the conflicts belongs to the merge view, and no message reports it.

`AppState.diff_selection_mode` shows History's selected diff alone or as a [diff stream](../crates/gitcomet-state/src/model/diff_stream.rs) of every file in its list. In stream mode, admission records the `StreamScope` that `RepoState::stream_scope` gives the target: a status area, a commit's files or a comparison's. A conflict, a submodule, a content view or a file outside every list gets no scope and loads as usual, so a submodule keeps its summary.

While a selection has a scope, it holds no content: ordinary reductions, navigation restores and inline tab switches withhold every effect that would load it, whichever path planned it, and reset what it marked as loading. Turning the stream on releases what the selection had loaded, and a single-file read that completes afterwards is dropped.

Selections the user asks for bump `selection_request_rev`; the stream's reports of the file being viewed do not. A report carries the request its frame had seen and is dropped once a later request, a dismissal or another list has superseded it. A report for a file the stream shows as a card (a conflict, a submodule) selects nothing and clears the selection, so no file action reaches the file viewed before it.

Staging or discarding the selected file clears the selection and keeps the scope. Everything else that closes the diff drops it: a dismissal, a commit, a reset or another command that clears the selection, and a reopen. A tab switch drops a commit's scope with the details that held its file list, and the retained diff loads in the single-file view.

The stream remembers encoding, line ending and tab size overrides by path for the lifetime of the list. Selecting a file restores its settings, even if its section unloaded. An encoding change reloads the sections showing that file. Hosted panes keep their own settings, and so do the sections of a hosted pane's stream: a stream session records its owner (`StreamOwner`), and only the selection's sections share these overrides. Every stream section probes an extensionless file for image content.

`DiffStreamMsg::Window` closes sessions and then opens or retargets the requested files in one reduction. The viewport queues visible files first, followed by nearby files. Each session has its own generation and cancellation token. Closing a section stops its pending reads and suppresses replies for that generation.

The [session worker](../crates/gitcomet-state/src/store/effects/diff_session.rs) can read up to eight adjacent unstaged patches in one Git process. The [Git reader](../crates/gitcomet-git-gix/src/repo/diff/unstaged.rs) matches each patch to the requested path and returns them in request order. Ambiguous headers, non-UTF-8 data, decoding overrides and truncated output fall back to individual reads. The other parts of each file, including its text and images, still use the same readers as a single-file diff.

[`RepoLoadsInFlight`](../crates/gitcomet-state/src/model/loads.rs) coalesces ordinary loads by `LoadKind`. Repository load epochs, log sequences, and line-statistics generations identify different kinds of stale work. Log walks, linked-worktree scans, and line statistics keep their own completion protocols. These loads check the current epoch or request when accepting a completion.

The worker's private [`RepositoryRuntimes`](../crates/gitcomet-state/src/store/repository_runtime.rs) pairs backend connections, ordinary repository load scopes, and linked-worktree cache leases with each model repository lifetime. These live resources belong to the worker. Calls within the same load epoch reuse an active scope; replacing it cancels the previous scope while retaining the connection and lease. Removing a repository retires the owner; disposal outside the state write lock revokes the lease, releases cache ownership, and cancels its load scope. The [repository resource budget](repository-resource-budget.md) also retires the owners of inactive tabs that are neither warm nor pinned. Those tabs stay open with their lifetime, and their next open resumes it. Tasks retaining a lease cannot repopulate a cache after its owner closes. Signature verification and history find retain independent cancellation protocols.

The cross-window [repository registry](../crates/gitcomet-state/src/store/repository_registry.rs) stores roots, weak backend handles and parking status. Tab changes bump `repo_tabs_rev`. Rebinding a root, opening a handle or retiring a runtime also invalidates the last publication. Other reductions skip the registry lock. The worker prepares targets under the model lock and holds the registry lock only for the swap. Window retirement removes the window from broadcasts while its worker finishes outstanding session updates.

Closing one or more tabs, moving a tab to another window and discarding a failed open use the same [retirement logic](../crates/gitcomet-state/src/store/reducer/repo_management/retire.rs). It cancels history work and releases the departing repository’s prompts and authentication validation. Late authentication challenges must still have an open repository unless they belong to a clone. Parking an inactive tab preserves its lifetime and prompts.

The private [`AutoFetchCoordinator`](../crates/gitcomet-state/src/store/auto_fetch.rs) owns process-shared automatic-fetch schedules and one worker. Normal repository windows subscribe by repository lifetime; canonical workdirs that share a Git common directory and resolve the same fetch configuration share one fetch and schedule, and canonical Git common directories arbitrate with foreground commands. Automatic-fetch cancellation is independent of ordinary load scopes, so changing tabs does not stop a fetch. Graceful application shutdown cancels the active fetch and joins the coordinator before returning to GPUI, including backend process reaping. Post-fetch reference and history reads retain background origin through the existing load-coalescing slots; their failures preserve cached snapshots and update quiet fetch status without foreground diagnostics.

GitComet shares one index snapshot when collecting staged, unstaged, conflicted and gitlink rows in a [status refresh](../crates/gitcomet-git-gix/src/repo/status.rs). Gitoxide may read the index separately to resolve rename attributes. A missing index gives an empty snapshot. A matching nonzero trailer permits reuse of the shared index. An unreadable or checksumless index forces a fresh read and bypasses cached results, even if its length and timestamp match. If the file changes between probing the trailer and parsing, the result stays out of the reusable cache.

The reference scheduler reads a current-branch tracking snapshot for the selected tab's action bar and tab mark. Repository state retains previously known tracking data as stale when revalidation fails or is cancelled. Pending replacement reads and repository load epochs prevent older completions from replacing a newer snapshot.

Every other tab gets its tracking from the window's tab sweep in [`repo_tabs`](../crates/gitcomet-state/src/store/reducer/repo_tabs.rs). That covers unselected tabs and a selected tab whose open failed. Tabs are queued when a session is restored, the window becomes active, automatic fetch refreshes a tab, or a tab opens in the background. Leaving a tab before its own tracking read finished queues it too.

The sweep sends one batch at a time to a dedicated worker. Batches normally contain 16 tabs. Larger windows increase the batch size to keep a full pass within 16 replies, since each reply can copy the window's state. An unchanged current result updates the check time without advancing the divergence revision. A recheck during a pass leaves queued tabs in place. Tabs already dispatched get one more read after the queued tabs finish. Closing the window cancels the current walk and skips the rest of the batch.

Each read goes by path through `GitBackend::repository_tab_tracking` and holds the repository's discovery lock during tracking. It opens no repository handle. Grouped tabs reuse the location and branch from the initial sweep to resolve names and group linked worktrees. If the read fails or the backend lacks tracking support, the name lookup discovers the location independently.

Counts are reused while both tips, the shallow boundary and the effective Git replacement refs match. Deepening a clone or replacing a commit can change which commits are reachable without moving either tip.

One reply answers a batch. The store discards results for tabs that closed, loaded their own tracking or queued a replacement after a fetch. A missing folder sets the tab's warning. Other read failures mark the tracking stale. A successful read through either the sweep or an open handle clears the warning. If the selected tab failed to open because its folder was missing, the store retries the open.

Linked-worktree scans report dirty rows and paths whose status is unknown. A failed open or status read keeps the last known row, selected files and diff visible. The reducer retries a newly unavailable selection once and guards removal while that row is stale. Cancellation keeps the previous observation. A successful scan can dismiss a selection only when it covers that checkout and confirms a clean status or removal from Git's worktree list.

### Sessions and preferences

The store submits a [tab snapshot and ordered recent-repository changes](../crates/gitcomet-state/src/session/repo_update.rs) to the session writer together. A bulk close, move or failed open applies them in one file update. Forgetting a repository follows any earlier promotions. Shutdown drains retiring workers before waiting for the shared writer.

A preference edit produces a [patch](../crates/gitcomet-ui-gpui/src/view/preferences/patch.rs) for the fields that changed. Clearing a value is explicit. Receiving windows apply the broadcast without writing it again. Each window compares its layout with its own restored or last submitted layout, so a resize leaves unrelated settings alone. The writer merges each patch with the file at the path captured on submission. Equal normalized values skip encoding and replacement. A [new window](../crates/gitcomet-state/src/store/ui_settings.rs) reads the saved session with outstanding patches for that file applied in order.

### Branch and stash actions

The palette and menus borrow [branch facts](../crates/gitcomet-ui-gpui/src/view/branch_actions.rs) from one snapshot. Commands such as Toggle Sidebar skip the lookup. A configured upstream can remain a valid push destination after the tracking ref disappears. Pull also checks whether the tracking branch is live.

Tag previews and [tag pushes](appearance-and-push.md#push-with-tags) belong to a repository opening. The remote listing includes an opaque digest of each remote's ordered push URLs. The UI binds a confirmation to the opening, local branch, tip and selected destination. The state worker checks the opening and destination again on submission and authentication retry. The Git backend reads the current branch, tip and push URLs before invoking Git. A dry run never reserves remote refs.

The [stash actions](../crates/gitcomet-ui-gpui/src/view/panels/popover/stash_actions.rs) resolve menu, sidebar and keyboard requests against the current listing. A confirmation carries the selected entry and repository lifetime. The [stash reducer](../crates/gitcomet-state/src/store/reducer/stash.rs) checks the active repository and its readiness before dispatch. The backend checks the selected stash again at the operation boundary.

### Worktree removals and force offers

A worktree removal has a record in `AppState.worktree_removals` that survives closing the repository tab. [Removal records](../crates/gitcomet-state/src/model/worktree_removal.rs) are Running, Finished or Failed. The window reads a settled record once and acknowledges it, which drops it. Removals run one at a time on `WORKTREE_REMOVAL_QUEUE`, a thread every store shares. Each store accepts only one outstanding removal for a given worktree path.

A removal still settles after its repository tab has closed. With the tab closed, the [removal reducer](../crates/gitcomet-state/src/store/reducer/worktree_removal.rs) reports a failed removal as an error notice and a branch left undeleted as a warning.

When Git refuses to delete an unmerged branch or refuses a worktree removal that `--force` would carry out, the reducer records a [force offer](../crates/gitcomet-state/src/store/reducer/force_offers.rs). `AppState` holds one offer per branch or worktree. A new request for the same target clears the offer, including requests from a linked tab. Closing a tab drops its offers. A repeated refusal gets a new generation. The reducer checks the whole offer, including its generation, before accepting either button.

The window draws each offer as an error [prompt toast](../crates/gitcomet-ui-gpui/src/view/toast_host/prompts.rs) that stays until answered. The toast names the branch or worktree, its repository and the Git command. Several offers can be open at once and scroll above the other prompt toasts.

### Close guards

A close of a window, a workspace or the app passes the [close guards](../crates/gitcomet-ui-gpui/src/view/close_guards.rs) in this order:

1. Running deletes
2. Unsaved editor buffers
3. Running terminal commands
4. Running Git operations
5. Extension guards

Each guard lets the close through or takes it over with a confirmation. Answering the delete or unsaved-edits confirmation re-runs the close from the first guard. Answering a later one goes on to the guards after it. Before shutting down terminals, the app checks again for deletes that started while another confirmation was open.

The [delete guard](../crates/gitcomet-ui-gpui/src/view/close_deletes.rs) keeps one record per close attempt in an app global, so a result arriving in any window reaches its dialog. A row is one source path of a Trash or permanent-delete request, or one running worktree removal. A quit gathers the rows of every window into one dialog in the active window. [File management](file-management.md#closing-during-a-delete) owns what the user sees.

The guard reads the store's latest snapshot. If the worker has yet to process a removal request, the guard retries after the worker publishes or rejects it. A closing window hands its store events to the app until the last removal settles. This lets a subsequent quit show removals still running for a closed window.

Confirming cancels the file requests and approves the close when they have all stopped. Worktree removals cannot be cancelled and do not hold the close. The guard asks again if a new delete has started or if closing the window would now quit the app and drop queued removals. Dismissing any confirmation of the same close ends the attempt.

Close confirmations are modal. `popover_is_close_confirmation` names them, and `PopoverHost::refuses_popover` lets only another close confirmation replace one. They dim the window, paint above the toasts and take every pointer event behind them. Other prompts stay queued and open on the render after the confirmation closes.

## Reusable UI components

Create a field with `cx.new(|cx| TextInput::new(options, cx))`. For a one-line field that only needs a placeholder, call `TextInput::single_line(placeholder, cx)`, which returns the entity. Extensions updating from the previous kit should drop the window argument from `TextInput::new` and replace `TextInput::new_inert` with the same two-argument constructor. The input attaches its focus listeners when it first renders. Pass the window to operations that use it, such as focusing a field or observing a window event. The [example extension](../crates/gitcomet-extension-example/src/changes.rs) creates the reply field for a discussion this way. For a labelled, copyable value, pair a label with a field built using `TextInputOptions::selectable()`. This replaces the gallery-only `selectable_field` wrapper.

`QuickSearchBar` takes the same `TextSearchOptions` as the matcher. The kit also exports the type as `SearchToggles`. When updating an extension, replace the previous and next handlers with `.navigation(can_step, |this, forward, window, cx| { ... })`. The bar passes `true` for the next match and `false` for the previous one. The view handles matching, focus and keyboard shortcuts.

Both [scrollbars](../crates/gitcomet-ui-kit/src/scrollbar.rs) show their thumb whenever content overflows. Remove calls to `.always_visible()` when updating an extension. Use `.auto_hide()` for a transient thumb. Reserve a fixed strip with `Scrollbar::gutter()` on either axis. For a strip that appears only on overflow, pass the driver by reference to `Scrollbar::visible_gutter(&handle, axis)`.

Picker navigation uses the same [filtered row layout](../crates/gitcomet-ui-gpui/src/view/panels/popover/rows_cache.rs) as rendering. Arrow and page keys use its length and geometry. Enter resolves one payload through [PickerNavRows](../crates/gitcomet-ui-gpui/src/view/panels/popover/picker_nav.rs), clamping the selection when filtering has shortened the list. A row menu or sort menu supplies its own indexed choices while open.

The reusable [`TextInput`](../crates/gitcomet-ui-kit/src/text_input.rs) owns text-edit history and selection/composition bookkeeping. Platform typing, IME composition and programmatic range replacements share one private edit operation. Composition selections are relative to the inserted text, and new replacements invalidate redo history. Entry points retain their focus, read-only and protected-content rules; programmatic view-preserving replacements retain their caret and scroll policy.

Wrapped editors and their gutters share a [line projection](../crates/gitcomet-ui-kit/src/text_input/wrap.rs). Each logical line owns one or more visual rows, with its number on the first. Measurements can move a boundary without changing the total height. That change schedules a gutter redraw. Scrolling and edits that keep the row counts reuse both line starts and pixel offsets. A height change recomputes pixel offsets. The layout retains shaped text only for the lines needed in that frame, including an offscreen caret.

[`focus_order`](../crates/gitcomet-ui-kit/src/focus_order.rs) gives every window browser-style Tab order. The host binds `focus_order::key_bindings()` and calls `focus_order::install` beside them, for every window kind; views take no part beyond declaring their fields. A field is a focus handle with a tab index (`field`, `field_at`, `TextInputOptions::tab_index`): lower indices come first, equal ones in paint order, and `tab_stop(false)` leaves a control to the pointer. A [`TabScope`](../crates/gitcomet-ui-kit/src/focus_order.rs) makes a form of an element: Tab wraps at its ends, indices inside it count from zero and apart from every other form's, and a press inside it that none of its controls took keeps the focused field. A `TabScope::modal` (a dialog, a popover) also takes Tab from the rest of its window while it is shown, so Tab from a window whose focus was cleared enters the dialog rather than what it covers; of several shown, the one painted last takes it, and one with no field takes focus itself. Every popover, the command palette, the Documents picker, the Go to dialog and hosted extension dialogs in both windows are modal scopes, and the authentication prompt is a plain one; none handles Tab itself or lists which forms may. An element that uses Tab adds `CAPTURES_TAB` to its key context and the bindings stand aside; a `TextInput` does so from its `TextInputTab` setting, `Report` for pickers and `Insert` for code editors, which give Tab up while read-only and Shift-Tab always.

[`ContextMenuEntry`](../crates/gitcomet-ui-kit/src/components/context_menu.rs) receives an explicit asset path and `ContextMenuTone`. The host's [menu presentation policy](../crates/gitcomet-ui-gpui/src/view/menu_presentation.rs) maps Git actions and English labels to icons. Supplied assets take precedence over inferred icons. TextInput and settings-hosted menus share the entry's disabled state, focus preservation and activation on completed clicks. Settings closes its menu and restores focus before invoking the action.

For an action that can be unavailable, pass the reason to `disabled_reason` or use [`Button::disabled_when`](../crates/gitcomet-ui-kit/src/components/button.rs). An absent reason enables the action. Give the user the specific prerequisite, such as selecting a file or waiting for a save. Put ordinary hover help on the button builder so the disabled reason can replace it until the action becomes available. A submenu with no available actions shows the first blocked item's reason.

When updating an existing button, replace `.disabled(saving)` with `.disabled_when(saving, "A save is already in progress.")`. [Extension buttons](../crates/gitcomet-ui-kit/src/components/action_button.rs) always carry their reason: pass it as the second argument of `enabled_when(available, reason)`, or call `disabled_reason(Some(reason))`. Extensions updating from the previous kit should replace `.enabled(false)` and `with_disabled_tooltip` with one of the two. For [hosted menu actions](../crates/gitcomet-extension-api/src/presentation.rs), supply a reason with `with_tooltip` when calling `disabled(true)`. If a menu action omits the reason or supplies blank text, the host displays “The extension disabled this action.”

Custom controls use [`control_interaction_with_help`](../crates/gitcomet-ui-kit/src/interaction.rs), which takes the disabled reason and the hover help, so the disabled style and the tooltip come from one value. Pass the same reason's presence to `on_activate`. Disabled controls expose that reason to accessibility tools and on hover, including inside the active dialog. A control behind a dialog cannot show its tooltip over the dialog.

Use `TextInput::set_edit_disabled_reason` for temporary editing locks. The field and its editing commands share the reason. Selection and copying remain available where the field permits them. Use `set_read_only` for selectable display text that has no editing mode.

For user-initiated copies, pass the originating window ID and a short description of the item to [`clipboard::copy_text`](../crates/gitcomet-ui-kit/src/clipboard.rs). Keep private clipboard contents out of the description. Use `copy_selected_text` for selections, `cut_text` for edits and `copy_files` for native file transfers. An absent selection does nothing. A selected blank diff line writes an empty string.

For a delayed text copy, capture `clipboard::snapshot` before starting the work and call `copy_text_if_unchanged` on that snapshot when the result is ready. It checks both GitComet's write revision and the clipboard contents GPUI can read. The GPUI Wayland backend also needs a focused GitComet window when the write runs.

An extension action in its host window can use `WindowHost::id()`. For a popped-out pane, use `window.window_handle().window_id()` from the action's callback. The host still identifies the window that opened the pane.

Each window subscribes through `on_clipboard_notification` and shows a confirmation such as “Error details copied to clipboard”. Clipboard maintenance, including cancelling a file cut, uses the silent write functions. GPUI provides no separate acknowledgment for a text write. The X11 bridge reports write failures. For Windows file transfers, GitComet checks the clipboard's ownership token, operation and item count before confirming the transfer.

## Resizable side panels

The repository window's [side panel layout](../crates/gitcomet-ui-gpui/src/view/side_panels.rs)
places any GPUI view beside the main canvas. `SplitLeft` and `SplitRight`
share the canvas above the bottom panel. `LeftEdge` and `RightEdge` span the
content row outside the sidebar and Details. Multiple features can share any
position. The newest panel sits closest to the canvas. Dragging its divider
takes space from the canvas or gives it back. The intervening panels and
menus move with the divider and keep their widths.

The [workspace layout](../crates/gitcomet-state/src/session/workspaces.rs)
stores a feature's last side placement and four independent widths in design
units. The layout reserves saved widths and shares the remaining space among
the canvas and panels without a saved width. A narrow window temporarily
compresses the columns. Only a user drag changes a saved width.
[History's diff](../crates/gitcomet-ui-gpui/src/view/diff_side_panel.rs)
uses the same layout. Its existing placement preference also covers full
screen, above, below and the external window.

### Opening a panel from an extension

Use a stable `ContributionId` for each feature. Panels with the same feature ID
share preferences across repositories in a workspace, even when they belong
to different views. The [side panel API](../crates/gitcomet-extension-api/src/side_panels.rs)
takes an `AnyView`, so a review diff can use `pane.view()` and a custom view
can use `entity.into()`. The extension controls the center. Mount each view
in one place at a time.

```rust
use gitcomet_extension_api::{SidePanelOwner, SidePanelPlacement, SidePanelRequest, ViewTarget};

let layout = host.side_panel_layout(&feature, cx)?;
let placement = layout.placement.unwrap_or(SidePanelPlacement::SplitRight);
let owner = SidePanelOwner::View(ViewTarget::Extension(review_view_id));
let request = SidePanelRequest::new(feature, owner, placement, pane.view());
let panel = host.open_side_panel(&repository, request, cx)?;
```

Keep the returned handle to call `panel.move_to(placement, cx)` or
`panel.close(cx)`. `panel.placement(cx)` returns `None` after close. Dropping
the handle leaves the panel open. A panel follows the repository and owning
view, including `ViewTarget::History`, or a
`SidePanelOwner::CanvasOverlay(overlay_id)`. Switching away hides it. Closing
the repository, dropping the owning overlay or closing the window releases
it. A second request for the same feature or view under the same owner is
rejected.

For content that changes in place, keep an `Entity` in the extension and pass
`entity.clone().into()` to the request. Update that entity and call
`cx.notify()` to switch the child views it renders. The panel retains its
position and width. Moving the panel also preserves the entity.

Use `with_focus` on the request to choose a control for `F6`. Otherwise,
`F6` focuses a hosted diff in the panel when available, preferring the one
used most recently. A panel with no hosted diff receives focus itself.

The [Changes example](../crates/gitcomet-extension-example/src/changes/side_panels.rs)
moves a live hosted diff and a separate review log independently. Its
[diff event handler](../crates/gitcomet-extension-example/src/changes.rs)
closes the side panel on `DiffPaneEvent::TargetChanged(None)`. Each extension
chooses what to show when a hosted pane clears its target.

To navigate to History and open its diff, use
`host.open_history_diff(&repository, target, Some(placement), cx)`. Pass
`None` to keep History's current choice. This queues navigation through the
window's usual checks for unsaved edits. History can show files in the
repository's own working tree. For a linked working tree, use
`host.create_diff_pane` and mount its view in a panel. The extension API's
fake host records panel operations in `HostRequest`.

## Documents and diff presentation

Each `WindowHost` shares one [`DocumentOwner`](../crates/gitcomet-ui-gpui/src/view/documents/buffers.rs) among its panes. The repository window's [UI model](../crates/gitcomet-ui-gpui/src/view/app_model.rs) creates the owner used by repository editors, standalone documents, and hosted diff panes. The [settings host](../crates/gitcomet-ui-gpui/src/view/settings_window/extension_host.rs) supplies its own owner with read-only services. A `BufferId` identifies an editing session independently of its path; disk identity and version track the file being edited. Dirty text, format choices, content fingerprints, and pending writes belong to the buffer. Save completion matches the operation and compares the current fingerprint with the submitted one, preserving edits made after the write was submitted.

The reusable [`DiffRenderer`](../crates/gitcomet-ui-gpui/src/view/panes/diff.rs) receives explicit [`DiffPaneInput`](../crates/gitcomet-ui-gpui/src/view/panes/diff/input.rs), preferences, and [`DiffServices`](../crates/gitcomet-ui-gpui/src/view/panes/diff/services.rs). Input selects a repository/session binding or supplied diff snapshot. Services provide document ownership, store access, commands, navigation, and tooltips. Repository bindings check the repository lifetime and session so a detached pane cannot silently attach to a replacement repository. The host-only [environment](../crates/gitcomet-ui-gpui/src/view/hosted/environment.rs) assembles services and a preference source; the renderer copies the preference values it needs.

Repository editor saves capture their repository lifetime and require a working tree both when obtaining the save origin and when submitting the write. `DocumentOwner` submits `FilesystemRequest` to state; it does not write directly. The filesystem executor retains the backend operation lease through the actual write and checks affected repository roots across windows. Detached documents outside those roots retain their normal save behavior.

Both editor types use the [same save result decoder](../crates/gitcomet-ui-gpui/src/view/documents/buffers.rs). The repository editor matches completed operations to their submitting buffers once per batch. Acknowledging a save after a file switch can retire a clean buffer while retaining later edits.

The [difftool launcher](../crates/gitcomet-app/src/launch.rs) transfers Git's decoded patch to the focused window on a successful GUI launch. The input selector can use a pair of small text files for syntax-aware comparison. It keeps the patch for mode changes, differing BOMs, binary data, directories and other unsupported pairs. CLI output and errors use the regular result writer.

The focused merge editor resolves `--merged` against the invoking directory and pins the worktree and relative path. The conflict loader records a `DiskVersion` from the exact bytes it read or confirms that the file is absent. Whole-side checkout filters run in background work. The filesystem executor rechecks the target and version before replacing or deleting it. A failed install restores the parked file or reports its recovery location. The window waits for the matching operation result and stays open if edits have continued. From then on, unsaved is what differs from the bytes that this save wrote. The next save starts from them, also when a load from before it still arrives. Closing the window without the newer edits counts as saved, because Git puts the conflict back into a file that is not. An export creates a new file without resolving the original conflict.

Worktree writes for conflict resolution and Markdown tasks use `SaveWorktreeFile`. Its receipt reports whether the write failed, succeeded alone, succeeded with staging, or succeeded before staging failed. A disconnected channel leaves the outcome unknown. The repository command still completes independently to release the operation count and publish Git errors.

The [resolver edit session](../crates/gitcomet-ui-gpui/src/view/panes/diff/conflict_edits/worktree.rs) matches the receipt to the repository lifetime, path, operation and submitted editor revision. A confirmed write advances the disk baseline to those exact bytes. Later edits and encoding choices remain dirty. A retry checks the disk again and skips rewriting matching bytes. After a lost reply the renderer compares the submitted bytes with the worktree in the background. Switching files parks the draft with its original repository so close guards still see it. A parked draft is the whole [merge view](../crates/gitcomet-ui-gpui/src/view/panes/diff/merge.rs), with its decisions, splits, aligned lines, encoding and undo history. When the store reads the file again and its text on disk is the same, the unsaved merge stays, and new versions of the sides become part of it. The sampled rendering key never substitutes for comparing the new worktree bytes on reload. Moving a tab with unsaved resolution edits requires saving them first.

**Reload from disk** asks before discarding worktree resolution edits. The store checks the repository opening and file path, then loads a fresh session. The renderer replaces the draft only after the matching load succeeds and the text and encoding still match the confirmation. A read error leaves the draft available for another attempt.

The [row dispatcher](../crates/gitcomet-ui-gpui/src/view/rows/diff.rs) reads the visible range from [file comparisons](../crates/gitcomet-ui-gpui/src/view/rows/diff/file_rows.rs) or [Git patches](../crates/gitcomet-ui-gpui/src/view/rows/diff/patch_rows.rs). Inline and Split use one [line renderer](../crates/gitcomet-ui-gpui/src/view/rows/diff/lines.rs) for colors, line numbers, [blame](../crates/gitcomet-ui-gpui/src/view/rows/diff/blame_presentation.rs) and stage controls. The [canvas](../crates/gitcomet-ui-gpui/src/view/rows/diff_canvas.rs) uses the same layout for painting and pointer interaction.

[The hunk parser](../crates/gitcomet-core/src/diff/hunk.rs) borrows labels and heading bytes from Git's patch. The classifier accepts combined parents. Display, eager and paged numbering, and alignment request a two-way projection. Both numbering paths advance the same cursor, including over missing-newline markers and unsupported headers.

[Text detection](../crates/gitcomet-core/src/text_format/utf8.rs) validates borrowed UTF-8 chunks and keeps at most one incomplete character across reads. File comparisons reject an invalid prefix as soon as it arrives. Content sniffing keeps its existing decision point at the end of a split character. [Line indexing](../crates/gitcomet-ui-gpui/src/view/panes/diff/helpers/line_index.rs) records byte offsets, tabs, ASCII and trailing CR across those reads. Both consumers retain the offset after a final LF. Preview displays a final empty row there and file comparisons count only physical lines.

[Paged row cursors](../crates/gitcomet-ui-gpui/src/view/panes/diff/diff_cache/paged_rows.rs) retain a single page for sequential reads. Consumers can clone owned rows or read a borrowed slice while the cursor holds the page. Split patch projection borrows annotations and keeps the content it needs. Each provider builds pages without holding the page cache lock. The patch provider keeps its own line-number checkpoints.

[Text selection](../crates/gitcomet-ui-gpui/src/view/panes/diff/diff_text.rs) moves the caret before requesting pair and occurrence highlights. A prepared resident document can answer immediately. For file-backed sides the [syntax worker](../crates/gitcomet-ui-gpui/src/view/panes/diff/diff_cache/syntax_documents.rs) validates even cached hits against the stamp captured from the file opened for indexing. The stamp covers path, length, kind, modification time and platform metadata such as device and inode on Unix. A rewrite in place that preserves all of this metadata can still escape detection. Writes use an independent content check. Cold clicks share the running parse for their generation. A later click on the same character gets a new sequence number, and a switch to another file clears the pending click. Revision-only changes keep identical rows and rekey the resulting syntax tree.

The [source adapter](../crates/gitcomet-ui-gpui/src/view/panes/diff/diff_cache/file_diff.rs) chooses between structural comparison, Git's patch and decoded source comparison. The [core patch planner](../crates/gitcomet-core/src/file_diff/from_patch.rs) pairs replacements by position, coalesces adjacent compatible runs and counts split and inline rows as it goes. A nonempty range starts at the numbered line. A zero-count range starts in the gap after it. Inconsistent ranges, unsupported headers and patches without usable hunks fall back to comparing the decoded sources. Missing-newline markers refer to the preceding side and consume no row. Staging keeps Git’s original patch coordinates.

Full and Collapsed draw the same file rows. Collapsed chooses which rows to show and inserts [hunk separators](../crates/gitcomet-ui-gpui/src/view/rows/diff/headers.rs) where context is hidden. Each separator scrolls horizontally with its column, including the reveal chevrons and case controls. File headings and the stash checkbox beside each separator stay fixed. A patch without file contents uses the same separators but has no additional context to reveal.

The diff and merge cog menus share **Show marker map**. It starts enabled, applies across open windows and is saved in the UI session. Hiding it puts the plain scrollbar back. File selection and change navigation still work with the map hidden.

Full and Collapsed comparisons show a [marker map](../crates/gitcomet-ui-gpui/src/view/panes/diff/marker_map.rs) in place of each active vertical scrollbar. The stream of all files keeps its scrollbar beside the map. Vertically synchronized columns share one map on the right. Dragging its viewport frame or clicking empty space moves only the associated column when scrolling is independent. Clicking an edit or a directional dot reveals the change in both columns. The [edit index](../crates/gitcomet-ui-gpui/src/view/panes/diff/marker_map/index.rs) projects change blocks onto the displayed rows, including wrapped lines and inserted review content. A replacement comparison takes effect when the new rows arrive.

Rendered Markdown shares a single marker map across both sides of a comparison. The map uses the heights of the rendered blocks or aligned pairs of blocks. Separate edits in a list or code block keep their own targets. The map estimates their positions within the block until the preview measures the rows. If the columns would put edits in opposite orders, the map keeps their order in the document. Clicking a tick reveals the changed row. As paragraphs wrap and diagrams load, the preview adjusts affected positions without rescanning the document.

The merge tool has one map for all of its panes, in the colors of its rows: green for added lines, blue for changed ones, a muted neutral for removed ones and red for a conflict that is still open. An open conflict has a wider tick and takes priority when several changes share one. The edge dots go to the nearest open conflict beyond the map in their direction, falling back to the nearest change. Pointing at a tick names its conflict, and clicking a tick or dot reveals the change in every pane.

The [marks of the changes](../crates/gitcomet-ui-gpui/src/view/panes/diff/merge/map.rs) are listed after each decision or edit, from the rows that the [merge document](../crates/gitcomet-conflict-resolver/src/document.rs) gives every change. The map measures them in the result, or in a pane that scrolls when the result fits its view as a whole.

The source marker map, toolbar, keyboard navigation and hosted change reports read the same [change index](../crates/gitcomet-ui-gpui/src/view/panes/diff/change_index.rs). Providers retain source change ranges. For text comparisons the provider skips unchanged runs and checks the visual kind of each edited row, so ignored changes produce no markers. The renderer builds a list of navigation stops only on demand and uses binary search for the previous and next positions. A wrap change moves the focused block by its source position. A replacement provider invalidates previous stops and wraps even if it has the same number of rows. This matters when an earlier provider stays visible during a background rebuild.

The [stash prompt](../crates/gitcomet-ui-gpui/src/view/panels/popover/stash_prompt.rs) prepares a [repository read](../crates/gitcomet-ui-gpui/src/view/pane_store.rs) with the tab identity and lifetime. The background job acquires the backend and reads the snapshot, preview or selection. At most one preview runs and one waits. Selecting another file replaces the waiting request and cancels the previous read. Closing the prompt cancels reads, while submitted mutations continue through the ordered store commands.

The [stash preview](../crates/gitcomet-ui-gpui/src/view/panels/popover/stash_prompt/preview.rs) supplies both sides of the selected comparison to the shared renderer. Its selection gutter maps visible lines to the original Git patch by side and line number. In a collapsed line-by-line comparison the hunk checkbox sits alongside the separator or, when there is no separator, beside the first edit. Switching views and expanding context leave the draft selection intact.

An added, untracked or deleted file fills the pane without an Inline/Split selector. The renderer remembers the preferred layout for the next comparison. A green or red margin marks the change while the editor background and scrollbar stay clear. The renderer uses the file status, the presence of each side and the file headers in a multi-file patch. An empty side still counts as a file, so an edit that adds only lines to an existing file keeps its normal highlights. Rendered Markdown uses the same rule for paragraphs and tables.

Blame follows the newer side except for a deletion, where it reads the file shown on the old side. An unstaged deletion reads the index, a staged deletion reads HEAD, and a commit or comparison reads its first parent or base. Each contiguous blame block shares a label. The first visible rows position the label and its click targets at the top of the visible block until the next block takes its place. A merge blames its two sides by the [commits their index stages come from](../crates/gitcomet-git-gix/src/repo/blame/conflict.rs), and not the file with the conflict markers.

[`MainPaneView`](../crates/gitcomet-ui-gpui/src/view/panes/main.rs) retains its history and diff child views and composes interactive rebase and cherry-pick setup for the repository window. [Hosted diff panes](../crates/gitcomet-ui-gpui/src/view/hosted/diff_pane.rs) use the same renderer for their session or snapshot; pop-outs remain bound to their originating window host. Hosted presentation options are supplied separately from repository binding, and snapshots use read-only services. Repository window actions and popovers pass through typed commands in the host's [weak command adapter](../crates/gitcomet-ui-gpui/src/view/diff_commands.rs), while each renderer retains its selection, scroll, search, and presentation caches.

A hosted pane decorates its file with what its owner's `DiffPaneOptions::file_decor` returns for that `DiffFile`: a repository target or a snapshot's one file. A stacked file of a hosted stream is decorated the same way, as [Diff stream](#diff-stream) describes. The [pane](../crates/gitcomet-ui-gpui/src/view/hosted/diff_pane.rs) asks when it opens the file, in a deferred callback that never runs while it draws, and holds the answer while it keeps the file. Retargeting, a new snapshot, a closed target and dropping the pane let go of it and send `DiffPaneEvent::FileReleased`. `DiffPane::refresh_file` asks again and replaces the decoration in place, so what stays the same keeps its rows, and no `FileReleased` is sent.

Context actions target the clicked side and line, or the selection containing that line. The action captures its source revision and is discarded if that source or the file's actions change before invocation. `text_for_range` reads that explicit source range independently of the active selection.

A decoration's hosted views are an extension's own views at a line. Each is identified by its entity, so it keeps its state, measured size and focus across replacements. A `DiffHostedView::block` reserves rows between lines, an `end_of_line` view sits after the line's text on the line's row, and an `over` view floats over the text beside the line in a layer clipped to its column. Their keys and presses stay their own. Block rows coexist with review insets while source copying, searching and navigation continue to use document rows, and a block view growing above the top line keeps that line in place. Setting the target a pane shows or is loading again, rename source included, keeps its decoration, selection and loading state, while a closed pane opens it again.

The rows of a hosted file list scroll below the fixed header. Dragging their scrollbar leaves list observers idle. Owners can use `FileList::filter_chip_active` to check a chip by label when its set of paths changes.

When switching between commits, the list keeps the previous rows, or the status shown in their place, for up to 100 ms before showing progress. During that interval the rows ignore input, and the list exposes no files to its owner or to a diff stream. The new commit's rows start at the top.

Hosted file lists accept `FileListHeaderItem` controls beside the native grouping and sorting controls, and `FileList::set_filter` takes the query with a quick search bar's match case, whole word and regex options; a filter chip's query is matched with the default options. `ShellEvent::MainViewChanged` identifies main-view navigation independently of the generic `ViewChanged` events emitted by details and sidebar switches, so extensions can end view-scoped work without cancelling it when a panel tab changes.

The sidebar holds an on-demand [file history tab](../crates/gitcomet-ui-gpui/src/view/panes/file_history.rs) bound to one file. Both the pane and the worker match history pages to the opening as well as the path. Closing and reopening the same file cannot select a commit from an older page. It drives the main diff through the existing `ShowFileChangesAtCommit` and `OpenFileAtCommit` messages and follows later diff target changes.

The [sidebar heading](../crates/gitcomet-ui-gpui/src/view/panes/sidebar/header.rs) places Branches, Files, History and registered `SidebarTabDescriptor` contributions in one shared segmented control. The active label stays full; inactive labels truncate and then collapse to icons. Sidebar and details tab contributions without an icon use `icons/box.svg`. The same measured control determines the sidebar's minimum width, including its active tools, so pane resizing cannot hide tabs. Selection and tab visibility changes invalidate the parent layout before drawing. A larger minimum widens the sidebar; a smaller minimum leaves its current width intact until resized.

### Merge tool

The [merge tool](merge-tool.md) has four layers. The core [plans the merge](../crates/gitcomet-core/src/merge/plan.rs) of three texts. The store loads the file and its versions together with that plan. A [model without GPUI](../crates/gitcomet-conflict-resolver/src/document.rs) keeps the changes and what was decided about them. The [merge view](../crates/gitcomet-ui-gpui/src/view/panes/diff/merge.rs) draws them, and the [actions](../crates/gitcomet-ui-gpui/src/view/panes/diff/conflict_actions/mod.rs) of the `DiffRenderer` around it connect the view with the store, the search, blame and comparisons.

**Planning.** The plan has the aligned rows and blocks of KDiff3, so the window and the headless merge agree. When the texts have 10,000 lines or more together, a [line diff](../crates/gitcomet-core/src/merge/plan/regions.rs) of the whole files first finds the regions that differ, and only those are aligned. Versions with more than 6,000,000 lines together get no plan. The view then shows the conflicts that the file marks and nothing else.

**Document.** A `MergeDocument` lists the changes between the texts, the decision about each, and how many bytes every change and the unchanged text between two of them take in the result. The result itself is the text of an editor. A decision becomes one edit of that editor, and an edit typed there moves the changes below it or [decides the one it is in](../crates/gitcomet-conflict-resolver/src/document/edit.rs). Each undo step of the editor [keeps the decisions](../crates/gitcomet-ui-gpui/src/view/panes/diff/merge/changes.rs) that belong to its text, so undo brings back both. An undecided conflict has its base text in the result. Saving [writes markers](../crates/gitcomet-conflict-resolver/src/document/output.rs) in its place, in the style that the file uses and as long as its `conflict-marker-size` attribute says. Git reads the attributes before it puts the merged files in place. So for an unmerged file, what `conflict-marker-size` and `merge` say [at `HEAD`](../crates/gitcomet-git-gix/src/repo/text_attributes.rs) counts as well.

**Opening a file.** A file can have more in it than Git wrote. [`MergeDocument::adopt`](../crates/gitcomet-conflict-resolver/src/document/adopt.rs) compares it with both sides and with the text that the merge starts with, and takes each conflict that it still marks as one piece. Such a conflict is open unless somebody edited it. A change that reads like one of the sides is decided for that side, and any other text is taken as typed. Markers that are part of a version are text, as in a test of a merge tool, or in a base that Git had to merge from several first.

Git leaves our version, without markers, in a file whose lines it does not merge, for example because of NUL bytes or `-merge` in `.gitattributes`. The [session](../crates/gitcomet-core/src/conflict_session.rs) says so, and the merge of such a file starts anew. A file that marks no conflict may be such a file, or one that somebody resolved, so it is shown only once its versions are read.

**Long files.** The store reads the file on disk before its versions, so the marked conflicts are on screen first. Versions of up to 1 MiB together are then merged at once. A longer merge is [prepared on another thread](../crates/gitcomet-ui-gpui/src/view/panes/diff/conflict_actions/preparing.rs), together with the lines and widths that its editors need. Work done meanwhile is part of what is shown at the end. The [marked conflicts](../crates/gitcomet-conflict-resolver/src/document/marked.rs) say where a place in the first text is in the merged one, which keeps the selection, the caret and the lines in view.

An edit of the result does not search the text again. It looks at the [changes](../crates/gitcomet-conflict-resolver/src/document/result_lines.rs) and at the [lines like conflict markers](../crates/gitcomet-conflict-resolver/src/document/marker_lines.rs) beside it, and moves the others. The text that is staged or handed back to Git is searched for markers once more as a whole.

**Panes.** Every pane is a text editor of the UI kit, and only the Result can be edited. The texts have different lengths, so the panes share [one measure of the file](../crates/gitcomet-ui-gpui/src/view/panes/diff/merge/scroll_map.rs) that is as long as the longest of them at every change. Without vertical scroll sync each pane [keeps its own place](../crates/gitcomet-ui-gpui/src/view/panes/diff/merge/scrolling.rs), and only going to a change brings them together. [Gaps between rows](../crates/gitcomet-ui-gpui/src/view/panes/diff/merge/pane.rs) hold what has no text of its own: folds, cards, and the row of a conflict without base text. Connectors, line numbers and row colors are [painted](../crates/gitcomet-ui-gpui/src/view/panes/diff/merge/paint.rs) behind the texts for the visible part alone. The layouts only arrange the same panes in other ways.

**Comparing two versions.** The comparison is a [`DiffRenderer` of its own](../crates/gitcomet-ui-gpui/src/view/panes/diff/conflict_actions/comparing.rs) in place of the merge, with a snapshot of the two texts. Both share their settings except for the diff engine. Search and change navigation belong to the comparison while it is open, and saving and file navigation to the merge.

**The window of `git mergetool`.** Git starts `gitcomet mergetool --gui` once for every file and waits for it to exit. The first call [starts a process](../crates/gitcomet-app/src/merge_window.rs) for the window and hands its file over through a local socket. Later calls for the same repository and display find that window. Each call then waits, and exits with 0 when its file was saved, 1 when it was closed without saving and 2 after an error. The [window](../crates/gitcomet-ui-gpui/src/view/merge_files.rs) keeps the list of files and waits five seconds for the next one after a save. When a calling process ends, its file leaves the list unless it has unsaved work, on screen or while another file is open. A file that is done stays on screen until the store has the next one. It is not saved again then, and not taken for the next one.

**Files in no repository.** Other version control systems hand a merge tool files that Git knows nothing of. A call for one names its versions too, and the process with the window gives them to a [backend of its own](../crates/gitcomet-git-gix/src/repo/loose_merge.rs). That opens the folder of the merged file like a repository which has these conflicts and nothing else, so the store and the merge view need no other way to load and save. No session remembers such a folder. All of these files share one window, which does not wait for another file. It refuses other versions of a file whose merge is not done, and such a call opens a window for itself.

### Diff stream

**Layout.** In stream mode the [diff stream](../crates/gitcomet-ui-gpui/src/view/panes/diff/stream.rs) is the diff renderer's body (`DiffBody::Stream`), so the pane keeps its header and bottom bar. Each file has a compact heading above its session-bound renderer. The top heading stays pinned until the next one pushes it out.

Inactive headings use the diff canvas background and the staging area's thin horizontal dividers. The selected heading [fades](../crates/gitcomet-ui-gpui/src/view/rows/selection.rs) to the same highlight as the selected row in the file list. The transition follows the file as its heading becomes pinned. Reduced motion makes the change immediate.

A [`flow_uniform_list`](../crates/gitcomet-ui-kit/src/flow_uniform_list.rs) reserves the height of each section and builds just the visible rows. Before the viewport has a size, the stream starts loading at the requested file. It retains renderers near the viewport and tracks their indices. Each newly opened session gets a fresh `DiffViewId` so that late replies cannot reach a reopened file. The stream reuses the list of section positions until a measurement, display setting or list change affects it. Wheel events pass through pinned headings and horizontal scrollbars to the scroller.

When the reader drags the vertical scrollbar by a viewport or more between frames, the headings and selected path keep following the thumb. The stream waits to open new file sessions until the reader releases the thumb or 100 ms pass without another such jump. Wheel scrolling, keyboard navigation and a running search continue to load files as usual.

The stream pins each overflowing column's [horizontal scrollbar](../crates/gitcomet-ui-gpui/src/view/panes/diff/stream/scrollbars.rs) to the bottom of the visible part of its file. The bar moves below the last row when the end of the file comes into view. Wrapped lines need no horizontal scrollbar.

The vertical scrollbar covers the whole list. In Full and Collapsed modes a separate [20-pixel marker map](../crates/gitcomet-ui-gpui/src/view/panes/diff/marker_map.rs) beside it shows the viewport and nearby edits. Thin dividers mark file ends. Faint chevrons indicate more content beyond the map. A colored dot beside a chevron jumps to the nearest edit in that direction in the current file.

Clicking a tick goes to an edit and clicking empty space centers that location. Edits in the same four-pixel band share a tick and keep their individual navigation targets. A mixed list shades added and removed sections green and red without adding navigation targets. A list made up entirely of one-sided files has no marker map. Pictures, diagrams and cards contribute height without ticks.

The [map](../crates/gitcomet-ui-gpui/src/view/panes/diff/stream/minimap.rs) covers at least five typical files and at least the square root of the file count in viewports, between four and ten, but never so much that the viewport outline drops below 24 pixels. Its scale comes from the files' estimated heights, so it holds while files load. The viewport outline moves within the middle half of the map, and the map slides under it when a scroll carries the outline past that band. A jump past the whole map centers the new place.

The map's start moves with the content when a loading file shifts it. Files load nearest first, so a load moves only files farther out. Dividers and one-sided shading appear only at files whose height is settled: measured, fixed or one-sided with line counts. Ticks come from the edits of loaded files.

Dragging the viewport outline keeps the map scale fixed. Holding the outline near the top or bottom scrolls through the diff, including across file boundaries. Scrolling speeds up as the outline approaches the edge and stops when the reader moves it back toward the middle or releases it. The stream loads nearby files as the viewport moves.

The [edit index](../crates/gitcomet-ui-gpui/src/view/panes/diff/stream/edits.rs) belongs to a loaded renderer. The map uses binary search on section positions and sorted edit spans to find nearby edits without opening more sessions. A neighboring Full comparison can supply edit positions before its first draw. Its rows request [syntax highlighting](../crates/gitcomet-ui-gpui/src/view/panes/diff/diff_cache/syntax_documents.rs) when they come into view. Unloading the renderer drops the index.

Rendered Markdown uses the same [block and split band heights](../crates/gitcomet-ui-gpui/src/view/rows/markdown_document.rs) as the single-file preview. Marker positions include the preview padding and Split labels. The loaded section keeps height estimates until each block is measured. A new measurement [shifts the affected edits](../crates/gitcomet-ui-gpui/src/view/rows/markdown_document/change_offsets.rs) even when the document’s total height stays the same. Resizing the pane or moving the Split divider invalidates estimates for offscreen sections too.

Each section keeps its last measured height after its renderer unloads. The stream [estimates](../crates/gitcomet-ui-gpui/src/view/panes/diff/stream/geometry.rs) each unread file independently from its line counts and display settings. Added, deleted and untracked files have no unchanged lines to account for. A rendered Markdown document shares the stream's vertical scroll handle. The stream estimates its height from the document blocks before the first layout and then uses their measured height. Pictures and diagrams reserve a viewport while they load. Each image section has its own preview controls. Files without extensions use the same image signature check as the single-file view.

A loading file replaces its estimate with its measured height, but the [scrollbar thumb](../crates/gitcomet-ui-gpui/src/view/panes/diff/stream/thumb.rs) does not move. The thumb maps the offset through the place it was last drawn and both ends of the list. Only scrolling moves it, and each end stays exact.

**List.** The stream walks the list the selected file sits in. With no selected file, or one that has left the status, it keeps the list it already walks, as long as the repository, its lifetime and the scope are the same; otherwise it walks the scope's own list. The sections are rebuilt only when what the list is read from changes (`ListInputs`: the backing slice, its line stats, the submodule list, HEAD's gitlinks and the drawn order), so a session's reply rebuilds nothing. A commit's or comparison's list that is not loaded is unavailable, not empty: the stream keeps the files it had.

**Selection.** An explicit selection increments `selection_request_rev` and brings the file into view. In Full mode the stream uses the loaded edit index to reveal the first edit with surrounding context under the pinned heading. The reveal leaves keyboard focus and row selection alone. A scroll or another navigation request cancels a pending reveal. Search results and directional review steps use their own destinations. Files without eligible edits open at the heading.

The stream reports the file being viewed with `DiffStreamMsg::Viewed`. It follows the last file pressed or reached with a keyboard step while any of it is visible, then follows the file at the top. The scroll anchor keeps the same source line visible when lines wrap or files above change height. Scrolling up into the previous file anchors the next visible heading while the previous file loads. End keeps the bottom visible until the user moves away.

When the stream moves the selection (a scroll's report or a step into the next file), `DiffCommand::FollowStreamFile` has the status list show that file and drop a single selected row, which would otherwise keep the highlight; a selection of several files stays. A commit's or comparison's list follows through `DiffCommand::RevealCommitFile`.

A file revealed for a request stays selected until the user scrolls or presses elsewhere, since it may sit below the top at the list's end. The hold ends when that file leaves the list.

Each working-tree file's heading, including the pinned heading, offers Stage or Unstage for that file alone. The bottom bar and Space still act on a multi-file selection. Conflicts and submodules keep their own card actions.

Unstaging a rename resets both paths in the index. If that would also unstage another file because a file and directory traded places, the user must select those changes together.

The pane keeps the stream visible while the status refreshes, even if staging cleared the selection. The file that takes a departed file's place becomes the viewed one. A status list left with no files ends the stream.

**Keys and settings.** The pane's change and file keys drive the stream. A change step starts in the viewed file and can cross into the neighbouring file. Once the file loads, the step focuses its first or last change so the section draws the change outline. The pane also handles staging, unstaging, discarding and opening the editor for the viewed file. Escape closes the search or moves to the file list.

The [file controls](../crates/gitcomet-ui-gpui/src/view/panes/diff/stream/controls.rs) appear in regular and pinned headings. Clicking the path or right-clicking its heading opens the file menu for that file alone, even when the file list has a multi-selection. The adjacent copy icon copies the absolute path in the displayed checkout. Neither action changes the selection. Edit opens the file in the owning pane so unloading a section cannot drop the editor. When space is tight, the view controls move into a View menu, which becomes an icon at the narrowest widths.

Each file follows its pane's layout and context until the reader chooses Inline or Split, or Full or Collapsed, for that file. Selecting a mode in the main header or settings cog resets that setting's overrides across the stream, even for unloaded files and even when reselecting the current default. Hosted panes keep their own defaults. Blame is opt-in per file. Alt+I, Alt+S and Alt+B act on the viewed file. SVG, diagram and Markdown headings switch between the rendered preview and its source. Choosing a Markdown preview also selects Full. The section keeps these choices by path within the current stream, including when its renderer unloads. Markdown image approvals stay with the file and are cleared when the remote image policy changes.

The window supplies scroll sync, wrap, line numbers, the diff engine, the default tab size and whitespace settings. The bottom bar shows the viewed text file's encoding, line endings and tab size. Split sections scroll sideways together within each file when horizontal sync is enabled. Dragging the split divider changes the split ratio for the whole stream.

The blame column stays beside the code during horizontal scrolling. The current block's annotation stays at the top of the visible rows until the next block takes its place. Its resize grip sits halfway down the visible part of that file, between the pinned heading and the end of the visible rows. Each file keeps its own column width when it scrolls out of view.

In History, clicking a Blame message selects its commit. The two icons open the file before the change or at that commit, following renames. For a local change, the prior revision is its base. The [pane store](../crates/gitcomet-ui-gpui/src/view/pane_store.rs) routes these actions from any live section of the current History stream, including a file outside the selection. A historical preview uses the single-file Blame preference. Back restores Blame for the files that were visible. A newer choice in the same stream takes precedence.

**Search.** Each loaded section searches the query on a worker and highlights its own matches. The stream scans up to eight more files at once, with a combined budget of 5,000 changed lines when line counts are available. Larger diffs are read individually. Known pictures and rendered diagrams outside the viewport need no search session. The bar reports the focused match, total matches and number of matching files (`QuickSearchStatus::Stream`). A step past a file's last match selects the next file with a match.

What a search reads of each kind of file:

- A long diff behind its card is read, and a step onto a match in it asks for the diff.
- A conflicted file is the merge tool's and is not searched.
- A submodule has no text and is not searched.
- Pictures and rendered diagrams count no matches. SVG and diagram source text is searchable, as are rendered Markdown documents.
- A file that is reloading is counted once the reload lands, not from the rows it is replacing.

A regular expression that does not compile is reported once by the stream and reads no file. A file that recounts its rows focuses no match of its own, so a reload never moves the stream.

A count stands for the content and display it was taken under. The counts are dropped for another stream (even over the same paths), another layout, content mode, wrap, whitespace comparison or engine, a file whose listing changed, and the working-tree paths the watcher reports changed. A change that names no paths (an index or git-state change, the app's own write, a worktree change too broad to list) drops them all.

**Cards.** Three kinds of file show a card in place of a diff and open no session: a conflicted file, whose Resolve selects it for the merge tool (`Msg::SelectConflictDiff` ends the stream's scope); a submodule the loaded state knows, whose Show summary selects it for the single-file view; and a diff past `STREAM_DEFERRED_CHANGED_LINES`, until its Show diff is pressed. Change steps pass over cards. A loaded file whose body is not rows (a notice) gets a fixed height.

**Hosted panes.** The stream asks its [source](../crates/gitcomet-ui-gpui/src/view/panes/diff/stream/source.rs) where it lives: History's selection, or a hosted pane that follows a hosted file list (`DiffPane::set_file_list`). A [hosted pane](../crates/gitcomet-ui-gpui/src/view/hosted/diff_pane.rs) owns its own stream and attaches it to its renderer while it follows a list. The stream is the pane's body while the window's stream setting is on, the same setting History follows. The header offers the ∞ toggle only in a pane with a stream attached.

A hosted stream walks the list's shown files in the list's order: its sort, layout, groups, filter and chips, with the files inside collapsed groups and directories. Its sections are rebuilt when the change list's revision, the list's projection, its mode or its grouping changes. Its sessions open through `DiffStreamMsg::Window` under `StreamOwner::HostedPane`, and dropping the pane closes them.

The viewed file is the pane's own state. A scroll or a step into another file sends `DiffPaneEvent::FileViewed` and selects the file in the list without running the list's pick callback. `DiffPane::set_target` scrolls to the named file and opens no session of the pane's own. The pane's file-line calls read the viewed file's section. Turning the setting off, or taking the list away, opens the viewed file in the pane's own session.

A hosted stream offers file actions through its path menus. Its panes keep their own selection and policy. Only History’s stream gives way to the built-in editor. Stage follows the pane's policy.

**Hosted headings.** A hosted pane's owner can list what each heading holds after its path through `DiffPaneOptions::stream_header`. The list is drawn in its order and mixes three kinds of `DiffHeaderItem`: the owner's buttons, the host's view controls and the host's Stage or Unstage. The stream asks for the list as it draws each regular or pinned heading, including headings that are still loading, and when it opens the file's menu. Without `stream_header` a heading holds the host's view controls, then Stage or Unstage.

A host control or a button id shows once, at its first place in the list. A host control left out is hidden from the heading only. Stage or Unstage and the view choices join the file's menu under a heading that leaves them out, and `DiffPanePolicy` still decides what the user may do.

A `DiffHeaderButton` is an icon, with its action's label as its tooltip and an id the owner chooses. Its action runs after the click and targets the file in that heading without moving the viewport. An owner can add a visible label with `DiffHeaderButton::with_label`, and the icon and label are then one click target. `DiffHeaderButton::with_style` picks one of four looks the host draws from its theme: plain, accent, selected or danger. `DiffHeaderButton::disabled_reason` disables the button and shows the reason as its tooltip.

The list sets how wide a heading must be before it shortens. That width counts each button with its label, and each listed host control whether or not the file draws it. Labels therefore move the view controls into the View menu sooner, and a heading too narrow for its labels shows every button as its icon alone.

**Hosted decorations.** Each stacked file is decorated as a file of its own. When a section loads, the stream asks the pane owner's `file_decor` for its file in a deferred callback, and gives the answer to the section's renderer if the section still shows that file. A section that unloads, is retargeted or leaves the list lets go of its decoration with `FileReleased`, and so does every section when the stream closes. `refresh_file` asks again for a loaded section. While the stream stands in for the pane's body, the pane's own file holds no decoration.

A section measures its hosted views and places its inset and view rows at the stream's row pitch before its rows are counted. It sends its own `ChangeStops` once drawn. Over views are not drawn in a section, and its annotations get no scrollbar markers.

**Edit.** The file path menu, the row context menu and Alt+E use the file's [editing rules](../crates/gitcomet-ui-gpui/src/view/panes/diff/file_editor.rs). The editor opens the working-tree copy. Bare repositories, deleted working-tree files, pictures and cards have no Edit action. Switching an SVG to Code makes its source editable. A dot beside the path marks unsaved work. The path menu offers Exit editing, and Escape, Save and Cancel stay available.

Edit selects the file and opens the editor. The stream closes its live diff sessions while the editor is open. Returning to the same repository and file list restores the view settings for each remaining file and opens fresh sessions near the viewport.

## Branch sidebar list

The branch sidebar uses one [virtualized list](../crates/gitcomet-ui-kit/src/variable_height_list.rs). Only open item details and the card shown when every section is hidden can exceed one line. The list knows every height before layout and renders only the rows in view.

The [worktree sort](../crates/gitcomet-ui-gpui/src/view/branch_sidebar/worktree_sort.rs) applies to filtered sidebar rows before the list assigns row keys and inserts open details. The repository keeps Git’s original order. Branch sorting uses the live checkout in each open tab. Activity sorting invalidates the cached ordering when the worktree revision changes. Equal sort keys use the full path in ascending order.

Opening details reuses the filtered rows and their keys. The renderer reads the latest worktree counts and activity time when it draws them. A refresh can change the order under activity sorting or change the height of an open worktree when a detail line appears or disappears.

Extension rows also stay on one line.

- A detail appears as a **·** note after the name and any state label. As space shrinks, the built-in folder and branch notes disappear first, then the extension note, then the state label.
- Trailing spans are one status part, left out before the row's own status.
- A contributed row's first time span ends the row in the built-in rows' short form, and the menu's "⋮" takes its place on hover.

Extensions add to it from data, never views:

| Extension point | What it does |
|---|---|
| `SidebarProvider` | Adds sections of rows, placed before or after a built-in section or at the end. The minimized rail uses the section’s icon, defaulting to `icons/box.svg`. The expanded header shows the title, row count and fold chevron. A click folds or unfolds the section. Clicking a folded or stuck header reveals its rows. `with_header_action` runs when the open header is at the start of its rows. The chevron still folds it. Rows can carry a detail, shown as a note on their line, buttons and a menu, and sit in collapsible groups; an empty section can show a caption. |
| `SidebarDecorator` | Hides, replaces or decorates built-in rows, branches and whole sections, and adds entries to built-in rows' menus; where two decorate the same row or branch, both decorations show in registration order, and for hiding, replacing and sections the later decorator wins. |

- Both are rebuilt only when their `SlotSignal` revision or the repository changes.
- A section with an empty caption keeps only its header, with a zero count.
- [The presentation](../crates/gitcomet-ui-gpui/src/view/sidebar_presentation.rs) splices them in before search, so contributed and hidden rows behave like built-in ones in search, match counts, the collapsed rail, saved collapse state and sticky headers, and a folder left empty goes too.
- The collapsed rail lists the same sections in the same order: a contributed section has its icon there and opens in the rail's popover, a section an extension hides has none, and a replaced one shows its replacement's. While the sidebar is collapsed the rail asks the providers itself, on the same signals.
- Users hide and order built-in and contributed sections by their header keys. The [sidebar preferences](../crates/gitcomet-ui-gpui/src/view/panes/sidebar/section_preferences.rs) keep the hidden set, [section order](../crates/gitcomet-ui-gpui/src/view/branch_sidebar/section_order.rs) and worktree sort in the session file. Each change goes to every main window and the settings window as one `PreferenceChange`.
- The row builder leaves hidden sections out before search, so they have no rows, rail icon or data request. The worktree list still loads for branch badges.
- Settings, the list and the rail share one section order.
- A contributed section follows its declared placement until the user first reorders the sidebar, which saves the place of every placed section loaded then. One placed next to a built-in section that is hidden or missing goes to the end. A section whose extension is not loaded keeps its saved place when others move. A replacement takes the place of the built-in section it replaces.
- A branch decoration's spans sit after the push and pull marks and before the worktree badge. A replaced branch keeps its pins and sticky place but runs the extension's actions instead of checkout.
