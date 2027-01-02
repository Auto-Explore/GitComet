//! Mode orchestration: runs the parsed mode and returns the process exit code.

#[cfg(any(test, feature = "ui-gpui-runtime"))]
use crate::cli;
use crate::cli::{AppMode, exit_code};
#[cfg(feature = "ui-gpui-runtime")]
use crate::git_root::{find_git_root, is_git_root_marker};
#[cfg(all(target_os = "linux", feature = "ui-gpui-runtime"))]
use crate::linux_wayland_fallback::maybe_relaunch_with_linux_x11_fallback;
#[cfg(feature = "ui-gpui-runtime")]
use crate::loose_merges::LooseMerges;
#[cfg(feature = "ui-gpui-runtime")]
use crate::merge_window::{self, MergeWindow};
#[cfg(feature = "ui-gpui-runtime")]
use crate::mergetool_mode::path_label;
#[cfg(feature = "ui-gpui-runtime")]
use crate::{browser_instance, crashlog};
use crate::{difftool_mode, extract_fixtures_mode, mergetool_mode, setup_mode};
#[cfg(feature = "ui-gpui-runtime")]
use gitcomet_core::identity;
use gitcomet_core::process::select_git_executable_path;

use std::io::{self, Write};

trait AppRunResult {
    fn stdout(&self) -> &str;
    fn stderr(&self) -> &str {
        ""
    }
    fn exit_code(&self) -> i32;
}

impl AppRunResult for difftool_mode::DifftoolRunResult {
    fn stdout(&self) -> &str {
        &self.stdout
    }

    fn stderr(&self) -> &str {
        &self.stderr
    }

    fn exit_code(&self) -> i32 {
        self.exit_code
    }
}

impl AppRunResult for mergetool_mode::MergetoolRunResult {
    fn stdout(&self) -> &str {
        &self.stdout
    }

    fn stderr(&self) -> &str {
        &self.stderr
    }

    fn exit_code(&self) -> i32 {
        self.exit_code
    }
}

impl AppRunResult for extract_fixtures_mode::ExtractMergeFixturesRunResult {
    fn stdout(&self) -> &str {
        &self.stdout
    }

    fn stderr(&self) -> &str {
        &self.stderr
    }

    fn exit_code(&self) -> i32 {
        self.exit_code
    }
}

impl AppRunResult for setup_mode::SetupResult {
    fn stdout(&self) -> &str {
        &self.stdout
    }

    fn exit_code(&self) -> i32 {
        self.exit_code
    }
}

impl AppRunResult for setup_mode::UninstallResult {
    fn stdout(&self) -> &str {
        &self.stdout
    }

    fn exit_code(&self) -> i32 {
        self.exit_code
    }
}

fn emit_result<R: AppRunResult, O: Write, E: Write>(
    result: Result<R, String>,
    stdout: &mut O,
    stderr: &mut E,
) -> i32 {
    match result {
        Ok(result) => {
            if !result.stdout().is_empty() {
                let _ = write!(stdout, "{}", result.stdout());
            }
            if !result.stderr().is_empty() {
                let _ = write!(stderr, "{}", result.stderr());
            }
            let _ = stdout.flush();
            let _ = stderr.flush();
            result.exit_code()
        }
        Err(msg) => {
            let _ = writeln!(stderr, "{msg}");
            exit_code::ERROR
        }
    }
}

fn emit<R: AppRunResult>(result: Result<R, String>) -> i32 {
    let mut stdout = io::stdout();
    let mut stderr = io::stderr();
    emit_result(result, &mut stdout, &mut stderr)
}

#[cfg(any(feature = "ui-gpui-runtime", test))]
fn should_launch_focused_diff_gui(
    config: &cli::DifftoolConfig,
    result: &difftool_mode::DifftoolRunResult,
) -> bool {
    config.gui && result.exit_code == exit_code::SUCCESS
}

#[cfg(feature = "ui-gpui-runtime")]
fn focused_diff_config(
    config: cli::DifftoolConfig,
    result: difftool_mode::DifftoolRunResult,
) -> gitcomet_ui_gpui::FocusedDiffConfig {
    let input = difftool_mode::focused_input(&config, result.stdout);
    gitcomet_ui_gpui::FocusedDiffConfig {
        label_left: config
            .label_left
            .unwrap_or_else(|| path_label(&config.local)),
        label_right: config
            .label_right
            .unwrap_or_else(|| path_label(&config.remote)),
        display_path: config.display_path,
        input,
    }
}

pub(crate) struct LaunchOptions {
    pub on_ready: Option<crate::ReadyCallback>,
    pub bundle: BundleRelaunch,
    pub browser_probed: bool,
    #[cfg(feature = "ui-gpui-runtime")]
    pub merge_window: MergeWindow,
    pub executable: bool,
}

pub(crate) fn run_mode(
    mode: AppMode,
    extensions: crate::Extensions,
    repository_options: gitcomet_core::services::RepositoryOptions,
    backend_override: Option<std::sync::Arc<dyn gitcomet_core::services::GitBackend>>,
    options: LaunchOptions,
) -> i32 {
    let LaunchOptions {
        on_ready,
        bundle,
        browser_probed,
        #[cfg(feature = "ui-gpui-runtime")]
        merge_window,
        executable,
    } = options;
    // Validated in every mode, so a broken product fails the same way
    // whichever mode it is started in.
    #[cfg(feature = "ui-gpui-runtime")]
    let extensions = match gitcomet_extension_api::Registry::build(extensions) {
        Ok(registry) => registry,
        Err(errors) => {
            for error in errors {
                eprintln!("Extension registration failed: {error}");
            }
            return exit_code::ERROR;
        }
    };
    #[cfg(not(feature = "ui-gpui-runtime"))]
    let () = extensions;

    {
        let _stage = gitcomet_core::startup_trace::span("git_executable_preference");
        install_configured_git_executable_preference(&mode);
    }
    #[cfg(feature = "ui-gpui-runtime")]
    let repositories = || build_backend(&repository_options, backend_override.clone());
    #[cfg(feature = "ui-gpui-runtime")]
    let ui = |backend, extensions| {
        gitcomet_ui_gpui::UiLaunch::new(backend)
            .extensions(extensions)
            .git_tool_setup(std::sync::Arc::new(crate::setup_mode::settings::GitTools))
            .on_fatal_panic(executable.then_some(crashlog::confirm_panic))
            .on_shutdown(finish_ui_session)
    };
    #[cfg(not(feature = "ui-gpui-runtime"))]
    let _ = (
        &repository_options,
        &backend_override,
        &on_ready,
        bundle,
        browser_probed,
        executable,
    );

    #[cfg(feature = "ui-gpui-runtime")]
    if let Some(code) = prepare_platform_launch(&mode, bundle) {
        return code;
    }

    match mode {
        AppMode::Difftool(config) => {
            #[cfg(not(feature = "ui-gpui-runtime"))]
            if config.gui {
                eprintln!("GUI difftool mode is unavailable in this build.");
                return exit_code::ERROR;
            }

            match difftool_mode::run_difftool(&config) {
                #[cfg(feature = "ui-gpui-runtime")]
                Ok(result) if should_launch_focused_diff_gui(&config, &result) => {
                    let gui_config = focused_diff_config(config, result);
                    let ui = ui(repositories(), extensions);
                    begin_ui_session();
                    let code = ui.run_focused_diff(gui_config);
                    finish_ui_session();
                    code
                }
                result => emit(result),
            }
        }
        AppMode::Browser { path } => {
            #[cfg(feature = "ui-gpui-runtime")]
            {
                let ui = ui(repositories(), extensions);
                run_browser(path, ui, on_ready, browser_probed)
            }

            #[cfg(not(feature = "ui-gpui-runtime"))]
            {
                let _ = path;
                eprintln!(
                    "{} UI is disabled in this build.",
                    gitcomet_core::identity::current().display_name()
                );
                exit_code::ERROR
            }
        }
        AppMode::Mergetool(config) => {
            #[cfg(not(feature = "ui-gpui-runtime"))]
            if config.gui {
                eprintln!("GUI mergetool mode is unavailable in this build.");
                return exit_code::ERROR;
            }

            #[cfg(feature = "ui-gpui-runtime")]
            if config.gui {
                return run_mergetool_gui(&config, merge_window, |loose| {
                    ui(loose.unwrap_or_else(repositories), extensions)
                });
            }

            emit(mergetool_mode::run_mergetool(&config))
        }
        AppMode::Setup { dry_run, local } => emit(setup_mode::run_setup(dry_run, local)),
        AppMode::Uninstall { dry_run, local } => emit(setup_mode::run_uninstall(dry_run, local)),
        AppMode::ExtractMergeFixtures(config) => {
            emit(extract_fixtures_mode::run_extract_merge_fixtures(&config))
        }
    }
}

/// `ui` gets the backend for a file that is in no repository.
#[cfg(feature = "ui-gpui-runtime")]
fn run_mergetool_gui(
    config: &cli::MergetoolConfig,
    window: MergeWindow,
    ui: impl FnOnce(
        Option<std::sync::Arc<dyn gitcomet_core::services::GitBackend>>,
    ) -> gitcomet_ui_gpui::UiLaunch,
) -> i32 {
    let loose = LooseMerges::default();
    // The call that started this window ran the headless merge, and hands its
    // file over like every other call.
    if let MergeWindow::Listening(instance) = window {
        return merge_window::serve_window(&instance, &loose, |first, more| {
            let ui = ui(loose.backend_for(&first.file));
            begin_ui_session();
            let code = ui.run_merge_window(first, more);
            finish_ui_session();
            code
        });
    }
    // Nothing is written to a file that the window would refuse.
    let file = match build_focused_mergetool_gui_config(config) {
        Ok(file) => file,
        Err(msg) => {
            eprintln!("{msg}");
            return exit_code::ERROR;
        }
    };
    // GUI mergetool must go straight into the streamed focused resolver.
    // Running the eager headless merge first duplicates giant conflict
    // payloads and defeats the streamed large-file path before the window can
    // even open. Only `--auto` asks for it, to do without a window when no
    // choice is left.
    if config.auto {
        let (worktree, path) = (&file.repo_path, &file.conflicted_file_path);
        match mergetool_mode::merge_without_window(config, worktree, path) {
            Ok(result) if result.exit_code != exit_code::SUCCESS => {}
            done => return emit(done),
        }
    }
    if let MergeWindow::Shared(args) = &window
        && let Some(code) = merge_window::merge(&file, args)
    {
        return code;
    }
    loose.add(&file);
    let ui = ui(loose.backend_for(&file));
    begin_ui_session();
    let code = ui.run_focused_mergetool(file);
    finish_ui_session();
    code
}

#[cfg(feature = "ui-gpui-runtime")]
pub(crate) fn browser_request(
    path: Option<std::path::PathBuf>,
) -> gitcomet_ui_gpui::BrowserOpenRequest {
    let path = browser_instance::normalize_browser_path(path);
    let session = {
        let _stage = gitcomet_core::startup_trace::span("browser_session_load");
        gitcomet_state::session::load()
    };
    let browser_open_target = session
        .browser_open_target
        .as_deref()
        .and_then(gitcomet_ui_gpui::BrowserOpenTarget::from_key)
        .unwrap_or_default();
    gitcomet_ui_gpui::BrowserOpenRequest {
        path,
        target: browser_open_target,
    }
}

#[cfg(feature = "ui-gpui-runtime")]
pub(crate) fn finish_browser_forward(on_ready: Option<crate::ReadyCallback>) -> i32 {
    if let Some(on_ready) = on_ready
        && let Err(error) = on_ready()
    {
        eprintln!("{error}");
        return exit_code::ERROR;
    }
    exit_code::SUCCESS
}

#[cfg(feature = "ui-gpui-runtime")]
fn run_browser(
    path: Option<std::path::PathBuf>,
    ui: gitcomet_ui_gpui::UiLaunch,
    on_ready: Option<crate::ReadyCallback>,
    probed: bool,
) -> i32 {
    let name = identity::current().display_name();
    let initial_browser_request = browser_request(path);
    let instance_result = {
        let _stage = gitcomet_core::startup_trace::span("browser_instance_broker");
        browser_instance::start_or_forward(initial_browser_request.clone(), probed)
    };
    let mut browser_instance = match instance_result {
        Ok(browser_instance::StartResult::Forwarded) => {
            return finish_browser_forward(on_ready);
        }
        Ok(browser_instance::StartResult::Primary(primary)) => Some(primary),
        Err(browser_instance::StartError::Forward(error)) => {
            eprintln!("Could not forward the browser request: {error}");
            return exit_code::ERROR;
        }
        Err(browser_instance::StartError::Broker(err)) => {
            eprintln!(
                "Could not initialize the {name} browser-instance broker; \
                     launching this process independently: {err}"
            );
            None
        }
    };
    let browser_requests = browser_instance
        .as_mut()
        .and_then(browser_instance::PrimaryBrowserInstance::take_requests);

    // Windows open repositories only once `git --version` has answered. Ask
    // now, while GPUI and the first window start, rather than after that
    // window's view is built; windows adopt the result (`runtime_probe`).
    if let Some(probe) = gitcomet_core::process::begin_git_runtime_probe(false) {
        // A thread that fails to spawn drops the probe unrun, which releases
        // the claim, so the windows then probe for themselves.
        let _ = std::thread::Builder::new()
            .name("git-probe".into())
            .spawn(move || {
                let _stage = gitcomet_core::startup_trace::span("git_runtime_probe_background");
                let _ = probe.run();
            });
    }

    let startup_crash_report = {
        let _stage = gitcomet_core::startup_trace::span("startup_crash_report");
        crashlog::take_startup_report()
    };
    if let Some(report) = startup_crash_report.as_ref() {
        // Keep the recovery path visible even if WSLg cannot create
        // a window for the in-app notification.
        print_startup_crash_report_hint(report);
    }
    {
        let _stage = gitcomet_core::startup_trace::span("crashlog_begin_session");
        begin_ui_session();
    }
    let startup_exit = startup_crash_report
        .as_ref()
        .map(|report| report.snapshot.clone());
    let startup_report = startup_crash_report.map(|report| gitcomet_ui_gpui::StartupCrashReport {
        issue_url: report.issue_url,
        summary: report.summary,
        crash_log_path: report.crash_log_path,
    });
    let mut ui_launch = ui
        .initial_request(initial_browser_request)
        .startup_exit(startup_exit)
        .startup_crash_report(startup_report)
        .browser_requests(browser_requests);
    if let Some(on_ready) = on_ready {
        ui_launch = ui_launch.on_ready(on_ready);
    }
    let run_result = ui_launch.run();
    match run_result {
        Ok(gitcomet_ui_gpui::UiRunOutcome::CleanShutdown) => {
            finish_ui_session();
            exit_code::SUCCESS
        }
        Ok(gitcomet_ui_gpui::UiRunOutcome::UnexpectedEventLoopExit) => {
            eprintln!("The GPUI event loop exited unexpectedly.");
            exit_code::ERROR
        }
        Err(err) => {
            if !err.is_panic()
                && let Err(record_err) =
                    crashlog::record_session_failure("main GPUI window launch", &err.to_string())
            {
                eprintln!("Failed to preserve {name} UI launch failure data: {record_err}");
            }
            eprintln!("Failed to launch GPUI browser UI: {err}");
            exit_code::ERROR
        }
    }
}

#[cfg(feature = "ui-gpui-runtime")]
fn begin_ui_session() {
    if let Err(error) = crashlog::begin_session() {
        eprintln!("Could not record the start of the UI session: {error}");
    }
}

#[cfg(feature = "ui-gpui-runtime")]
fn finish_ui_session() {
    if let Err(error) = crashlog::finish_session() {
        eprintln!("Could not retire the UI session marker: {error}");
    }
}

/// How a macOS browser launch moves into its app bundle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BundleRelaunch {
    /// Become the bundled app: keeps the pid a launcher supervises and the
    /// terminal a foreground launch asked for.
    Exec,
    Spawn,
}

pub(crate) fn bundle_relaunch(
    cli_browser: bool,
    supervised: bool,
    foreground: bool,
) -> BundleRelaunch {
    if cli_browser && (supervised || foreground) {
        BundleRelaunch::Exec
    } else {
        BundleRelaunch::Spawn
    }
}

#[cfg(feature = "ui-gpui-runtime")]
fn prepare_platform_launch(mode: &AppMode, bundle: BundleRelaunch) -> Option<i32> {
    #[cfg(target_os = "linux")]
    if let Some(code) = maybe_relaunch_with_linux_x11_fallback(mode) {
        return Some(code);
    }
    #[cfg(target_os = "macos")]
    if matches!(mode, AppMode::Browser { .. }) {
        return maybe_relaunch_browser_from_macos_app_bundle(bundle);
    }
    let _ = (mode, bundle);
    None
}

fn mode_uses_configured_git_executable_preference(mode: &AppMode) -> bool {
    // The persisted custom Git executable is a browser-window preference.
    // Git-invoked command modes intentionally keep using `git` from PATH so
    // they track the invoking Git installation rather than browser settings.
    matches!(mode, AppMode::Browser { .. })
}

fn install_configured_git_executable_preference(mode: &AppMode) {
    if !mode_uses_configured_git_executable_preference(mode) {
        return;
    }

    let session = gitcomet_state::session::load();
    let _ = select_git_executable_path(session.git_executable_path);
}

#[cfg(all(target_os = "macos", feature = "ui-gpui-runtime"))]
const MACOS_BUNDLE_RELAUNCH_ENV: &str = "GITCOMET_SKIP_APP_BUNDLE_RELAUNCH";
#[cfg(all(target_os = "macos", feature = "ui-gpui-runtime"))]
const GITCOMET_APP_ICON_PNG: &[u8] = include_bytes!("../../../assets/gitcomet-512.png");

#[cfg(all(target_os = "macos", feature = "ui-gpui-runtime"))]
fn xml_text(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(all(feature = "ui-gpui-runtime", any(target_os = "macos", all(test, unix))))]
fn resolve_executable_path_for_bundle_detection(path: &std::path::Path) -> std::path::PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(all(feature = "ui-gpui-runtime", any(target_os = "macos", test)))]
fn is_macos_app_bundle_executable(path: &std::path::Path) -> bool {
    path.to_string_lossy().contains(".app/Contents/MacOS/")
}

#[cfg(all(target_os = "macos", feature = "ui-gpui-runtime"))]
fn macos_user_app_bundle_path_with_home(home: Option<&std::path::Path>) -> std::path::PathBuf {
    let name = identity::current().display_name();
    let base_dir = home
        .map(|value| value.join("Library/Application Support").join(name))
        .unwrap_or_else(|| std::env::temp_dir().join(name));
    base_dir.join(format!("{name}.app"))
}

#[cfg(all(target_os = "macos", feature = "ui-gpui-runtime"))]
fn macos_user_app_bundle_path() -> std::path::PathBuf {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    macos_user_app_bundle_path_with_home(home.as_deref())
}

#[cfg(all(target_os = "macos", feature = "ui-gpui-runtime"))]
fn candidate_macos_app_bundle_paths(resolved_exe: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut candidates = Vec::with_capacity(2);
    if let Some(bin_dir) = resolved_exe.parent() {
        candidates.push(bin_dir.join(format!("{}.app", identity::current().display_name())));
    }

    let fallback = macos_user_app_bundle_path();
    if !candidates.iter().any(|candidate| candidate == &fallback) {
        candidates.push(fallback);
    }

    candidates
}

#[cfg(all(target_os = "macos", feature = "ui-gpui-runtime"))]
fn maybe_relaunch_browser_from_macos_app_bundle(bundle: BundleRelaunch) -> Option<i32> {
    if std::env::var_os(MACOS_BUNDLE_RELAUNCH_ENV).is_some() {
        return None;
    }

    let Ok(current_exe) = std::env::current_exe() else {
        return None;
    };
    let resolved_exe = resolve_executable_path_for_bundle_detection(&current_exe);
    if is_macos_app_bundle_executable(&resolved_exe) {
        return None;
    }

    let mut prep_errors = Vec::new();
    let mut app_exe = None;
    for app_bundle in candidate_macos_app_bundle_paths(&resolved_exe) {
        match ensure_macos_dev_app_bundle(&resolved_exe, &app_bundle) {
            Ok(path) => {
                app_exe = Some(path);
                break;
            }
            Err(err) => {
                prep_errors.push(format!("{}: {err}", app_bundle.display()));
            }
        }
    }

    let Some(app_exe) = app_exe else {
        let details = if prep_errors.is_empty() {
            "no app bundle destination available".to_string()
        } else {
            prep_errors.join("; ")
        };
        eprintln!("Failed to prepare macOS app bundle: {details}");
        return None;
    };

    // The process's own arguments, not the ones a library caller passed:
    // the relaunched executable runs its `main` again.
    let mut command = std::process::Command::new(app_exe);
    command.args(std::env::args_os().skip(1));
    command.env(MACOS_BUNDLE_RELAUNCH_ENV, "1");
    if bundle == BundleRelaunch::Exec {
        use std::os::unix::process::CommandExt as _;
        let error = command.exec();
        eprintln!("Failed to relaunch via macOS app bundle: {error}");
        return None;
    }
    match command.spawn() {
        Ok(_) => Some(exit_code::SUCCESS),
        Err(err) => {
            eprintln!("Failed to relaunch via macOS app bundle: {err}");
            None
        }
    }
}

#[cfg(all(target_os = "macos", feature = "ui-gpui-runtime"))]
fn ad_hoc_codesign(path: &std::path::Path) -> Result<(), String> {
    let output = std::process::Command::new("codesign")
        .arg("--force")
        .arg("--sign")
        .arg("-")
        .arg(path)
        .output()
        .map_err(|e| format!("failed to run codesign for {}: {e}", path.display()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let details = match (stdout.is_empty(), stderr.is_empty()) {
            (true, true) => String::new(),
            (false, true) => format!(": {stdout}"),
            (true, false) => format!(": {stderr}"),
            (false, false) => format!(": stdout={stdout}; stderr={stderr}"),
        };
        return Err(format!(
            "codesign returned non-zero exit status while signing {}{}",
            path.display(),
            details
        ));
    }
    Ok(())
}

#[cfg(all(target_os = "macos", feature = "ui-gpui-runtime"))]
fn ensure_macos_dev_app_bundle(
    current_exe: &std::path::Path,
    app_bundle: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    let contents = app_bundle.join("Contents");
    let macos = contents.join("MacOS");
    let resources = contents.join("Resources");
    std::fs::create_dir_all(&macos).map_err(|e| format!("failed to create MacOS dir: {e}"))?;
    std::fs::create_dir_all(&resources)
        .map_err(|e| format!("failed to create Resources dir: {e}"))?;

    let identity = identity::current();
    let name = identity.display_name();
    let app_exe = macos.join(identity.executable_name());
    std::fs::copy(current_exe, &app_exe)
        .map_err(|e| format!("failed to copy executable into bundle: {e}"))?;

    let icon_png = resources.join(format!("{name}.png"));
    let icon_icns = resources.join(format!("{name}.icns"));
    let icon = identity
        .branding()
        .app_icon_png
        .unwrap_or(GITCOMET_APP_ICON_PNG);
    std::fs::write(&icon_png, icon).map_err(|e| format!("failed to write icon PNG: {e}"))?;

    let icon_output = std::process::Command::new("sips")
        .arg("-s")
        .arg("format")
        .arg("icns")
        .arg(&icon_png)
        .arg("--out")
        .arg(&icon_icns)
        .output()
        .map_err(|e| format!("failed to run sips: {e}"))?;
    if !icon_output.status.success() {
        let stderr = String::from_utf8_lossy(&icon_output.stderr)
            .trim()
            .to_string();
        let stdout = String::from_utf8_lossy(&icon_output.stdout)
            .trim()
            .to_string();
        let details = match (stdout.is_empty(), stderr.is_empty()) {
            (true, true) => String::new(),
            (false, true) => format!(": {stdout}"),
            (true, false) => format!(": {stderr}"),
            (false, false) => format!(": stdout={stdout}; stderr={stderr}"),
        };
        return Err(format!(
            "sips returned non-zero exit status while generating {}{}",
            icon_icns.display(),
            details
        ));
    }
    let _ = std::fs::remove_file(icon_png);

    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "https://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>{name}</string>
  <key>CFBundleExecutable</key>
  <string>{executable}</string>
  <key>CFBundleIdentifier</key>
  <string>{bundle_id}.dev</string>
  <key>CFBundleIconFile</key>
  <string>{name}.icns</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>{name}</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>{version}</string>
  <key>CFBundleVersion</key>
  <string>{version}</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
"#,
        name = xml_text(name),
        executable = xml_text(identity.executable_name()),
        bundle_id = identity.macos_bundle_id(),
        version = xml_text(identity.version()),
    );
    std::fs::write(contents.join("Info.plist"), plist)
        .map_err(|e| format!("failed to write Info.plist: {e}"))?;

    ad_hoc_codesign(app_bundle)?;

    Ok(app_exe)
}

#[cfg(feature = "ui-gpui-runtime")]
fn print_startup_crash_report_hint(report: &crashlog::StartupCrashReport) {
    eprintln!("{}", report.summary);
    if !report.issue_url.is_empty() {
        eprintln!(
            "Open this URL to file a prefilled crash report:\n{}",
            report.issue_url
        );
    }
    eprintln!("Crash log: {}", report.crash_log_path.display());
}

#[cfg(feature = "ui-gpui-runtime")]
fn build_backend(
    options: &gitcomet_core::services::RepositoryOptions,
    backend_override: Option<std::sync::Arc<dyn gitcomet_core::services::GitBackend>>,
) -> std::sync::Arc<dyn gitcomet_core::services::GitBackend> {
    #[cfg(feature = "gix")]
    let backend: std::sync::Arc<dyn gitcomet_core::services::GitBackend> =
        std::sync::Arc::new(gitcomet_git_gix::GixBackend);
    #[cfg(not(feature = "gix"))]
    let backend: std::sync::Arc<dyn gitcomet_core::services::GitBackend> =
        std::sync::Arc::new(gitcomet_core::services::UnavailableGitBackend);
    let backend = backend_override.unwrap_or(backend);
    if options.is_default() {
        backend
    } else {
        std::sync::Arc::new(gitcomet_core::services::ConfiguredBackend::new(
            backend,
            options.clone(),
        ))
    }
}

#[cfg(feature = "ui-gpui-runtime")]
fn build_focused_mergetool_gui_config(
    config: &cli::MergetoolConfig,
) -> Result<gitcomet_ui_gpui::FocusedMergetoolConfig, String> {
    let cwd = std::env::current_dir()
        .map_err(|error| format!("Cannot locate working directory: {error}"))?;
    build_focused_mergetool_gui_config_from(config, &cwd)
}

#[cfg(feature = "ui-gpui-runtime")]
fn build_focused_mergetool_gui_config_from(
    config: &cli::MergetoolConfig,
    cwd: &std::path::Path,
) -> Result<gitcomet_ui_gpui::FocusedMergetoolConfig, String> {
    use gitcomet_core::path_utils::{symlink_free_write_target, validated_repo_relative_path};
    use std::path::{Component, PathBuf};

    let absolute = cwd.join(&config.merged);
    let (Some(parent), Some(name)) = (absolute.parent(), absolute.file_name()) else {
        return Err(format!("Invalid merged file path: {}", absolute.display()));
    };
    let mut directory = PathBuf::new();
    let mut repo_path = None;
    for component in parent.components() {
        match component {
            Component::ParentDir if repo_path.is_none() => {
                let parent = std::fs::canonicalize(directory.join(".."))
                    .map_err(|error| format!("Cannot locate {}: {error}", directory.display()))?;
                directory = gitcomet_core::path_utils::strip_windows_verbatim_prefix(parent);
            }
            Component::ParentDir => {
                if repo_path.as_ref() == Some(&directory) || !directory.pop() {
                    return Err(format!(
                        "Merged path escapes the worktree: {}",
                        absolute.display()
                    ));
                }
            }
            Component::Normal(name) if repo_path.is_some() => {
                let relative = validated_repo_relative_path(std::path::Path::new(name))
                    .map_err(|error| error.to_string())?;
                directory = symlink_free_write_target(&directory, &relative)
                    .map_err(|error| error.to_string())?;
            }
            _ => directory.push(component),
        }
        if directory.is_absolute() && is_git_root_marker(&directory.join(".git")) {
            repo_path = Some(directory.clone());
        }
    }
    let mut loose_sides = None;
    let repo_path = match repo_path {
        Some(repo_path) => repo_path,
        None => {
            // The way to the folder can have links, which may lead into a
            // repository.
            directory = std::fs::canonicalize(&directory)
                .map_err(|error| format!("Cannot locate {}: {error}", directory.display()))?;
            find_git_root(&directory).unwrap_or_else(|| {
                loose_sides = Some(gitcomet_ui_gpui::LooseSides {
                    base: config.base.as_deref().map(|base| cwd.join(base)),
                    local: cwd.join(&config.local),
                    remote: cwd.join(&config.remote),
                });
                directory.clone()
            })
        }
    };
    if loose_sides.is_some() && cfg!(not(feature = "gix")) {
        return Err(format!(
            "Failed to locate repository root for merged path {}",
            config.merged.display()
        ));
    }

    let labels = mergetool_mode::mergetool_labels(config);
    let telling = |label: String, given: &Option<String>| match given {
        None if is_written_by_git(&label) => String::new(),
        _ => label,
    };
    gitcomet_ui_gpui::FocusedMergetoolConfig {
        repo_path,
        conflicted_file_path: directory.join(name),
        label_local: telling(labels.local, &config.label_local),
        label_remote: telling(labels.remote, &config.label_remote),
        label_base: telling(labels.base, &config.label_base),
        loose_sides,
    }
    .validated()
    .map_err(|err| format!("Invalid merged path {}: {err}", config.merged.display()))
}

/// Whether `name` is that of a file which `git mergetool` wrote one version to,
/// such as `name_LOCAL_123.txt`. The window knows the branch, which says more.
#[cfg(feature = "ui-gpui-runtime")]
fn is_written_by_git(name: &str) -> bool {
    ["_BASE_", "_LOCAL_", "_REMOTE_"].iter().any(|version| {
        name.rsplit_once(version).is_some_and(|(_, rest)| {
            let process = rest.split_once('.').map_or(rest, |(process, _)| process);
            !process.is_empty() && process.bytes().all(|byte| byte.is_ascii_digit())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitcomet_core::merge::{ConflictStyle, DEFAULT_MARKER_SIZE, DiffAlgorithm};
    #[cfg(feature = "ui-gpui-runtime")]
    use std::fs;
    use std::io::{self, Write};

    #[test]
    fn only_supervised_or_foreground_cli_launches_exec_into_the_bundle() {
        for (cli_browser, supervised, foreground, expected) in [
            (true, true, false, BundleRelaunch::Exec),
            (true, false, true, BundleRelaunch::Exec),
            (true, false, false, BundleRelaunch::Spawn),
            (false, false, true, BundleRelaunch::Spawn),
        ] {
            assert_eq!(
                bundle_relaunch(cli_browser, supervised, foreground),
                expected,
                "cli_browser={cli_browser} supervised={supervised} foreground={foreground}"
            );
        }
    }

    #[derive(Default)]
    struct RecordingWriter {
        bytes: Vec<u8>,
        flush_count: usize,
    }

    impl RecordingWriter {
        fn as_text(&self) -> &str {
            std::str::from_utf8(&self.bytes).expect("writer should contain valid utf-8 in tests")
        }
    }

    impl Write for RecordingWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.bytes.extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            self.flush_count += 1;
            Ok(())
        }
    }

    #[derive(Clone)]
    struct TestRunResult {
        stdout: String,
        stderr: String,
        exit_code: i32,
    }

    impl AppRunResult for TestRunResult {
        fn stdout(&self) -> &str {
            &self.stdout
        }

        fn stderr(&self) -> &str {
            &self.stderr
        }

        fn exit_code(&self) -> i32 {
            self.exit_code
        }
    }

    #[cfg(feature = "ui-gpui-runtime")]
    fn mergetool_config(
        repo_root: &std::path::Path,
        merged: std::path::PathBuf,
        base: Option<std::path::PathBuf>,
    ) -> cli::MergetoolConfig {
        cli::MergetoolConfig {
            merged,
            local: repo_root.join("local.txt"),
            remote: repo_root.join("remote.txt"),
            base,
            label_base: None,
            label_local: None,
            label_remote: None,
            conflict_style: ConflictStyle::Merge,
            diff_algorithm: DiffAlgorithm::Myers,
            marker_size: DEFAULT_MARKER_SIZE,
            auto: false,
            gui: true,
        }
    }

    #[cfg(feature = "ui-gpui-runtime")]
    fn create_git_root_marker(repo_root: &std::path::Path) {
        let git_dir = repo_root.join(".git");
        fs::create_dir_all(&git_dir).expect("create git dir marker");
        fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").expect("write git HEAD marker");
    }

    #[cfg(feature = "ui-gpui-runtime")]
    #[test]
    fn focused_diff_passes_the_original_patch_allocation_to_the_window() {
        let config = cli::DifftoolConfig {
            local: "left".into(),
            remote: "right".into(),
            display_path: Some("example".into()),
            label_left: Some("before".into()),
            label_right: Some("after".into()),
            gui: true,
        };
        let patch = format!(
            "old mode 100644\nnew mode 100755\n{}",
            "+next line\n".repeat(100_000)
        );
        let original = patch.as_ptr();
        let size = patch.len();
        let gui = focused_diff_config(
            config,
            difftool_mode::DifftoolRunResult {
                stdout: patch,
                stderr: String::new(),
                exit_code: exit_code::SUCCESS,
            },
        );
        assert_eq!(gui.display_path.as_deref(), Some("example"));
        assert_eq!(
            (gui.label_left.as_str(), gui.label_right.as_str()),
            ("before", "after")
        );
        let gitcomet_ui_gpui::FocusedDiffInput::Patch(patch) = gui.input else {
            panic!("mode changes need a patch")
        };
        assert_eq!(patch.len(), size);
        assert_eq!(patch.as_ptr(), original);
    }

    #[test]
    fn focused_diff_gui_launches_for_success_even_when_diff_output_is_empty() {
        let config = cli::DifftoolConfig {
            local: std::path::PathBuf::from("left.txt"),
            remote: std::path::PathBuf::from("right.txt"),
            display_path: None,
            label_left: None,
            label_right: None,
            gui: true,
        };
        let result = difftool_mode::DifftoolRunResult {
            stdout: String::new(),
            stderr: String::new(),
            exit_code: exit_code::SUCCESS,
        };

        assert!(should_launch_focused_diff_gui(&config, &result));
    }

    #[test]
    fn focused_diff_gui_does_not_launch_when_not_requested() {
        let config = cli::DifftoolConfig {
            local: std::path::PathBuf::from("left.txt"),
            remote: std::path::PathBuf::from("right.txt"),
            display_path: None,
            label_left: None,
            label_right: None,
            gui: false,
        };
        let result = difftool_mode::DifftoolRunResult {
            stdout: "diff --git".to_string(),
            stderr: String::new(),
            exit_code: exit_code::SUCCESS,
        };

        assert!(!should_launch_focused_diff_gui(&config, &result));
    }

    #[test]
    fn focused_diff_gui_does_not_launch_on_error_exit() {
        let config = cli::DifftoolConfig {
            local: std::path::PathBuf::from("left.txt"),
            remote: std::path::PathBuf::from("right.txt"),
            display_path: None,
            label_left: None,
            label_right: None,
            gui: true,
        };
        let result = difftool_mode::DifftoolRunResult {
            stdout: "diff --git".to_string(),
            stderr: "error".to_string(),
            exit_code: exit_code::ERROR,
        };

        assert!(!should_launch_focused_diff_gui(&config, &result));
    }

    #[test]
    fn configured_git_preference_is_intentionally_browser_only() {
        assert!(mode_uses_configured_git_executable_preference(
            &AppMode::Browser { path: None }
        ));
        assert!(!mode_uses_configured_git_executable_preference(
            &AppMode::Difftool(cli::DifftoolConfig {
                local: std::path::PathBuf::from("left.txt"),
                remote: std::path::PathBuf::from("right.txt"),
                display_path: None,
                label_left: None,
                label_right: None,
                gui: false,
            })
        ));
        assert!(!mode_uses_configured_git_executable_preference(
            &AppMode::Mergetool(cli::MergetoolConfig {
                merged: std::path::PathBuf::from("merged.txt"),
                local: std::path::PathBuf::from("local.txt"),
                remote: std::path::PathBuf::from("remote.txt"),
                base: Some(std::path::PathBuf::from("base.txt")),
                label_base: None,
                label_local: None,
                label_remote: None,
                conflict_style: ConflictStyle::Merge,
                diff_algorithm: DiffAlgorithm::Myers,
                marker_size: DEFAULT_MARKER_SIZE,
                auto: false,
                gui: false,
            })
        ));
        assert!(!mode_uses_configured_git_executable_preference(
            &AppMode::Setup {
                dry_run: false,
                local: false,
            }
        ));
        assert!(!mode_uses_configured_git_executable_preference(
            &AppMode::Uninstall {
                dry_run: false,
                local: false,
            }
        ));
        assert!(!mode_uses_configured_git_executable_preference(
            &AppMode::ExtractMergeFixtures(cli::ExtractMergeFixturesConfig {
                repo: std::path::PathBuf::from("/tmp/repo"),
                output_dir: std::path::PathBuf::from("/tmp/out"),
                max_merges: 10,
                max_files_per_merge: 5,
            })
        ));
    }

    #[test]
    #[cfg(feature = "ui-gpui-runtime")]
    fn build_focused_mergetool_gui_config_uses_default_labels() {
        let tmp = tempfile::tempdir().unwrap();
        let repo_root = tmp.path().join("repo");
        let merged = repo_root.join("src/conflicted.txt");
        let base = repo_root.join("base.txt");

        create_git_root_marker(&repo_root);
        fs::create_dir_all(merged.parent().unwrap()).unwrap();

        let config = mergetool_config(&repo_root, merged.clone(), Some(base));
        let gui_config = build_focused_mergetool_gui_config(&config).expect("gui config");

        assert_eq!(
            gui_config.repo_path,
            gitcomet_core::path_utils::canonicalize_or_original(repo_root)
        );
        assert_eq!(
            gui_config.conflicted_file_path,
            std::path::Path::new("src/conflicted.txt")
        );
        assert_eq!(gui_config.label_local, "local.txt");
        assert_eq!(gui_config.label_remote, "remote.txt");
        assert_eq!(gui_config.label_base, "base.txt");

        // The names that Git makes up say nothing, unless they were asked for.
        let config = cli::MergetoolConfig {
            base: Some("./src/conflicted_BASE_29744.txt".into()),
            local: "/tmp/git-mergetool-a1B2c3/conflicted_LOCAL_29744.txt".into(),
            remote: "./src/conflicted_REMOTE_29744".into(),
            label_remote: Some("conflicted_REMOTE_29744".into()),
            ..config
        };
        let gui_config = build_focused_mergetool_gui_config(&config).expect("gui config");
        assert_eq!(gui_config.label_local, "");
        assert_eq!(gui_config.label_remote, "conflicted_REMOTE_29744");
        assert_eq!(gui_config.label_base, "");
        for telling in ["mine_LOCAL_.txt", "a_LOCAL_copy.txt", "LOCAL", "12.txt"] {
            assert!(!is_written_by_git(telling), "{telling}");
        }
    }

    #[test]
    #[cfg(feature = "ui-gpui-runtime")]
    fn focused_mergetool_resolves_duplicate_conflicts_from_the_invocation_directory() {
        use std::path::Path;
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        let git = |args: &[&str], code| {
            let result = gitcomet_core::test_support::git_fixture::git_command()
                .current_dir(repo)
                .args([
                    "-c",
                    "user.name=Tester",
                    "-c",
                    "user.email=test@example.com",
                    "-c",
                    "commit.gpgSign=false",
                ])
                .args(args)
                .output()
                .unwrap();
            assert_eq!(result.status.code(), Some(code), "{args:?} {result:?}");
            result.stdout
        };
        git(&["init", "-b", "main"], 0);
        let nested = repo.join("nested");
        fs::create_dir(&nested).unwrap();
        for revision in ["base", "ours", "theirs"] {
            match revision {
                "ours" => {
                    git(&["checkout", "-b", "topic"], 0);
                }
                "theirs" => {
                    git(&["checkout", "main"], 0);
                }
                _ => {}
            }
            fs::write(repo.join("a.txt"), format!("root {revision}\n")).unwrap();
            fs::write(nested.join("a.txt"), format!("nested {revision}\n")).unwrap();
            git(&["add", "."], 0);
            git(&["commit", "-m", revision], 0);
        }
        git(&["merge", "topic"], 1);
        assert_eq!(
            git(&["diff", "--diff-filter=U", "--name-only"], 0),
            b"a.txt\nnested/a.txt\n"
        );
        for (cwd, merged) in [
            (nested.as_path(), Path::new("a.txt").to_owned()),
            (nested.as_path(), nested.join("a.txt")),
            (repo, Path::new("nested/a.txt").to_owned()),
        ] {
            let config = mergetool_config(repo, merged, None);
            let gui = build_focused_mergetool_gui_config_from(&config, cwd).unwrap();
            assert_eq!(
                gui.repo_path,
                gitcomet_core::path_utils::canonicalize_or_original(repo.to_owned())
            );
            assert_eq!(gui.conflicted_file_path, Path::new("nested/a.txt"));
        }
        let config = mergetool_config(repo, "../a.txt".into(), None);
        assert_eq!(
            build_focused_mergetool_gui_config_from(&config, &nested)
                .unwrap()
                .conflicted_file_path,
            Path::new("a.txt")
        );
        git(&["worktree", "add", "--detach", "linked", "HEAD"], 0);
        let linked = repo.join("linked");
        let config = mergetool_config(&linked, "a.txt".into(), None);
        let gui = build_focused_mergetool_gui_config_from(&config, &linked.join("nested")).unwrap();
        assert_eq!(
            gui.repo_path,
            gitcomet_core::path_utils::canonicalize_or_original(linked)
        );
        assert_eq!(gui.conflicted_file_path, Path::new("nested/a.txt"));
    }

    #[test]
    #[cfg(feature = "ui-gpui-runtime")]
    fn focused_mergetool_accepts_a_sibling_repository_from_outside_a_worktree() {
        let tmp = tempfile::tempdir().unwrap();
        let caller = tmp.path().join("caller");
        let repo = tmp.path().join("repo");
        fs::create_dir(&caller).unwrap();
        create_git_root_marker(&repo);
        fs::write(repo.join("a.txt"), "conflict").unwrap();
        let relative = std::path::Path::new("../repo/a.txt");
        for merged in [relative.to_owned(), caller.join(relative)] {
            let config = mergetool_config(&repo, merged, None);
            let gui = build_focused_mergetool_gui_config_from(&config, &caller).unwrap();
            assert_eq!(
                gui.repo_path,
                gitcomet_core::path_utils::canonicalize_or_original(repo.clone())
            );
            assert_eq!(gui.conflicted_file_path, std::path::Path::new("a.txt"));
        }
    }

    #[test]
    #[cfg(all(feature = "ui-gpui-runtime", unix))]
    fn focused_mergetool_resolves_the_callers_parent_before_finding_the_worktree() {
        let tmp = tempfile::tempdir().unwrap();
        let caller = tmp.path().join("real/caller");
        fs::create_dir_all(&caller).unwrap();
        std::os::unix::fs::symlink(&caller, tmp.path().join("alias")).unwrap();
        let repo = tmp.path().join("real/repo");
        create_git_root_marker(&repo);
        create_git_root_marker(&tmp.path().join("repo"));
        let config = mergetool_config(&repo, "alias/../repo/a.txt".into(), None);
        let gui = build_focused_mergetool_gui_config_from(&config, tmp.path()).unwrap();
        assert_eq!(
            gui.repo_path,
            gitcomet_core::path_utils::canonicalize_or_original(repo)
        );
    }

    #[test]
    #[cfg(feature = "ui-gpui-runtime")]
    fn focused_mergetool_allows_missing_parents_in_a_linked_worktree() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(
            tmp.path().join(".git"),
            "gitdir: ../main/.git/worktrees/topic\n",
        )
        .unwrap();
        let config = mergetool_config(tmp.path(), "new/sub/merged".into(), None);
        let gui = build_focused_mergetool_gui_config_from(&config, tmp.path()).unwrap();
        assert_eq!(
            gui.conflicted_file_path,
            std::path::Path::new("new/sub/merged")
        );
        assert!(!tmp.path().join("new").exists());
    }

    #[test]
    #[cfg(feature = "ui-gpui-runtime")]
    fn focused_mergetool_refuses_metadata_and_escape_paths() {
        let tmp = tempfile::tempdir().unwrap();
        create_git_root_marker(tmp.path());
        create_git_root_marker(&tmp.path().join(".git/inner"));
        for path in [
            ".git/inner/a.txt",
            ".git/config",
            ".GIT/new",
            "../escaped",
            "nested/../../escaped",
        ] {
            let config = mergetool_config(tmp.path(), path.into(), None);
            assert!(
                build_focused_mergetool_gui_config_from(&config, tmp.path()).is_err(),
                "{path}"
            );
        }
    }

    #[test]
    #[cfg(all(feature = "ui-gpui-runtime", unix))]
    fn focused_mergetool_refuses_symlinks_even_when_the_target_is_in_a_repo() {
        let tmp = tempfile::tempdir().unwrap();
        create_git_root_marker(tmp.path());
        fs::write(tmp.path().join("real"), "untouched").unwrap();
        std::os::unix::fs::symlink("real", tmp.path().join("merged")).unwrap();
        std::os::unix::fs::symlink(".", tmp.path().join("link")).unwrap();
        let outside = tempfile::tempdir().unwrap();
        create_git_root_marker(&outside.path().join("inner"));
        std::os::unix::fs::symlink(outside.path(), tmp.path().join("other")).unwrap();
        for path in ["other/inner/a.txt", "merged", "link/real"] {
            let config = mergetool_config(tmp.path(), path.into(), None);
            assert!(
                build_focused_mergetool_gui_config_from(&config, tmp.path()).is_err(),
                "{path}"
            );
        }
        assert_eq!(fs::read(tmp.path().join("real")).unwrap(), b"untouched");
    }

    /// What `--gui --auto` ends with for a merge into `merged` that leaves no
    /// choice, so that no window opens.
    #[cfg(feature = "ui-gpui-runtime")]
    fn merge_without_a_window(merged: std::path::PathBuf) -> i32 {
        let versions = tempfile::tempdir().unwrap();
        for (name, text) in [
            ("base.txt", "one\n"),
            ("local.txt", "one\ntwo\n"),
            ("remote.txt", "one\n"),
        ] {
            fs::write(versions.path().join(name), text).unwrap();
        }
        let base = versions.path().join("base.txt");
        let mut config = mergetool_config(versions.path(), merged, Some(base));
        config.auto = true;
        run_mergetool_gui(&config, MergeWindow::Own, |_| panic!("no window opens"))
    }

    #[test]
    #[cfg(feature = "ui-gpui-runtime")]
    fn an_automatic_merge_writes_only_where_the_window_would() {
        let tmp = tempfile::tempdir().unwrap();
        create_git_root_marker(tmp.path());
        fs::create_dir(tmp.path().join("nested")).unwrap();
        for path in [
            ".git/config",
            "nested/../../escaped",
            "nested/../.git/config",
        ] {
            let merged = tmp.path().join(path);
            let before = fs::read(&merged).ok();
            assert_eq!(merge_without_a_window(merged.clone()), exit_code::ERROR);
            assert_eq!(fs::read(&merged).ok(), before, "{path}");
        }
        for path in ["nested/there.txt", "nested/new.txt"] {
            let merged = tmp.path().join(path);
            if path.contains("there") {
                fs::write(&merged, "conflict").unwrap();
            }
            assert_eq!(merge_without_a_window(merged.clone()), exit_code::SUCCESS);
            assert_eq!(fs::read(&merged).unwrap(), b"one\ntwo\n", "{path}");
        }
    }

    #[test]
    #[cfg(all(feature = "ui-gpui-runtime", unix))]
    fn an_automatic_merge_does_not_write_through_a_link() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        create_git_root_marker(tmp.path());
        fs::write(outside.path().join("a.txt"), "untouched").unwrap();
        let file = outside.path().join("a.txt");
        std::os::unix::fs::symlink(outside.path(), tmp.path().join("folder")).unwrap();
        std::os::unix::fs::symlink(&file, tmp.path().join("file")).unwrap();
        for path in ["folder/a.txt", "file", "folder/new.txt"] {
            let code = merge_without_a_window(tmp.path().join(path));
            assert_eq!(code, exit_code::ERROR, "{path}");
        }
        assert_eq!(fs::read(&file).unwrap(), b"untouched");
        assert!(!outside.path().join("new.txt").exists());
    }

    #[test]
    #[cfg(feature = "ui-gpui-runtime")]
    fn build_focused_mergetool_gui_config_uses_empty_tree_without_base() {
        let tmp = tempfile::tempdir().unwrap();
        let repo_root = tmp.path().join("repo");
        let merged = repo_root.join("src/conflicted.txt");

        create_git_root_marker(&repo_root);
        fs::create_dir_all(merged.parent().unwrap()).unwrap();

        let config = mergetool_config(&repo_root, merged, None);
        let gui_config = build_focused_mergetool_gui_config(&config).expect("gui config");

        assert_eq!(gui_config.label_base, "empty tree");
    }

    #[test]
    #[cfg(all(feature = "ui-gpui-runtime", feature = "gix"))]
    fn focused_mergetool_knows_the_versions_of_a_file_in_no_repository() {
        use std::path::Path;
        let tmp = tempfile::tempdir().unwrap();
        let folder = gitcomet_core::path_utils::canonicalize_or_original(tmp.path().join("."));
        let mut config = mergetool_config(Path::new(""), "merged.txt".into(), None);
        for base in [None, Some("base.txt")] {
            config.base = base.map(Into::into);
            let gui = build_focused_mergetool_gui_config_from(&config, &folder).unwrap();
            assert_eq!(gui.repo_path, folder);
            assert_eq!(gui.conflicted_file_path, Path::new("merged.txt"));
            assert_eq!(gui.label_local, "local.txt");
            let sides = gui.loose_sides.expect("Git has none of them");
            assert_eq!(sides.base, base.map(|base| folder.join(base)));
            assert_eq!(sides.local, folder.join("local.txt"));
            assert_eq!(sides.remote, folder.join("remote.txt"));
        }

        config.merged = "missing/merged.txt".into();
        let error = build_focused_mergetool_gui_config_from(&config, &folder).unwrap_err();
        assert!(error.contains("missing"), "{error}");
    }

    /// The temporary folder of macOS is behind a link, and so are some home
    /// folders.
    #[test]
    #[cfg(all(feature = "ui-gpui-runtime", feature = "gix", unix))]
    fn focused_mergetool_follows_links_on_the_way_to_a_folder() {
        use std::path::Path;
        let tmp = tempfile::tempdir().unwrap();
        let root = gitcomet_core::path_utils::canonicalize_or_original(tmp.path().join("."));
        fs::create_dir(root.join("loose")).unwrap();
        create_git_root_marker(&root.join("repo"));
        fs::create_dir(root.join("repo/nested")).unwrap();
        for (link, target) in [("first", "loose"), ("second", "repo/nested")] {
            std::os::unix::fs::symlink(root.join(target), root.join(link)).unwrap();
        }
        let ask = |merged: &str| {
            let config = mergetool_config(&root, merged.into(), None);
            build_focused_mergetool_gui_config_from(&config, &root)
        };
        let loose = ask("first/a.txt").unwrap();
        assert_eq!(loose.repo_path, root.join("loose"));
        assert_eq!(loose.conflicted_file_path, Path::new("a.txt"));
        assert!(loose.loose_sides.is_some());

        let in_repository = ask("second/a.txt").unwrap();
        assert_eq!(in_repository.repo_path, root.join("repo"));
        assert_eq!(
            in_repository.conflicted_file_path,
            Path::new("nested/a.txt")
        );
        assert_eq!(in_repository.loose_sides, None);

        // The file itself is not followed, because saving would replace it.
        std::os::unix::fs::symlink("b.txt", root.join("loose/a.txt")).unwrap();
        assert!(ask("loose/a.txt").is_err());
    }

    #[test]
    #[cfg(all(feature = "ui-gpui-runtime", not(feature = "gix")))]
    fn focused_mergetool_needs_a_repository_in_a_build_without_a_backend() {
        let tmp = tempfile::tempdir().unwrap();
        let config = mergetool_config(tmp.path(), "merged.txt".into(), None);
        let error = build_focused_mergetool_gui_config_from(&config, tmp.path()).unwrap_err();
        assert!(error.contains("Failed to locate repository root"));
        assert!(error.contains("merged.txt"));
    }

    #[test]
    #[cfg(feature = "ui-gpui-runtime")]
    fn detects_macos_app_bundle_executable_paths() {
        assert!(is_macos_app_bundle_executable(std::path::Path::new(
            "/tmp/GitComet.app/Contents/MacOS/gitcomet"
        )));
        assert!(!is_macos_app_bundle_executable(std::path::Path::new(
            "/opt/homebrew/bin/gitcomet"
        )));
    }

    #[test]
    #[cfg(all(feature = "ui-gpui-runtime", unix))]
    fn canonicalized_symlink_resolves_to_macos_app_bundle_executable() {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir().unwrap();
        let app_exe = temp.path().join("GitComet.app/Contents/MacOS/gitcomet");
        fs::create_dir_all(app_exe.parent().unwrap()).unwrap();
        fs::write(&app_exe, b"#!/bin/sh\n").unwrap();

        let bin_dir = temp.path().join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let symlink_path = bin_dir.join("gitcomet");
        symlink(&app_exe, &symlink_path).unwrap();

        assert!(!is_macos_app_bundle_executable(&symlink_path));

        let resolved = resolve_executable_path_for_bundle_detection(&symlink_path);
        let expected = app_exe.canonicalize().unwrap();
        assert_eq!(resolved, expected);
        assert!(is_macos_app_bundle_executable(&resolved));
    }

    #[test]
    #[cfg(all(feature = "ui-gpui-runtime", target_os = "macos"))]
    fn macos_user_app_bundle_path_uses_home_directory_when_available() {
        let home = std::path::Path::new("/Users/example");
        let bundle = macos_user_app_bundle_path_with_home(Some(home));
        assert_eq!(
            bundle,
            std::path::PathBuf::from(
                "/Users/example/Library/Application Support/GitComet/GitComet.app"
            )
        );
    }

    #[test]
    #[cfg(all(feature = "ui-gpui-runtime", target_os = "macos"))]
    fn candidate_macos_app_bundle_paths_include_executable_dir_and_fallback() {
        let exe = std::path::Path::new("/opt/homebrew/bin/gitcomet");
        let candidates = candidate_macos_app_bundle_paths(exe);

        assert_eq!(
            candidates.first(),
            Some(&std::path::PathBuf::from("/opt/homebrew/bin/GitComet.app"))
        );
        assert_eq!(candidates.last(), Some(&macos_user_app_bundle_path()));
    }

    #[test]
    #[cfg(all(feature = "ui-gpui-runtime", target_os = "macos"))]
    fn ensure_macos_dev_app_bundle_replaces_stale_signature_artifacts() {
        let temp = tempfile::tempdir().unwrap();
        let app_bundle = temp.path().join("GitComet.app");
        let stale_signature = app_bundle.join("Contents/_CodeSignature/CodeResources");

        fs::create_dir_all(stale_signature.parent().unwrap()).unwrap();
        fs::write(&stale_signature, b"stale-signature").unwrap();

        let current_exe = std::env::current_exe().expect("current test executable path");
        let app_exe =
            ensure_macos_dev_app_bundle(&current_exe, &app_bundle).expect("prepare app bundle");

        assert_eq!(
            app_exe,
            app_bundle.join(std::path::Path::new("Contents/MacOS/gitcomet"))
        );

        let status = std::process::Command::new("codesign")
            .arg("--verify")
            .arg("--strict")
            .arg("--verbose=2")
            .arg(&app_bundle)
            .status()
            .expect("run codesign verification");
        assert!(
            status.success(),
            "expected rebuilt app bundle to pass codesign verification"
        );
    }

    #[test]
    fn emit_result_writes_stdout_stderr_and_flushes() {
        let result = Ok(TestRunResult {
            stdout: "out".to_string(),
            stderr: "err".to_string(),
            exit_code: 7,
        });
        let mut stdout = RecordingWriter::default();
        let mut stderr = RecordingWriter::default();

        let code = emit_result(result, &mut stdout, &mut stderr);

        assert_eq!(code, 7);
        assert_eq!(stdout.as_text(), "out");
        assert_eq!(stderr.as_text(), "err");
        assert_eq!(stdout.flush_count, 1);
        assert_eq!(stderr.flush_count, 1);
    }

    #[test]
    fn emit_result_writes_error_message_to_stderr() {
        let mut stdout = RecordingWriter::default();
        let mut stderr = RecordingWriter::default();

        let code =
            emit_result::<TestRunResult, _, _>(Err("boom".to_string()), &mut stdout, &mut stderr);

        assert_eq!(code, exit_code::ERROR);
        assert_eq!(stdout.as_text(), "");
        assert_eq!(stderr.as_text(), "boom\n");
        assert_eq!(stdout.flush_count, 0);
        assert_eq!(stderr.flush_count, 0);
    }
}
