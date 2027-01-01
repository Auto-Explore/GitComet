use super::pane_store::PaneStore;
use gitcomet_core::external_tool::MergetoolCommand;
use gitcomet_state::model::RepoId;
use gitcomet_state::msg::{MergetoolRequest, Msg};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Default)]
struct Commands {
    diff: Option<String>,
    merge: Option<String>,
}
gitcomet_ui_kit::global_state!(Commands);

#[derive(Clone, Copy)]
pub(super) enum ExternalTool {
    Diff,
    Merge,
}

impl ExternalTool {
    pub(super) fn initialize(session: &gitcomet_state::session::UiSession, cx: &mut gpui::App) {
        if cx.try_read_global::<Commands>().is_none() {
            gitcomet_ui_kit::globals::set(
                cx,
                Commands {
                    diff: session.external_diff_command.clone(),
                    merge: session.external_merge_command.clone(),
                },
            );
        }
    }

    pub(super) fn current(self, cx: &gpui::App) -> Option<&str> {
        let commands = cx.try_read_global::<Commands>()?;
        match self {
            Self::Diff => &commands.diff,
            Self::Merge => &commands.merge,
        }
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    }

    pub(super) fn set(self, command: Option<String>, cx: &mut gpui::App) {
        gitcomet_ui_kit::globals::update_default::<Commands, _>(cx, |commands| match self {
            Self::Diff => commands.diff = command,
            Self::Merge => commands.merge = command,
        });
    }
}

pub(super) fn open_settings(cx: &mut gpui::App) {
    cx.defer(|cx| {
        super::settings_window::open_settings_at(
            gitcomet_extension_api::SettingsTarget::Builtin("diff".into()),
            cx,
        )
    });
}

pub(super) fn launch_merge(
    store: &PaneStore,
    repo_id: RepoId,
    path: PathBuf,
    cx: &mut gpui::App,
) -> Result<(), &'static str> {
    let command = ExternalTool::Merge
        .current(cx)
        .map(MergetoolCommand::parse)
        .transpose()
        .inspect_err(|_| open_settings(cx))?
        .map(Arc::new);
    store.dispatch(Msg::LaunchMergetool {
        repo_id,
        merge: MergetoolRequest { path, command },
    });
    Ok(())
}
