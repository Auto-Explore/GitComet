# Architecture

GitComet separates Git contracts, application state, and GPUI presentation, with explicit owners for repository work and editable documents.

## Crate boundaries

The [workspace layout](../CONTRIBUTING.md#workspace-layout) lists each crate's role. `gitcomet-base` holds product identity, per-user directories and instrumentation without Git domain types, so the UI kit builds on it rather than on core. `gitcomet-core` re-exports those modules and defines domain types and service contracts; `gitcomet-git-gix` implements those contracts using gix and Git subprocesses. `gitcomet-state` depends on core and receives its backend through the service traits. The GPUI host composes state, reusable UI components, and compiled-in extensions.

Products launch through [`AppLaunch`](../crates/gitcomet-app/src/lib.rs) or [`UiLaunch`](../crates/gitcomet-ui-gpui/src/app/launch.rs). Extensions use [`gitcomet-extension-api`](../crates/gitcomet-extension-api/src/lib.rs), including weak window and repository handles; its contract does not depend on the UI host. The [example product](../crates/gitcomet-extension-example-app) exercises these public interfaces in its own build context.

The extension [`Registry`](../crates/gitcomet-extension-api/src/registry.rs) validates key chords and optional context predicates with GPUI's parsers before keymap installation. Invalid contexts join the existing registration errors, preserving declaration order and reporting all registration problems together.

A [canvas overlay](../crates/gitcomet-ui-gpui/src/view/canvas_overlays.rs) replaces one repository's main slot with an extension's view, at most one per repository, while the action bar, sidebar, details, bottom panel and status bar stay. History or the selected repository view stays built behind it and is drawn again unchanged when the overlay hides; showing and hiding never emit `ViewChanged` or `MainViewChanged`. Anything that asks for the main canvas hides it: a view tab, including the one behind, navigation, Back, choosing a commit or file (the one shown included), or a document taking the slot. Background changes such as reloads never do.

Extension commands declare working-file access with `CommandDescriptor::requiring_working_tree()`. The default requirement permits repository-only and generic commands in bare mode. The host applies declared requirements in palettes, menus and deferred key-command dispatch, then rechecks the selected repository before invoking the handler. Backend guards also protect extensions that obtain an `Arc<dyn GitRepository>` directly. Extensions can place the mode indicator with `BuiltinBarItem::RepositoryMode`; its default location is `ActionBarStart`, beside `Worktree`, and it remains visible in extension repository views.

[Dependency checks](../scripts/ci/boundaries.py) enforce the layering across normal and build dependencies, and [a grammar check](../scripts/ci/grammar_symbols.py) fails when two linked crates define the same tree-sitter language. GPUI revisions and gix features are selected in the [workspace manifest](../Cargo.toml); local dependency patches and grammar changes are documented in [vendor/README.md](../vendor/README.md).

Back and Forward follow repository tabs, view tabs, History steps and deliberate visits inside extension views on one timeline per window. Closing a repository removes its visits. Canvas overlays and standalone documents sit outside the timeline. [Window timeline](../crates/gitcomet-ui-gpui/src/view/nav_timeline.rs)

Holding or right-clicking Back or Forward lists the places it leads to. Each row names its repository, plus its view when that is an extension view. An extension that calls `Registrar::name_history_places` names History too. [Place names](../crates/gitcomet-ui-gpui/src/view/nav_timeline_host/menu.rs)

### History visits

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

### Testing with FakeWindowHost

The extension API's `test-support` feature provides `FakeWindowHost`. Register the descriptor with `register_repository_view` and use a GPUI test window's ID to exercise preparation. After running pending GPUI tasks, `requests()` reports actual selections, declines and cancellations. Register canvas overlays with `register_canvas_overlay` to receive visibility callbacks, including `Dropped` when an overlay is forgotten or its repository closes. [Fake host](../crates/gitcomet-extension-api/src/fake_host.rs)

Register History visit handlers with `register_history_visit_handler` before calling `update_history_visit`, which `requests()` then records. The fake keeps one History visit per repository. `history_visit_data` returns what a contribution last kept there, to hand to its handler's restore, until the repository closes.

## Git contracts and errors

[`GitBackend` and `GitRepository`](../crates/gitcomet-core/src/services.rs) are `Send + Sync` traits used through `Arc<dyn ...>`, including by downstream backend implementations. Required methods define the common behavior; optional capabilities have conservative defaults. The canonical cancellable read families accept an explicit token. Implementations that perform these reads preserve the token when delegating and check it before work and before returning success; optional absent/unsupported defaults retain their capability-specific behavior. `ConfiguredBackend` applies repository options and forwards backend-wide object-store release for maintenance.

The gix backend owns its repository handles and private [history cache](../crates/gitcomet-git-gix/src/repo/log/cache.rs). Cache keys, retention limits, canonical repository identity, and shared history data remain backend concerns.

Repository mode comes from native Git's effective `--is-bare-repository` result. A shared bare configuration does not make a linked checkout bare. `RepositoryRequirement` expresses whether an operation needs a repository or a working tree, independently of its mutation classification. UI availability, state admission, queued execution and backend methods enforce the same distinction. Large-file requirements also depend on paths, diff targets and explicit force flags.

Bare conversion uses a read-only preview bound to the observed repository identity. Existing checkout repair updates local configuration; genuine conversion stages a native checkout beside the original root, then installs it under a durable recovery journal and cross-process operation lock. State quiesces affected repository work, retires old handles and reopens the main and linked repositories. Old backend handles fail with `RepositoryChanged`. [Bare repositories](bare-repositories.md) owns the user-facing behavior and supported layouts.

Core [`Error`](../crates/gitcomet-core/src/error.rs) retains an `ErrorKind` for recovery decisions, with optional typed source and operation/path context. Backend and state wrappers preserve native I/O causes; recovery and cleanup errors retain independent failures together. Paths keep their native representation, and `GitFailure` retains raw stdout and stderr bytes. The shared error representation makes errors cheap to clone into state. Formatting includes diagnostic context; callers classify failures through `kind()`.

## State and repository work

[`AppStore`](../crates/gitcomet-state/src/store/mod.rs) processes messages on its worker and publishes `Arc<AppState>` snapshots. [`PreparedReduction`](../crates/gitcomet-state/src/store/reducer/prepared.rs) resolves the required time, paths, saved preferences, and selected-file Git/filesystem facts before the model write lock. Short read-lock sections capture the required inputs without retaining a full snapshot during those queries. Reducers consume the prepared facts, update the model, and return effects; the scheduler dispatches work and sends completion messages back through the store. Failed repository-open cleanup retains synchronous session and recent-repository persistence.

```text
UI or filesystem event → Msg → prepare inputs → reducer → AppState snapshot
                                                 |
                                                 → Effect → scheduler → Git/filesystem work
                                                                |
                                                                → completion Msg → worker
```

The [message classification](../crates/gitcomet-state/src/msg/class.rs) holds one row per message: whether it needs Git, how it moves the main view, whether it is a control message or a completion, and which facts it prepares. The worker's queue, the preparation step and the reducer's entry read that row. The table has no fallback, so a new message does not compile without one.

The public [`msg`](../crates/gitcomet-state/src/msg.rs) facade exposes typed effect families for persistence, control, status, references, and repository commands. Their [schedulers](../crates/gitcomet-state/src/store/effects.rs) select the existing executor pools. Background worktree scans, history searches, persistence, and foreground loads retain separate scheduling needs; file-management mutations use the shared filesystem executor.

File-history and conflict loading have private feature owners on both sides of the effect boundary. Their [history reducer](../crates/gitcomet-state/src/store/reducer/file_history.rs) and [conflict reducer](../crates/gitcomet-state/src/store/reducer/conflict_load.rs) own feature transitions and completion handling. The matching [history scheduler](../crates/gitcomet-state/src/store/effects/file_history.rs) and [conflict scheduler](../crates/gitcomet-state/src/store/effects/conflict_load.rs) own executor payloads and reads. The central reducer and scheduler dispatch to these modules; request admission remains in the model owners described below.

Each file-history opening issues a [`FileHistoryRequestId`](../crates/gitcomet-state/src/model/history.rs). Its first page and continuation chain retain that identity. Completions must match the active request, path and expected page before replacing or extending history; an earlier opening cannot overwrite a newer result for the same path.

Conflict loads issue a separate [`ConflictLoadRequestId`](../crates/gitcomet-state/src/model/diff.rs). The conflict owner begins each load and accepts only completions matching its current identity and path. Admission precedes session restoration and autosolve, so an earlier same-path load cannot consume a pending restore or replace a newer full conflict load with provisional content.

`AppState.diff_selection_mode` shows History's selected diff alone or as a [diff stream](../crates/gitcomet-state/src/model/diff_stream.rs) of every file in its list. In stream mode, admission records the `StreamScope` that `RepoState::stream_scope` gives the target: a status area, a commit's files or a comparison's. A conflict, a submodule, a content view or a file outside every list gets no scope and loads as usual, so a submodule keeps its summary.

While a selection has a scope, it holds no content: both ways into the reducer (`reduce_prepared` and the store's inline tab switch) withhold every effect that would load it, whichever path planned it, and reset what it marked as loading. Turning the stream on releases what the selection had loaded, and a single-file read that completes afterwards is dropped.

Selections the user asks for bump `selection_request_rev`; the stream's reports of the file being viewed do not. A report carries the request its frame had seen and is dropped once a later request, a dismissal or another list has superseded it. A report for a file the stream shows as a card (a conflict, a submodule) selects nothing and clears the selection, so no file action reaches the file viewed before it.

Staging or discarding the selected file clears the selection and keeps the scope. Everything else that closes the diff drops it: a dismissal, a commit, a reset or another command that clears the selection, and a reopen. A tab switch drops a commit's scope with the details that held its file list, and the retained diff loads in the single-file view.

The user's encoding override belongs to the selected file. It is shared only with the stream's own sessions, the ones its window opened, never with a hosted pane's session on the same file. A section opened for that file reads with it, a change to it reloads the sections showing the file, and selecting a file again takes back the override its section still reads with.

The stream loads its sections through diff sessions. `Msg::DiffSessionWindow` closes the sessions it lists, then opens or retargets the rest in its order, in one reduction, so their loads queue in screen order on the session lane.

[`RepoLoadsInFlight`](../crates/gitcomet-state/src/model/loads.rs) coalesces ordinary loads by `LoadKind`. Repository load epochs, log sequences, and line-statistics generations identify different kinds of stale work. Log walks, linked-worktree scans, and line statistics keep their own completion protocols. These loads check the current epoch or request when accepting a completion.

The worker's private [`RepositoryRuntimes`](../crates/gitcomet-state/src/store/repository_runtime.rs) pairs backend connections, ordinary repository load scopes, and linked-worktree cache leases with each model repository lifetime. These live resources belong to the worker. Calls within the same load epoch reuse an active scope; replacing it cancels the previous scope while retaining the connection and lease. Removing a repository retires the owner; disposal outside the state write lock revokes the lease, releases cache ownership, and cancels its load scope. The [repository resource budget](repository-resource-budget.md) also retires the owners of inactive tabs that are neither warm nor pinned. Those tabs stay open with their lifetime, and their next open resumes it. Tasks retaining a lease cannot repopulate a cache after its owner closes. Signature verification and history find retain independent cancellation protocols.

The private [`AutoFetchCoordinator`](../crates/gitcomet-state/src/store/auto_fetch.rs) owns process-shared automatic-fetch schedules and one worker. Normal repository windows subscribe by repository lifetime; canonical workdirs that share a Git common directory and resolve the same fetch configuration share one fetch and schedule, and canonical Git common directories arbitrate with foreground commands. Automatic-fetch cancellation is independent of ordinary load scopes, so changing tabs does not stop a fetch. Graceful application shutdown cancels the active fetch and joins the coordinator before returning to GPUI, including backend process reaping. Post-fetch reference and history reads retain background origin through the existing load-coalescing slots; their failures preserve cached snapshots and update quiet fetch status without foreground diagnostics.

The reference scheduler reads a current-branch tracking snapshot for repository-tab indicators and the action bar. For unopened restored tabs it uses a temporary backend handle while leaving normal history and worktree data unloaded. Repository state retains previously known tracking data as stale when revalidation fails or is cancelled. Pending replacement reads and repository load epochs prevent older completions from replacing a newer snapshot.

## Reusable UI components

The reusable [`TextInput`](../crates/gitcomet-ui-kit/src/text_input.rs) owns text-edit history and selection/composition bookkeeping. Platform typing, IME composition and programmatic range replacements share one private edit operation. Composition selections are relative to the inserted text, and new replacements invalidate redo history. Entry points retain their focus, read-only and protected-content rules; programmatic view-preserving replacements retain their caret and scroll policy.

[`focus_order`](../crates/gitcomet-ui-kit/src/focus_order.rs) gives every window browser-style Tab order. The host binds `focus_order::key_bindings()` and calls `focus_order::install` beside them, for every window kind; views take no part beyond declaring their fields. A field is a focus handle with a tab index (`field`, `field_at`, `TextInputOptions::tab_index`): lower indices come first, equal ones in paint order, and `tab_stop(false)` leaves a control to the pointer. A [`TabScope`](../crates/gitcomet-ui-kit/src/focus_order.rs) makes a form of an element: Tab wraps at its ends, indices inside it count from zero and apart from every other form's, and a press inside it that none of its controls took keeps the focused field. A `TabScope::modal` (a dialog, a popover) also takes Tab from the rest of its window while it is shown, so Tab from a window whose focus was cleared enters the dialog rather than what it covers; of several shown, the one painted last takes it, and one with no field takes focus itself. Every popover, the command palette, the Documents picker, the Go to dialog and hosted extension dialogs in both windows are modal scopes, and the authentication prompt is a plain one; none handles Tab itself or lists which forms may. An element that uses Tab adds `CAPTURES_TAB` to its key context and the bindings stand aside; a `TextInput` does so from its `TextInputTab` setting, `Report` for pickers and `Insert` for code editors, which give Tab up while read-only and Shift-Tab always.

[`ContextMenuEntry`](../crates/gitcomet-ui-kit/src/components/context_menu.rs) receives an explicit asset path and `ContextMenuTone`. Git action names and English-label inference belong to the host's [menu presentation policy](../crates/gitcomet-ui-gpui/src/view/menu_presentation.rs); supplied assets take precedence over inferred icons. TextInput and settings-hosted menus share the entry's disabled gate, focus preservation and activation on completed clicks. Settings closes its menu and restores focus before invoking the action.

## Documents and diff presentation

Each `WindowHost` shares one [`DocumentOwner`](../crates/gitcomet-ui-gpui/src/view/documents/buffers.rs) among its panes. The repository window's [UI model](../crates/gitcomet-ui-gpui/src/view/app_model.rs) creates the owner used by repository editors, standalone documents, and hosted diff panes. The [settings host](../crates/gitcomet-ui-gpui/src/view/settings_window/extension_host.rs) supplies its own owner with read-only services. A `BufferId` identifies an editing session independently of its path; disk identity and version track the file being edited. Dirty text, format choices, content fingerprints, and pending writes belong to the buffer. Save completion matches the operation and compares the current fingerprint with the submitted one, preserving edits made after the write was submitted.

The reusable [`DiffRenderer`](../crates/gitcomet-ui-gpui/src/view/panes/diff.rs) receives explicit [`DiffPaneInput`](../crates/gitcomet-ui-gpui/src/view/panes/diff/input.rs), preferences, and [`DiffServices`](../crates/gitcomet-ui-gpui/src/view/panes/diff/services.rs). Input selects a repository/session binding or supplied diff snapshot. Services provide document ownership, store access, commands, navigation, and tooltips. Repository bindings check the repository lifetime and session so a detached pane cannot silently attach to a replacement repository. The host-only [environment](../crates/gitcomet-ui-gpui/src/view/hosted/environment.rs) assembles services and a preference source; the renderer copies the preference values it needs.

Repository editor saves capture their repository lifetime and require a working tree both when obtaining the save origin and when submitting the write. `DocumentOwner` submits `FilesystemRequest` to state; it does not write directly. The filesystem executor retains the backend operation lease through the actual write and checks affected repository roots across windows. Detached documents outside those roots retain their normal save behavior.

The [row dispatcher](../crates/gitcomet-ui-gpui/src/view/rows/diff.rs) prepares shared render-pass inputs and delegates to [file rows](../crates/gitcomet-ui-gpui/src/view/rows/diff/file_rows.rs), [patch rows](../crates/gitcomet-ui-gpui/src/view/rows/diff/patch_rows.rs) and [blame presentation](../crates/gitcomet-ui-gpui/src/view/rows/diff/blame_presentation.rs). Branch helpers receive the renderer, visible range and GPUI context explicitly. The [canvas element](../crates/gitcomet-ui-gpui/src/view/rows/diff_canvas.rs) owns row layout and painting; its private modules own annotations, stage gutters, streamed text and pointer interaction around the shared geometry.

[`MainPaneView`](../crates/gitcomet-ui-gpui/src/view/panes/main.rs) retains its history and diff child views and composes interactive rebase and cherry-pick setup for the repository window. [Hosted diff panes](../crates/gitcomet-ui-gpui/src/view/hosted/diff_pane.rs) use the same renderer for their session or snapshot; pop-outs remain bound to their originating window host. Hosted presentation options are supplied separately from repository binding, and snapshots use read-only services. Repository window actions and popovers pass through typed commands in the host's [weak command adapter](../crates/gitcomet-ui-gpui/src/view/diff_commands.rs), while each renderer retains its selection, scroll, search, and presentation caches.

Hosted panes accept source context actions targeted at the clicked side and line, or the selection containing that line. The action captures its source revision and is discarded if that source or the available actions change before invocation. `text_for_range` reads that explicit source range independently of the active selection. `DiffPane::set_views` hosts an extension's own views at a line; each is identified by its entity, so it keeps its state and measured size across replacements. A `DiffHostedView::block` reserves rows between lines, an `end_of_line` view sits after the line's text on the line's row, and an `over` view floats over the text beside the line in a layer clipped to its column. Their keys and presses stay their own. Block rows coexist with review insets while source copying, searching and navigation continue to use document rows, and a block view growing above the top line keeps that line in place. Replacing the source removes the views. Setting the target a pane shows or is loading again, rename source included, preserves the views, selection and loading state, while a closed pane opens it again; insets and annotations are managed explicitly by the extension. Hosted file lists accept `FileListHeaderItem` controls beside the native grouping and sorting controls, and `FileList::set_filter` takes the query with a quick search bar's match case, whole word and regex options; a filter chip's query is matched with the default options. `ShellEvent::MainViewChanged` identifies main-view navigation independently of the generic `ViewChanged` events emitted by details and sidebar switches, so extensions can end view-scoped work without cancelling it when a panel tab changes.

The sidebar holds an on-demand [file history tab](../crates/gitcomet-ui-gpui/src/view/panes/file_history.rs) bound to one file. It drives the main diff through the existing `ShowFileChangesAtCommit` and `OpenFileAtCommit` messages and follows later diff target changes.

The [sidebar heading](../crates/gitcomet-ui-gpui/src/view/panes/sidebar/header.rs) places Branches, Files, History and registered `SidebarTabDescriptor` contributions in one shared segmented control. The active label stays full; inactive labels truncate and then collapse to icons. Sidebar and details tab contributions without an icon use `icons/box.svg`. The same measured control determines the sidebar's minimum width, including its active tools, so pane resizing cannot hide tabs. Selection and tab visibility changes invalidate the parent layout before drawing. A larger minimum widens the sidebar; a smaller minimum leaves its current width intact until resized.

### Diff stream

**Layout.** In stream mode the [diff stream](../crates/gitcomet-ui-gpui/src/view/panes/diff/stream.rs) is the diff renderer's body (`DiffBody::Stream`), so the pane keeps its header and bottom bar. Each file of the selection's list is a section: a heading over a session-bound renderer whose hosted layout is a stream section. The heading of the file at the top stays pinned until the next one pushes it out. The selected file's heading wears the file list's selected-row fill.

A section's rows are a [`flow_uniform_list`](../crates/gitcomet-ui-kit/src/flow_uniform_list.rs) at their full height, built only where the stream's scroller clips them. The stream keeps renderers for the sections near its viewport and moves their sessions with `Msg::DiffSessionWindow`. Each load opens a session under a new `DiffViewId`: a session reopened under an old id would count its generations from zero, and a late reply to the closed one could pass for it. A section's reveals and paging become requests the stream carries out. Headings and section bodies are built for the rows the list shows, not for every file of the list.

The stream pins each overflowing column's [horizontal scrollbar](../crates/gitcomet-ui-gpui/src/view/panes/diff/stream/scrollbars.rs) to the bottom of the visible part of its file. The bar moves below the last row when the end of the file comes into view. Wrapped lines need no horizontal scrollbar.

Each section keeps its last measured row count and scrollbar height after its renderer unloads. The stream [estimates](../crates/gitcomet-ui-gpui/src/view/panes/diff/stream/geometry.rs) the heights of files it has yet to load from their line counts. This keeps the vertical scroll position stable as files load and unload.

**List.** The stream walks the list the selected file sits in. With no selected file, or one that has left the status, it keeps the list it already walks, as long as the repository, its lifetime and the scope are the same; otherwise it walks the scope's own list. The sections are rebuilt only when what the list is read from changes (`ListInputs`: the backing slice, its line stats, the submodule list, HEAD's gitlinks and the drawn order), so a session's reply rebuilds nothing. A commit's or comparison's list that is not loaded is unavailable, not empty: the stream keeps the files it had.

**Selection.** A selection the user asks for (a moved `selection_request_rev`) scrolls its file to the top, and the stream reports the file being viewed with `Msg::StreamViewedChanged`: the file last pressed or stepped in while any of it shows, else the file at the top. The stream anchors on the file at the top and its offset into it, so its place holds while files above load or leave.

When the stream moves the selection (a scroll's report or a step into the next file), `DiffCommand::FollowStreamFile` has the status list show that file and drop a single selected row, which would otherwise keep the highlight; a selection of several files stays. A commit's or comparison's list follows through `DiffCommand::RevealCommitFile`.

A file revealed for a request stays selected until the user scrolls or presses elsewhere, since it may sit below the top at the list's end. The hold ends when that file leaves the list.

Each working-tree file's heading, including the pinned heading, offers Stage or Unstage for that file alone. The bottom bar and Space still act on a multi-file selection. Conflicts and submodules keep their own card actions.

Unstaging a rename resets both paths in the index. If that would also unstage another file because a file and directory traded places, the user must select those changes together.

The pane keeps the stream visible while the status refreshes, even if staging cleared the selection. The file that takes a departed file's place becomes the viewed one. A status list left with no files ends the stream.

**Keys and settings.** The pane's change and file keys drive the stream: a change step runs in the file last pressed or stepped in, or the top one, and past its last change selects the neighbouring file and lands on its first or last change once it has loaded. A focused section leaves those keys to the pane. It also leaves the chords that act on the viewed file: stage, unstage and discard (Ctrl/Cmd+S, Ctrl/Cmd+U) and the editor (Alt+E). The pane's settings go to the pane too: layout (Alt+I, Alt+S), blame (Alt+B), and Escape, which closes the search or moves to the file list. A step gives keyboard focus to the section it lands in, because a section draws its change outline only while focused.

As the pane draws, it gives every live section the window's layout, scroll sync, content mode, wrap, line-number, engine, tab size, whitespace comparison and whitespace marker settings; a split section draws its two columns as flow lists, which scroll sideways together when the scroll sync says so. It also keeps each live section as wide as the list and at the stream's one split ratio: a divider dragged in any file sets it for all of them, and a file that loads later starts there. Blame is one of those display settings: each live section loads and draws its own annotation column, and the pane requests none for its unloaded selection.

**Search.** The pane's search bar searches the stream: the stream gives the query to every loaded section, which highlights and counts its own matches on the search worker, and reads the rest by loading one file beyond its window at a time. The bar reports the focused match over all files and the files that have one (`QuickSearchStatus::Stream`) and enables its previous and next from the stream's counts; a step past a file's last match selects the next file that has one.

What a search reads of each kind of file:

- A long diff behind its card is read, and a step onto a match in it asks for the diff.
- A conflicted file is the merge tool's and is not searched.
- A submodule has no text and is not searched.
- A file read as a picture counts no matches.
- A file that is reloading is counted once the reload lands, not from the rows it is replacing.

A regular expression that does not compile is reported once by the stream and reads no file. A file that recounts its rows focuses no match of its own, so a reload never moves the stream.

A count stands for the content and display it was taken under. The counts are dropped for another stream (even over the same paths), another layout, content mode, wrap, whitespace comparison or engine, a file whose listing changed, and the working-tree paths the watcher reports changed. A change that names no paths (an index or git-state change, the app's own write, a worktree change too broad to list) drops them all.

**Cards.** Three kinds of file show a card in place of a diff and open no session: a conflicted file, whose Resolve selects it for the merge tool (`Msg::SelectConflictDiff` ends the stream's scope); a submodule the loaded state knows, whose Show summary selects it for the single-file view; and a diff past `STREAM_DEFERRED_CHANGED_LINES`, until its Show diff is pressed. Change steps pass over cards. A loaded file whose body is not rows (a notice) gets a fixed height.

**Edit.** Edit is per file: the pane's header drops its Edit while the stream shows, and each section's heading has one that selects the file and opens the editor, which the stream gives way to until it closes. A heading offers it by the single-file control's rule (`edit_offered`, which both call): for a file with a working-tree copy (the working tree's own or a commit's) in a repository that has a working tree, and not for a picture. A card's file has its own action and no Edit.

## Branch sidebar list

The branch sidebar is one [virtualized list](../crates/gitcomet-ui-kit/src/variable_height_list.rs) that builds only the rows in view; a row is one line, two lines (worktrees, stashes, submodules, and any row an extension gives a detail line) or a three-line empty-section card.

Extensions add to it from data, never views:

| Extension point | What it does |
|---|---|
| `SidebarProvider` | Adds sections of rows, placed before or after a built-in section or at the end. A section's header carries its icon (`icons/box.svg` without one) and, like a built-in header, scrolls to the section when clicked; the section does not fold. `with_header_action` gives the click something else to do where the section starts, and a header stuck to an edge still scrolls. Rows can carry a second line, buttons and a right-click menu, and sit in collapsible groups; an empty section can show a caption. |
| `SidebarDecorator` | Hides, replaces or decorates built-in rows, branches and whole sections, and adds entries to built-in rows' menus; where two decorate the same row or branch, both decorations show in registration order, and for hiding, replacing and sections the later decorator wins. |

- Both are rebuilt only when their `SlotSignal` revision or the repository changes.
- [The presentation](../crates/gitcomet-ui-gpui/src/view/sidebar_presentation.rs) splices them in before search, so contributed and hidden rows behave like built-in ones in search, match counts, the collapsed rail, saved collapse state and sticky headers, and a folder left empty goes too.
- The collapsed rail lists the same sections in the same order: a contributed section has its icon there and opens in the rail's popover, a hidden section has none, and a replaced one shows its replacement's. While the sidebar is collapsed the rail asks the providers itself, on the same signals.
- Branch rows stay one line, since they stick to the top. A replaced branch keeps its pins and sticky place but runs the extension's actions instead of checkout.
