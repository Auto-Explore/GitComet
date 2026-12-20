use super::*;
use crate::view::hosted::environment::{DiffPaneEnvironment, DiffPreferences};
use crate::view::panes::diff::diff_cache::{PrefetchedFileDiff, SharedFileDiffCache};
use crate::view::panes::diff::input::DiffPaneInput;
use crate::view::panes::diff::{DiffBody, DiffRendererInit, FileDecor};
use gitcomet_core::domain::DiffTarget;
use gitcomet_core::text_format::TextEncoding;
use gitcomet_extension_api::{
    DiffFile, DiffLayout, DiffLegendItem, DiffLineRange, DiffLineSide, DiffPaneEvent,
    DiffPaneOptions, DiffPanePolicy, DiffScrollAnchor, DiffSnapshot, RepositoryHandle,
    StateSubscription, WindowHost, panes::DiffPaneImpl,
};
use gitcomet_state::diff_session::{DiffSession, DiffSessionMsg, DiffViewId};
use std::rc::Rc;

enum PaneSource {
    Session {
        store: std::sync::Weak<AppStore>,
        repository: RepositoryHandle,
    },
    Snapshot(DiffSnapshot),
}

static ENGAGED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn next_engaged() -> u64 {
    ENGAGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

pub(crate) struct DiffPaneView {
    host: WindowHost,
    environment: DiffPaneEnvironment,
    engaged: u64,
    _focus_in: Option<gpui::Subscription>,
    focus_window: Option<gpui::WindowId>,
    /// `DiffPane::focus` came before the renderer existed.
    focus_pending: bool,
    renderer: Option<Entity<DiffRenderer>>,
    renderer_subscription: Option<gpui::Subscription>,
    preferences_subscription: Option<gpui::Subscription>,
    #[cfg(test)]
    rendered_statuses: Vec<Option<SharedString>>,
    source: PaneSource,
    view_id: DiffViewId,
    options: DiffPaneOptions,
    file_cache: Option<Arc<SharedFileDiffCache>>,
    next_file: Option<Arc<PrefetchedFileDiff>>,
    current_prefetch: Option<Arc<PrefetchedFileDiff>>,
    raw: [Option<super::raw_lines::RawLines>; 2],
    raw_task: Option<gpui::Task<()>>,
    revision: u64,
    loaded_revision: Option<u64>,
    session_revision: Option<u64>,
    snapshot_rev: u64,
    loading: bool,
    pending_target: Option<DiffTarget>,
    /// Numbers each open; the session echoes the last once it is reduced, so
    /// no snapshot from before answers `pending_target`.
    open_request: u64,
    error: Option<SharedString>,
    /// A patch that failed while its file loaded. The renderer shows it only
    /// when its body is the patch.
    patch_error: Option<SharedString>,
    /// The file the pane decorates on its own: its file while no stream
    /// stands in for it.
    decor_wanted: Option<DiffFile>,
    /// Numbers each ask for a decoration; an answer to an earlier one is
    /// dropped unasked.
    decor_request: u64,
    /// The file whose decoration the pane holds, once its owner gave it.
    decorated: Option<DiffFile>,
    decor: FileDecor,
    _released: gpui::Subscription,
    legend: Vec<DiffLegendItem>,
    selection: Option<DiffLineRange>,
    search: SharedString,
    pending_reveal: Option<(DiffLineSide, u32)>,
    pending_scroll_top: bool,
    stream: Option<FollowedList>,
    _state: Option<StateSubscription>,
}

struct FollowedList {
    stream: Entity<crate::view::panes::diff::stream::DiffStreamView>,
    list: gpui::WeakEntity<super::file_list::FileListView>,
    was_shown: bool,
    owes_loaded_for: Option<DiffTarget>,
    _subscriptions: [gpui::Subscription; 4],
}

impl DiffPaneView {
    fn with_source(
        host: WindowHost,
        environment: DiffPaneEnvironment,
        source: PaneSource,
        mut options: DiffPaneOptions,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        if matches!(source, PaneSource::Snapshot(_)) {
            read_only_policy(&mut options.policy);
        }
        let window = environment.window;
        let weak = cx.weak_entity();
        let _released = cx.on_release(|pane: &mut Self, cx| {
            if let (Some(file), Some(handler)) =
                (pane.decorated.take(), pane.options.on_event.clone())
            {
                cx.defer(move |cx| handler(DiffPaneEvent::FileReleased(file), cx));
            }
        });
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |pane, cx| pane.prepare_renderer(window, cx));
            });
        });
        Self {
            host,
            environment,
            source,
            options,
            view_id: DiffViewId::next(),
            engaged: next_engaged(),
            _focus_in: None,
            focus_window: None,
            focus_pending: false,
            renderer: None,
            renderer_subscription: None,
            preferences_subscription: None,
            #[cfg(test)]
            rendered_statuses: Vec::new(),
            file_cache: None,
            next_file: None,
            current_prefetch: None,
            raw: [None, None],
            raw_task: None,
            revision: 0,
            loaded_revision: None,
            session_revision: None,
            snapshot_rev: 0,
            loading: true,
            pending_target: None,
            open_request: 0,
            error: None,
            patch_error: None,
            decor_wanted: None,
            decor_request: 0,
            decorated: None,
            decor: FileDecor::default(),
            _released,
            legend: Vec::new(),
            selection: None,
            search: SharedString::default(),
            pending_reveal: None,
            pending_scroll_top: false,
            stream: None,
            _state: None,
        }
    }

    pub(in crate::view) fn new(
        host: WindowHost,
        environment: DiffPaneEnvironment,
        store: std::sync::Weak<AppStore>,
        repository: RepositoryHandle,
        target: DiffTarget,
        options: DiffPaneOptions,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let weak = cx.weak_entity();
        let subscription = host
            .observe_state(move |_, cx| {
                let _ = weak.update(cx, |pane, cx| pane.sync(cx));
            })
            .ok();
        let mut pane = Self::with_source(
            host,
            environment,
            PaneSource::Session { store, repository },
            options,
            cx,
        );
        pane._state = subscription;
        pane.open(target, cx);
        pane
    }

    pub(in crate::view) fn snapshot(
        host: WindowHost,
        environment: DiffPaneEnvironment,
        snapshot: DiffSnapshot,
        options: DiffPaneOptions,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let mut pane = Self::with_source(
            host,
            environment,
            PaneSource::Snapshot(snapshot.clone()),
            options,
            cx,
        );
        pane.set_snapshot(snapshot, cx);
        pane
    }

    fn preferred_view_mode(&self, cx: &App) -> DiffViewMode {
        self.environment.preferences.read(cx).diff.view_mode
    }

    fn effective_engine(&self, cx: &App) -> DiffEngine {
        self.options
            .engine_override
            .unwrap_or_else(|| self.environment.preferences.read(cx).diff.engine)
    }

    fn comparison(&self, cx: &App) -> DiffComparison {
        self.renderer
            .as_ref()
            .map(|pane| pane.read(cx).diff_comparison())
            .unwrap_or_else(|| self.environment.preferences.read(cx).diff.comparison())
    }

    fn binding(&self) -> Option<crate::view::pane_store::DiffBinding> {
        let PaneSource::Session { repository, .. } = &self.source else {
            return None;
        };
        Some(crate::view::pane_store::DiffBinding {
            repo_id: repository.repo_id(),
            lifetime: repository.lifetime(),
            view: self.view_id,
        })
    }

    fn input(&self, cx: &App) -> Option<DiffPaneInput> {
        match &self.source {
            PaneSource::Session { .. } => Some(DiffPaneInput::session(
                self.host.state(cx).ok()?,
                self.binding()?,
            )),
            PaneSource::Snapshot(snapshot) => Some(DiffPaneInput::snapshot(
                snapshot.path.clone(),
                snapshot.patch.clone(),
                self.file_cache.as_ref().map(|cache| cache.file.clone()),
                self.snapshot_rev,
            )),
        }
    }

    fn prepare_renderer(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if self.renderer.is_none() {
            let Some(input) = self.input(cx) else {
                return;
            };
            let mut services = self.environment.services.clone();
            if let Some(binding) = self.binding() {
                services.store.bind(binding, self.options.policy);
                if let Some(state) = input.repository_state() {
                    services
                        .store
                        .set_linked(services.store.shows_linked_worktree(state));
                }
            } else {
                services.store.disable_commands();
            }
            let mut preferences = self.environment.preferences.read(cx);
            preferences.diff.content_mode = DiffContentMode::Full;
            let preferred = preferences.diff.view_mode;
            let theme = self.host.theme(cx);
            let renderer = cx.new(|cx| {
                let mut pane = DiffRenderer::new(
                    input,
                    &preferences,
                    services,
                    DiffRendererInit {
                        theme,
                        view_mode: GitCometViewMode::Normal,
                        focused_mergetool_labels: None,
                        focused_mergetool_exit_code: None,
                    },
                    cx,
                );
                pane.set_hosted_options(self.view_id.0, self.options.clone());
                pane.set_file_decor(self.decor.clone(), cx);
                pane.hosted_decor.as_mut().unwrap().file_cache = self.file_cache.clone();
                pane.annotate_enabled = self.options.policy.blame;
                pane.set_diff_view_mode(diff_view_mode(self.options.layout, preferred), cx);
                pane.diff_engine_override = self
                    .options
                    .engine_override
                    .map(crate::view::panes::diff::helpers::state::DiffEngineOverride::new);
                pane.measured_content_width = Some(
                    self.options
                        .content_width
                        .map(px)
                        .unwrap_or(window.viewport_size().width),
                );
                pane.diff_autoscroll_pending = self.pending_reveal.is_none();
                pane.ensure_file_diff_cache(cx);
                pane
            });
            self.renderer_subscription = Some(cx.observe(&renderer, |this, renderer, cx| {
                this.options.engine_override = renderer.read(cx).diff_engine_override();
                let cache = renderer
                    .read(cx)
                    .hosted_decor
                    .as_ref()
                    .and_then(|decor| decor.file_cache.clone());
                if cache.as_ref().is_some_and(|cache| {
                    this.file_cache
                        .as_ref()
                        .is_none_or(|shown| !Arc::ptr_eq(shown, cache))
                }) {
                    this.revision = this.revision.wrapping_add(1);
                    this.set_file_cache(cache, cx);
                }
                if this.shown_stream(cx).is_some() {
                    cx.notify();
                    return;
                }
                let selection = renderer.read(cx).hosted_selection();
                if this.selection != selection {
                    this.selection = selection;
                    this.emit(DiffPaneEvent::SelectionChanged(selection), cx);
                }
                if let Some((side, line)) = this.pending_reveal
                    && renderer.update(cx, |pane, _| {
                        pane.hosted_reveal_at(side, line, this.pending_scroll_top)
                    })
                {
                    this.pending_reveal = None;
                }
                this.notify_loaded(cx);
                cx.notify();
            }));
            if let DiffPreferences::Window(model) = &self.environment.preferences
                && let Some(model) = model.upgrade()
            {
                self.preferences_subscription = Some(cx.observe(&model, |this, model, cx| {
                    let engine = model.read(cx).preferences.diff.engine;
                    if let Some(renderer) = &this.renderer {
                        renderer.update(cx, |pane, cx| pane.set_diff_engine_default(engine, cx));
                    }
                }));
            }
            if let Some(followed) = &self.stream {
                let stream = followed.stream.clone();
                renderer.update(cx, |pane, cx| pane.attach_stream(stream, cx));
            }
            self.renderer = Some(renderer);
            self.set_search(self.search.clone(), cx);
            self.notify_loaded(cx);
        }
        if self.focus_window != Some(window.window_handle().window_id()) {
            let focus = self
                .renderer
                .as_ref()
                .unwrap()
                .read(cx)
                .diff_panel_focus_handle
                .clone();
            self._focus_in = Some(cx.on_focus_in(&focus, window, |this, _, _| {
                this.engaged = next_engaged();
            }));
            self.focus_window = Some(window.window_handle().window_id());
        }
        if std::mem::take(&mut self.focus_pending)
            && let Some(renderer) = &self.renderer
        {
            let focus = renderer.read(cx).diff_panel_focus_handle.clone();
            window.focus(&focus, cx);
        }
    }

    fn prepare_rows(&self, theme: AppTheme, window: &mut Window, cx: &mut App) {
        let Some(renderer) = &self.renderer else {
            return;
        };
        renderer.update(cx, |pane, cx| {
            if pane.theme != theme {
                pane.set_theme(theme, cx);
            }
            pane.sync_hosted_row_height(window, cx);
        });
        crate::view::panes::diff::measure_hosted_views(renderer, window, cx);
    }

    fn notify_loaded(&mut self, cx: &mut gpui::Context<Self>) {
        if self.loading
            || self.raw_task.is_some()
            || self.loaded_revision == Some(self.revision)
            || self.shown_stream(cx).is_some()
        {
            return;
        }
        let Some(renderer) = &self.renderer else {
            return;
        };
        let pane = renderer.read(cx);
        if pane.file_diff_cache_inflight.is_some() {
            return;
        }
        if let Some(error) = &pane.file_diff_cache_error {
            let error: SharedString = error.to_string().into();
            if self.error.as_ref() != Some(&error) {
                self.error = Some(error.clone());
                self.emit(DiffPaneEvent::Error(error), cx);
            }
            return;
        }
        self.loaded_revision = Some(self.revision);
        self.emit(DiffPaneEvent::Loaded, cx);
    }

    fn sync_renderer(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(input) = self.input(cx) else {
            return;
        };
        if let Some(renderer) = &self.renderer {
            renderer.update(cx, |pane, cx| {
                if let Some(state) = input.repository_state() {
                    pane.store
                        .set_linked(pane.store.shows_linked_worktree(state));
                }
                pane.apply_input(input, cx);
            });
        }
    }

    /// Forgets the shown file, its decoration with it: the renderer too, so
    /// it neither draws its views nor keeps their rows in the next file.
    fn reset(&mut self, cx: &mut gpui::Context<Self>) {
        self.forget_decor(cx);
        self.engaged = next_engaged();
        self.revision = self.revision.wrapping_add(1);
        if let Some(cache) = self.file_cache.take() {
            cache.cancel();
        }
        self.raw = [None, None];
        self.raw_task = None;
        self.loading = true;
        self.error = None;
        self.patch_error = None;
        self.selection = None;
        self.pending_reveal = None;
    }

    fn set_file_cache(
        &mut self,
        cache: Option<Arc<SharedFileDiffCache>>,
        cx: &mut gpui::Context<Self>,
    ) {
        let changed = match (&self.file_cache, &cache) {
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
            (None, None) => false,
            _ => true,
        };
        if changed && let Some(previous) = &self.file_cache {
            previous.cancel();
        }
        self.file_cache = cache;
        if let Some(renderer) = &self.renderer {
            renderer.update(cx, |pane, _| {
                pane.hosted_decor.as_mut().unwrap().file_cache = self.file_cache.clone();
            });
        }
        if !changed {
            return;
        }
        self.raw_task = None;
        self.raw = [None, None];
        if let Some(cache) = &self.file_cache {
            let cache = cache.clone();
            let file = cache.file.clone();
            self.raw_task = Some(cx.spawn(async move |pane, cx| {
                let raw = cx
                    .background_executor()
                    .spawn(async move { super::raw_lines::RawLines::file(&file) })
                    .await;
                let _ = pane.update(cx, |pane, cx| {
                    if !pane
                        .file_cache
                        .as_ref()
                        .is_some_and(|shown| Arc::ptr_eq(shown, &cache))
                    {
                        return;
                    }
                    pane.raw = raw;
                    pane.raw_task = None;
                    pane.notify_loaded(cx);
                    cx.notify();
                });
            }));
        }
    }

    pub(crate) fn set_snapshot(&mut self, snapshot: DiffSnapshot, cx: &mut gpui::Context<Self>) {
        let PaneSource::Snapshot(shown) = &mut self.source else {
            return;
        };
        *shown = snapshot.clone();
        self.snapshot_rev = self.snapshot_rev.wrapping_add(1);
        self.reset(cx);
        let cache = snapshot.patch.is_none().then(|| {
            Arc::new(SharedFileDiffCache::with_engine(
                Arc::new(gitcomet_core::domain::FileDiffText::new_shared(
                    snapshot.path.clone(),
                    Some(snapshot.old),
                    Some(snapshot.new),
                )),
                None,
                std::path::PathBuf::new(),
                self.effective_engine(cx),
                self.comparison(cx),
            ))
        });
        self.set_file_cache(cache, cx);
        self.loading = false;
        self.sync_renderer(cx);
        self.decorate_the_file_alone(cx);
        self.notify_loaded(cx);
        cx.notify();
    }

    fn sync(&mut self, cx: &mut gpui::Context<Self>) {
        let Ok(state) = self.host.state(cx) else {
            return;
        };
        if let Some(followed) = &self.stream {
            let stream = followed.stream.clone();
            stream.update(cx, |stream, cx| stream.set_state(state.clone(), cx));
            self.follow_stream(cx);
        }
        let Some(session) = self.session(&state) else {
            return;
        };
        self.pending_target = None;
        if self.session_revision == Some(session.rev) {
            self.sync_renderer(cx);
            self.decorate_the_file_alone(cx);
            return;
        }
        self.revision = self.revision.wrapping_add(1);
        self.session_revision = Some(session.rev);
        let file = match &session.diff_file {
            Loadable::Ready(Some(file)) => Some(file.clone()),
            _ => None,
        };
        let patch = match &session.diff {
            Loadable::Ready(patch) => Some(patch.clone()),
            _ => None,
        };
        let workdir = session
            .worktree()
            .map(std::path::Path::to_path_buf)
            .or_else(|| {
                self.binding().and_then(|binding| {
                    state
                        .repos
                        .iter()
                        .find(|repo| repo.id == binding.repo_id)
                        .map(|repo| repo.spec.workdir.clone())
                })
            });
        let cache = file.zip(workdir).map(|(file, workdir)| {
            self.file_cache
                .as_ref()
                .filter(|cache| {
                    cache.matches_engine(
                        &file,
                        patch.as_ref(),
                        &workdir,
                        self.effective_engine(cx),
                        self.comparison(cx),
                    )
                })
                .cloned()
                .unwrap_or_else(|| {
                    Arc::new(
                        SharedFileDiffCache::with_engine(
                            file,
                            patch.as_ref(),
                            workdir,
                            self.effective_engine(cx),
                            self.comparison(cx),
                        )
                        .with_prefetch(self.current_prefetch.clone()),
                    )
                })
        });
        self.set_file_cache(cache, cx);
        let error = match (&session.diff, &session.diff_file) {
            (Loadable::Error(error), _) | (_, Loadable::Error(error)) => {
                Some(SharedString::from(error.clone()))
            }
            _ => None,
        };
        if let Some(error) = &error
            && self.error.as_ref() != Some(error)
        {
            self.emit(DiffPaneEvent::Error(error.clone()), cx);
        }
        self.error = error;
        self.patch_error = match (&session.diff, &session.diff_file) {
            (Loadable::Error(error), file) if !matches!(file, Loadable::Error(_)) => {
                Some(SharedString::from(error.clone()))
            }
            _ => None,
        };
        self.loading = session.is_loading();
        if session.diff_target.is_none() {
            self.emit(DiffPaneEvent::TargetChanged(None), cx);
        }
        self.sync_renderer(cx);
        self.decorate_the_file_alone(cx);
        self.notify_loaded(cx);
        cx.notify();
    }

    fn shown_stream(
        &self,
        cx: &App,
    ) -> Option<&Entity<crate::view::panes::diff::stream::DiffStreamView>> {
        let followed = self.stream.as_ref()?;
        followed.stream.read(cx).shows().then_some(&followed.stream)
    }

    fn file_viewed_in_the_stream(&self, cx: &App) -> Option<DiffTarget> {
        self.shown_stream(cx)?.read(cx).selected_target().cloned()
    }

    fn renderer_of_the_file_shown(&self, cx: &App) -> Option<Entity<DiffRenderer>> {
        match self.shown_stream(cx) {
            Some(stream) => {
                let stream = stream.read(cx);
                stream.file_renderer(stream.selected_target()?).cloned()
            }
            None => self.renderer.clone(),
        }
    }

    pub(crate) fn set_file_list(
        &mut self,
        list: Option<Entity<super::file_list::FileListView>>,
        cx: &mut gpui::Context<Self>,
    ) {
        let PaneSource::Session { store, repository } = &self.source else {
            return;
        };
        let Some(list) = list.filter(|list| list.read(cx).lists_changes_of(repository)) else {
            if let Some(followed) = &self.stream {
                let stream = followed.stream.clone();
                self.leave_the_stream(cx);
                stream.update(cx, close_the_sessions_of);
                self.stream = None;
                if let Some(renderer) = &self.renderer {
                    renderer.update(cx, |pane, cx| pane.detach_stream(cx));
                }
                self.decorate_the_file_alone(cx);
                cx.notify();
            }
            return;
        };
        if self
            .stream
            .as_ref()
            .is_some_and(|followed| followed.list == list.downgrade())
        {
            return;
        }
        let Ok(state) = self.host.state(cx) else {
            return;
        };
        let (stream, was_shown) = match self.stream.take() {
            Some(followed) => (followed.stream, followed.was_shown),
            None => {
                let pane = cx.weak_entity();
                let file_viewed = Rc::new(move |target: &DiffTarget, cx: &mut App| {
                    let _ = pane.update(cx, |pane, cx| {
                        pane.emit(DiffPaneEvent::FileViewed(target.clone()), cx);
                        pane.follow_stream(cx);
                    });
                });
                let source = crate::view::panes::diff::stream::source::StreamSource::hosted_pane(
                    store.clone(),
                    &self.environment,
                    state,
                    repository.clone(),
                    self.options.policy,
                    crate::view::panes::diff::stream::source::HostedOwner {
                        pane: cx.weak_entity(),
                        file_viewed,
                        file_decor: self.options.file_decor.clone(),
                        header_button: self.options.stream_header_button.clone(),
                        on_event: self.options.on_event.clone(),
                    },
                );
                let (environment, theme) = (self.environment.clone(), self.host.theme(cx));
                let stream = cx.new(|cx| {
                    crate::view::panes::diff::stream::DiffStreamView::new(
                        cx.weak_entity(),
                        source,
                        environment,
                        theme,
                        GitCometViewMode::Normal,
                    )
                });
                if let Some(renderer) = &self.renderer {
                    renderer.update(cx, |pane, cx| pane.attach_stream(stream.clone(), cx));
                }
                (stream, false)
            }
        };
        let followed_list = stream.clone();
        let _subscriptions = [
            cx.observe(&stream, |pane, _, cx| pane.follow_stream(cx)),
            cx.observe(&list, move |_, _, cx| {
                followed_list.update(cx, |stream, cx| stream.refresh_list(cx));
            }),
            cx.observe_release(&list, |pane, _, cx| pane.set_file_list(None, cx)),
            cx.on_release({
                let stream = stream.clone();
                move |_, cx| stream.update(cx, close_the_sessions_of)
            }),
        ];
        self.stream = Some(FollowedList {
            list: list.downgrade(),
            was_shown,
            owes_loaded_for: None,
            _subscriptions,
            stream: stream.clone(),
        });
        let followed = list.downgrade();
        stream.update(cx, |stream, cx| {
            stream.update_source(|source| source.follow_hosted_list(Some(followed)), cx)
        });
        self.follow_stream(cx);
        cx.notify();
    }

    fn leave_the_stream(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(followed) = &mut self.stream else {
            return;
        };
        if !std::mem::take(&mut followed.was_shown) {
            return;
        }
        let viewed = followed.stream.read(cx).selected_target().cloned();
        self.pending_reveal = None;
        if let Some(viewed) = viewed
            && !self.target_alone(cx).is_some_and(|shown| {
                shown == viewed && shown.old_file_path() == viewed.old_file_path()
            })
        {
            self.open(viewed.clone(), cx);
            if let Some(renderer) = &self.renderer {
                renderer.update(cx, |pane, cx| pane.set_pending_target(viewed, cx));
            }
        }
        cx.notify();
    }

    fn follow_stream(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(followed) = &self.stream else {
            return;
        };
        let stream = followed.stream.clone();
        if !stream.read(cx).shows() {
            self.leave_the_stream(cx);
            self.decorate_the_file_alone(cx);
            return;
        }
        if !followed.was_shown {
            let shown_alone = self.target_alone(cx);
            if let Some(followed) = &mut self.stream {
                followed.was_shown = true;
                followed.owes_loaded_for = shown_alone.clone();
            }
            if let Some(target) = shown_alone
                && stream.read(cx).selected_target() != Some(&target)
            {
                stream.update(cx, |stream, cx| {
                    stream.update_source(|source| source.select(&target), cx)
                });
            }
            self.decorate_the_file_alone(cx);
            cx.notify();
        }
        let Some(viewed) = stream.read(cx).selected_target().cloned() else {
            return;
        };
        if let Some((side, line)) = self.pending_reveal
            && stream.update(cx, |stream, cx| {
                stream.reveal_line_in_file(
                    &viewed,
                    DiffScrollAnchor { side, line },
                    self.pending_scroll_top,
                    cx,
                )
            })
        {
            self.pending_reveal = None;
        }
        let selection = stream
            .read(cx)
            .file_renderer(&viewed)
            .and_then(|renderer| renderer.read(cx).hosted_selection());
        if self.selection != selection {
            self.selection = selection;
            self.emit(DiffPaneEvent::SelectionChanged(selection), cx);
        }
        if let Some(followed) = &mut self.stream
            && let Some(named) = &followed.owes_loaded_for
            && stream.read(cx).file_is_loaded(named, cx)
        {
            followed.owes_loaded_for = None;
            self.emit(DiffPaneEvent::Loaded, cx);
        }
    }

    pub(crate) fn set_target(&mut self, target: DiffTarget, cx: &mut gpui::Context<Self>) {
        // `==` ignores the rename source, which the old side loads from.
        if !matches!(self.source, PaneSource::Session { .. })
            || self.target(cx).is_some_and(|shown| {
                shown == target && shown.old_file_path() == target.old_file_path()
            })
        {
            return;
        }
        if let Some(stream) = self.shown_stream(cx).cloned() {
            self.pending_reveal = None;
            if let Some(followed) = &mut self.stream {
                followed.owes_loaded_for = Some(target.clone());
            }
            stream.update(cx, |stream, cx| {
                stream.update_source(|source| source.select(&target), cx)
            });
            self.emit(DiffPaneEvent::TargetChanged(Some(target)), cx);
            cx.notify();
            return;
        }
        self.open(target.clone(), cx);
        if let Some(renderer) = &self.renderer {
            renderer.update(cx, |pane, cx| pane.set_pending_target(target.clone(), cx));
        }
        self.emit(DiffPaneEvent::TargetChanged(Some(target)), cx);
        cx.notify();
    }

    fn reveal_at(
        &mut self,
        side: DiffLineSide,
        line: u32,
        top: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.pending_scroll_top = top;
        self.pending_reveal = Some((side, line));
        if self.shown_stream(cx).is_some() {
            self.follow_stream(cx);
            return;
        }
        if let Some(renderer) = &self.renderer
            && renderer.update(cx, |pane, cx| {
                pane.diff_autoscroll_pending = false;
                let found = pane.hosted_reveal_at(side, line, top);
                cx.notify();
                found
            })
        {
            self.pending_reveal = None;
        }
    }

    pub(crate) fn set_search(&mut self, query: SharedString, cx: &mut gpui::Context<Self>) {
        if !self.options.policy.search {
            return;
        }
        self.search = query.clone();
        if let Some(renderer) = &self.renderer {
            renderer.update(cx, |pane, cx| {
                pane.diff_search_query = query.clone();
                pane.diff_search_active = !query.is_empty();
                pane.diff_search_input
                    .update(cx, |input, cx| input.set_text(query.to_string(), cx));
                pane.diff_search_recompute_matches_and_scroll_to_first();
                cx.notify();
            });
        }
        cx.notify();
    }

    /// The file the pane shows on its own, whether a stream stands in for
    /// it or not.
    fn file_alone(&self, cx: &App) -> Option<DiffFile> {
        match &self.source {
            PaneSource::Snapshot(_) => Some(DiffFile::Snapshot),
            PaneSource::Session { .. } => self.target_alone(cx).map(DiffFile::Target),
        }
    }

    /// Asks for the decoration of the file the pane shows on its own, and
    /// lets go of the one it held for another, or for a file a stream now
    /// shows in its place.
    fn decorate_the_file_alone(&mut self, cx: &mut gpui::Context<Self>) {
        let wanted = self
            .options
            .file_decor
            .as_ref()
            .filter(|_| self.shown_stream(cx).is_none())
            .and_then(|_| self.file_alone(cx));
        let unchanged = match (&wanted, &self.decor_wanted) {
            (Some(wanted), Some(held)) => is_same_file(wanted, held),
            (None, None) => true,
            _ => false,
        };
        if unchanged {
            return;
        }
        self.forget_decor(cx);
        if let Some(file) = wanted {
            self.decor_wanted = Some(file.clone());
            self.ask_for_decor(file, cx);
        }
    }

    /// Asks the owner for `file`'s decoration once the pane and its owner
    /// are no longer being updated.
    fn ask_for_decor(&mut self, file: DiffFile, cx: &mut gpui::Context<Self>) {
        let Some(provider) = self.options.file_decor.clone() else {
            return;
        };
        self.decor_request = self.decor_request.wrapping_add(1);
        let request = self.decor_request;
        let pane = cx.weak_entity();
        cx.defer(move |cx| {
            if !pane
                .read_with(cx, |pane, _| pane.decor_request == request)
                .unwrap_or(false)
            {
                return;
            }
            let decor = provider(&file, cx).into();
            let _ = pane.update(cx, |pane, cx| {
                if pane.decor_request == request {
                    pane.decorated = Some(file);
                    pane.decor = decor;
                    pane.sync_file_decor(cx);
                }
            });
        });
    }

    /// Drops the decoration held, telling the owner, and any ask on its way.
    fn forget_decor(&mut self, cx: &mut gpui::Context<Self>) {
        self.decor_wanted = None;
        self.decor_request = self.decor_request.wrapping_add(1);
        self.decor = FileDecor::default();
        self.sync_file_decor(cx);
        if let Some(file) = self.decorated.take() {
            self.emit(DiffPaneEvent::FileReleased(file), cx);
        }
    }

    pub(crate) fn refresh_file(&mut self, file: &DiffFile, cx: &mut gpui::Context<Self>) {
        if self
            .decor_wanted
            .as_ref()
            .is_some_and(|wanted| is_same_file(wanted, file))
        {
            self.ask_for_decor(file.clone(), cx);
        }
        if let (Some(followed), DiffFile::Target(target)) = (&self.stream, file) {
            let stream = followed.stream.clone();
            stream.update(cx, |stream, cx| stream.refresh_file(target, cx));
        }
    }

    pub(in crate::view) fn renderer(&self) -> Option<&Entity<DiffRenderer>> {
        self.renderer.as_ref()
    }

    pub(in crate::view) fn engaged(&self) -> u64 {
        self.engaged
    }

    fn emit(&self, event: DiffPaneEvent, cx: &mut gpui::Context<Self>) {
        if let Some(handler) = &self.options.on_event {
            let handler = handler.clone();
            cx.defer(move |cx| handler(event, cx));
        }
    }

    fn sync_options(&self, cx: &mut gpui::Context<Self>) {
        if let Some(renderer) = &self.renderer {
            renderer.update(cx, |pane, cx| {
                pane.set_hosted_options(self.view_id.0, self.options.clone());
                cx.notify();
            });
        }
        cx.notify();
    }

    fn sync_file_decor(&self, cx: &mut gpui::Context<Self>) {
        if let Some(renderer) = &self.renderer {
            let decor = self.decor.clone();
            renderer.update(cx, |pane, cx| pane.set_file_decor(decor, cx));
        }
        cx.notify();
    }

    pub(crate) fn set_legend(&mut self, legend: Vec<DiffLegendItem>, cx: &mut gpui::Context<Self>) {
        self.legend = legend;
        cx.notify();
    }

    fn open(&mut self, target: DiffTarget, cx: &mut gpui::Context<Self>) {
        let PaneSource::Session { store, repository } = &self.source else {
            return;
        };
        let (store, repo_id, lifetime) =
            (store.clone(), repository.repo_id(), repository.lifetime());
        self.reset(cx);
        if let Some(previous) = self.current_prefetch.take() {
            previous.cancel();
        }
        self.current_prefetch = self.next_file.take().and_then(|next| {
            if next.targets(&target) {
                Some(next)
            } else {
                next.cancel();
                None
            }
        });
        self.pending_target = Some(target.clone());
        self.open_request = self.open_request.wrapping_add(1);
        self.decorate_the_file_alone(cx);
        let Some(store) = store.upgrade() else {
            return;
        };
        store.dispatch(Msg::DiffSession(DiffSessionMsg::Open {
            repo_id,
            lifetime,
            view: self.view_id,
            target,
            request: Some(self.open_request),
        }));
        if self.options.policy.blame {
            store.dispatch(Msg::DiffSession(DiffSessionMsg::LoadBlame {
                repo_id,
                lifetime,
                view: self.view_id,
            }));
        }
    }

    fn prefetch_target(&mut self, target: Option<DiffTarget>, cx: &mut gpui::Context<Self>) {
        let PaneSource::Session { repository, .. } = &self.source else {
            return;
        };
        let engine = self.effective_engine(cx);
        let comparison = self.comparison(cx);
        if let Some(target) = &target
            && self
                .next_file
                .as_ref()
                .is_some_and(|next| next.matches(target, engine, comparison))
        {
            return;
        }
        if let Some(previous) = self.next_file.take() {
            previous.cancel();
        }
        let Some(next) =
            target.and_then(|target| PrefetchedFileDiff::new(target, engine, comparison))
        else {
            return;
        };
        let next = Arc::new(next);
        let reader = self.host.repository_reader();
        let repository = repository.clone();
        self.next_file = Some(next.clone());
        cx.background_executor()
            .spawn(async move {
                if let Ok(repo) = reader.repository(&repository) {
                    next.prepare(repo.as_ref());
                }
            })
            .detach();
    }

    #[cfg(test)]
    pub(in crate::view) fn prefetched_rows(
        &self,
    ) -> Option<Arc<crate::view::panes::diff::diff_cache::PagedFileDiffRows>> {
        self.next_file.as_ref()?.prepared_rows().cloned()
    }

    fn session<'a>(&self, state: &'a AppState) -> Option<&'a DiffSession> {
        let PaneSource::Session { repository, .. } = &self.source else {
            return None;
        };
        crate::view::extension_host::repo_for(state, repository)?
            .diff_sessions
            .get(&self.view_id)
            .filter(|session| {
                self.pending_target.is_none() || session.open_request == Some(self.open_request)
            })
    }

    fn target(&self, cx: &App) -> Option<DiffTarget> {
        if self.shown_stream(cx).is_some() {
            return self.file_viewed_in_the_stream(cx);
        }
        self.target_alone(cx)
    }

    /// The target on its way, else the one shown; `None` once closed.
    fn target_alone(&self, cx: &App) -> Option<DiffTarget> {
        if let Some(target) = &self.pending_target {
            return Some(target.clone());
        }
        let state = self.host.state(cx).ok()?;
        self.session(&state)?.diff_target.clone()
    }

    pub(crate) fn set_encoding(&mut self, encoding: Option<TextEncoding>) {
        if let PaneSource::Session { store, repository } = &self.source
            && let Some(store) = store.upgrade()
        {
            store.dispatch(Msg::DiffSession(DiffSessionMsg::SetEncoding {
                repo_id: repository.repo_id(),
                lifetime: repository.lifetime(),
                view: self.view_id,
                encoding,
            }));
        }
    }

    pub(crate) fn reveal(&mut self, side: DiffLineSide, line: u32, cx: &mut gpui::Context<Self>) {
        self.reveal_at(side, line, false, cx);
    }
    #[cfg(test)]
    pub(in crate::view) fn view_mode_for_test(&self, cx: &App) -> Option<DiffViewMode> {
        self.renderer
            .as_ref()
            .map(|renderer| renderer.read(cx).diff_view)
    }
    #[cfg(test)]
    pub(in crate::view) fn stream_for_test(
        &self,
    ) -> Option<Entity<crate::view::panes::diff::stream::DiffStreamView>> {
        self.stream.as_ref().map(|followed| followed.stream.clone())
    }
    #[cfg(test)]
    pub(crate) fn view_id(&self) -> u64 {
        self.view_id.0
    }
    #[cfg(test)]
    pub(crate) fn renderer_offers(&self, cx: &App) -> Option<(bool, bool)> {
        let renderer = self.renderer.as_ref()?.read(cx);
        Some((
            renderer.diff_stage_gutter_area().is_some(),
            renderer.editable_path_for_current_target(cx).is_some(),
        ))
    }
    #[cfg(test)]
    pub(crate) fn renderer_for_test(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Entity<DiffRenderer> {
        self.prepare_renderer(window, cx);
        self.renderer.clone().expect("hosted renderer")
    }
    #[cfg(test)]
    pub(crate) fn renderer_workdir(&self, cx: &App) -> Option<std::path::PathBuf> {
        let renderer = self.renderer.as_ref()?.read(cx);
        renderer
            .rendered_diff_workdir()
            .map(std::path::Path::to_path_buf)
    }
    #[cfg(test)]
    pub(crate) fn renderer_dispatch(&self, msg: Msg, cx: &App) {
        if let Some(renderer) = &self.renderer {
            renderer.read(cx).store.dispatch(msg);
        }
    }
    #[cfg(test)]
    pub(crate) fn shares_renderer_rows(&self, cx: &App) -> bool {
        self.file_cache.as_ref().is_some_and(|cache| {
            self.renderer.as_ref().is_some_and(|renderer| {
                renderer
                    .read(cx)
                    .file_diff_row_provider
                    .as_ref()
                    .is_some_and(|rows| {
                        cache
                            .build()
                            .is_ok_and(|prepared| Arc::ptr_eq(rows, &prepared.row_provider))
                    })
            })
        })
    }
    #[cfg(feature = "benchmarks")]
    pub(in crate::view) fn benchmark_ready(&self, cx: &mut App) -> bool {
        self.renderer
            .as_ref()
            .is_some_and(|pane| pane.update(cx, |pane, _| pane.diff_list_len() >= 400))
    }
    #[cfg(feature = "benchmarks")]
    pub(in crate::view) fn benchmark_window(
        &mut self,
        start: usize,
        count: usize,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> usize {
        self.prepare_renderer(window, cx);
        self.renderer.as_ref().map_or(0, |renderer| {
            renderer.update(cx, |pane, cx| {
                let end = (start + count).min(pane.diff_list_len());
                let rows = DiffRenderer::render_projected_inline(pane, start..end, window, cx);
                std::hint::black_box(rows).len()
            })
        })
    }
    #[cfg(test)]
    pub(crate) fn marker_builds(&self, cx: &App) -> usize {
        self.renderer
            .as_ref()
            .and_then(|renderer| renderer.read(cx).hosted_decor.as_ref())
            .map_or(0, |decor| decor.marker_builds)
    }
    #[cfg(test)]
    pub(crate) fn rendered_statuses(&self) -> &[Option<SharedString>] {
        &self.rendered_statuses
    }
}

impl Render for DiffPaneView {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        self.prepare_renderer(window, cx);
        let theme = self.host.theme(cx);
        self.prepare_rows(theme, window, cx);
        let ui_scale = ui_scale::UiScale::current(cx);
        let pane_id = self.view_id.0;
        // The renderer shows its own loading, empty and file error states.
        let status = self.patch_error.clone().filter(|_| {
            self.renderer
                .as_ref()
                .is_some_and(|renderer| renderer.read(cx).diff_surface().body != DiffBody::Patch)
        });
        #[cfg(test)]
        self.rendered_statuses.push(status.clone());
        let legend = (!self.legend.is_empty()).then(|| {
            div()
                .id(("hosted_diff_legend", pane_id))
                .debug_selector(move || format!("hosted_diff_{pane_id}_legend"))
                .flex()
                .flex_wrap()
                .flex_none()
                .gap(ui_scale.px(10.0))
                .px(ui_scale.px(8.0))
                .py(ui_scale.px(4.0))
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                .border_b_1()
                .border_color(theme.colors.stroke.subtle)
                .children(self.legend.iter().map(|item| {
                    div()
                        .flex()
                        .items_center()
                        .gap(ui_scale.px(4.0))
                        .child(
                            div()
                                .size(ui_scale.px(8.0))
                                .rounded(ui_scale.px(2.0))
                                .bg(item.color),
                        )
                        .child(item.label.clone())
                }))
        });
        let selection_actions = self
            .renderer_of_the_file_shown(cx)
            .and_then(|renderer| renderer.read(cx).hosted_selection_actions());
        let actions = self
            .selection
            .filter(|_| self.options.policy.select_lines)
            .zip(selection_actions)
            .map(|(range, selection_actions)| {
                div()
                    .flex()
                    .flex_none()
                    .gap(ui_scale.px(4.0))
                    .px(ui_scale.px(8.0))
                    .py(ui_scale.px(4.0))
                    .border_b_1()
                    .border_color(theme.colors.stroke.subtle)
                    .children(selection_actions.iter().enumerate().map(|(index, action)| {
                        let run = Rc::clone(&action.run);
                        components::Button::new(
                            format!("hosted_diff_{pane_id}_action_{index}"),
                            action.label.clone(),
                        )
                        .on_click(theme, cx, move |_, _, _, cx| {
                            let run = Rc::clone(&run);
                            cx.defer(move |cx| run(range, cx));
                        })
                    }))
            });
        let markers = self
            .renderer
            .as_ref()
            .map(|renderer| renderer.update(cx, |pane, _| pane.hosted_markers()))
            .unwrap_or_default();
        div()
            .id(("hosted_diff_pane", self.view_id.0))
            .debug_selector(move || format!("hosted_diff_{pane_id}"))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.colors.surface.canvas)
            // A pane may be mounted anywhere; its text should not depend on
            // what encloses it.
            .text_color(theme.colors.foreground.primary)
            .children(legend)
            .children(actions)
            .when_some(status, |pane, status| {
                pane.child(
                    div()
                        .p_2()
                        .text_color(theme.colors.foreground.secondary)
                        .child(status),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .relative()
                    .child(if let Some(renderer) = &self.renderer {
                        let measured = renderer.downgrade();
                        let explicit = self.options.content_width;
                        div()
                            .size_full()
                            .relative()
                            .child(renderer.clone())
                            .child(
                                gpui::canvas(
                                    move |bounds, _, cx| {
                                        let width = explicit.map(px).unwrap_or(bounds.size.width);
                                        let _ = measured.update(cx, |pane, cx| {
                                            if pane.measured_content_width != Some(width) {
                                                pane.measured_content_width = Some(width);
                                                cx.notify();
                                            }
                                        });
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .size_full(),
                            )
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    })
                    .when(!markers.is_empty(), |list| {
                        list.child(
                            div()
                                .debug_selector(move || format!("hosted_diff_{pane_id}_markers"))
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .right_0()
                                .w(ui_scale.px(4.0))
                                .children(markers.iter().map(|(fraction, color)| {
                                    div()
                                        .absolute()
                                        .left_0()
                                        .right_0()
                                        .top(gpui::relative(*fraction))
                                        .h(ui_scale.px(2.0))
                                        .bg(*color)
                                })),
                        )
                    }),
            )
    }
}

impl Drop for DiffPaneView {
    fn drop(&mut self) {
        for prefetch in self.next_file.iter().chain(&self.current_prefetch) {
            prefetch.cancel();
        }
        if let Some(cache) = &self.file_cache {
            cache.cancel();
        }
        if let PaneSource::Session { store, repository } = &self.source
            && let Some(store) = store.upgrade()
        {
            store.dispatch(Msg::DiffSession(DiffSessionMsg::Close {
                repo_id: repository.repo_id(),
                lifetime: repository.lifetime(),
                view: self.view_id,
            }));
        }
    }
}

fn close_the_sessions_of(
    stream: &mut crate::view::panes::diff::stream::DiffStreamView,
    cx: &mut gpui::Context<crate::view::panes::diff::stream::DiffStreamView>,
) {
    stream.update_source(|source| source.follow_hosted_list(None), cx);
}

/// Whether `a` and `b` are one file; `==` on targets leaves out the rename
/// source, which the old side loads from.
fn is_same_file(a: &DiffFile, b: &DiffFile) -> bool {
    match (a, b) {
        (DiffFile::Target(a), DiffFile::Target(b)) => {
            a == b && a.old_file_path() == b.old_file_path()
        }
        _ => a == b,
    }
}

fn diff_view_mode(layout: DiffLayout, preferred: DiffViewMode) -> DiffViewMode {
    match layout {
        DiffLayout::Split => DiffViewMode::Split,
        DiffLayout::Inline => DiffViewMode::Inline,
        _ => preferred,
    }
}

/// The extension-facing handle; it owns the pane.
pub(crate) struct HostedDiffPane {
    pub(crate) entity: Entity<DiffPaneView>,
}

impl DiffPaneImpl for HostedDiffPane {
    fn view(&self) -> gpui::AnyView {
        self.entity.clone().into()
    }

    fn target(&self, cx: &App) -> Option<DiffTarget> {
        self.entity.read(cx).target(cx)
    }

    fn set_target(&self, target: DiffTarget, cx: &mut App) {
        self.entity
            .update(cx, |pane, cx| pane.set_target(target, cx));
    }

    fn prefetch_target(&self, target: Option<DiffTarget>, cx: &mut App) {
        self.entity
            .update(cx, |pane, cx| pane.prefetch_target(target, cx));
    }

    fn set_snapshot(&self, snapshot: DiffSnapshot, cx: &mut App) {
        self.entity
            .update(cx, |pane, cx| pane.set_snapshot(snapshot, cx));
    }

    fn set_encoding(&self, encoding: Option<TextEncoding>, cx: &mut App) {
        self.entity
            .update(cx, |pane, _| pane.set_encoding(encoding));
    }

    fn set_file_list(&self, list: Option<&gitcomet_extension_api::FileList>, cx: &mut App) {
        let list = list.and_then(|list| {
            list.view()
                .downcast::<super::file_list::FileListView>()
                .ok()
        });
        self.entity
            .update(cx, |pane, cx| pane.set_file_list(list, cx));
    }

    fn is_loading(&self, cx: &App) -> bool {
        let pane = self.entity.read(cx);
        if let Some(stream) = pane.shown_stream(cx) {
            let stream = stream.read(cx);
            return !stream
                .selected_target()
                .is_some_and(|viewed| stream.file_is_loaded(viewed, cx));
        }
        pane.loading
            || pane.raw_task.is_some()
            || pane
                .renderer
                .as_ref()
                .is_none_or(|renderer| renderer.read(cx).file_diff_cache_inflight.is_some())
    }

    fn selection(&self, cx: &App) -> Option<DiffLineRange> {
        let pane = self.entity.read(cx);
        pane.renderer_of_the_file_shown(cx)
            .and_then(|renderer| renderer.read(cx).hosted_selection())
            .or(pane.selection)
    }

    fn reveal(&self, side: DiffLineSide, line: u32, cx: &mut App) {
        self.entity
            .update(cx, |pane, cx| pane.reveal(side, line, cx));
    }

    fn set_search(&self, query: SharedString, cx: &mut App) {
        self.entity
            .update(cx, |pane, cx| pane.set_search(query, cx));
    }

    fn search_matches(&self, cx: &App) -> usize {
        let pane = self.entity.read(cx);
        pane.renderer.as_ref().map_or(0, |renderer| {
            renderer.read(cx).hosted_search_match_count(&pane.search)
        })
    }

    fn set_legend(&self, legend: Vec<DiffLegendItem>, cx: &mut App) {
        self.entity
            .update(cx, |pane, cx| pane.set_legend(legend, cx));
    }

    fn refresh_file(&self, file: &DiffFile, cx: &mut App) {
        self.entity
            .update(cx, |pane, cx| pane.refresh_file(file, cx));
    }

    fn selected_text(&self, cx: &App) -> Option<String> {
        let pane = self.entity.read(cx);
        let range = self.selection(cx)?;
        Some(
            pane.renderer_of_the_file_shown(cx)?
                .read(cx)
                .hosted_selected_text(range),
        )
    }
    fn text_for_range(&self, range: DiffLineRange, cx: &App) -> Option<String> {
        if range.start == 0 || range.end < range.start {
            return None;
        }
        let pane = self.entity.read(cx);
        pane.renderer_of_the_file_shown(cx)?
            .read(cx)
            .hosted_text_for_range(range)
    }
    fn selected_bytes(&self, cx: &App) -> Option<Arc<[u8]>> {
        let pane = self.entity.read(cx);
        if pane.shown_stream(cx).is_some() {
            return None;
        }
        let range = self.selection(cx)?;
        pane.raw[match range.side {
            DiffLineSide::Old => 0,
            DiffLineSide::New => 1,
        }]
        .as_ref()?
        .range(range.start, range.end)
    }
    fn set_policy(&self, policy: DiffPanePolicy, cx: &mut App) {
        self.entity.update(cx, |pane, cx| {
            let mut policy = policy;
            if matches!(pane.source, PaneSource::Snapshot(_)) {
                policy.allow_edit = false;
                policy.allow_stage = false;
                policy.allow_annotate = false;
                policy.blame = false;
                policy.file_navigation = false;
            }
            pane.options.policy = policy;
            if let Some(followed) = &pane.stream {
                let stream = followed.stream.clone();
                stream.update(cx, |stream, cx| stream.set_hosted_policy(policy, cx));
            }
            if let Some(renderer) = &pane.renderer {
                renderer.update(cx, |renderer, cx| {
                    renderer.annotate_enabled = policy.blame;
                    cx.notify();
                });
            }
            if policy.blame
                && let PaneSource::Session { store, repository } = &pane.source
                && let Some(store) = store.upgrade()
            {
                store.dispatch(Msg::DiffSession(DiffSessionMsg::LoadBlame {
                    repo_id: repository.repo_id(),
                    lifetime: repository.lifetime(),
                    view: pane.view_id,
                }));
            }
            pane.sync_options(cx);
        });
    }
    fn set_layout(&self, layout: DiffLayout, cx: &mut App) {
        self.entity.update(cx, |pane, cx| {
            pane.options.layout = layout;
            let preferred = pane.preferred_view_mode(cx);
            if let Some(renderer) = &pane.renderer {
                renderer.update(cx, |pane, cx| {
                    pane.set_diff_view_mode(diff_view_mode(layout, preferred), cx)
                });
            }
            cx.notify();
        });
    }
    fn set_engine_override(&self, engine: Option<DiffEngine>, cx: &mut App) {
        self.entity.update(cx, |pane, cx| {
            pane.options.engine_override = engine;
            if let Some(renderer) = &pane.renderer {
                renderer.update(cx, |pane, cx| pane.set_diff_engine_override(engine, cx));
            }
            cx.notify();
        });
    }
    fn set_content_width(&self, width: Option<f32>, cx: &mut App) {
        self.entity.update(cx, |pane, cx| {
            let width = width.filter(|width| width.is_finite() && *width > 0.0);
            pane.options.content_width = width;
            if let Some(renderer) = &pane.renderer {
                renderer.update(cx, |pane, cx| {
                    pane.measured_content_width = width.map(px);
                    cx.notify();
                });
            }
            cx.notify();
        });
    }
    fn restore_scroll_anchor(&self, anchor: DiffScrollAnchor, cx: &mut App) {
        self.entity.update(cx, |pane, cx| {
            pane.reveal_at(anchor.side, anchor.line, true, cx)
        });
    }
    fn set_file_navigation(
        &self,
        navigation: gitcomet_extension_api::DiffFileNavigation,
        cx: &mut App,
    ) {
        self.entity.update(cx, |pane, cx| {
            pane.options.file_navigation = navigation;
            pane.sync_options(cx);
        });
    }
    fn focus(&self, window: &mut Window, cx: &mut App) {
        self.entity.update(cx, |pane, cx| match &pane.renderer {
            Some(renderer) => {
                let focus = renderer.read(cx).diff_panel_focus_handle.clone();
                window.focus(&focus, cx);
            }
            None => {
                pane.focus_pending = true;
                cx.notify();
            }
        });
    }
    fn set_bar(&self, bar: gitcomet_extension_api::DiffBar, cx: &mut App) {
        self.entity.update(cx, |pane, cx| {
            pane.options.bar = bar;
            pane.sync_options(cx);
        });
    }
    fn scroll_anchor(&self, cx: &App) -> Option<DiffScrollAnchor> {
        let pane = self.entity.read(cx);
        if let Some(stream) = pane.shown_stream(cx) {
            let stream = stream.read(cx);
            return stream.scroll_anchor_in_file(stream.selected_target()?, cx);
        }
        pane.renderer.as_ref()?.read(cx).hosted_scroll_anchor()
    }
}

fn read_only_policy(policy: &mut DiffPanePolicy) {
    policy.allow_edit = false;
    policy.allow_stage = false;
    policy.allow_annotate = false;
    policy.blame = false;
    policy.file_navigation = false;
}
