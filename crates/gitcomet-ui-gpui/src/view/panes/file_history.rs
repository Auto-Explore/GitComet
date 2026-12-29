use super::super::*;
use crate::ui_scale::UiScale;
use crate::view::date_time::{DateTimeFormat, Timezone};
use crate::view::gitcomet_view_requests::{RootRequest, RootRequests as _};
use crate::view::panels::popover::picker_nav::{
    PickerNavKeys, PickerNavOutcome, handle_picker_nav,
};
use crate::view::panels::popover::rows_cache::{self, CachedRows, RowsCache};
use gitcomet_core::domain::{FOLDER_HISTORY_LIMIT, HistorySubject};
use gitcomet_core::services::CancellationToken;
use gitcomet_state::model::OlderFileHistory;
use gitcomet_state::msg::FileHistoryAction;
use std::rc::Rc;

mod folder;
#[cfg(test)]
mod tests;

/// Commits per first page; the backend appends the rest on its own.
const FILE_HISTORY_PAGE_LIMIT: usize = 200;
/// Height of the filter row plus its rule, in design pixels. The measured pane
/// body includes it, the row list does not.
const FILTER_ROW_HEIGHT_PX: f32 = 37.0;

#[derive(Clone, Copy, Hash)]
pub(in crate::view) struct FileHistoryRowPrefs {
    pub(in crate::view) format: DateTimeFormat,
    pub(in crate::view) timezone: Timezone,
    pub(in crate::view) show_timezone: bool,
    pub(in crate::view) relative_dates: bool,
}

pub(in crate::view) fn file_history_item(
    commit: &gitcomet_core::domain::Commit,
    date: String,
) -> components::PickerPromptItem {
    use components::PickerPromptItemPart as Part;
    let sha = commit.id.as_ref();
    let short = sha.get(0..8).unwrap_or(sha).to_owned();
    let mut details = vec![Part::new(short).flexible(false).tooltip(false).mono()];
    if !commit.author.is_empty() {
        let mut chars = commit.author.chars();
        let mut author: String = chars.by_ref().take(24).collect();
        if chars.next().is_some() {
            author.push('…');
        }
        details.extend([
            Part::separator("  •  "),
            Part::new(author).flexible(false).tooltip(false),
        ]);
    }
    details.extend([
        Part::separator("  •  "),
        Part::new(date)
            .flexible(false)
            .searchable(false)
            .tooltip(false),
    ]);
    components::PickerPromptItem::from_parts([Part::new(SharedString::from(Arc::clone(
        &commit.summary,
    )))])
    .selection_chevron()
    .secondary_parts(details)
}

pub(in crate::view) fn rows(
    page: &gitcomet_core::domain::LogPage,
    now: std::time::SystemTime,
    prefs: FileHistoryRowPrefs,
) -> (Vec<components::PickerPromptItem>, Vec<CommitId>) {
    let mut date = String::new();
    page.commits
        .iter()
        .map(|commit| {
            date.clear();
            if prefs.relative_dates {
                let secs = match commit.time.duration_since(std::time::UNIX_EPOCH) {
                    Ok(duration) => duration.as_secs() as i64,
                    Err(error) => -(error.duration().as_secs() as i64),
                };
                date = crate::view::date_time::format_relative_time(secs, now);
            } else {
                crate::view::date_time::format_datetime_into(
                    &mut date,
                    commit.time,
                    prefs.format,
                    prefs.timezone,
                    prefs.show_timezone,
                );
            }
            (file_history_item(commit, date.clone()), commit.id.clone())
        })
        .unzip()
}

#[cfg(feature = "benchmarks")]
pub(in crate::view) fn benchmark_rows(
    page: &gitcomet_core::domain::LogPage,
    now: std::time::SystemTime,
) -> Vec<components::PickerPromptItem> {
    rows(
        page,
        now,
        FileHistoryRowPrefs {
            format: DateTimeFormat::YmdHm,
            timezone: Timezone::Utc,
            show_timezone: false,
            relative_dates: true,
        },
    )
    .0
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::view) enum FileHistoryMode {
    /// The change the commit made to the file.
    #[default]
    Diff,
    /// The whole file as of the commit.
    File,
}

pub(in crate::view) struct FileHistoryPaneInit {
    pub(in crate::view) root_view: WeakEntity<GitCometView>,
    pub(in crate::view) history_view: WeakEntity<HistoryView>,
}

/// What the tab lists the commits of, and which row it marks.
enum Target {
    File {
        path: std::path::PathBuf,
        picks: FilePicks,
    },
    Folder {
        path: std::path::PathBuf,
        /// The commit the list starts at, or `None` for `HEAD`.
        from: Option<CommitId>,
        /// The marked commit the list was last scrolled to. History's
        /// selection is the mark, whichever of the commit's files is shown.
        revealed: Option<CommitId>,
    },
}

impl Target {
    fn new(subject: HistorySubject, repo: Option<&RepoState>) -> Self {
        match subject {
            HistorySubject::File(path) => Self::File {
                path,
                picks: FilePicks {
                    last_target: repo.map(ShownDiff::of),
                    ..FilePicks::default()
                },
            },
            HistorySubject::Folder { path, from } => Self::Folder {
                path,
                from,
                revealed: None,
            },
        }
    }

    fn subject(&self) -> HistorySubject {
        match self {
            Self::File { path, .. } => HistorySubject::File(path.clone()),
            Self::Folder { path, from, .. } => HistorySubject::Folder {
                path: path.clone(),
                from: from.clone(),
            },
        }
    }
}

/// The main diff's target, and whether it shows the whole file.
#[derive(Clone, Eq, PartialEq)]
struct ShownDiff {
    target: Option<DiffTarget>,
    file: bool,
}

impl ShownDiff {
    fn of(repo: &RepoState) -> Self {
        Self {
            target: repo.diff_state.diff_target.clone(),
            file: repo.diff_state.content_preview,
        }
    }
}

/// What the tab does after the main diff changed.
enum Followed {
    Nothing,
    /// An older result overwrote this newer one: ask again.
    AskAgain(CommitId),
    /// Another row is marked.
    Marked,
}

/// The picks of a file's commits, whose versions the main diff shows.
#[derive(Default)]
struct FilePicks {
    /// The commit whose version of the file the main diff shows.
    selected: Option<CommitId>,
    mode: FileHistoryMode,
    in_flight: FxHashSet<CommitId>,
    latest_request: Option<CommitId>,
    latest_arrived: bool,
    /// Paths that the tab's own requests resolved to (renames), per commit.
    resolved: FxHashSet<(CommitId, std::path::PathBuf)>,
    last_target: Option<ShownDiff>,
}

impl FilePicks {
    /// Marks the row whose version of `path` the main diff now shows.
    fn follow(
        &mut self,
        path: &std::path::Path,
        shown: ShownDiff,
        page: Option<&gitcomet_core::domain::LogPage>,
    ) -> Followed {
        if self.last_target.as_ref() == Some(&shown) {
            return Followed::Nothing;
        }
        self.last_target = Some(shown.clone());
        if let Some(DiffTarget::Commit {
            commit_id,
            path: shown_path,
            ..
        }) = shown.target
        {
            if self.in_flight.remove(&commit_id) {
                self.resolved.insert((commit_id.clone(), shown_path));
                if self.latest_request.as_ref() == Some(&commit_id) {
                    self.latest_arrived = true;
                } else if self.latest_arrived
                    && let Some(latest) = self.latest_request.clone()
                {
                    return Followed::AskAgain(latest);
                }
                return Followed::Nothing;
            }
            let listed = page.is_some_and(|page| page.commits.iter().any(|c| c.id == commit_id));
            if listed && shown_path == path {
                self.selected = Some(commit_id);
                self.mode = if shown.file {
                    FileHistoryMode::File
                } else {
                    FileHistoryMode::Diff
                };
                return Followed::Marked;
            }
        }
        self.selected = None;
        Followed::Nothing
    }

    /// The message that shows `commit_id` in the main diff, unless it is
    /// shown already.
    fn request(
        &mut self,
        repo_id: RepoId,
        repo: Option<&RepoState>,
        path: &std::path::Path,
        commit_id: CommitId,
    ) -> Option<Msg> {
        let file = self.mode == FileHistoryMode::File;
        let shown = repo.is_some_and(|repo| {
            matches!(
                &repo.diff_state.diff_target,
                Some(DiffTarget::Commit { commit_id: shown, path: shown_path, .. })
                    if *shown == commit_id
                        && (shown_path == path
                            || self.resolved.contains(&(commit_id.clone(), shown_path.clone())))
            ) && repo.diff_state.content_preview == file
        });
        if shown {
            if !self.in_flight.is_empty() {
                // The diff will show an older result first: ask again after it.
                self.latest_request = Some(commit_id);
                self.latest_arrived = true;
            }
            return None;
        }
        self.in_flight.insert(commit_id.clone());
        self.latest_request = Some(commit_id.clone());
        self.latest_arrived = false;
        let path = path.to_path_buf();
        Some(if file {
            Msg::OpenFileAtCommit {
                repo_id,
                commit_id,
                path,
            }
        } else {
            Msg::ShowFileChangesAtCommit {
                repo_id,
                commit_id,
                path,
            }
        })
    }
}

/// The file-history sidebar tab: the commits of one file or folder, whose
/// selection drives the main diff through the existing commit messages.
pub(in crate::view) struct FileHistoryPaneView {
    store: Arc<AppStore>,
    state: Arc<AppState>,
    root_view: WeakEntity<GitCometView>,
    history_view: WeakEntity<HistoryView>,
    row_prefs: FileHistoryRowPrefs,
    target: Option<(RepoId, Target)>,
    search_input: Entity<components::TextInput>,
    /// Trimmed text of `search_input` as of the last change.
    query: String,
    scroll: ScrollHandle,
    list_height: Pixels,
    rows_cache: RowsCache<CommitId>,
    opening: Option<(RepoId, CancellationToken)>,
    load_sent: bool,
    initial_done: bool,
    #[cfg(test)]
    sent: Vec<String>,
    _subscriptions: Vec<gpui::Subscription>,
}

impl Drop for FileHistoryPaneView {
    fn drop(&mut self) {
        self.stop_loading();
    }
}

impl FileHistoryPaneView {
    pub(in crate::view) fn new(
        store: Arc<AppStore>,
        ui_model: Entity<AppUiModel>,
        init: FileHistoryPaneInit,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let FileHistoryPaneInit {
            root_view,
            history_view,
        } = init;
        let preferences = ui_model.read(cx).preferences.clone();
        let state = Arc::clone(&ui_model.read(cx).state);
        let search_input = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "Filter commits".into(),
                    // Tab walks the filtered commits.
                    tab: components::TextInputTab::Report,
                    ..Default::default()
                },
                cx,
            )
        });
        let model_subscription = cx.observe(&ui_model, |this, model, cx| {
            this.state = Arc::clone(&model.read(cx).state);
            this.on_state(cx);
            if this.target.is_some() {
                cx.notify();
            }
        });
        let input_subscription =
            cx.observe_in(&search_input, window, |this, input, _window, cx| {
                let keys = input.update(cx, |input, _| PickerNavKeys::take(input));
                this.on_filter_changed(keys, cx);
            });
        Self {
            store,
            state,
            root_view,
            history_view,
            row_prefs: FileHistoryRowPrefs {
                format: preferences.appearance.date_time_format,
                timezone: preferences.appearance.timezone,
                show_timezone: preferences.appearance.show_timezone,
                relative_dates: preferences.history.relative_dates,
            },
            target: None,
            search_input,
            query: String::new(),
            scroll: ScrollHandle::new(),
            list_height: px(340.0),
            rows_cache: RowsCache::default(),
            opening: None,
            load_sent: false,
            initial_done: false,
            #[cfg(test)]
            sent: Vec::new(),
            _subscriptions: vec![model_subscription, input_subscription],
        }
    }

    pub(in crate::view) fn set_date_settings(
        &mut self,
        format: DateTimeFormat,
        timezone: Timezone,
        show_timezone: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.row_prefs.format = format;
        self.row_prefs.timezone = timezone;
        self.row_prefs.show_timezone = show_timezone;
        cx.notify();
    }

    pub(in crate::view) fn set_relative_dates(
        &mut self,
        enabled: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.row_prefs.relative_dates = enabled;
        cx.notify();
    }

    fn send(&mut self, msg: Msg) {
        #[cfg(test)]
        self.sent.push(format!("{msg:?}"));
        self.store.dispatch(msg);
    }

    fn repo(&self, repo_id: RepoId) -> Option<&RepoState> {
        self.state.repos.iter().find(|repo| repo.id == repo_id)
    }

    pub(in crate::view) fn target(&self) -> Option<(RepoId, HistorySubject)> {
        let (repo_id, target) = self.target.as_ref()?;
        Some((*repo_id, target.subject()))
    }

    fn current_history(&self) -> Option<&gitcomet_state::model::HistoryState> {
        let (repo_id, target) = self.target.as_ref()?;
        let (owner, opening) = self.opening.as_ref()?;
        let history = &self.repo(*repo_id)?.history_state;
        (owner == repo_id && history.matches_file_history_opening(&target.subject(), opening))
            .then_some(history)
    }

    fn history(&self) -> &Loadable<Arc<gitcomet_core::domain::LogPage>> {
        self.current_history()
            .map_or(&Loadable::Loading, |history| &history.file_history)
    }

    pub(in crate::view) fn open(
        &mut self,
        repo_id: RepoId,
        subject: HistorySubject,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.target = Some((repo_id, Target::new(subject.clone(), self.repo(repo_id))));
        self.initial_done = false;
        self.query.clear();
        self.scroll.set_offset(point(px(0.0), px(0.0)));
        self.search_input.update(cx, |input, cx| {
            input.clear_transient_key_presses();
            input.set_text("", cx);
        });
        self.start_loading(repo_id, subject);
        let focus_handle = self.search_input.read(cx).focus_handle();
        window.focus(&focus_handle, cx);
        cx.notify();
    }

    fn start_loading(&mut self, repo_id: RepoId, subject: HistorySubject) {
        self.stop_loading();
        let opening = CancellationToken::new();
        self.opening = Some((repo_id, opening.clone()));
        self.send(Msg::FileHistory {
            repo_id,
            action: FileHistoryAction::Open {
                subject,
                limit: FILE_HISTORY_PAGE_LIMIT,
                opening,
            },
        });
        self.load_sent = true;
    }

    fn stop_loading(&mut self) {
        if let Some((repo_id, opening)) = self.opening.take() {
            // Interrupt an active walk even while the store worker is busy.
            opening.cancel();
            self.send(Msg::FileHistory {
                repo_id,
                action: FileHistoryAction::Close { opening },
            });
        }
        self.load_sent = false;
        self.rows_cache.clear();
    }

    pub(in crate::view) fn close(&mut self, cx: &mut gpui::Context<Self>) {
        self.stop_loading();
        self.target = None;
        cx.notify();
    }

    #[cfg(test)]
    pub(in crate::view) fn filter_input(&self) -> Entity<components::TextInput> {
        self.search_input.clone()
    }

    /// Reloads a cleared history, picks the first selection and follows
    /// changes of the main diff's target.
    fn on_state(&mut self, cx: &mut gpui::Context<Self>) {
        let Some((repo_id, subject)) = self.target() else {
            return;
        };
        if self.state.active_repo != Some(repo_id) {
            return;
        }
        let Some(repo) = self.repo(repo_id) else {
            return;
        };
        // Do not acknowledge this Open with an earlier Ready for the
        // same path. The earlier Close can still be queued behind it.
        if self.current_history().is_none() {
            if (!self.load_sent && repo.history_state.file_history_subject.is_none())
                || self
                    .opening
                    .as_ref()
                    .is_some_and(|(_, token)| token.is_cancelled())
            {
                self.start_loading(repo_id, subject);
            }
            return;
        }
        let shown = ShownDiff::of(repo);
        self.load_sent = false;
        self.start_selection(cx);
        let page = self.history().ready().cloned();
        let marked = self.selected(cx);
        match &mut self.target {
            Some((_, Target::File { path, picks })) => {
                match picks.follow(path, shown, page.as_deref()) {
                    Followed::Nothing => {}
                    Followed::AskAgain(commit_id) => self.request(commit_id, cx),
                    Followed::Marked => self.scroll_to_selected(cx),
                }
            }
            Some((_, Target::Folder { revealed, .. })) if *revealed != marked => {
                *revealed = marked;
                self.scroll_to_selected(cx);
            }
            Some((_, Target::Folder { .. })) | None => {}
        }
    }

    /// Picks the first selection once the tab's history has loaded.
    fn start_selection(&mut self, cx: &mut gpui::Context<Self>) {
        if self.initial_done {
            return;
        }
        let Loadable::Ready(page) = self.history() else {
            return;
        };
        let Some((repo_id, target)) = &self.target else {
            return;
        };
        let pick = self.repo(*repo_id).and_then(|repo| match target {
            Target::File { path, .. } => first_file_pick(repo, path, page),
            Target::Folder { path, .. } => self.first_folder_pick(repo, path, page, cx),
        });
        self.initial_done = true;
        if let Some(commit_id) = pick {
            self.select(commit_id, cx);
        }
    }

    /// Shows `commit_id` in the main diff, unless it is shown already.
    fn request(&mut self, commit_id: CommitId, cx: &mut gpui::Context<Self>) {
        match &mut self.target {
            Some((repo_id, Target::File { path, picks })) => {
                let repo = self.state.repos.iter().find(|repo| repo.id == *repo_id);
                if let Some(msg) = picks.request(*repo_id, repo, path, commit_id) {
                    self.send(msg);
                }
            }
            Some((repo_id, Target::Folder { path, .. })) => {
                let (repo_id, folder) = (*repo_id, path.clone());
                self.request_folder(repo_id, commit_id, folder, cx);
            }
            None => {}
        }
    }

    /// A commit the user picked: shown in the History view's diff, so that
    /// view takes the main canvas.
    fn pick(&mut self, commit_id: CommitId, cx: &mut gpui::Context<Self>) {
        self.select(commit_id, cx);
        self.show_history_view(cx);
    }

    /// Brings the History view to the main canvas once this update is over,
    /// keeping the keyboard with the filter when it had it: a view that takes
    /// the canvas takes the focus too, and Up and Down move through this list.
    fn show_history_view(&self, cx: &mut gpui::Context<Self>) {
        let root_view = self.root_view.clone();
        let filter = self.search_input.read(cx).focus_handle();
        cx.defer(move |cx| {
            let Ok(window) = root_view.read_with(cx, |root, _| root.window_handle) else {
                return;
            };
            let _ = window.update(cx, |_, window, cx| {
                let focused = filter.is_focused(window);
                let _ = root_view.update(cx, |root, cx| root.show_history_view(window, cx));
                if focused {
                    window.focus(&filter, cx);
                }
            });
        });
    }

    fn select(&mut self, commit_id: CommitId, cx: &mut gpui::Context<Self>) {
        if let Some(picks) = self.file_picks() {
            picks.selected = Some(commit_id.clone());
        }
        self.request(commit_id, cx);
        self.scroll_to_selected(cx);
        cx.notify();
    }

    pub(in crate::view) fn set_mode(
        &mut self,
        mode: FileHistoryMode,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(picks) = self.file_picks() {
            picks.mode = mode;
        }
        if let Some(selected) = self.selected(cx) {
            self.request(selected, cx);
        }
        cx.notify();
    }

    /// A file's own mark and mode. A folder has neither.
    fn file_picks(&mut self) -> Option<&mut FilePicks> {
        match &mut self.target {
            Some((_, Target::File { picks, .. })) => Some(picks),
            Some((_, Target::Folder { .. })) | None => None,
        }
    }

    /// The commit whose row is marked.
    pub(in crate::view) fn selected(&self, cx: &App) -> Option<CommitId> {
        match &self.target {
            Some((_, Target::File { picks, .. })) => picks.selected.clone(),
            Some((_, Target::Folder { .. })) => self.selected_in_history(cx),
            None => None,
        }
    }

    fn rows(&self) -> Rc<CachedRows<CommitId>> {
        use std::hash::Hash;

        let history = self.history();
        let signature = rows_cache::signature(|hasher| {
            self.target().hash(hasher);
            rows_cache::loadable_kind(history).hash(hasher);
            crate::view::fingerprint::hash_loadable_arc(history, hasher);
            if let Loadable::Ready(page) = history {
                page.commits.len().hash(hasher);
                page.commits.first().map(|commit| &commit.id).hash(hasher);
                page.commits.last().map(|commit| &commit.id).hash(hasher);
            }
            self.row_prefs.hash(hasher);
            if self.row_prefs.relative_dates {
                rows_cache::current_date_bucket().hash(hasher);
            }
        });
        let key = rows_cache::RowsCacheKey::new(
            rows_cache::RowsCacheOwner::FileHistory,
            signature,
            &self.query,
        )
        .with_order(components::PickerPromptOrder::Source);
        rows_cache::get_or_build(&self.rows_cache, key, |now| {
            let Loadable::Ready(page) = history else {
                return (Vec::new(), Vec::new(), None);
            };
            let (items, payloads) = rows(page, now, self.row_prefs);
            (items, payloads, None)
        })
    }

    /// Position of the selected commit among the rows the filter keeps.
    fn display_index(&self, rows: &CachedRows<CommitId>, cx: &App) -> Option<usize> {
        rows.position(&self.selected(cx)?)
    }

    fn scroll_to_selected(&self, cx: &mut gpui::Context<Self>) {
        let rows = self.rows();
        let Some(ix) = self.display_index(&rows, cx) else {
            return;
        };
        let current = -self.scroll.offset().y;
        let offset =
            rows.geometry(UiScale::current(cx))
                .reveal_offset(ix, self.list_height, current);
        self.scroll.set_offset(point(px(0.0), -offset));
    }

    fn on_filter_changed(&mut self, keys: PickerNavKeys, cx: &mut gpui::Context<Self>) {
        let query = self.search_input.read(cx).text().trim().to_string();
        let changed = query != self.query;
        self.query = query;
        let rows = self.rows();
        let page_rows = if keys.page_up || keys.page_down {
            let row_height = components::picker_row_height(UiScale::current(cx), true);
            (f32::from(self.list_height) / f32::from(row_height))
                .floor()
                .max(1.0) as usize
        } else {
            1
        };
        let mut display = self.display_index(&rows, cx);
        match handle_picker_nav(&keys, &mut display, rows.filtered_len(), page_rows) {
            PickerNavOutcome::Escape => {
                if !self.query.is_empty() {
                    self.search_input
                        .update(cx, |input, cx| input.set_text("", cx));
                }
            }
            PickerNavOutcome::Navigated => {
                if let Some(commit_id) = display.and_then(|ix| rows.filtered_payload(ix).cloned()) {
                    self.pick(commit_id, cx);
                }
            }
            PickerNavOutcome::Enter | PickerNavOutcome::Idle => {}
        }
        if changed {
            cx.notify();
        }
    }

    /// Popovers are owned by the root view; hop through `cx.defer` so the
    /// root→pane→root update does not panic (as the reflog panel does).
    fn open_commit_menu(
        &mut self,
        repo_id: RepoId,
        commit_id: CommitId,
        subject: HistorySubject,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let kind = PopoverKind::FileHistoryCommitMenu {
            repo_id,
            commit_id,
            subject,
        };
        self.root_view.defer_window_request(
            RootRequest::OpenPopoverAt(kind.into(), anchor),
            window,
            cx,
        );
    }

    fn set_list_height(&mut self, body: Pixels, cx: &mut gpui::Context<Self>) {
        let list = (body - UiScale::current(cx).px(FILTER_ROW_HEIGHT_PX)).max(px(0.0));
        if (list - self.list_height).abs() > px(0.5) {
            self.list_height = list;
            cx.notify();
        }
    }
}

/// What opening a file's tab shows: nothing new over the file's working-tree
/// diff, else the listed commit it is shown at, else the newest.
fn first_file_pick(
    repo: &RepoState,
    path: &std::path::Path,
    page: &gitcomet_core::domain::LogPage,
) -> Option<CommitId> {
    let shown = match &repo.diff_state.diff_target {
        Some(DiffTarget::WorkingTree { path: shown, .. }) if shown == path => return None,
        Some(DiffTarget::Commit {
            commit_id,
            path: shown,
            ..
        }) if shown == path => Some(commit_id),
        _ => None,
    };
    shown
        .filter(|id| page.commits.iter().any(|commit| commit.id == **id))
        .or_else(|| page.commits.first().map(|commit| &commit.id))
        .cloned()
}

/// The subject's last component. A folder's ends with a slash and names the
/// commit its list starts at, unless that is `HEAD`.
fn subject_name(subject: &HistorySubject) -> String {
    let path = subject.path();
    let name = path.file_name().unwrap_or(path.as_os_str());
    let name = name.to_string_lossy();
    match subject {
        HistorySubject::File(_) => name.into_owned(),
        HistorySubject::Folder { from: None, .. } => format!("{name}/"),
        HistorySubject::Folder { from: Some(id), .. } => {
            let sha = id.as_ref();
            format!("{name}/ at {}", sha.get(..8).unwrap_or(sha))
        }
    }
}

impl FileHistoryPaneView {
    fn mode_switch(
        &self,
        mode: FileHistoryMode,
        theme: AppTheme,
        ui_scale: UiScale,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement + use<> {
        components::SegmentedControl::new("file_history_mode")
            .segment(
                components::Segment::new("file_history_mode_diff", "Diff")
                    .selected(mode == FileHistoryMode::Diff),
            )
            .segment(
                components::Segment::new("file_history_mode_file", "File")
                    .selected(mode == FileHistoryMode::File),
            )
            .render(theme, ui_scale, cx, |this, index, _window, cx| {
                let mode = if index == 0 {
                    FileHistoryMode::Diff
                } else {
                    FileHistoryMode::File
                };
                this.set_mode(mode, cx);
                this.show_history_view(cx);
            })
    }
}

impl Render for FileHistoryPaneView {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let ui_scale = UiScale::current(cx);
        let scaled_px = crate::ui_scale::scaler(ui_scale.percent());
        let Some((repo_id, target)) = &self.target else {
            return div().into_any_element();
        };
        let (repo_id, subject) = (*repo_id, target.subject());
        let path = subject.path().display();
        let title: SharedString = match subject.start() {
            Some(commit) => format!("{path} at {}", commit.as_ref()).into(),
            None => path.to_string().into(),
        };
        let name = subject_name(&subject);
        let mode_switch = match target {
            Target::File { picks, .. } => Some(self.mode_switch(picks.mode, theme, ui_scale, cx)),
            Target::Folder { .. } => None,
        };

        let header = div()
            .flex()
            .items_center()
            .gap(scaled_px(6.0))
            .px(scaled_px(8.0))
            .py(scaled_px(4.0))
            .child(
                div()
                    .id("file_history_title")
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_size(theme.ui_text(13.0))
                    .font_weight(FontWeight::BOLD)
                    .child(name)
                    .gitcomet_tooltip(theme, title),
            )
            .children(mode_switch)
            .child(
                components::Button::new("file_history_close", "×")
                    .style(components::ButtonStyle::Outlined)
                    .on_click(theme, cx, |this, _e, _window, cx| this.close(cx)),
            );

        let built = self.rows();
        let empty_text: SharedString = match self.history() {
            Loadable::Ready(_) => "No commits".into(),
            Loadable::Error(error) => error.clone().into(),
            Loadable::NotLoaded => "Not loaded".into(),
            Loadable::Loading => "Loading".into(),
        };
        let older = self
            .current_history()
            .map_or(OlderFileHistory::None, |history| {
                history.older_file_history()
            });
        let footer_text: Option<SharedString> = match older {
            OlderFileHistory::None => None,
            OlderFileHistory::Loading => Some("Loading older commits…".into()),
            OlderFileHistory::LeftOut => {
                Some(format!("Only the newest {FOLDER_HISTORY_LIMIT} commits are listed.").into())
            }
        };
        let commit_ids = Rc::clone(&built.payloads);
        let menu_ids = Rc::clone(&built.payloads);
        let list = components::PickerPrompt::new(self.search_input.clone(), self.scroll.clone())
            .prebuilt_items(Rc::clone(&built.items), Rc::clone(&built.layout))
            .prebuilt_geometry(built.geometry(ui_scale))
            .padded_query_row()
            .empty_text(empty_text)
            .max_height(self.list_height)
            .selected_index(self.display_index(&built, cx))
            .on_context_menu(cx.listener(
                move |this, event: &components::PickerPromptContextMenuEvent, window, cx| {
                    let Some(commit_id) = menu_ids.get(event.original_index).cloned() else {
                        return;
                    };
                    let subject = subject.clone();
                    this.open_commit_menu(repo_id, commit_id, subject, event.position, window, cx);
                },
            ))
            .render(theme, ui_scale, cx, move |this, ix, _e, _window, cx| {
                if let Some(commit_id) = commit_ids.get(ix).cloned() {
                    this.pick(commit_id, cx);
                }
            });
        let entity = cx.entity().downgrade();
        // The body is measured so the list can be windowed for its real height.
        let body = div()
            .relative()
            .flex_1()
            .min_h(px(0.0))
            .overflow_hidden()
            .child(
                gpui::canvas(
                    move |bounds, _window, cx| {
                        let _ = entity.update(cx, |this, cx| {
                            this.set_list_height(bounds.size.height, cx);
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(list);
        let footer = footer_text.map(|text| {
            div()
                .px(scaled_px(8.0))
                .py(scaled_px(4.0))
                .border_t_1()
                .border_color(theme.colors.stroke.default)
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                .child(text)
        });
        #[cfg(test)]
        let footer = footer
            .map(|footer| footer.debug_selector(move || format!("file_history_older_{older:?}")));

        div()
            .id("file_history_pane")
            .size_full()
            .flex()
            .flex_col()
            // The sidebar clears its search on Escape; here Escape clears the
            // filter only (the filter handles it), so it must not travel on.
            .on_key_down(cx.listener(|_, event: &gpui::KeyDownEvent, _window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                }
            }))
            // Up/Down reach the list through the filter, so a click keeps them working.
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    let focus = this.search_input.read(cx).focus_handle();
                    window.focus(&focus, cx);
                }),
            )
            .child(header)
            .child(body)
            .children(footer)
            .into_any_element()
    }
}
