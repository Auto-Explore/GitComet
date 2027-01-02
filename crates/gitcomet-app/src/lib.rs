//! Process launch for GitComet and applications built on its crates.
//!
//! [`AppLaunch`] installs the product identity, then crash logging, parses the
//! command line, runs the caller's preparation hook, and runs the selected
//! mode: the repository browser, the focused difftool or mergetool, or Git
//! tool setup. The executable keeps only its allocator, platform resources,
//! and `main`.
//!
//! [`AppLaunch::run_cli`] is the executable entry: before any GUI work a
//! browser launch forwards to a running instance. From a terminal, release
//! builds start a detached copy and wait for its first window. A merge goes
//! to the merge window of its repository, or to that of all files that are in
//! none. Release builds start these as a detached copy as well.
//! [`AppLaunch::run`] and [`AppLaunch::run_with_args`] are library entries
//! that never detach.

#[cfg(feature = "ui-gpui-runtime")]
mod browser_instance;
pub mod cli;
#[cfg(feature = "ui-gpui-runtime")]
mod crashlog;

// Only the windowed modes open repositories, so a headless build with `gix`
// links the backend without using it.
#[cfg(all(feature = "gix", not(feature = "ui-gpui-runtime")))]
use gitcomet_git_gix as _;

mod difftool_mode;
mod extract_fixtures_mode;
mod git_root;
mod launch;
#[cfg(any(
    all(target_os = "linux", feature = "ui-gpui-runtime"),
    all(test, feature = "ui-gpui-runtime")
))]
mod linux_wayland_fallback;
#[cfg(feature = "ui-gpui-runtime")]
mod local_broker;
#[cfg(feature = "ui-gpui-runtime")]
mod loose_merges;
#[cfg(any(target_os = "macos", all(test, unix)))]
mod macos_launch_path;
#[cfg(feature = "ui-gpui-runtime")]
mod merge_window;
mod mergetool_mode;
#[cfg(all(unix, feature = "ui-gpui-runtime"))]
mod process_launch;
#[cfg(feature = "ui-gpui-runtime")]
mod process_liveness;
mod setup_mode;

pub use cli::{AppMode, CliOutcome, exit_code};
pub use gitcomet_core::identity::ProductIdentity;
/// The extension API this launch accepts, re-exported so a product names
/// one revision of it.
#[cfg(feature = "ui-gpui-runtime")]
pub use gitcomet_extension_api as extension_api;

pub(crate) use gitcomet_core::hex::encode as hex_encode;

use std::ffi::OsString;
use std::io::Write;

type PrepareHook = Box<dyn FnOnce(&AppMode) -> Result<(), String>>;
type ReadyCallback = Box<dyn FnOnce() -> Result<(), String>>;

#[derive(Clone, Copy)]
enum LaunchEntry {
    Library,
    Cli,
    Executable,
}

/// The compiled-in extensions, in registration order.
#[cfg(feature = "ui-gpui-runtime")]
pub(crate) type Extensions = Vec<Box<dyn gitcomet_extension_api::Extension>>;
#[cfg(not(feature = "ui-gpui-runtime"))]
pub(crate) type Extensions = ();

/// Everything a product decides about its process launch.
pub struct AppLaunch {
    identity: ProductIdentity,
    about: String,
    on_prepare: Option<PrepareHook>,
    extensions: Extensions,
    repository_options: gitcomet_core::services::RepositoryOptions,
    repository_options_customized: bool,
    backend: Option<std::sync::Arc<dyn gitcomet_core::services::GitBackend>>,
}

impl AppLaunch {
    pub fn new(identity: ProductIdentity) -> Self {
        let repository_options =
            gitcomet_core::services::RepositoryOptions::for_identity(&identity);
        Self {
            identity,
            about: cli::DEFAULT_ABOUT.to_string(),
            on_prepare: None,
            extensions: Extensions::default(),
            repository_options,
            repository_options_customized: false,
            backend: None,
        }
    }

    /// GitComet's own launch.
    pub fn gitcomet() -> Self {
        Self::new(ProductIdentity::gitcomet())
    }

    /// Installs a product's identity before logging and any path resolution.
    pub fn identity(mut self, identity: ProductIdentity) -> Self {
        if !self.repository_options_customized {
            self.repository_options =
                gitcomet_core::services::RepositoryOptions::for_identity(&identity);
        }
        self.identity = identity;
        self
    }

    /// The one-line description in `--help`.
    pub fn about(mut self, about: impl Into<String>) -> Self {
        self.about = about.into();
        self
    }

    /// Runs after the command line parsed into a mode and before the mode
    /// runs; `--help` and `--version` skip it. An error is printed and the
    /// process exits with [`exit_code::ERROR`].
    pub fn on_prepare(
        mut self,
        prepare: impl FnOnce(&AppMode) -> Result<(), String> + 'static,
    ) -> Self {
        self.on_prepare = Some(Box::new(prepare));
        self
    }

    /// Compiles in `extension`. Extensions register in the order added; the
    /// set is validated once the command line has parsed, before any window
    /// opens, and a registration error exits with [`exit_code::ERROR`].
    #[cfg(feature = "ui-gpui-runtime")]
    pub fn extension(mut self, extension: impl gitcomet_extension_api::Extension) -> Self {
        self.extensions.push(Box::new(extension));
        self
    }

    /// Options every repository opens with, such as refs History leaves out.
    /// Defaults to the product identity's hidden ref prefixes.
    pub fn repository_options(
        mut self,
        options: gitcomet_core::services::RepositoryOptions,
    ) -> Self {
        self.repository_options_customized = true;
        self.repository_options = options;
        self
    }

    /// Uses this backend for repository operations in every UI window.
    /// Repository options apply to custom backends just as to the default.
    pub fn backend(
        mut self,
        backend: std::sync::Arc<dyn gitcomet_core::services::GitBackend>,
    ) -> Self {
        self.backend = Some(backend);
        self
    }

    /// Runs with the process arguments and returns the exit code.
    ///
    /// On macOS, a launch from Finder or the Dock, which gets launchd's bare
    /// system `PATH`, first restarts itself in place with the Homebrew,
    /// MacPorts and `/etc/paths` directories on `PATH`, so that the helpers
    /// Git config names, such as `git-lfs`, are found.
    pub fn run(self) -> i32 {
        let args: Vec<OsString> = std::env::args_os().collect();
        #[cfg(target_os = "macos")]
        macos_launch_path::restart_with_package_manager_path(&args);
        self.run_with_args(args)
    }

    /// Runs with `args` (including the program name) and returns the exit code.
    pub fn run_with_args(self, args: Vec<OsString>) -> i32 {
        self.run_args(args, LaunchEntry::Library)
    }

    /// Runs as the product executable with the process arguments: forwards
    /// to a running browser, detaches release builds from an interactive terminal
    /// unless `--foreground`/`GITCOMET_FOREGROUND=1`, then runs like [`Self::run`].
    /// Debug builds stay attached by default; `GITCOMET_FOREGROUND=0` opts in
    /// to detachment in either build.
    pub fn run_cli(self) -> i32 {
        self.run_args(std::env::args_os().collect(), LaunchEntry::Cli)
    }

    pub fn run_cli_and_exit(self) -> ! {
        let launch = || self.run_args(std::env::args_os().collect(), LaunchEntry::Executable);
        #[cfg(feature = "ui-gpui-runtime")]
        let code = exit_on_panic(launch);
        #[cfg(not(feature = "ui-gpui-runtime"))]
        let code = launch();
        std::process::exit(code)
    }

    fn run_args(self, args: Vec<OsString>, entry: LaunchEntry) -> i32 {
        gitcomet_core::startup_trace::mark("app_entry");
        let Self {
            identity,
            about,
            on_prepare,
            extensions,
            repository_options,
            backend,
            repository_options_customized: _,
        } = self;
        if let Err(message) = install_identity(identity) {
            eprintln!("{message}");
            return exit_code::ERROR;
        }

        if let Err(error) =
            gitcomet_core::platform::resource_limits::ensure_file_descriptor_headroom()
        {
            eprintln!("Could not raise the process file descriptor limit: {error}");
        }

        #[cfg(feature = "ui-gpui-runtime")]
        let (args, merge_window) = merge_window::MergeWindow::from_args(
            args,
            matches!(entry, LaunchEntry::Library) || merge_window::stays_in_process(),
        );
        let parsed = {
            let _stage = gitcomet_core::startup_trace::span("parse_cli");
            cli::parse_launch(args.clone(), &about)
        };
        let mut on_ready: Option<ReadyCallback> = None;
        let mut bundle_relaunch = launch::BundleRelaunch::Spawn;
        let mut browser_probed = false;
        let parsed = match parsed {
            Ok(parsed) => {
                let is_cli_browser = matches!(entry, LaunchEntry::Cli | LaunchEntry::Executable)
                    && matches!(parsed.outcome, CliOutcome::Run(AppMode::Browser { .. }));
                if parsed.startup_socket.is_some()
                    && (!is_cli_browser || !cfg!(all(unix, feature = "ui-gpui-runtime")))
                {
                    eprintln!(
                        "A startup acknowledgement is only valid for a Unix browser CLI launch."
                    );
                    return exit_code::ERROR;
                }
                let foreground = if is_cli_browser {
                    match cli::foreground_requested(
                        parsed.foreground,
                        std::env::var_os("GITCOMET_FOREGROUND"),
                    ) {
                        Ok(foreground) => foreground,
                        Err(message) => {
                            eprintln!("{message}");
                            return exit_code::ERROR;
                        }
                    }
                } else {
                    true
                };
                #[cfg(all(unix, feature = "ui-gpui-runtime"))]
                if let Some(endpoint) = parsed.startup_socket {
                    on_ready = Some(Box::new(move || process_launch::notify_ready(&endpoint)));
                }
                #[cfg(feature = "ui-gpui-runtime")]
                if is_cli_browser
                    && let CliOutcome::Run(AppMode::Browser { path }) = &parsed.outcome
                {
                    match browser_instance::forward_if_running(|| {
                        launch::browser_request(path.clone())
                    }) {
                        Ok(true) => return launch::finish_browser_forward(on_ready.take()),
                        Ok(false) => {}
                        Err(error) => {
                            eprintln!("Could not forward the browser request: {error}");
                            return exit_code::ERROR;
                        }
                    }
                }
                #[cfg(all(unix, feature = "ui-gpui-runtime"))]
                if is_cli_browser && on_ready.is_none() && !foreground {
                    use std::io::IsTerminal as _;
                    if std::io::stdin().is_terminal() {
                        match process_launch::launch(&args) {
                            Ok(code) => return code,
                            Err(process_launch::LaunchError::Setup(error)) => eprintln!(
                                "Could not detach from the terminal ({error}); \
                                 running in the foreground."
                            ),
                            Err(process_launch::LaunchError::Startup(error)) => {
                                eprintln!("Failed to start the browser: {error}");
                                return exit_code::ERROR;
                            }
                        }
                    }
                }
                bundle_relaunch =
                    launch::bundle_relaunch(is_cli_browser, on_ready.is_some(), foreground);
                // A CLI browser launch that got here found no browser above.
                browser_probed = is_cli_browser;
                Ok(parsed.outcome)
            }
            Err(message) => Err(message),
        };
        #[cfg(feature = "ui-gpui-runtime")]
        if let Ok(CliOutcome::Run(_)) = &parsed {
            let _stage = gitcomet_core::startup_trace::span("crashlog_install");
            crashlog::install();
        }
        dispatch(parsed, on_prepare, move |mode| {
            launch::run_mode(
                mode,
                extensions,
                repository_options,
                backend,
                launch::LaunchOptions {
                    on_ready: on_ready.take(),
                    bundle: bundle_relaunch,
                    browser_probed,
                    #[cfg(feature = "ui-gpui-runtime")]
                    merge_window,
                    executable: matches!(entry, LaunchEntry::Executable),
                },
            )
        })
    }
}

/// The process builder used by product binaries. Identity is installed only
/// when running, before crash logging, argument handling, or path resolution.
///
/// ```no_run
/// fn main() -> ! { gitcomet_app::App::new().run() }
/// ```
pub struct App(AppLaunch);

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}
impl App {
    pub fn new() -> Self {
        Self(AppLaunch::gitcomet())
    }
    pub fn identity(self, identity: ProductIdentity) -> Self {
        Self(self.0.identity(identity))
    }
    pub fn on_prepare(
        self,
        prepare: impl FnOnce(&AppMode) -> Result<(), String> + 'static,
    ) -> Self {
        Self(self.0.on_prepare(prepare))
    }
    pub fn backend(self, backend: std::sync::Arc<dyn gitcomet_core::services::GitBackend>) -> Self {
        Self(self.0.backend(backend))
    }
    pub fn repository_options(self, options: gitcomet_core::services::RepositoryOptions) -> Self {
        Self(self.0.repository_options(options))
    }
    pub fn about(self, about: impl Into<String>) -> Self {
        Self(self.0.about(about))
    }
    #[cfg(feature = "ui-gpui-runtime")]
    pub fn extension(self, extension: impl gitcomet_extension_api::Extension) -> Self {
        Self(self.0.extension(extension))
    }
    pub fn run(self) -> ! {
        self.0.run_cli_and_exit()
    }
}

#[cfg(feature = "ui-gpui-runtime")]
fn exit_on_panic(launch: impl FnOnce() -> i32) -> i32 {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(launch)) {
        Ok(code) => code,
        Err(payload) => {
            crashlog::confirm_panic("Application entry point", payload.as_ref());
            std::mem::forget(payload);
            101
        }
    }
}

/// Prints help or version, or prepares and runs the parsed mode.
fn dispatch(
    parsed: Result<CliOutcome, String>,
    on_prepare: Option<PrepareHook>,
    run_mode: impl FnOnce(AppMode) -> i32,
) -> i32 {
    let mode = match parsed {
        Ok(CliOutcome::Run(mode)) => mode,
        Ok(CliOutcome::Inform(info)) => {
            let _ = info.print();
            let _ = std::io::stdout().flush();
            return info.exit_code();
        }
        Err(message) => {
            eprintln!("{message}");
            return exit_code::ERROR;
        }
    };
    if let Some(prepare) = on_prepare
        && let Err(message) = prepare(&mode)
    {
        eprintln!("{message}");
        return exit_code::ERROR;
    }
    run_mode(mode)
}

/// Installs `identity` unless the same identity is already in place.
fn install_identity(identity: ProductIdentity) -> Result<(), String> {
    match gitcomet_core::identity::install(identity) {
        Ok(()) => Ok(()),
        Err(identity) if gitcomet_core::identity::current() == &*identity => Ok(()),
        Err(identity) => Err(format!(
            "Cannot launch {}: the process identity was resolved before launch as {}.",
            identity.display_name(),
            gitcomet_core::identity::current().display_name()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    fn parse(args: &[&str]) -> Result<CliOutcome, String> {
        cli::parse_cli(
            args.iter().map(OsString::from).collect(),
            cli::DEFAULT_ABOUT,
        )
    }

    #[test]
    fn product_builder_uses_identity_defaults_and_preserves_explicit_repository_options() {
        use gitcomet_core::services::{HistoryRefFilter, RepositoryOptions};
        const IDENTITY: ProductIdentity =
            ProductIdentity::new("Example", "example", "com.example.app")
                .with_hidden_ref_prefixes(&["refs/example/"]);
        let default = App::new().identity(IDENTITY.clone());
        assert!(
            default
                .0
                .repository_options
                .history_ref_filter
                .excludes("refs/example/1")
        );
        assert!(
            !default
                .0
                .repository_options
                .history_ref_filter
                .excludes("refs/pull/1")
        );
        let explicit = RepositoryOptions::default()
            .with_history_ref_filter(HistoryRefFilter::excluding(["refs/custom/"]));
        let customized = App::new()
            .repository_options(explicit.clone())
            .identity(IDENTITY);
        assert_eq!(customized.0.repository_options, explicit);
    }

    #[test]
    fn help_and_version_print_without_preparing_or_running() {
        // Clap writes straight to stdout, bypassing libtest's per-test capture.
        if !gitcomet_core::test_support::child_test::in_child(
            "GITCOMET_TEST_HELP_AND_VERSION",
            module_path!(),
            "help_and_version_print_without_preparing_or_running",
            |_| {},
        ) {
            return;
        }
        for flag in ["--help", "--version"] {
            let outcome = parse(&["gitcomet", flag]).unwrap();
            let CliOutcome::Inform(info) = &outcome else {
                panic!("{flag} must be informational");
            };
            assert!(info.text().contains("gitcomet"), "{}", info.text());
            let code = dispatch(
                Ok(outcome),
                Some(Box::new(move |_: &AppMode| {
                    panic!("{flag} must bypass on_prepare")
                })),
                move |_| panic!("{flag} must not run a mode"),
            );
            assert_eq!(code, exit_code::SUCCESS);
        }
    }

    #[test]
    fn a_failed_preparation_reports_an_error_and_skips_the_mode() {
        let prepared = Rc::new(Cell::new(false));
        let seen = Rc::clone(&prepared);
        let code = dispatch(
            parse(&["gitcomet", "setup", "--dry-run"]),
            Some(Box::new(move |mode: &AppMode| {
                seen.set(matches!(mode, AppMode::Setup { dry_run: true, .. }));
                Err("extension registration failed".to_string())
            })),
            |_| panic!("the mode must not run after a failed preparation"),
        );
        assert!(prepared.get(), "on_prepare must see the parsed mode");
        assert_eq!(code, exit_code::ERROR);
    }

    #[test]
    fn a_successful_preparation_runs_the_mode_and_returns_its_code() {
        let code = dispatch(
            parse(&["gitcomet", "setup", "--dry-run"]),
            Some(Box::new(|_: &AppMode| Ok(()))),
            |mode| {
                assert!(matches!(mode, AppMode::Setup { dry_run: true, .. }));
                7
            },
        );
        assert_eq!(code, 7);
    }

    #[test]
    fn a_parse_error_exits_with_the_error_code_before_preparing() {
        let code = dispatch(
            parse(&["gitcomet", "--no-such-flag"]),
            Some(Box::new(|_: &AppMode| {
                panic!("a parse error must not prepare")
            })),
            |_| panic!("a parse error must not run a mode"),
        );
        assert_eq!(code, exit_code::ERROR);
    }
}
