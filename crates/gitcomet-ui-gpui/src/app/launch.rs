//! Launching: configuration, the application run loop, and opening main windows.

use super::readiness::{ReadyCallback, StartupReadiness};
use super::*;
use crate::launch_guard::FatalPanicObserver;
use crate::{GitToolSetup, MergeCaller, MergeOutcome, MergeRequest};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FocusedMergetoolConfig {
    /// The worktree of the file, or its folder when it is in no repository.
    pub repo_path: PathBuf,
    pub conflicted_file_path: PathBuf,
    pub label_local: String,
    pub label_remote: String,
    pub label_base: String,
    /// The versions to merge when the file is in no repository. Git's index
    /// has them otherwise.
    pub loose_sides: Option<LooseSides>,
}

/// The versions of a file that is in no repository, by absolute path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LooseSides {
    pub base: Option<PathBuf>,
    pub local: PathBuf,
    pub remote: PathBuf,
}

impl FocusedMergetoolConfig {
    /// Whether the window of this file can take `other` too. Every repository
    /// has a window of its own, and the files that are in none share one.
    pub fn shares_a_window_with(&self, other: &Self) -> bool {
        match (&self.loose_sides, &other.loose_sides) {
            (Some(_), Some(_)) => true,
            (None, None) => self.repo_path == other.repo_path,
            _ => false,
        }
    }

    pub fn validated(mut self) -> std::io::Result<Self> {
        use gitcomet_core::path_utils::{
            strip_windows_verbatim_prefix, symlink_free_write_target, validated_repo_relative_path,
        };
        use std::io::{Error, ErrorKind};
        let root = strip_windows_verbatim_prefix(self.repo_path);
        let canonical = gitcomet_core::path_utils::canonical_worktree_root(&root)?;
        let path = strip_windows_verbatim_prefix(self.conflicted_file_path);
        let relative = if path.is_absolute() {
            path.strip_prefix(&root)
                .or_else(|_| path.strip_prefix(&canonical))
                .map_err(|_| {
                    Error::new(
                        ErrorKind::InvalidInput,
                        "merge target is outside the worktree",
                    )
                })?
        } else {
            &path
        };
        self.conflicted_file_path = validated_repo_relative_path(relative)?;
        symlink_free_write_target(&canonical, &self.conflicted_file_path)?;
        self.repo_path = canonical;
        Ok(self)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UiRunOutcome {
    CleanShutdown,
    /// Retained for API compatibility. A successfully returned event loop is
    /// now classified as a clean shutdown.
    UnexpectedEventLoopExit,
}

#[derive(Clone, Debug)]
pub(super) struct WindowLaunchConfig {
    startup_exit: Option<gitcomet_extension_api::StartupExitReport>,
    pub(super) title: String,
    pub(super) app_id: String,
    pub(super) view_config: GitCometViewConfig,
    /// How an initial browser request should be routed after saved workspaces have
    /// been restored. Constructors keep the historical existing-window
    /// behavior unless the executable explicitly carries a different choice.
    pub(super) browser_open_target: BrowserOpenTarget,
}

#[derive(Clone)]
pub(super) struct CleanShutdownTracker {
    pub(super) requested: Arc<AtomicBool>,
}
gitcomet_ui_kit::global_state!(CleanShutdownTracker);

impl Default for CleanShutdownTracker {
    fn default() -> Self {
        Self {
            requested: Arc::new(AtomicBool::new(false)),
        }
    }
}

#[derive(Clone)]
pub(super) struct GitCometBackendGlobal(pub(super) Arc<dyn GitBackend>);
gitcomet_ui_kit::global_state!(GitCometBackendGlobal);

pub(crate) fn repository_settings(
    cx: &App,
) -> Option<gitcomet_state::store::repository_settings::RepositorySettings> {
    let backend = &cx.try_read_global::<GitCometBackendGlobal>()?.0;
    Some(gitcomet_state::store::repository_settings::RepositorySettings::shared(backend.clone()))
}

pub(super) type ShutdownCallback = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum BrowserOpenTarget {
    #[default]
    ExistingWindow,
    NewWindow,
}

impl BrowserOpenTarget {
    pub const ALL: [Self; 2] = [Self::ExistingWindow, Self::NewWindow];

    pub const fn key(self) -> &'static str {
        match self {
            Self::ExistingWindow => "existing_window",
            Self::NewWindow => "new_window",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "existing_window" => Some(Self::ExistingWindow),
            "new_window" => Some(Self::NewWindow),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::ExistingWindow => "Active window",
            Self::NewWindow => "New window",
        }
    }

    pub fn detail(self) -> String {
        match self {
            Self::ExistingWindow => format!(
                "Add the repository to the active {} window.",
                identity::current().display_name()
            ),
            Self::NewWindow => "Create a separate window for the repository.".to_string(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BrowserOpenRequest {
    pub path: Option<PathBuf>,
    pub target: BrowserOpenTarget,
}

pub(crate) fn main_window_min_size_for_percent(percent: u32) -> Size<Pixels> {
    ui_scale::design_size_from_percent(WINDOW_MIN_WIDTH_PX, WINDOW_MIN_HEIGHT_PX, percent)
}

pub(super) fn main_window_default_size_for_percent(percent: u32) -> Size<Pixels> {
    ui_scale::design_size_from_percent(WINDOW_DEFAULT_WIDTH_PX, WINDOW_DEFAULT_HEIGHT_PX, percent)
}

/// Shrinks a default window size to the primary display, never below `min_size`.
pub(crate) fn fit_default_window_size(
    default_size: Size<Pixels>,
    min_size: Size<Pixels>,
    cx: &App,
) -> Size<Pixels> {
    let Some(visible) = cx
        .primary_display()
        .map(|display| display.visible_bounds().size)
    else {
        return default_size;
    };
    size(
        default_size.width.min(visible.width).max(min_size.width),
        default_size.height.min(visible.height).max(min_size.height),
    )
}

pub(crate) fn ensure_window_respects_min_size(window: &mut Window, min_size: Size<Pixels>) {
    let current = window.viewport_size();
    let next = size(
        current.width.max(min_size.width),
        current.height.max(min_size.height),
    );
    if next != current {
        window.resize(next);
    }
}

/// What a real launch tells the UI kit before its first window: run live, and
/// read custom themes from the user's theme folder. Tests skip this and stay
/// deterministic without touching the user's files.
pub(crate) fn install_live_kit_policy() {
    crate::ui_runtime::install(crate::ui_runtime::UiRuntime::live());
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    crate::linux_gui_env::LinuxDisplay::install();
    crate::theme::set_user_themes_dir(session::user_themes_dir());
}

/// A browser-window launch: configure it, then [`run`](Self::run) it.
pub struct UiLaunch {
    startup_exit: Option<gitcomet_extension_api::StartupExitReport>,
    pub(super) backend: Arc<dyn GitBackend>,
    pub(super) extensions: gitcomet_extension_api::Registry,
    pub(super) initial_request: BrowserOpenRequest,
    pub(super) startup_crash_report: Option<StartupCrashReport>,
    pub(super) on_shutdown: Option<ShutdownCallback>,
    pub(super) browser_requests: Option<crate::BrowserRequestReceiver>,
    on_ready: Option<ReadyCallback>,
    on_fatal_panic: Option<FatalPanicObserver>,
    git_tools: Option<Arc<dyn GitToolSetup>>,
}

impl UiLaunch {
    pub fn new(backend: Arc<dyn GitBackend>) -> Self {
        Self {
            backend,
            extensions: gitcomet_extension_api::Registry::default(),
            initial_request: BrowserOpenRequest {
                path: None,
                target: BrowserOpenTarget::ExistingWindow,
            },
            startup_crash_report: None,
            startup_exit: None,
            on_shutdown: None,
            browser_requests: None,
            on_ready: None,
            on_fatal_panic: None,
            git_tools: None,
        }
    }

    /// The compiled-in extensions, validated and frozen. Installed before the
    /// first window opens; an empty registry adds no work anywhere.
    pub fn extensions(mut self, registry: gitcomet_extension_api::Registry) -> Self {
        self.extensions = registry;
        self
    }

    /// The process's own open request. Its routing preference matters on a
    /// cold start: saved workspaces are restored before the path is routed,
    /// just like a forwarded request.
    pub fn initial_request(mut self, request: BrowserOpenRequest) -> Self {
        self.initial_request = request;
        self
    }

    pub fn startup_exit(mut self, exit: Option<gitcomet_extension_api::StartupExitReport>) -> Self {
        self.startup_exit = exit;
        self
    }

    pub fn startup_crash_report(mut self, report: Option<StartupCrashReport>) -> Self {
        self.startup_crash_report = report;
        self
    }

    pub fn on_fatal_panic(mut self, observer: Option<FatalPanicObserver>) -> Self {
        self.on_fatal_panic = observer;
        self
    }

    /// Invoked from GPUI's graceful-shutdown callback. On Windows GPUI
    /// terminates with `ExitProcess`, so cleanup cannot wait for [`run`](Self::run)
    /// to return.
    pub fn on_shutdown(mut self, callback: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_shutdown = Some(Arc::new(callback));
        self
    }

    /// Repository-open requests forwarded by another process. The caller owns
    /// the single-instance transport, which keeps the wire protocol outside
    /// this crate and independently testable.
    pub fn browser_requests(mut self, requests: Option<crate::BrowserRequestReceiver>) -> Self {
        self.browser_requests = requests;
        self
    }

    /// Offers buttons in the settings that make Git's tools open this program.
    pub fn git_tool_setup(mut self, setup: Arc<dyn GitToolSetup>) -> Self {
        self.git_tools = Some(setup);
        self
    }

    /// Runs once when the first window exists. An `Err` is the callback's to
    /// report; the UI keeps running.
    pub fn on_ready(mut self, callback: impl FnOnce() -> Result<(), String> + 'static) -> Self {
        self.on_ready = Some(Box::new(callback));
        self
    }

    pub fn run(self) -> Result<UiRunOutcome, UiLaunchError> {
        {
            let _stage = gitcomet_core::startup_trace::span("ui_runtime_policy");
            install_live_kit_policy();
        }
        let Self {
            backend,
            extensions,
            initial_request,
            startup_crash_report,
            startup_exit,
            on_shutdown,
            browser_requests,
            on_ready,
            on_fatal_panic,
            git_tools,
        } = self;
        let readiness = StartupReadiness::new(on_ready);
        let window_readiness = readiness.clone();
        let mut launch = normal_launch_config(initial_request.path, startup_crash_report);
        launch.browser_open_target = initial_request.target;
        launch.startup_exit = startup_exit;
        {
            let _stage = gitcomet_core::startup_trace::span("graphics_device_precheck");
            ensure_graphics_device_available("main GPUI window launch")?;
        }
        run_with_panic_guard("main GPUI window launch", on_fatal_panic, move || {
            run_windowed_app(
                backend,
                extensions,
                launch,
                CleanShutdownTracker::default(),
                on_shutdown,
                browser_requests,
                None,
                git_tools,
                window_readiness,
            )
        })?;
        readiness.result()?;
        Ok(UiRunOutcome::CleanShutdown)
    }
}

/// Configuration for a standalone diff using the same pane as repository views.
#[derive(Clone, Debug)]
pub struct FocusedDiffConfig {
    pub label_left: String,
    pub label_right: String,
    pub display_path: Option<String>,
    pub input: FocusedDiffInput,
}

#[derive(Clone, Debug)]
pub enum FocusedDiffInput {
    FilePair {
        path: PathBuf,
        old: Arc<str>,
        new: Arc<str>,
    },
    Patch(String),
}

impl UiLaunch {
    pub fn run_focused_diff(self, config: FocusedDiffConfig) -> i32 {
        install_live_kit_policy();
        if let Err(err) = ensure_graphics_device_available("focused diff GPUI launch") {
            eprintln!("Failed to launch focused diff window: {err}");
            return 2;
        }
        let launch = WindowLaunchConfig {
            startup_exit: None,
            title: format!("{} — Diff", identity::current().display_name()),
            app_id: identity::current().window_app_id(WindowKind::FocusedDiff),
            view_config: GitCometViewConfig {
                view_mode: GitCometViewMode::FocusedDiff,
                focused_diff: Some(config),
                workspace: WorkspaceBootstrap::Empty,
                ..Default::default()
            },
            browser_open_target: BrowserOpenTarget::ExistingWindow,
        };
        match run_with_panic_guard("focused diff GPUI launch", self.on_fatal_panic, move || {
            run_windowed_app(
                self.backend,
                self.extensions,
                launch,
                CleanShutdownTracker::default(),
                self.on_shutdown,
                None,
                None,
                self.git_tools,
                StartupReadiness::new(None),
            )
        }) {
            Ok(()) => 0,
            Err(err) => {
                eprintln!("Failed to launch focused diff window: {err}");
                2
            }
        }
    }

    /// Merges one file in a window of its own. Returns 0 once the file is
    /// saved, 1 when it was closed, and 2 after an error.
    pub fn run_focused_mergetool(self, config: FocusedMergetoolConfig) -> i32 {
        struct ExitCode(Arc<AtomicI32>);
        impl MergeCaller for ExitCode {
            fn answer(self: Box<Self>, outcome: MergeOutcome) {
                self.0.store(outcome.exit_code(), Ordering::SeqCst);
            }
        }
        let exit_code = Arc::new(AtomicI32::new(MergeOutcome::Cancelled.exit_code()));
        let first = MergeRequest {
            file: config,
            caller: Box::new(ExitCode(Arc::clone(&exit_code))),
        };
        // Nobody can ask for another file.
        let (_, more) = crate::merge_request_channel();
        match self.open_merge_window(first, more) {
            Ok(()) => exit_code.load(Ordering::SeqCst),
            Err(outcome) => outcome.exit_code(),
        }
    }

    /// Merges `first` and the files that come through `more` in one window.
    /// Every caller hears how its file ended; one that hears nothing was not
    /// served. The files that come later have to be
    /// [validated](FocusedMergetoolConfig::validated) and belong to the
    /// repository of the first one. Returns 0 once the window closed, and 2
    /// when it could not open.
    pub fn run_merge_window(self, first: MergeRequest, more: crate::MergeRequestReceiver) -> i32 {
        match self.open_merge_window(first, more) {
            Ok(()) => 0,
            Err(outcome) => outcome.exit_code(),
        }
    }

    fn open_merge_window(
        self,
        first: MergeRequest,
        more: crate::MergeRequestReceiver,
    ) -> Result<(), MergeOutcome> {
        let MergeRequest { file, caller } = first;
        let file = file.validated().map_err(|err| {
            eprintln!("Invalid mergetool destination: {err}");
            MergeOutcome::Failed
        })?;
        install_live_kit_policy();
        if let Err(err) = ensure_graphics_device_available("focused mergetool GPUI launch") {
            eprintln!("Failed to launch focused mergetool window: {err}");
            return Err(MergeOutcome::Failed);
        }
        let launch = focused_mergetool_launch_config(&file);
        let merges = MergeWindowRequests {
            first: MergeRequest { file, caller },
            more,
        };
        run_with_panic_guard(
            "focused mergetool GPUI launch",
            self.on_fatal_panic,
            move || {
                run_windowed_app(
                    self.backend,
                    self.extensions,
                    launch,
                    CleanShutdownTracker::default(),
                    self.on_shutdown,
                    None,
                    Some(merges),
                    self.git_tools,
                    StartupReadiness::new(None),
                )
            },
        )
        .map_err(|err| {
            eprintln!("Failed to launch focused mergetool window: {err}");
            MergeOutcome::Failed
        })
    }
}

/// What a merge window opens for, and what may come after it.
pub(super) struct MergeWindowRequests {
    pub(super) first: MergeRequest,
    pub(super) more: crate::MergeRequestReceiver,
}

/// Compatibility entry point for a snapshot-only standalone diff.
pub fn run_focused_diff(config: FocusedDiffConfig) -> i32 {
    struct SnapshotBackend;
    impl GitBackend for SnapshotBackend {
        fn open(
            &self,
            _: &Path,
        ) -> gitcomet_core::services::Result<Arc<dyn gitcomet_core::services::GitRepository>>
        {
            Err(gitcomet_core::error::Error::new(
                gitcomet_core::error::ErrorKind::Unsupported("snapshot window has no repository"),
            ))
        }
    }
    UiLaunch::new(Arc::new(SnapshotBackend)).run_focused_diff(config)
}

/// Launch the unified focused mergetool window using the shared `GitCometView`.
pub fn run_focused_mergetool(backend: Arc<dyn GitBackend>, config: FocusedMergetoolConfig) -> i32 {
    UiLaunch::new(backend).run_focused_mergetool(config)
}

pub(super) fn normal_launch_config(
    initial_path: Option<PathBuf>,
    startup_crash_report: Option<StartupCrashReport>,
) -> WindowLaunchConfig {
    let mut view_config = GitCometViewConfig::normal(startup_crash_report);
    view_config.initial_path = initial_path;
    WindowLaunchConfig {
        startup_exit: None,
        title: identity::current().display_name().to_string(),
        app_id: identity::current().window_app_id(WindowKind::Main),
        view_config,
        browser_open_target: BrowserOpenTarget::ExistingWindow,
    }
}

pub(super) fn normal_launch_config_with_initial_repository(
    initial_path: PathBuf,
    startup_crash_report: Option<StartupCrashReport>,
) -> WindowLaunchConfig {
    WindowLaunchConfig {
        startup_exit: None,
        title: identity::current().display_name().to_string(),
        app_id: identity::current().window_app_id(WindowKind::Main),
        view_config: GitCometViewConfig::normal_with_initial_repository(
            initial_path,
            startup_crash_report,
        ),
        browser_open_target: BrowserOpenTarget::ExistingWindow,
    }
}

pub(super) fn normal_empty_launch_config(
    startup_crash_report: Option<StartupCrashReport>,
) -> WindowLaunchConfig {
    let mut launch = normal_launch_config(None, startup_crash_report);
    launch.view_config.workspace = WorkspaceBootstrap::Empty;
    launch
}

pub(super) fn launch_config_for_workspace(
    base: &WindowLaunchConfig,
    workspace: session::Workspace,
    startup_crash_report: Option<StartupCrashReport>,
) -> WindowLaunchConfig {
    let mut launch = base.clone();
    launch.title = format!(
        "{} — {}",
        workspace.display_name(),
        identity::current().display_name()
    );
    launch.view_config.initial_path = None;
    launch.view_config.initial_repository_launch_mode = InitialRepositoryLaunchMode::RestoreSession;
    launch.view_config.startup_crash_report = startup_crash_report;
    launch.view_config.workspace = WorkspaceBootstrap::Saved(Box::new(workspace));
    launch
}

pub(super) fn focused_mergetool_launch_config(
    config: &FocusedMergetoolConfig,
) -> WindowLaunchConfig {
    WindowLaunchConfig {
        startup_exit: None,
        title: focused_mergetool_window_title(Some(&config.conflicted_file_path)),
        app_id: identity::current().window_app_id(WindowKind::FocusedMergetool),
        view_config: GitCometViewConfig {
            initial_path: Some(config.repo_path.clone()),
            initial_repository_launch_mode: InitialRepositoryLaunchMode::RestoreSession,
            view_mode: GitCometViewMode::FocusedMergetool,
            focused_diff: None,
            focused_mergetool: Some(config.clone()),
            startup_crash_report: None,
            workspace: WorkspaceBootstrap::LegacySession,
        },
        browser_open_target: BrowserOpenTarget::ExistingWindow,
    }
}

/// The title of the merge window, without a file while it waits for one.
pub(crate) fn focused_mergetool_window_title(conflicted_file_path: Option<&Path>) -> String {
    let product = identity::current().display_name();
    let Some(path) = conflicted_file_path else {
        return format!("{product} - Mergetool");
    };
    let display = path
        .file_name()
        .and_then(|name| name.to_str().map(ToOwned::to_owned))
        .unwrap_or_else(|| format!("{path:?}"));
    format!("{product} - Mergetool ({display})")
}

/// Keep undo/staging areas under the app state dir instead of repository
/// worktrees, and clear what crashed instances left there off the UI thread.
fn configure_filesystem_journal_storage() {
    let Some(root) = session::journal_storage_dir() else {
        return;
    };
    match gitcomet_core::filesystem::configure_journal_storage(&root) {
        Ok(_) => {
            smol::unblock(move || gitcomet_core::filesystem::sweep_leaked_journal_storage(&root))
                .detach();
        }
        Err(err) => eprintln!("Failed to configure filesystem journal storage: {err}"),
    }
}

pub(super) fn run_windowed_app(
    backend: Arc<dyn GitBackend>,
    extensions: gitcomet_extension_api::Registry,
    launch: WindowLaunchConfig,
    clean_shutdown_tracker: CleanShutdownTracker,
    on_shutdown: Option<ShutdownCallback>,
    browser_requests: Option<crate::BrowserRequestReceiver>,
    merges: Option<MergeWindowRequests>,
    git_tools: Option<Arc<dyn GitToolSetup>>,
    readiness: StartupReadiness,
) -> Result<(), UiLaunchError> {
    let quit_when_all_windows_closed = should_quit_when_all_windows_closed(&launch);
    // Without this, `gpui` keeps its null client and every request — the
    // update check, and images a markdown preview points at — fails silently.
    let platform_stage = gitcomet_core::startup_trace::span("native_application");
    // AccessKit stays off on every platform: no view sets a role or label yet,
    // and an attached assistive client makes gpui re-render every view each frame.
    #[cfg(target_os = "windows")]
    let (application, renderer_session) = crate::windows_renderer::application(
        launch.view_config.view_mode == GitCometViewMode::Normal,
    );
    #[cfg(not(target_os = "windows"))]
    let application = gpui::Application::new_inaccessible(gpui_platform::current_platform(false));
    drop(platform_stage);
    let http_stage = gitcomet_core::startup_trace::span("http_client");
    let application = application
        .with_assets(GitCometAssets::with_extensions(extensions.assets()))
        .with_http_client(crate::http::client());
    drop(http_stage);

    #[cfg(target_os = "macos")]
    let open_urls_rx = if launch.view_config.view_mode == GitCometViewMode::Normal {
        let (open_urls_tx, open_urls_rx) = smol::channel::unbounded::<Vec<String>>();
        application.on_open_urls(move |urls| {
            let _ = open_urls_tx.try_send(urls);
        });
        Some(open_urls_rx)
    } else {
        None
    };

    #[cfg(target_os = "macos")]
    if launch.view_config.view_mode == GitCometViewMode::Normal {
        let reopen_backend = Arc::clone(&backend);
        application.on_reopen(move |cx: &mut App| {
            if cx.windows().is_empty() {
                if !reopen_restorable_workspaces(cx) {
                    let reopen_launch = normal_empty_launch_config(None);
                    open_gitcomet_window(cx, Arc::clone(&reopen_backend), &reopen_launch);
                }
                cx.activate(true);
            }
        });
    }

    gitcomet_core::startup_trace::mark("event_loop_start");
    let handle = application.run(move |cx: &mut App| {
        gitcomet_core::startup_trace::mark("event_loop_callback");
        if let Some(exit) = launch.startup_exit.clone() {
            gitcomet_ui_kit::globals::set(cx, gitcomet_extension_api::host::RecoveredExit(exit));
        }
        gitcomet_ui_kit::globals::set(cx, clean_shutdown_tracker);
        #[cfg(target_os = "linux")]
        crate::view::wslg::initialize(launch.view_config.view_mode, cx);
        #[cfg(target_os = "windows")]
        gitcomet_ui_kit::globals::set(cx, renderer_session);
        crate::ui_probe::start_if_enabled(cx);
        crate::environment::initialize(cx);
        gitcomet_ui_kit::globals::set(cx, GitCometBackendGlobal(Arc::clone(&backend)));
        configure_filesystem_journal_storage();
        cx.on_app_quit(|_| {
            AppStore::shutdown_background_fetches();
            AppStore::flush_session_updates();
            // GPUI only waits 200 ms for returned futures. Journal directories
            // can be large, so finish cleanup before that timeout starts.
            gitcomet_core::filesystem::cleanup_on_shutdown();
            async { smol::unblock(session::flush_recent_documents).await }
        })
        .detach();
        cx.on_app_quit(move |cx| {
            flush_open_workspace_environments(cx);
            crate::workspaces::flush_to_disk(cx);
            if cx.event_loop_error().is_none()
                && let Some(on_shutdown) = on_shutdown.as_ref()
            {
                on_shutdown();
            }
            async {}
        })
        .detach();
        if quit_when_all_windows_closed {
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
        }

        // Every window kind runs extension gates, guards, and window hooks;
        // only main windows offer extension commands.
        crate::view::extension_host::install_registry(extensions, cx);
        crate::git_tools::install(git_tools, cx);
        if launch.view_config.view_mode == GitCometViewMode::Normal {
            // Before the host's keys, so a chord both claim stays the host's.
            crate::view::extension_host::install_bindings(cx);
            bind_app_keys(cx);
            install_app_actions(cx, Arc::clone(&backend));
            if let Some(browser_requests) = browser_requests {
                register_browser_open_request_handler(cx, Arc::clone(&backend), browser_requests.0);
            }

            #[cfg(target_os = "macos")]
            {
                install_macos_app_menu(cx, Arc::clone(&backend));
                cx.on_window_closed(|cx, _| {
                    cx.defer(refresh_macos_app_menus);
                })
                .detach();
                if let Some(open_urls_rx) = open_urls_rx {
                    register_macos_open_request_handler(cx, Arc::clone(&backend), open_urls_rx);
                }
            }
        }
        bind_text_input_keys(cx);
        bind_terminal_keys(cx);

        let launch_is_normal = launch.view_config.view_mode == GitCometViewMode::Normal;
        readiness.watch(cx);
        let resume = move |cx: &mut App| {
            let _stage = gitcomet_core::startup_trace::span("open_initial_windows");
            if let Some(merges) = merges {
                let window = open_gitcomet_window(cx, Arc::clone(&backend), &launch);
                register_merge_request_handler(cx, window, merges);
            } else {
                open_initial_gitcomet_windows(cx, Arc::clone(&backend), &launch);
            }
            crate::view::scenario_driver::start_if_requested(cx);
            cx.activate(true);
            readiness.observe(cx);
        };
        run_startup_workflows(cx, launch_is_normal, resume);
    });
    match handle.event_loop_error() {
        Some(error) => Err(UiLaunchError::from_event_loop(error)),
        None => Ok(()),
    }
}

fn run_startup_workflows(
    cx: &mut App,
    launch_is_normal: bool,
    resume: impl FnOnce(&mut App) + 'static,
) {
    let workflows: Vec<_> = crate::view::extension_host::registry(cx)
        .filter(|_| launch_is_normal)
        .map(|registry| {
            registry
                .startup_workflows()
                .iter()
                .map(|(_, workflow)| workflow.clone())
                .collect()
        })
        .unwrap_or_default();
    if !workflows.is_empty()
        && let Err(err) = crate::bundled_fonts::register(cx)
    {
        eprintln!("Failed to register startup workflow fonts: {err:#}");
    }
    let mut next: Box<dyn FnOnce(&mut App)> = Box::new(resume);
    for workflow in workflows.into_iter().rev() {
        next = Box::new(move |cx| {
            workflow(gitcomet_extension_api::StartupContinuation::new(next), cx)
        });
    }
    next(cx);
}

pub(super) fn open_initial_gitcomet_windows(
    cx: &mut App,
    backend: Arc<dyn GitBackend>,
    launch: &WindowLaunchConfig,
) {
    if launch.view_config.view_mode != GitCometViewMode::Normal {
        open_gitcomet_window(cx, backend, launch);
        return;
    }

    let ui_session = crate::session_writes::load_for_window(cx);
    crate::view::repository_names::initialize(ui_session.has_custom_repository_names, cx);
    let all_workspaces = ui_session.workspaces.clone();
    crate::workspaces::initialize(cx, all_workspaces.clone());
    open_initial_gitcomet_windows_after_workspace_initialization(
        cx,
        backend,
        launch,
        all_workspaces,
    );
}

/// The startup sequence after the durable workspace manager has been initialized.
/// Split out so tests can provide an in-memory workspace manager and never touch a
/// developer's real session file.
pub(super) fn open_initial_gitcomet_windows_after_workspace_initialization(
    cx: &mut App,
    backend: Arc<dyn GitBackend>,
    launch: &WindowLaunchConfig,
    all_workspaces: Vec<session::Workspace>,
) {
    let mut restorable_workspaces: Vec<_> = all_workspaces
        .into_iter()
        .filter(|workspace| workspace.restore_on_launch)
        .collect();
    restorable_workspaces.sort_by_key(|workspace| workspace.last_activation_order);

    let requested_repository = launch.view_config.initial_path.clone();
    let restored_any_workspace = !restorable_workspaces.is_empty();
    // Empty customized workspaces open on Home; a command-line path still
    // belongs in one of those rather than a further window.
    let restored_any_repository = restorable_workspaces
        .iter()
        .any(|workspace| !workspace.repositories.is_empty());
    let startup_window = if !restored_any_workspace {
        let mut initial_launch = launch.clone();
        initial_launch.view_config.workspace = WorkspaceBootstrap::Empty;
        Some(open_gitcomet_window(
            cx,
            Arc::clone(&backend),
            &initial_launch,
        ))
    } else {
        let startup_crash_report = launch.view_config.startup_crash_report.clone();
        let final_workspace_index = restorable_workspaces.len().saturating_sub(1);
        let mut startup_window = None;
        for (index, workspace) in restorable_workspaces.into_iter().enumerate() {
            let report = (index == final_workspace_index)
                .then(|| startup_crash_report.clone())
                .flatten();
            let workspace_launch = launch_config_for_workspace(launch, workspace, report);
            startup_window = Some(open_gitcomet_window(
                cx,
                Arc::clone(&backend),
                &workspace_launch,
            ));
        }
        // Activation is asynchronous on Linux. Keep the last-activated
        // workspace's handle as the routing target until focus catches up.
        if let Some(window) = startup_window {
            activate_gitcomet_window(cx, window.into());
        }
        startup_window
    };

    if let Some(path) = requested_repository {
        handle_browser_open_request_with_window(
            cx,
            backend,
            BrowserOpenRequest {
                path: Some(path),
                // With no restored repository, the startup window is the
                // natural destination even when future forwarded opens are
                // configured to create new windows.
                target: if restored_any_repository {
                    launch.browser_open_target
                } else {
                    BrowserOpenTarget::ExistingWindow
                },
            },
            startup_window.map(|window| window.window_id()),
        );
    }

    run_process_startup_hooks_once(cx, startup_window.map(|window| window.window_id()));
}

/// A Dock click with no windows brings back the workspaces a launch would
/// restore. False when it opened none.
#[cfg(target_os = "macos")]
pub(super) fn reopen_restorable_workspaces(cx: &mut App) -> bool {
    for workspace_id in crate::workspaces::restorable_closed_workspace_ids(cx) {
        let _ = activate_or_open_workspace(cx, workspace_id);
    }
    !cx.windows().is_empty()
}

pub(super) fn should_quit_when_all_windows_closed(launch: &WindowLaunchConfig) -> bool {
    launch.view_config.view_mode != GitCometViewMode::Normal || !cfg!(target_os = "macos")
}

fn after_first_window_submission(
    window: &gpui::Window,
    mut journal: gpui::profiler::journal::ForegroundJournalCollector,
) {
    use gpui::profiler::journal::{ForegroundEvent, ForegroundJournalEntry, IntervalBoundary};
    window.on_next_frame(move |window, cx| {
        if !crate::bundled_fonts::has_deferred_fonts(cx)
            && !crate::startup_probe::waiting_for_first_presentation()
        {
            return;
        }
        let id = window.window_handle().window_id();
        let presented = journal
            .collect_unseen()
            .entries
            .iter()
            .any(|entry| match entry {
                ForegroundJournalEntry::Boundary(IntervalBoundary::Presented(frame)) => {
                    frame.presentation.window_id == id
                }
                ForegroundJournalEntry::Event(ForegroundEvent::Present(submit)) => {
                    submit.window_id == id
                }
                _ => false,
            });
        if !presented {
            after_first_window_submission(window, journal);
            return;
        }
        crate::startup_probe::record_first_presentation(cx);
        if let Err(err) = crate::bundled_fonts::register_after_first_frame(cx) {
            eprintln!("Failed to register deferred fonts: {err:#}");
        }
    });
}

pub(super) fn open_gitcomet_window(
    cx: &mut App,
    backend: Arc<dyn GitBackend>,
    launch: &WindowLaunchConfig,
) -> gpui::WindowHandle<GitCometView> {
    clear_clean_shutdown_request(cx);
    let ui_session = crate::session_writes::load_for_window(cx);
    {
        let _stage = gitcomet_core::startup_trace::span("register_ui_font");
        if let Err(err) =
            crate::bundled_fonts::register_ui_face(ui_session.ui_font_family.as_deref(), cx)
        {
            eprintln!("Failed to register UI font: {err:#}");
        }
    }
    let ui_scale = crate::session_ui::ui_scale(&ui_session, cx);
    crate::session_ui::window_controls(&ui_session, cx);
    let min_size = main_window_min_size_for_percent(ui_scale.percent);
    let default_size = fit_default_window_size(
        main_window_default_size_for_percent(ui_scale.percent),
        min_size,
        cx,
    );
    let workspace_placement = match &launch.view_config.workspace {
        WorkspaceBootstrap::Saved(workspace) => Some(workspace.placement.clone()),
        WorkspaceBootstrap::LegacySession | WorkspaceBootstrap::Empty => None,
    };
    // The focused mergetool keeps its own size; workspace frames never apply.
    let (saved_w, saved_h) = if launch.view_config.view_mode == GitCometViewMode::FocusedMergetool {
        (
            ui_session.mergetool_window_width,
            ui_session.mergetool_window_height,
        )
    } else {
        (ui_session.window_width, ui_session.window_height)
    };
    let restored_w = workspace_placement
        .as_ref()
        .and_then(|placement| placement.normal_frame)
        .map(|frame| frame.width)
        .or(saved_w)
        .map(|w| px(w as f32))
        .unwrap_or(default_size.width)
        .max(min_size.width);
    let restored_h = workspace_placement
        .as_ref()
        .and_then(|placement| placement.normal_frame)
        .map(|frame| frame.height)
        .or(saved_h)
        .map(|h| px(h as f32))
        .unwrap_or(default_size.height)
        .max(min_size.height);
    let fallback_size = size(restored_w, restored_h);
    let (window_bounds, display_id) = match workspace_placement.as_ref() {
        None => (
            WindowBounds::Windowed(Bounds::centered(None, fallback_size, cx)),
            None,
        ),
        Some(placement) => restored_window_bounds(
            placement,
            fallback_size,
            min_size,
            crate::workspaces::WorkspaceWindow::Main,
            cx,
        ),
    };
    let window_title = launch.title.clone();
    let app_id = launch.app_id.clone();
    let view_config = launch.view_config.clone();
    let ui_scale_percent = ui_scale.percent;

    let store_stage = gitcomet_core::startup_trace::span("app_store_init");
    #[cfg(test)]
    let (store, events) = AppStore::new_test(Arc::clone(&backend));
    #[cfg(not(test))]
    let (store, events) = AppStore::new(Arc::clone(&backend));
    drop(store_stage);
    // The store's own workers can open the active repository while the native
    // window initializes its renderer. Entry gates and store settings are applied
    // before any repository request, and the view consumes this decision once.
    let bootstrap = crate::view::window_bootstrap::PreparedWindowBootstrap::new(
        &store,
        view_config,
        ui_session,
        cx,
    );

    let window = crate::ui_probe::time_section("open main window", || {
        let _stage = gitcomet_core::startup_trace::span("open_window");
        open_placed_window(
            cx,
            with_window_appearance(WindowOptions {
                window_bounds: Some(window_bounds),
                window_min_size: Some(min_size),
                titlebar: Some(TitlebarOptions {
                    title: Some(window_title.into()),
                    appears_transparent: true,
                    traffic_light_position: Some(
                        crate::kit::window_chrome::macos_traffic_light_position(),
                    ),
                }),
                app_id: Some(app_id),
                display_id,
                icon: crate::assets::window_icon(),
                is_movable: true,
                app_owns_titlebar_drag: true,
                is_resizable: true,
                ..Default::default()
            }),
            move |window, cx| {
                let _stage = gitcomet_core::startup_trace::span("window_view_init");
                if crate::bundled_fonts::has_deferred_fonts(cx)
                    || crate::startup_probe::waiting_for_first_presentation()
                {
                    after_first_window_submission(window, cx.foreground_journal().collector());
                }
                ui_scale::apply_to_window(window, ui_scale_percent);
                window.on_window_should_close(cx, |window, cx| {
                    close_window_or_warn(window, cx);
                    false
                });
                cx.new(|cx| GitCometView::new_with_bootstrap(store, events, bootstrap, window, cx))
            },
        )
    })
    .unwrap_or_else(|err| panic!("{}", window_open_failure_message(&err)));

    if let Some(readiness) = cx.try_read_global::<StartupReadiness>().cloned() {
        readiness.observe(cx);
    }

    #[cfg(target_os = "macos")]
    refresh_macos_app_menus(cx);
    if let Ok(view) = window.update(cx, |_, _, cx| cx.entity()) {
        crate::view::extension_host::window_opened(&view, cx);
    }

    window
}

pub(super) fn window_open_failure_message(err: &anyhow::Error) -> String {
    let name = identity::current().display_name();
    format!(
        "failed to open main {name} window: {err:#}\n\
         For diagnostics, include the crash report from the next launch."
    )
}

/// WSLg X11 owns the title bar and resize edges. Request its native frame
/// explicitly for every window, even if a compositor advertises client
/// decorations. Only Linux client frames need a transparent inset.
///
/// `GITCOMET_WINDOW_BACKGROUND=opaque|transparent` overrides the choice for
/// compositor and startup diagnostics.
pub(crate) fn with_window_appearance(mut options: WindowOptions) -> WindowOptions {
    use crate::linux_gui_env::LinuxDisplay;
    let native_frame = LinuxDisplay::current() == Some(LinuxDisplay::WslgX11);
    options.window_decorations = Some(if native_frame {
        WindowDecorations::Server
    } else {
        WindowDecorations::Client
    });
    let transparent = match std::env::var("GITCOMET_WINDOW_BACKGROUND") {
        Ok(value) if value.trim().eq_ignore_ascii_case("opaque") => false,
        Ok(value) if value.trim().eq_ignore_ascii_case("transparent") => true,
        _ => !native_frame && !cfg!(any(target_os = "macos", target_os = "windows")),
    };
    #[cfg(target_os = "macos")]
    {
        options.macos_window_background = if transparent {
            gpui::MacosWindowBackground::Transparent
        } else {
            gpui::MacosWindowBackground::Opaque
        };
    }
    #[cfg(target_os = "windows")]
    {
        options.windows_window_background = if transparent {
            gpui::WindowsWindowBackground::Transparent
        } else {
            gpui::WindowsWindowBackground::Opaque
        };
    }
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    {
        options.linux_window_background = if transparent {
            gpui::LinuxWindowBackground::Transparent
        } else {
            gpui::LinuxWindowBackground::Opaque
        };
    }
    options
}

fn apply_ui_scale_to_window(cx: &mut App, handle: AnyWindowHandle, percent: u32) {
    let _ = handle.update(cx, |root_view, window, cx| {
        let root_view = match root_view.downcast::<GitCometView>() {
            Ok(view) => {
                view.update(cx, |view, cx| {
                    view.apply_ui_scale_percent(percent, window, cx);
                });
                return;
            }
            Err(root_view) => root_view,
        };

        if let Ok(view) = root_view.downcast::<SettingsWindowView>() {
            view.update(cx, |view, cx| {
                view.apply_ui_scale_percent(percent, window, cx);
            });
            return;
        }

        if window.rem_size() != ui_scale::rem_size_for_percent(percent) {
            if handle
                .downcast::<crate::view::settings_window::repository::RepositoryWindow>()
                .is_some()
            {
                crate::view::settings_window::apply_settings_window_scale(window, percent);
            } else {
                ui_scale::apply_to_window(window, percent);
            }
            window.refresh();
        }
    });
}

/// Moves every window to its scale: its own zoom, its main window's (for a
/// pop-out), or the default.
pub(crate) fn apply_ui_scale_to_windows(cx: &mut App) {
    for handle in cx.windows() {
        let percent = ui_scale::percent_for_window(cx, handle.window_id());
        apply_ui_scale_to_window(cx, handle, percent);
    }
}

/// Zooms one window; `None` returns it to the default UI scale. Call it
/// deferred: a window cannot be updated while it is mid-update.
pub(crate) fn set_window_ui_scale_percent(cx: &mut App, window_id: WindowId, percent: Option<u32>) {
    ui_scale::set_window_percent(cx, window_id, percent);
    apply_ui_scale_to_windows(cx);
    // Its footer shows whether it has its own zoom, which can change while
    // the percent does not.
    for handle in cx.windows() {
        let _ = handle.update(cx, |root_view, _, cx| {
            if let Ok(view) = root_view.downcast::<GitCometView>() {
                view.update(cx, |view, cx| view.refresh_zoom_indicator(cx));
            }
        });
    }
}

/// The window a zoom shortcut acts on: the one dispatching it, else the
/// focused one (the macOS menu bar dispatches outside any window).
pub(crate) fn zoom_target_window(cx: &App) -> Option<WindowId> {
    cx.current_window_id()
        .or_else(|| cx.active_window().map(|window| window.window_id()))
}

#[cfg(target_os = "macos")]
pub(crate) fn ensure_graphics_device_available(context: &'static str) -> Result<(), UiLaunchError> {
    if metal::Device::all().is_empty() {
        return Err(UiLaunchError::from_launch_failure(
            context,
            "no compatible Metal graphics device is available in this macOS session. \
             GPUI requires Metal to open windows; launch from an active local GUI session.",
        ));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn ensure_graphics_device_available(context: &'static str) -> Result<(), UiLaunchError> {
    let env = crate::linux_gui_env::LinuxGuiEnvironment::detect();
    if env.session_is_gui_capable() {
        return Ok(());
    }

    Err(UiLaunchError::from_launch_failure(
        context,
        env.launch_failure_message(),
    ))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn ensure_graphics_device_available(
    _context: &'static str,
) -> Result<(), UiLaunchError> {
    Ok(())
}

/// Opens a fresh workspace on behalf of an extension. The returned handle is
/// weak and the normal repository entry gates apply to each path.
pub(crate) fn open_extension_workspace(
    paths: Vec<PathBuf>,
    cx: &mut App,
) -> Result<gitcomet_extension_api::WindowHost, gitcomet_extension_api::HostError> {
    let backend = cx
        .try_read_global::<GitCometBackendGlobal>()
        .ok_or(gitcomet_extension_api::HostError::Unsupported)?
        .0
        .clone();
    let launch = normal_empty_launch_config(None);
    let window = open_gitcomet_window(cx, backend, &launch);
    window
        .update(cx, |view, _, _| view.extension_open_repositories(paths))
        .map_err(|_| gitcomet_extension_api::HostError::WindowClosed)?
}
