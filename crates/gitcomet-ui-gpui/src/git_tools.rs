//! Whether `git mergetool` and `git difftool` open this program, and changing
//! that from the settings.

use gpui::App;
use std::sync::Arc;

/// Which of Git's two tool commands open this program.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GitToolUse {
    pub merge: bool,
    pub diff: bool,
}

/// What the program's `setup` and `uninstall` commands do, for the buttons in
/// the settings. Every call runs Git, so none is made on the UI thread.
pub trait GitToolSetup: Send + Sync + 'static {
    fn current(&self) -> Result<GitToolUse, String>;
    fn set_up(&self) -> Result<(), String>;
    fn remove(&self) -> Result<(), String>;
}

#[derive(Clone)]
struct Installed(Arc<dyn GitToolSetup>);
gitcomet_ui_kit::global_state!(Installed);

pub(crate) fn install(setup: Option<Arc<dyn GitToolSetup>>, cx: &mut App) {
    if let Some(setup) = setup {
        gitcomet_ui_kit::globals::set(cx, Installed(setup));
    }
}

/// `None` in a program that has no such commands.
pub(crate) fn installed(cx: &App) -> Option<Arc<dyn GitToolSetup>> {
    Some(Arc::clone(&cx.try_read_global::<Installed>()?.0))
}
