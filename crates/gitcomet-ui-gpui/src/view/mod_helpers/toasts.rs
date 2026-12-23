use super::*;
use gitcomet_state::model::{CommandLogEntry, CommandLogKind};

#[derive(Clone)]
pub(crate) struct ToastState {
    pub(crate) id: u64,
    pub(crate) kind: components::ToastKind,
    pub(crate) body: ToastBody,
    pub(crate) actions: Vec<ToastAction>,
    pub(crate) dismiss_behavior: ToastDismissBehavior,
    /// The repository its offer is for; the toast goes when that one closes.
    pub(crate) offered_for: Option<RepoId>,
    /// The TTL ran out and the toast is fading out. Separate from the fade-in
    /// so the time in between draws no frames: one animation spanning the
    /// whole lifetime would redraw the window every display refresh.
    pub(crate) leaving: bool,
}

#[derive(Clone)]
pub(crate) enum ToastBody {
    /// Selectable text; indented lines show as code.
    Text {
        /// A success summary's first line, shown as its title above the rest.
        title: Option<SharedString>,
        input: Entity<components::TextInput>,
        is_code_message: bool,
    },
    /// An error, shown until closed; the details dialog has the rest.
    Error(std::rc::Rc<ErrorNotice>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ToastAction {
    Hosted(gitcomet_extension_api::HostedAction),
    OpenUrl {
        url: String,
        label: String,
    },
    OpenSurvey {
        survey_id: String,
        survey_name: String,
        url: String,
        label: String,
    },
    PostponeSurvey {
        survey_id: String,
        survey_name: String,
        postpone_seconds: u64,
        label: String,
    },
    OpenHookActivity {
        repo_id: RepoId,
        operation_id: GitOperationId,
        label: String,
    },
    /// Opens the confirmation to undo the Git Flow finish just done.
    UndoGitFlowFinish {
        repo_id: RepoId,
    },
    /// Opens the dialog that adds ignore and attributes templates.
    AddRepositoryTemplates {
        repo_id: RepoId,
    },
}

impl ToastAction {
    pub(crate) fn label(&self) -> String {
        match self {
            Self::Hosted(action) => action.label().to_string(),
            Self::OpenUrl { label, .. }
            | Self::OpenSurvey { label, .. }
            | Self::PostponeSurvey { label, .. }
            | Self::OpenHookActivity { label, .. } => label.clone(),
            Self::UndoGitFlowFinish { .. } => "Undo".to_owned(),
            Self::AddRepositoryTemplates { .. } => "Add template…".to_owned(),
        }
    }

    /// Postponing is the quiet choice beside a survey's open button.
    pub(crate) fn button_style(&self) -> components::ButtonStyle {
        match self {
            Self::PostponeSurvey { .. } => components::ButtonStyle::Transparent,
            Self::Hosted(_)
            | Self::OpenUrl { .. }
            | Self::OpenSurvey { .. }
            | Self::OpenHookActivity { .. }
            | Self::UndoGitFlowFinish { .. }
            | Self::AddRepositoryTemplates { .. } => components::ButtonStyle::Outlined,
        }
    }

    /// The buttons on a command's success toast: Undo after a Git Flow
    /// finish that Undo can reverse.
    pub(crate) fn for_success(repo_id: RepoId, entry: &CommandLogEntry) -> Vec<Self> {
        match entry.kind {
            CommandLogKind::GitFlowUndoableFinish => vec![Self::UndoGitFlowFinish { repo_id }],
            CommandLogKind::Pull
            | CommandLogKind::GitFlow
            | CommandLogKind::GitFlowPushFailed
            | CommandLogKind::Other => Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) enum ToastDismissBehavior {
    #[default]
    Remove,
    PostponeSurvey {
        survey_id: String,
        survey_name: String,
        postpone_seconds: u64,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct CommitDetailsDelayState {
    pub(crate) repo_id: RepoId,
    pub(crate) commit_id: CommitId,
    pub(crate) show_loading: bool,
}
