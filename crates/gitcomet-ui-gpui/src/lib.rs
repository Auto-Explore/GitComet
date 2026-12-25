// `clippy.toml` bans disk and process calls; tests and benchmark fixtures are exempt.
#![cfg_attr(any(test, feature = "benchmarks"), allow(clippy::disallowed_methods))]

mod app;
mod browser_requests;
pub use browser_requests::{
    BrowserRequestClosed, BrowserRequestReceiver, BrowserRequestSender, browser_request_channel,
};
// Foundations live in the UI kit; these keep the host's `crate::` paths.
pub(crate) use gitcomet_ui_kit as kit;
pub(crate) use gitcomet_ui_kit::{
    appearance, bundled_fonts, clipboard, font_preferences, linux_gui_env, press_gesture,
    text_runs, text_selection, text_selection_owner, theme, ui_probe, ui_runtime, ui_scale,
    window_focus,
};
mod assets;
mod environment;
mod external_editor;
mod git_tools;
pub use git_tools::{GitToolSetup, GitToolUse};
pub mod http;
mod launch_guard;
mod menu_labels;
mod merge_requests;
pub use merge_requests::{
    CallerGone, CallerPresence, MergeCaller, MergeOutcome, MergeRequest, MergeRequestReceiver,
    MergeRequestSender, caller_presence, merge_request_channel,
};
#[doc(hidden)]
pub mod perf_alloc;
#[doc(hidden)]
pub mod perf_ram_guard;
mod preference_writer;
#[cfg(test)]
mod render_guards;
mod session_ui;
mod session_writes;
mod startup_probe;
mod view;
#[cfg(test)]
mod window_focus_tests;
#[cfg(any(target_os = "windows", test))]
mod windows_renderer;
mod workspaces;

#[cfg(feature = "component-gallery")]
pub use app::gallery;
pub use app::{
    BrowserOpenRequest, BrowserOpenTarget, FocusedMergetoolConfig, LooseSides, UiLaunch,
    UiRunOutcome, run_focused_mergetool,
};
pub use app::{FocusedDiffConfig, FocusedDiffInput, run_focused_diff};
pub use assets::{BRAND_ASSETS, GitCometAssets};
pub use launch_guard::UiLaunchError;
pub use view::StartupCrashReport;

#[cfg(feature = "benchmarks")]
#[doc(hidden)]
pub mod benchmarks {
    pub use crate::view::ImageInspectionFixture;
    pub use crate::view::MermaidPreviewFixture;
    pub use crate::view::rows::benchmarks::*;

    /// Benchmarks measure the live app: background work, timers, and
    /// animations run as they do after a real launch.
    pub fn install_live_runtime() {
        crate::ui_runtime::install(crate::ui_runtime::UiRuntime::live());
    }
}

#[cfg(test)]
mod smoke_tests;
#[cfg(test)]
mod test_support;
pub use gitcomet_ui_kit::gpui::set_native_panic_observer;
