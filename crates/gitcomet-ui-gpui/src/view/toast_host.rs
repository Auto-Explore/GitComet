use super::hosted_progress::HostedProgress;
use super::operation_progress::{
    MAINTENANCE_RECOMMENDATION_TEXT, MaintenanceRecommendation, OperationProgress,
    OperationProgressDetail, ProgressCardFace,
};
use super::*;
use crate::view::gitcomet_view_requests::{RootRequest, RootRequests as _};
use gitcomet_state::model::SubmoduleAddProgressState;

mod prompts;
pub(super) use prompts::{
    AnnexRemoteCheckToast, AuthPromptToast, ForceDeleteBranchToast, ForceRemoveWorktreeToast,
    PromptToast, PromptToastAction, StartupCrashReportToast,
};

/// The toast layer's padding on each side, before the UI scale.
const TOAST_LAYER_PADDING_PX: f32 = 16.0;
const PROGRESS_PERCENT_SAMPLE: &str = "100%";
const PROGRESS_ESTIMATED_PERCENT_SAMPLE: &str = "~100%";
const PROGRESS_BYTES_SAMPLE: &str = "1023.99 MiB";
const PROGRESS_SPEED_SAMPLE: &str = "1023.99 MiB/s";
/// Stands in for a metric git has not reported yet.
const PROGRESS_PLACEHOLDER: &str = "–";

fn monospace_sample_width(
    window: &mut Window,
    theme: AppTheme,
    text_px: f32,
    weight: FontWeight,
    sample: &str,
) -> Pixels {
    let font_size = theme.ui_text(text_px).to_pixels(window.rem_size());
    let style = gpui::TextStyle {
        font_family: UI_MONOSPACE_FONT_FAMILY.into(),
        font_features: gpui::FontFeatures::disable_ligatures(),
        font_weight: weight,
        font_size: font_size.into(),
        ..Default::default()
    };
    window
        .text_system()
        .shape_line(
            sample.to_owned().into(),
            font_size,
            &[style.to_run(sample.len())],
        )
        .width
        .ceil()
}

fn render_steady_percent(
    width: Pixels,
    label: String,
    selector: impl Fn() -> String + 'static,
) -> gpui::Div {
    div()
        .debug_selector(selector)
        .w(width)
        .flex_none()
        .flex()
        .justify_end()
        .font_family(UI_MONOSPACE_FONT_FAMILY)
        .font_features(gpui::FontFeatures::disable_ligatures())
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .child(label)
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct HookProgressToast {
    repo_id: RepoId,
    operation: GitHookOperation,
}

pub(super) struct ToastHost {
    root_view: Option<WeakEntity<GitCometView>>,
    /// The main window's. Other windows have none and show no prompts.
    tooltip_host: Option<WeakEntity<TooltipHost>>,

    toasts: Vec<ToastState>,
    /// Monotonic, so an id is never reused. Deriving the next id from
    /// `toasts.last()` restarted numbering whenever the list emptied, and both
    /// removal paths are deferred — the TTL timer below and the launch
    /// callbacks in `handle_toast_action` — so a recycled id let a stale
    /// removal delete an unrelated newer toast.
    next_toast_id: u64,
    clone_progress: Option<CloneOpState>,
    clone_progress_last_seq: u64,
    clone_progress_dest: Option<std::sync::Arc<std::path::PathBuf>>,
    submodule_add_progress: Vec<SubmoduleAddProgressState>,
    hook_progress: Vec<HookProgressToast>,
    operation_progress: Vec<OperationProgress>,
    /// Extensions' cards, oldest first.
    hosted_progress: Vec<HostedProgress>,
    /// Asked until answered: never expires and is never pushed out of view.
    maintenance_recommendations: Vec<MaintenanceRecommendation>,
    /// Questions waiting for an answer, such as a passphrase git needs. Like
    /// the maintenance recommendations they never expire and are never
    /// pushed out of view.
    prompts: prompts::PromptStack,
    /// Repaints elapsed times while an operation's or an extension's card is
    /// up, and takes away a card whose handle was dropped.
    progress_ticker: Option<gpui::Task<()>>,
    /// Progress remains live while Activity is open, but compact progress for
    /// the repository represented by that dialog must not render behind it.
    hook_activity_dialog_repo: Option<RepoId>,
    #[cfg(any(test, feature = "benchmarks"))]
    pub(in crate::view) render_count: usize,
}

#[derive(Debug, Eq, PartialEq)]
struct CloneProgressSyncAction {
    progress_changed: bool,
    notice: Option<(components::ToastKind, String)>,
}

fn progress_border_color(theme: AppTheme) -> gpui::Rgba {
    with_alpha(
        theme.colors.accent.foreground,
        if theme.is_dark { 0.36 } else { 0.28 },
    )
}

fn progress_surface(theme: AppTheme) -> gpui::Div {
    div()
        .bg(with_alpha(
            theme.colors.surface.raised,
            if theme.is_dark { 0.96 } else { 0.98 },
        ))
        .border_1()
        .border_color(progress_border_color(theme))
        .rounded(px(theme.radii.popover))
        .text_color(theme.colors.foreground.primary)
}

fn looks_like_code_message(message: &str) -> bool {
    message.lines().any(|line| line.starts_with("    "))
}

fn strip_code_message_indentation(message: &str) -> String {
    message
        .lines()
        .map(|line| line.strip_prefix("    ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n")
}

/// How long a toast stays: errors until the user closes them.
fn toast_ttl(kind: components::ToastKind) -> Option<Duration> {
    match kind {
        components::ToastKind::Error => None,
        components::ToastKind::Warning => Some(Duration::from_secs(10)),
        components::ToastKind::Success => Some(Duration::from_secs(6)),
    }
}

fn apply_clone_progress_sync(
    clone_progress: &mut Option<CloneOpState>,
    clone_progress_last_seq: &mut u64,
    clone_progress_dest: &mut Option<std::sync::Arc<std::path::PathBuf>>,
    next_clone: Option<&CloneOpState>,
) -> CloneProgressSyncAction {
    if let Some(op) = next_clone
        && clone_progress_dest
            .as_ref()
            .is_some_and(|dest| !std::sync::Arc::ptr_eq(dest, &op.dest))
    {
        // A fresh clone attempt owns a new destination Arc, even at the same
        // path. Detect retries when both Waiting and Running were coalesced.
        *clone_progress_last_seq = 0;
    }
    match next_clone {
        Some(op) => match &op.status {
            CloneOpStatus::Running | CloneOpStatus::Cancelling => {
                let needs_reset = clone_progress.is_none()
                    || !matches!(
                        clone_progress_dest.as_ref(),
                        Some(dest) if std::sync::Arc::ptr_eq(dest, &op.dest)
                    );
                if needs_reset {
                    *clone_progress_last_seq = 0;
                    *clone_progress_dest = Some(op.dest.clone());
                }

                if needs_reset || *clone_progress_last_seq != op.seq {
                    *clone_progress_last_seq = op.seq;
                    *clone_progress = Some(op.clone());
                    CloneProgressSyncAction {
                        progress_changed: true,
                        notice: None,
                    }
                } else {
                    CloneProgressSyncAction {
                        progress_changed: false,
                        notice: None,
                    }
                }
            }
            CloneOpStatus::WaitingForAuthentication => {
                let had_progress = clone_progress.take().is_some();
                // A retry starts its sequence again. It can finish before the
                // UI sees Running, so the challenge's sequence must not mask
                // the eventual success or terminal failure.
                *clone_progress_last_seq = 0;
                *clone_progress_dest = None;
                CloneProgressSyncAction {
                    progress_changed: had_progress,
                    notice: None,
                }
            }
            CloneOpStatus::FinishedOk => {
                if *clone_progress_last_seq != op.seq {
                    let had_progress = clone_progress.take().is_some();
                    *clone_progress_dest = None;
                    *clone_progress_last_seq = op.seq;
                    CloneProgressSyncAction {
                        progress_changed: had_progress,
                        notice: Some((
                            components::ToastKind::Success,
                            format!("Clone finished: {}", op.dest.display()),
                        )),
                    }
                } else {
                    CloneProgressSyncAction {
                        progress_changed: false,
                        notice: None,
                    }
                }
            }
            CloneOpStatus::Cancelled => {
                if *clone_progress_last_seq != op.seq {
                    let had_progress = clone_progress.take().is_some();
                    *clone_progress_dest = None;
                    *clone_progress_last_seq = op.seq;
                    CloneProgressSyncAction {
                        progress_changed: had_progress,
                        notice: Some((
                            components::ToastKind::Warning,
                            format!("Clone aborted: {}", op.dest.display()),
                        )),
                    }
                } else {
                    CloneProgressSyncAction {
                        progress_changed: false,
                        notice: None,
                    }
                }
            }
            CloneOpStatus::FinishedErr(err) => {
                if *clone_progress_last_seq != op.seq {
                    let had_progress = clone_progress.take().is_some();
                    *clone_progress_dest = None;
                    *clone_progress_last_seq = op.seq;
                    CloneProgressSyncAction {
                        progress_changed: had_progress,
                        notice: Some((components::ToastKind::Error, err.clone())),
                    }
                } else {
                    CloneProgressSyncAction {
                        progress_changed: false,
                        notice: None,
                    }
                }
            }
        },
        None => {
            let had_progress = clone_progress.take().is_some();
            *clone_progress_last_seq = 0;
            *clone_progress_dest = None;
            CloneProgressSyncAction {
                progress_changed: had_progress,
                notice: None,
            }
        }
    }
}

fn apply_submodule_add_progress_sync(
    submodule_add_progress: &mut Vec<SubmoduleAddProgressState>,
    next_submodule_add_progress: &[SubmoduleAddProgressState],
) -> bool {
    if submodule_add_progress == next_submodule_add_progress {
        return false;
    }
    *submodule_add_progress = next_submodule_add_progress.to_vec();
    true
}

fn submodule_add_progress_url_label(url: &str) -> String {
    gitcomet_core::text_utils::redact_url_userinfo(url)
}

/// The size of a toast's detail under its title, as error toasts use.
const DETAIL_TEXT_SIZE: f32 = 13.0;

impl ToastHost {
    /// The main window's host: its toasts can ask the root view for things,
    /// and cut text shows in full through the window's tooltip host.
    pub(super) fn for_root(
        root_view: &WeakEntity<GitCometView>,
        tooltip_host: &Entity<TooltipHost>,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let mut host = Self::for_window_of(Some(root_view.clone()), window, cx);
        host.tooltip_host = Some(tooltip_host.downgrade());
        host
    }

    /// A host for a window without the root view.
    pub(super) fn for_window(window: &Window, cx: &mut gpui::Context<Self>) -> Self {
        Self::for_window_of(None, window, cx)
    }

    fn for_window_of(
        root_view: Option<WeakEntity<GitCometView>>,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        crate::clipboard::on_clipboard_notification(
            window.window_handle().window_id(),
            cx,
            |host, kind, message, cx| {
                if host.root_view.is_none() {
                    host.toasts.clear();
                }
                host.push_toast(kind, message, cx);
            },
        );
        Self::new(root_view)
    }

    pub(super) fn layer(ui_scale_percent: u32) -> gpui::Stateful<gpui::Div> {
        let scaled_px = crate::ui_scale::scaler(ui_scale_percent);
        div()
            .id("toast_layer")
            .absolute()
            .inset_0()
            .p(scaled_px(TOAST_LAYER_PADDING_PX))
            .flex()
            .flex_col()
            .gap(scaled_px(12.0))
            .justify_end()
            .items_start()
    }

    /// The widest and tallest a toast can be inside the layer's padding.
    fn layer_room(window: &Window, ui_scale_percent: u32) -> (Pixels, Pixels) {
        let padding = crate::ui_scale::scaler(ui_scale_percent)(2.0 * TOAST_LAYER_PADDING_PX);
        let viewport = window.viewport_size();
        (
            (viewport.width - padding).max(px(0.0)),
            (viewport.height - padding).max(px(0.0)),
        )
    }

    fn new(root_view: Option<WeakEntity<GitCometView>>) -> Self {
        Self {
            root_view,
            tooltip_host: None,
            toasts: Vec::new(),
            next_toast_id: 1,
            clone_progress: None,
            clone_progress_last_seq: 0,
            clone_progress_dest: None,
            submodule_add_progress: Vec::new(),
            hook_progress: Vec::new(),
            operation_progress: Vec::new(),
            hosted_progress: Vec::new(),
            maintenance_recommendations: Vec::new(),
            prompts: prompts::PromptStack::default(),
            progress_ticker: None,
            hook_activity_dialog_repo: None,
            #[cfg(any(test, feature = "benchmarks"))]
            render_count: 0,
        }
    }

    pub(super) fn push_toast(
        &mut self,
        kind: components::ToastKind,
        message: String,
        cx: &mut gpui::Context<Self>,
    ) {
        if kind == components::ToastKind::Error && self.root_view.is_some() {
            self.push_error(ErrorReport::message(None, message), cx);
            return;
        }
        let _ = self.push_toast_inner(
            kind,
            message,
            Vec::new(),
            ToastDismissBehavior::Remove,
            toast_ttl(kind),
            cx,
        );
    }

    /// A command's success, with the buttons it offers. It expires unless it
    /// is to stay `until_closed`.
    pub(super) fn push_success_toast(
        &mut self,
        message: String,
        actions: Vec<ToastAction>,
        until_closed: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let kind = components::ToastKind::Success;
        // A multi-line summary, such as a Git Flow finish with its steps,
        // reads as a title over secondary detail.
        let (title, message) = match message.split_once('\n') {
            Some((title, detail)) => (
                Some(SharedString::from(title.to_owned())),
                detail.to_owned(),
            ),
            None => (None, message),
        };
        let _ = self.push_text_toast(
            kind,
            title,
            message,
            actions,
            ToastDismissBehavior::Remove,
            toast_ttl(kind).filter(|_| !until_closed),
            cx,
        );
    }

    /// Show `report` until the user closes it. The same message again bumps
    /// the toast already showing it instead of stacking a copy.
    pub(super) fn push_error(&mut self, report: ErrorReport, cx: &mut gpui::Context<Self>) {
        if report.message.trim().is_empty() {
            return;
        }
        let existing = self.toasts.iter().position(|toast| {
            matches!(&toast.body, ToastBody::Error(notice)
                if notice.message == report.message && notice.git_flow_pause == report.git_flow_pause
                && (!report.git_flow_pause || notice.repo_id == report.repo_id))
        });
        if let Some(ix) = existing {
            let mut toast = self.toasts.remove(ix);
            if let ToastBody::Error(notice) = &mut toast.body {
                std::rc::Rc::make_mut(notice).repeat(report);
            }
            self.toasts.push(toast);
            cx.notify();
            return;
        }
        let id = self.next_id();
        self.toasts.push(ToastState {
            id,
            kind: components::ToastKind::Error,
            body: ToastBody::Error(std::rc::Rc::new(ErrorNotice::new(report))),
            actions: Vec::new(),
            dismiss_behavior: ToastDismissBehavior::Remove,
            leaving: false,
        });
        cx.notify();
    }

    /// Errors on screen, newest first.
    pub(super) fn error_notices(&self) -> Vec<(u64, std::rc::Rc<ErrorNotice>)> {
        self.toasts
            .iter()
            .rev()
            .filter_map(|toast| match &toast.body {
                ToastBody::Error(notice) => Some((toast.id, std::rc::Rc::clone(notice))),
                ToastBody::Text { .. } => None,
            })
            .collect()
    }

    pub(super) fn dismiss_all_errors(&mut self, cx: &mut gpui::Context<Self>) {
        self.retain_errors(|_| false, cx);
    }

    pub(super) fn retain_errors_of_open_repos(
        &mut self,
        is_open: impl Fn(RepoId) -> bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.retain_errors(|notice| notice.repo_id.is_none_or(&is_open), cx);
    }

    pub(super) fn retain_errors(
        &mut self,
        keep: impl Fn(&ErrorNotice) -> bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let before = self.toasts.len();
        self.toasts.retain(|toast| match &toast.body {
            ToastBody::Error(notice) => keep(notice),
            ToastBody::Text { .. } => true,
        });
        if self.toasts.len() != before {
            cx.notify();
        }
    }

    /// Open the details dialog on the error shown by toast `id`.
    fn open_error_details(&self, id: u64, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let root_view = self.root_view.clone();
        let window_handle = window.window_handle();
        cx.defer(move |cx| {
            let _ = window_handle.update(cx, |_, window, cx| {
                let _ = root_view.request(
                    RootRequest::open_centered(PopoverKind::ErrorDetails { toast_id: id }),
                    Some(window),
                    cx,
                );
            });
        });
    }

    fn next_id(&mut self) -> u64 {
        let id = self.next_toast_id;
        self.next_toast_id = self.next_toast_id.wrapping_add(1).max(1);
        id
    }

    #[cfg_attr(test, allow(dead_code))]
    pub(super) fn push_toast_with_link(
        &mut self,
        kind: components::ToastKind,
        message: String,
        link_url: String,
        link_label: String,
        cx: &mut gpui::Context<Self>,
    ) {
        if kind == components::ToastKind::Error {
            self.push_error(
                ErrorReport::message(None, message).with_action(ErrorAction::OpenUrl {
                    url: link_url,
                    label: link_label,
                }),
                cx,
            );
            return;
        }
        let _ = self.push_toast_inner(
            kind,
            message,
            vec![ToastAction::OpenUrl {
                url: link_url,
                label: link_label,
            }],
            ToastDismissBehavior::Remove,
            toast_ttl(kind),
            cx,
        );
    }

    /// Like [`Self::push_toast_with_link`], but stays until closed.
    pub(super) fn push_sticky_toast_with_link(
        &mut self,
        kind: components::ToastKind,
        message: String,
        link_url: String,
        link_label: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let _ = self.push_toast_inner(
            kind,
            message,
            vec![ToastAction::OpenUrl {
                url: link_url,
                label: link_label,
            }],
            ToastDismissBehavior::Remove,
            None,
            cx,
        );
    }

    pub(super) fn push_hook_activity_toast(
        &mut self,
        kind: components::ToastKind,
        message: String,
        repo_id: RepoId,
        operation_id: GitOperationId,
        cx: &mut gpui::Context<Self>,
    ) {
        let _ = self.push_toast_inner(
            kind,
            message,
            vec![ToastAction::OpenHookActivity {
                repo_id,
                operation_id,
                label: "View output".to_string(),
            }],
            ToastDismissBehavior::Remove,
            toast_ttl(kind),
            cx,
        );
    }

    #[cfg(test)]
    pub(in crate::view) fn hook_activity_notice_count_for_test(&self, repo_id: RepoId) -> usize {
        self.toasts
            .iter()
            .filter(|toast| {
                toast.actions.iter().any(|action| {
                    matches!(
                        action,
                        ToastAction::OpenHookActivity {
                            repo_id: action_repo_id,
                            ..
                        } if *action_repo_id == repo_id
                    )
                })
            })
            .count()
    }

    pub(super) fn push_survey_toast(
        &mut self,
        survey_id: &str,
        survey_name: &str,
        message: &str,
        url: &str,
        open_label: &str,
        postpone_label: &str,
        postpone_seconds: u64,
        cx: &mut gpui::Context<Self>,
    ) {
        let _ = self.push_toast_inner(
            components::ToastKind::Warning,
            message.to_string(),
            vec![
                ToastAction::OpenSurvey {
                    survey_id: survey_id.to_string(),
                    survey_name: survey_name.to_string(),
                    url: url.to_string(),
                    label: open_label.to_string(),
                },
                ToastAction::PostponeSurvey {
                    survey_id: survey_id.to_string(),
                    survey_name: survey_name.to_string(),
                    postpone_seconds,
                    label: postpone_label.to_string(),
                },
            ],
            ToastDismissBehavior::PostponeSurvey {
                survey_id: survey_id.to_string(),
                survey_name: survey_name.to_string(),
                postpone_seconds,
            },
            None,
            cx,
        );
    }

    pub(in crate::view) fn push_hosted_toast(
        &mut self,
        kind: components::ToastKind,
        message: String,
        actions: Vec<gitcomet_extension_api::HostedAction>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.push_toast_inner(
            kind,
            message,
            actions.into_iter().map(ToastAction::Hosted).collect(),
            ToastDismissBehavior::Remove,
            toast_ttl(kind),
            cx,
        );
    }

    fn push_toast_inner(
        &mut self,
        kind: components::ToastKind,
        message: String,
        actions: Vec<ToastAction>,
        dismiss_behavior: ToastDismissBehavior,
        ttl: Option<Duration>,
        cx: &mut gpui::Context<Self>,
    ) -> u64 {
        self.push_text_toast(kind, None, message, actions, dismiss_behavior, ttl, cx)
    }

    fn push_text_toast(
        &mut self,
        kind: components::ToastKind,
        title: Option<SharedString>,
        message: String,
        actions: Vec<ToastAction>,
        dismiss_behavior: ToastDismissBehavior,
        ttl: Option<Duration>,
        cx: &mut gpui::Context<Self>,
    ) -> u64 {
        let id = self.next_id();
        let is_code_message = looks_like_code_message(&message);
        let display_message = if is_code_message {
            strip_code_message_indentation(&message)
        } else {
            message
        };
        let input = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    multiline: true,
                    read_only: true,
                    chrome: components::TextInputChrome::None,
                    soft_wrap: true,
                    text_size: title.is_some().then_some(DETAIL_TEXT_SIZE),
                    secondary_text: title.is_some(),
                    ..Default::default()
                },
                cx,
            )
        });
        input.update(cx, |input, cx| {
            input.set_text(display_message, cx);
            input.set_read_only(true, cx);
        });

        let ttl = if crate::ui_runtime::current().uses_toast_ttl() {
            ttl
        } else {
            None
        };

        self.toasts.push(ToastState {
            id,
            kind,
            body: ToastBody::Text {
                title,
                input,
                is_code_message,
            },
            actions,
            dismiss_behavior,
            leaving: false,
        });
        cx.notify();

        if let Some(ttl) = ttl {
            cx.spawn(
                async move |view: WeakEntity<ToastHost>, cx: &mut gpui::AsyncApp| {
                    cx.background_executor()
                        .timer(toast_fade_in_duration() + ttl)
                        .await;
                    let still_shown = view.update(cx, |this, cx| {
                        let Some(toast) = this.toasts.iter_mut().find(|toast| toast.id == id)
                        else {
                            return false;
                        };
                        toast.leaving = true;
                        cx.notify();
                        true
                    });
                    if !matches!(still_shown, Ok(true)) {
                        return;
                    }
                    cx.background_executor()
                        .timer(toast_fade_out_duration())
                        .await;
                    let _ = view.update(cx, |this, cx| {
                        this.remove_toast(id, cx);
                    });
                },
            )
            .detach();
        }

        id
    }

    #[cfg(test)]
    pub(super) fn toast_count_for_tests(&self) -> usize {
        self.toasts.len()
    }

    /// Each toast button's debug selector and label, oldest toast first.
    #[cfg(test)]
    pub(in crate::view) fn toast_buttons_for_test(&self) -> Vec<(String, String)> {
        self.toasts
            .iter()
            .flat_map(|toast| {
                toast.actions.iter().enumerate().map(move |(ix, action)| {
                    (format!("toast_action_{}_{ix}", toast.id), action.label())
                })
            })
            .collect()
    }

    /// The kind and wording of every toast on screen, oldest first.
    #[cfg(test)]
    pub(super) fn toasts_for_tests(&self, cx: &gpui::App) -> Vec<(components::ToastKind, String)> {
        self.toasts
            .iter()
            .map(|toast| {
                let text = match &toast.body {
                    ToastBody::Text { title, input, .. } => {
                        let detail = input.read(cx).text().to_string();
                        match title {
                            Some(title) => format!("{title}\n{detail}"),
                            None => detail,
                        }
                    }
                    ToastBody::Error(notice) => notice.message.clone(),
                };
                (toast.kind, text)
            })
            .collect()
    }

    pub(super) fn remove_toast(&mut self, id: u64, cx: &mut gpui::Context<Self>) {
        let before = self.toasts.len();
        self.toasts.retain(|t| t.id != id);
        if self.toasts.len() != before {
            cx.notify();
        }
    }

    fn dismiss_toast(
        &mut self,
        id: u64,
        behavior: ToastDismissBehavior,
        cx: &mut gpui::Context<Self>,
    ) {
        match behavior {
            ToastDismissBehavior::Remove => {}
            ToastDismissBehavior::PostponeSurvey {
                survey_id,
                survey_name,
                postpone_seconds,
            } => {
                if let Err(err) = crate::session_writes::persist_survey_prompt_postponed(
                    &survey_id,
                    postpone_seconds,
                ) {
                    self.push_toast(
                        components::ToastKind::Error,
                        format!("Failed to save {survey_name} reminder preference: {err}"),
                        cx,
                    );
                }
            }
        }
        self.remove_toast(id, cx);
    }

    fn handle_toast_action(
        &mut self,
        id: u64,
        action: ToastAction,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        match action {
            ToastAction::Hosted(action) => {
                self.remove_toast(id, cx);
                action.invoke(cx);
            }
            ToastAction::OpenUrl { url, .. } => {
                // Keep the toast until the open succeeds: it carries the URL and
                // its button, so dismissing it up front would leave a user whose
                // browser failed to launch with no way to read or retry the link.
                // Ids are monotonic, so this deferred removal cannot hit a
                // different toast.
                super::platform_open::spawn_launch(
                    cx,
                    move || super::platform_open::open_url_blocking(&url),
                    move |this, result, cx| match result {
                        Ok(()) => this.remove_toast(id, cx),
                        Err(err) => this.push_toast(
                            components::ToastKind::Error,
                            format!("Failed to open link: {err}"),
                            cx,
                        ),
                    },
                );
            }
            ToastAction::OpenSurvey {
                survey_id,
                survey_name,
                url,
                ..
            } => {
                if let Err(err) = crate::session_writes::persist_survey_prompt_opened(&survey_id) {
                    self.push_toast(
                        components::ToastKind::Error,
                        format!("Failed to save {survey_name} preference: {err}"),
                        cx,
                    );
                }
                self.remove_toast(id, cx);
                super::platform_open::spawn_launch(
                    cx,
                    move || super::platform_open::open_url_blocking(&url),
                    move |this, result, cx| {
                        if let Err(err) = result {
                            this.push_toast(
                                components::ToastKind::Error,
                                format!("Failed to open {survey_name}: {err}"),
                                cx,
                            );
                        }
                    },
                );
            }
            ToastAction::PostponeSurvey {
                survey_id,
                survey_name,
                postpone_seconds,
                ..
            } => {
                self.dismiss_toast(
                    id,
                    ToastDismissBehavior::PostponeSurvey {
                        survey_id,
                        survey_name,
                        postpone_seconds,
                    },
                    cx,
                );
            }
            ToastAction::OpenHookActivity {
                repo_id,
                operation_id,
                ..
            } => {
                let popover = PopoverKind::HookActivity {
                    repo_id,
                    operation_id: Some(operation_id),
                };
                self.open_centered_from_toast(id, popover, window, cx);
            }
            ToastAction::UndoGitFlowFinish { repo_id } => {
                let popover = PopoverKind::git_flow(repo_id, GitFlowPopoverKind::UndoConfirm);
                self.open_centered_from_toast(id, popover, window, cx);
            }
        }
    }

    /// Opens `popover` in the middle of the window, then closes the toast.
    fn open_centered_from_toast(
        &mut self,
        id: u64,
        popover: PopoverKind,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let root_view = self.root_view.clone();
        let window_handle = window.window_handle();
        cx.defer(move |cx| {
            let _ = window_handle.update(cx, |_, window, cx| {
                let _ = root_view.request(RootRequest::open_centered(popover), Some(window), cx);
            });
        });
        self.remove_toast(id, cx);
    }

    pub(super) fn sync_clone_progress(
        &mut self,
        next_clone: Option<&CloneOpState>,
        cx: &mut gpui::Context<Self>,
    ) {
        let action = apply_clone_progress_sync(
            &mut self.clone_progress,
            &mut self.clone_progress_last_seq,
            &mut self.clone_progress_dest,
            next_clone,
        );
        if action.progress_changed {
            cx.notify();
        }
        if let Some((kind, message)) = action.notice {
            self.push_toast(kind, message, cx);
        }
    }

    pub(super) fn sync_submodule_add_progress(
        &mut self,
        next_submodule_add_progress: &[SubmoduleAddProgressState],
        cx: &mut gpui::Context<Self>,
    ) {
        if apply_submodule_add_progress_sync(
            &mut self.submodule_add_progress,
            next_submodule_add_progress,
        ) {
            cx.notify();
        }
    }

    pub(super) fn sync_hook_progress(
        &mut self,
        next: Vec<(RepoId, GitHookOperation)>,
        cx: &mut gpui::Context<Self>,
    ) {
        let next = next
            .into_iter()
            .map(|(repo_id, operation)| HookProgressToast { repo_id, operation })
            .collect::<Vec<_>>();
        if self.hook_progress != next {
            self.hook_progress = next;
            cx.notify();
        }
    }

    pub(super) fn sync_operation_progress(
        &mut self,
        next: Vec<OperationProgress>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.operation_progress != next {
            self.operation_progress = next;
            cx.notify();
        }
        self.sync_progress_ticker(cx);
    }

    fn sync_progress_ticker(&mut self, cx: &mut gpui::Context<Self>) {
        if self.operation_progress.is_empty() && self.hosted_progress.is_empty() {
            self.progress_ticker = None;
        } else if self.progress_ticker.is_none()
            && crate::ui_runtime::current().uses_progress_ticker()
        {
            self.progress_ticker = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(1))
                        .await;
                    let ticked = this.update(cx, |host, cx| {
                        host.drop_released_progress(cx);
                        cx.notify();
                    });
                    if ticked.is_err() {
                        break;
                    }
                }
            }));
        }
    }

    /// An extension's card, shown until [`Self::close_hosted_progress`] or
    /// until `released` is set.
    pub(in crate::view) fn open_hosted_progress(
        &mut self,
        id: u64,
        spec: gitcomet_extension_api::ProgressCardSpec,
        released: std::rc::Rc<std::cell::Cell<bool>>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.hosted_progress.push(HostedProgress::new(
            id,
            spec,
            std::time::SystemTime::now(),
            released,
        ));
        self.sync_progress_ticker(cx);
        cx.notify();
    }

    pub(in crate::view) fn set_hosted_progress(
        &mut self,
        id: u64,
        update: gitcomet_extension_api::ProgressUpdate,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(card) = self.hosted_progress.iter_mut().find(|card| card.id == id) {
            card.set(update, std::time::Instant::now());
            cx.notify();
        }
    }

    pub(in crate::view) fn close_hosted_progress(&mut self, id: u64, cx: &mut gpui::Context<Self>) {
        self.hosted_progress.retain(|card| card.id != id);
        self.sync_progress_ticker(cx);
        cx.notify();
    }

    fn drop_released_progress(&mut self, cx: &mut gpui::Context<Self>) {
        self.hosted_progress.retain(|card| !card.is_released());
        self.sync_progress_ticker(cx);
    }

    #[cfg(test)]
    pub(super) fn hosted_progress_for_tests(&self) -> &[HostedProgress] {
        &self.hosted_progress
    }

    pub(super) fn sync_maintenance_recommendations(
        &mut self,
        next: Vec<MaintenanceRecommendation>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.maintenance_recommendations != next {
            self.maintenance_recommendations = next;
            cx.notify();
        }
    }

    #[cfg(test)]
    pub(super) fn operation_progress_for_tests(&self) -> &[OperationProgress] {
        &self.operation_progress
    }

    #[cfg(test)]
    pub(super) fn has_progress_ticker_for_tests(&self) -> bool {
        self.progress_ticker.is_some()
    }

    pub(super) fn set_hook_activity_dialog_repo(
        &mut self,
        repo_id: Option<RepoId>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.hook_activity_dialog_repo == repo_id {
            return;
        }
        self.hook_activity_dialog_repo = repo_id;
        cx.notify();
    }

    fn render_progress_shell(
        &self,
        theme: AppTheme,
        ui_scale: crate::ui_scale::UiScale,
        content: impl IntoElement,
    ) -> AnyElement {
        progress_surface(theme)
            .w(ui_scale.px(components::TOAST_WIDTH_PX))
            .text_size(theme.ui_text(14.0))
            .px(ui_scale.px(14.0))
            .py(ui_scale.px(12.0))
            .child(content)
            .into_any_element()
    }

    fn render_clone_progress_toast(
        &self,
        op: CloneOpState,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = AppTheme::current(cx);
        let ui_scale = crate::ui_scale::UiScale::current(cx).with_appearance(theme.metrics);
        let spinner_color = crate::view::clone_progress::clone_progress_color(theme, &op);
        let percent = op.progress.percent.min(100);
        let percent_width = monospace_sample_width(
            window,
            theme,
            14.0,
            FontWeight::SEMIBOLD,
            PROGRESS_PERCENT_SAMPLE,
        );
        let bar_fill_color = crate::view::clone_progress::clone_progress_bar_fill_color(theme, &op);
        let aborting = matches!(op.status, CloneOpStatus::Cancelling);
        let dest = op.dest.as_ref().clone();
        let root_view = self.root_view.clone();

        let mut abort_button = components::Button::new(
            "clone_progress_abort",
            if aborting { "Aborting…" } else { "Abort" },
        )
        .style(components::ButtonStyle::Transparent)
        .borderless()
        .disabled_when(aborting, "The clone is already being cancelled.");
        if aborting {
            abort_button = abort_button.start_slot(components::ButtonSlot::spinner(
                "clone_progress_abort_spinner",
                spinner_color,
                ui_scale.px(10.0),
            ));
        }
        let abort_button = abort_button.on_click(theme, cx, move |_this, _e, _w, cx| {
            let _ = root_view.request(
                RootRequest::dispatch(Msg::AbortCloneRepo { dest: dest.clone() }),
                None,
                cx,
            );
        });

        let content = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(svg_spinner(
                        "clone_progress_spinner",
                        spinner_color,
                        ui_scale.px(16.0),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .font_weight(FontWeight::BOLD)
                                    .child(crate::view::clone_progress::clone_progress_title(&op)),
                            )
                            .child(
                                div()
                                    .text_size(theme.ui_text(14.0))
                                    .text_color(theme.colors.foreground.secondary)
                                    .child(crate::view::clone_progress::clone_progress_dest_label(
                                        op.dest.as_ref(),
                                    )),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(theme.ui_text(14.0))
                    .child(
                        div()
                            .text_color(spinner_color)
                            .child(crate::view::clone_progress::clone_progress_phase_label(&op)),
                    )
                    .child(render_steady_percent(
                        percent_width,
                        format!("{percent}%"),
                        || "clone_progress_percent".to_string(),
                    )),
            )
            .child(components::progress_bar(
                theme,
                ui_scale,
                crate::view::clone_progress::clone_progress_fill_ratio(percent),
                bar_fill_color,
            ))
            .child(div().pt_1().child(abort_button));

        self.render_progress_shell(theme, ui_scale, content)
    }

    fn render_submodule_add_progress_toast(
        &self,
        ix: u64,
        progress: &SubmoduleAddProgressState,
        cx: &mut App,
    ) -> AnyElement {
        let theme = AppTheme::current(cx);
        let ui_scale = crate::ui_scale::UiScale::current(cx).with_appearance(theme.metrics);
        let spinner_color = crate::view::clone_progress::clone_progress_loading_color(theme);
        let content = div().w_full().flex().flex_col().gap_2().child(
            div()
                .w_full()
                .flex()
                .items_start()
                .gap_2()
                .child(svg_spinner(
                    ("submodule_add_progress_spinner", ix),
                    spinner_color,
                    ui_scale.px(16.0),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .child("Adding submodule…"),
                        )
                        .child(
                            div()
                                .text_size(theme.ui_text(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(progress.path.display().to_string()),
                        )
                        .child(
                            div()
                                .text_size(theme.ui_text(14.0))
                                .text_color(theme.colors.foreground.secondary)
                                .child(submodule_add_progress_url_label(&progress.url)),
                        ),
                ),
        );
        self.render_progress_shell(theme, ui_scale, content)
    }

    fn render_maintenance_recommendation(
        &self,
        recommendation: &MaintenanceRecommendation,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = AppTheme::current(cx);
        let ui_scale = crate::ui_scale::UiScale::current(cx).with_appearance(theme.metrics);
        let repo_id = recommendation.repo_id;
        let dispatch = |msg: fn(RepoId) -> Msg| {
            let root_view = self.root_view.clone();
            move |_this: &mut Self,
                  _e: &ClickEvent,
                  _w: &mut Window,
                  cx: &mut gpui::Context<Self>| {
                let _ = root_view.request(RootRequest::dispatch(msg(repo_id)), None, cx);
            }
        };
        let start = components::Button::new(format!("maintenance_start_{}", repo_id.0), "Start")
            .style(components::ButtonStyle::Outlined)
            .on_click(
                theme,
                cx,
                dispatch(|repo_id| Msg::StartRepoMaintenance { repo_id }),
            );
        let later = components::Button::new(
            format!("maintenance_later_{}", repo_id.0),
            "Remind me later",
        )
        .style(components::ButtonStyle::Transparent)
        .borderless()
        .on_click(
            theme,
            cx,
            dispatch(|repo_id| Msg::SnoozeRepoMaintenance { repo_id }),
        );

        let content = div()
            .debug_selector(move || format!("maintenance_recommendation_{}", repo_id.0))
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .child("Maintenance recommended"),
                    )
                    .child(
                        div()
                            .text_size(theme.ui_text(14.0))
                            .text_color(theme.colors.foreground.secondary)
                            .line_clamp(1)
                            .overflow_hidden()
                            .child(recommendation.repo_name.clone()),
                    ),
            )
            .child(
                div()
                    .text_size(theme.ui_text(14.0))
                    .child(MAINTENANCE_RECOMMENDATION_TEXT),
            )
            .child(
                div()
                    .pt_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(start)
                    .child(later),
            );
        self.render_progress_shell(theme, ui_scale, content)
    }

    /// One line: spinner, title, subtitle, elapsed time and the card's actions.
    fn render_operation_progress_header(
        theme: AppTheme,
        ui_scale: crate::ui_scale::UiScale,
        face: &ProgressCardFace<'_>,
        accent: gpui::Rgba,
        actions: gpui::Div,
    ) -> gpui::Div {
        let (selector, id) = (face.selector, face.id);
        div()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .child(svg_spinner((face.spinner, id), accent, ui_scale.px(16.0)))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .items_baseline()
                    .gap_1p5()
                    .whitespace_nowrap()
                    .child(
                        div()
                            .min_w(px(0.0))
                            .font_weight(FontWeight::BOLD)
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(face.title.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(theme.ui_text(14.0))
                            .text_color(theme.colors.foreground.secondary)
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(face.subtitle.to_string()),
                    ),
            )
            .child(
                div()
                    .debug_selector(move || format!("{selector}_elapsed_{id}"))
                    .flex_none()
                    .font_family(UI_MONOSPACE_FONT_FAMILY)
                    .font_features(gpui::FontFeatures::disable_ligatures())
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .whitespace_nowrap()
                    .child(face.elapsed.clone()),
            )
            .child(actions)
    }

    fn render_operation_progress_phase_row(
        window: &mut Window,
        theme: AppTheme,
        face: &ProgressCardFace<'_>,
        accent: gpui::Rgba,
        inline_count: Option<u64>,
    ) -> gpui::Div {
        let (selector, id) = (face.selector, face.id);
        let percent_sample = if face.estimated {
            PROGRESS_ESTIMATED_PERCENT_SAMPLE
        } else {
            PROGRESS_PERCENT_SAMPLE
        };
        let percent_width =
            monospace_sample_width(window, theme, 14.0, FontWeight::SEMIBOLD, percent_sample);
        let right_slot = match (face.percent_label(), inline_count) {
            (Some(percent_label), _) => {
                render_steady_percent(percent_width, percent_label, move || {
                    format!("{selector}_percent_{id}")
                })
            }
            (None, Some(count)) => div()
                .debug_selector(move || format!("{selector}_count_{id}"))
                .flex_none()
                .font_family(UI_MONOSPACE_FONT_FAMILY)
                .font_features(gpui::FontFeatures::disable_ligatures())
                .font_weight(FontWeight::SEMIBOLD)
                .whitespace_nowrap()
                .child(count.to_string()),
            (None, None) => {
                render_steady_percent(percent_width, PROGRESS_PLACEHOLDER.to_string(), move || {
                    format!("{selector}_percent_{id}")
                })
            }
        };
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .text_size(theme.ui_text(14.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_color(accent)
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(face.phase.to_string()),
            )
            .child(right_slot)
    }

    /// One steady line under the bar. Metrics a phase lacks show a placeholder,
    /// so the card keeps its size from the first frame to the last.
    fn render_operation_progress_detail_row(
        window: &mut Window,
        theme: AppTheme,
        (selector, id): (&'static str, u64),
        detail: Option<OperationProgressDetail<'_>>,
    ) -> gpui::Div {
        let base = div()
            .debug_selector(move || format!("{selector}_output_{id}"))
            .w_full()
            .font_family(UI_MONOSPACE_FONT_FAMILY)
            .font_features(gpui::FontFeatures::disable_ligatures())
            .text_size(theme.ui_text(12.0))
            .text_color(theme.colors.foreground.secondary);

        let metric_width = |sample: &str, window: &mut Window| {
            monospace_sample_width(window, theme, 12.0, FontWeight::NORMAL, sample)
        };
        let bytes_width = metric_width(PROGRESS_BYTES_SAMPLE, window);
        let speed_width = metric_width(PROGRESS_SPEED_SAMPLE, window);

        // Git reports the bytes moved beside its object count; an extension's
        // two sizes are the count itself, so its row has no bytes cell.
        let mut has_bytes_cell = true;
        let (count, transferred, throughput) = match detail {
            Some(OperationProgressDetail::Raw(line)) => {
                return base
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(line.to_string());
            }
            Some(OperationProgressDetail::Transfer {
                count,
                total,
                transferred,
                throughput,
            }) => {
                let (count, total) = (count.to_string(), total.to_string());
                let width = metric_width(&"8".repeat(total.len().max(count.len())), window);
                (
                    Some((count, format!("/{total}"), width)),
                    transferred,
                    throughput,
                )
            }
            Some(OperationProgressDetail::Bytes {
                done,
                total,
                throughput,
            }) => {
                has_bytes_cell = false;
                (
                    Some((done.to_string(), format!(" of {total}"), bytes_width)),
                    None,
                    throughput,
                )
            }
            Some(OperationProgressDetail::Count(_)) | None => (None, None, None),
        };

        let count_cell = div()
            .debug_selector(move || format!("{selector}_count_{id}"))
            .flex_none()
            .flex()
            .items_center()
            .whitespace_nowrap();
        let count_cell = match count {
            Some((done, total, done_width)) => count_cell
                .child(div().w(done_width).flex().justify_end().child(done))
                .child(
                    div()
                        .debug_selector(move || format!("{selector}_total_{id}"))
                        .child(total),
                ),
            None => count_cell.child(PROGRESS_PLACEHOLDER),
        };
        let metric = |name: &'static str, width: Pixels, value: Option<&str>| {
            div()
                .debug_selector(move || format!("{selector}_{name}_{id}"))
                .min_w(width)
                .flex()
                .justify_end()
                .child(value.unwrap_or(PROGRESS_PLACEHOLDER).to_string())
        };

        base.flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_x_2()
            .gap_y_1()
            .overflow_hidden()
            .child(count_cell)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_3()
                    .whitespace_nowrap()
                    .when(has_bytes_cell, |row| {
                        row.child(metric("bytes", bytes_width, transferred))
                    })
                    .child(metric("speed", speed_width, throughput)),
            )
    }

    fn render_operation_progress_actions(
        &self,
        theme: AppTheme,
        progress: &OperationProgress,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let operation_id = progress.operation_id;
        let repo_id = progress.repo_id;
        let details_button = components::Button::new(
            format!("operation_progress_details_{}", operation_id.0),
            "Details",
        )
        .style(components::ButtonStyle::Outlined)
        .disabled_when(
            progress.command.is_none(),
            "This operation has no Git command details.",
        )
        .on_click(theme, cx, move |this, _e, window, cx| {
            let root_view = this.root_view.clone();
            let window_handle = window.window_handle();
            cx.defer(move |cx| {
                let _ = window_handle.update(cx, |_, window, cx| {
                    let _ = root_view.request(
                        RootRequest::open_centered(PopoverKind::HookActivity {
                            repo_id,
                            operation_id: Some(operation_id),
                        }),
                        Some(window),
                        cx,
                    );
                });
            });
        });

        let root_view = self.root_view.clone();
        let stop_button = components::Button::new(
            format!("operation_progress_stop_{}", operation_id.0),
            if progress.cancelling {
                "Stopping…"
            } else {
                "Stop"
            },
        )
        .style(components::ButtonStyle::Transparent)
        .borderless()
        .disabled_when(progress.cancelling, "This operation is already stopping.")
        .on_click(theme, cx, move |_this, _e, _w, cx| {
            let _ = root_view.request(
                RootRequest::dispatch(Msg::CancelGitOperation {
                    repo_id,
                    operation_id,
                }),
                None,
                cx,
            );
        });

        div()
            .flex_none()
            .flex()
            .gap_1()
            .when(progress.label == "Pull", |actions| {
                actions.child(details_button)
            })
            .child(stop_button)
    }

    fn render_operation_progress_toast(
        &self,
        progress: &OperationProgress,
        now: std::time::SystemTime,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = AppTheme::current(cx);
        let face = progress.face(now);
        let actions = self.render_operation_progress_actions(theme, progress, cx);
        self.render_progress_card(face, actions, window, cx)
    }

    /// An extension's card: the same face, with the extension's own stop.
    fn render_hosted_progress_toast(
        &self,
        progress: &HostedProgress,
        now: std::time::SystemTime,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = AppTheme::current(cx);
        let id = progress.id;
        let face = ProgressCardFace {
            selector: "hosted_progress",
            spinner: "hosted_progress_spinner",
            id,
            title: progress.spec.title.clone(),
            subtitle: &progress.spec.subtitle,
            elapsed: progress.elapsed(now),
            explanation: None,
            phase: progress.phase(),
            percent: progress.percent(),
            estimated: false,
            detail: progress.detail(),
        };
        let actions = div()
            .flex_none()
            .when_some(progress.spec.stop.clone(), |actions, stop| {
                actions.child(
                    components::Button::new(
                        format!("hosted_progress_stop_{id}"),
                        stop.label().clone(),
                    )
                    .style(components::ButtonStyle::Transparent)
                    .borderless()
                    .on_click(theme, cx, move |_this, _e, _w, cx| stop.invoke(cx))
                    .debug_selector(move || format!("hosted_progress_stop_{id}")),
                )
            });
        self.render_progress_card(face, actions, window, cx)
    }

    /// The card fetch, pull and an extension's own work share.
    fn render_progress_card(
        &self,
        face: ProgressCardFace<'_>,
        actions: gpui::Div,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = AppTheme::current(cx);
        let ui_scale = crate::ui_scale::UiScale::current(cx).with_appearance(theme.metrics);
        let (selector, id) = (face.selector, face.id);
        let accent = theme.colors.accent.foreground;
        let inline_count = match (&face.percent, &face.detail) {
            (None, Some(OperationProgressDetail::Count(count))) => Some(*count),
            _ => None,
        };
        let detail = if inline_count.is_some() {
            None
        } else {
            face.detail.clone()
        };
        let fill_ratio =
            crate::view::clone_progress::clone_progress_fill_ratio(face.percent.unwrap_or(0));

        let content = div()
            .debug_selector(move || format!("{selector}_toast_{id}"))
            .w_full()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(Self::render_operation_progress_header(
                theme, ui_scale, &face, accent, actions,
            ))
            .when_some(face.explanation, |this, explanation| {
                this.child(div().text_size(theme.ui_text(14.0)).child(explanation))
            })
            .child(Self::render_operation_progress_phase_row(
                window,
                theme,
                &face,
                accent,
                inline_count,
            ))
            .child(
                components::progress_bar(
                    theme,
                    ui_scale,
                    fill_ratio,
                    with_alpha(accent, if theme.is_dark { 0.88 } else { 0.80 }),
                )
                .debug_selector(move || format!("{selector}_bar_{id}")),
            )
            .child(Self::render_operation_progress_detail_row(
                window,
                theme,
                (selector, id),
                detail,
            ));

        self.render_progress_shell(theme, ui_scale, content)
    }

    fn render_hook_progress_toast(
        &self,
        progress: &[HookProgressToast],
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = AppTheme::current(cx);
        let latest = progress
            .iter()
            .max_by_key(|progress| progress.operation.time)
            .expect("hook progress renderer requires at least one operation");
        let repo_id = latest.repo_id;
        let operation_id = latest.operation.id;
        let title = if progress.len() > 1 {
            format!("{} Git operations active", progress.len())
        } else if latest.operation.status == GitHookOperationStatus::Cancelling {
            "Stopping…".to_string()
        } else if let Some(hook_name) = latest.operation.active_hook_name() {
            format!("Running {hook_name} hook…")
        } else {
            format!("{} in progress…", latest.operation.label)
        };
        let ui_scale_percent = crate::ui_scale::current(cx).percent;
        let scaled_px = crate::ui_scale::scaler(ui_scale_percent);

        let open_button =
            components::Button::new(format!("hook_progress_open_{}", operation_id.0), "Open")
                .style(components::ButtonStyle::Outlined)
                .on_click(theme, cx, move |this, _e, window, cx| {
                    let root_view = this.root_view.clone();
                    let window_handle = window.window_handle();
                    cx.defer(move |cx| {
                        let _ = window_handle.update(cx, |_, window, cx| {
                            let _ = root_view.request(
                                RootRequest::open_centered(PopoverKind::HookActivity {
                                    repo_id,
                                    operation_id: Some(operation_id),
                                }),
                                Some(window),
                                cx,
                            );
                        });
                    });
                })
                .debug_selector(|| "hook_progress_open".to_string());

        progress_surface(theme)
            .debug_selector(|| "hook_progress_toast".to_string())
            .w(scaled_px(300.0))
            .min_w(scaled_px(300.0))
            .max_w(scaled_px(300.0))
            .flex()
            .items_center()
            .gap(scaled_px(10.0))
            .px(scaled_px(12.0))
            .py(scaled_px(10.0))
            .overflow_hidden()
            .child(svg_spinner(
                ("hook_progress_spinner", operation_id.0),
                theme.colors.accent.foreground,
                scaled_px(16.0),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(theme.ui_text(14.0))
                    .font_weight(FontWeight::BOLD)
                    .line_clamp(1)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(title),
            )
            .child(open_button)
            .into_any_element()
    }
}

impl ToastHost {
    /// The shell every toast shares: the status card, the close button in its
    /// corner and the fade/slide in and out.
    fn render_toast_frame(
        theme: AppTheme,
        ui_scale_percent: u32,
        max_width: Pixels,
        toast: &ToastState,
        message: impl IntoElement,
        close: impl IntoElement,
    ) -> AnyElement {
        let scaled_px = crate::ui_scale::scaler(ui_scale_percent);
        let leaving = toast.leaving;
        // A new id restarts the animation state for the fade-out.
        let (animation_id, duration) = if leaving {
            ("toast_leaving", toast_fade_out_duration())
        } else {
            ("toast", toast_fade_in_duration())
        };
        div()
            .relative()
            .child(components::toast(theme, ui_scale_percent, toast.kind, message).max_w(max_width))
            .child(
                div()
                    .absolute()
                    .top(scaled_px(12.0))
                    .right(scaled_px(10.0))
                    .child(close),
            )
            .with_animation(
                (animation_id, toast.id),
                Animation::new(duration).with_easing(gpui::quadratic),
                move |toast, delta| {
                    let (opacity, slide_x) = if leaving {
                        (1.0 - delta, -delta * TOAST_SLIDE_PX)
                    } else {
                        (delta, -(1.0 - delta) * TOAST_SLIDE_PX)
                    };
                    toast.opacity(opacity).relative().left(px(slide_x))
                },
            )
            .into_any_element()
    }

    /// A text toast's body: its title, the selectable message and the
    /// action buttons under them.
    fn render_text_toast_body(
        theme: AppTheme,
        ui_scale_percent: u32,
        toast_id: u64,
        title: Option<SharedString>,
        input: Entity<components::TextInput>,
        is_code_message: bool,
        actions: &[ToastAction],
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let scaled_px = crate::ui_scale::scaler(ui_scale_percent);
        let message_scroll = div()
            .id(("toast_message_scroll", toast_id))
            .max_h(scaled_px(200.0))
            .overflow_y_scroll()
            .child(
                div()
                    .when(is_code_message, |this| {
                        this.font_family(crate::font_preferences::EDITOR_MONOSPACE_FONT_FAMILY)
                            .bg(with_alpha(
                                theme.colors.surface.canvas,
                                if theme.is_dark { 0.28 } else { 0.75 },
                            ))
                            .rounded(px(theme.radii.row))
                            .px_2()
                            .py_1()
                    })
                    .child(input),
            );

        let action_buttons = (!actions.is_empty()).then(|| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .children(actions.iter().enumerate().map(|(ix, action)| {
                    let style = action.button_style();
                    let label = action.label();
                    let action = action.clone();
                    components::Button::new(format!("toast_action_{}_{}", toast_id, ix), label)
                        .style(style)
                        .on_click(theme, cx, move |this, _e, window, cx| {
                            this.handle_toast_action(toast_id, action.clone(), window, cx);
                        })
                }))
        });

        // As tall as the badge, so a one-line message centres on it.
        div()
            .flex()
            .flex_col()
            .gap(scaled_px(8.0))
            .child(
                div()
                    .min_h(scaled_px(components::TOAST_BADGE_PX))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(scaled_px(2.0))
                    .when_some(title, |this, title| {
                        this.child(
                            div()
                                .debug_selector(move || format!("toast_title_{toast_id}"))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                    })
                    .child(message_scroll),
            )
            .when_some(action_buttons, |this, buttons| this.child(buttons))
    }

    /// An error in brief: what failed, where the output starts, and Show for
    /// the rest.
    fn render_error_toast_body(
        theme: AppTheme,
        ui_scale_percent: u32,
        id: u64,
        notice: &ErrorNotice,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let scaled_px = crate::ui_scale::scaler(ui_scale_percent);
        let summary: SharedString = if notice.text.summary.is_empty() {
            "Error".into()
        } else {
            notice.text.summary.clone().into()
        };
        let show = components::Button::new(format!("toast_error_show_{id}"), "Show")
            .style(components::ButtonStyle::Outlined)
            .on_click(theme, cx, move |this, _e, window, cx| {
                this.open_error_details(id, window, cx);
            });
        let review = notice
            .actions
            .iter()
            .find_map(|action| match action {
                ErrorAction::ReviewLocalChanges { repo_id } => Some(*repo_id),
                _ => None,
            })
            .map(|repo_id| {
                components::Button::new(format!("toast_error_review_{id}"), "Review local changes")
                    .style(components::ButtonStyle::Filled)
                    .on_click(theme, cx, move |this, _e, window, cx| {
                        let Some(root) = this.root_view.clone() else {
                            return;
                        };
                        let window_handle = window.window_handle();
                        cx.defer(move |cx| {
                            let _ = window_handle.update(cx, |_root, window, cx| {
                                let _ = root.update(cx, |root, cx| {
                                    root.review_local_changes(repo_id, window, cx);
                                });
                            });
                        });
                    })
            });
        let retry_push = notice
            .actions
            .iter()
            .find_map(|action| match action {
                ErrorAction::RetryGitFlowPush { repo_id } => Some(*repo_id),
                _ => None,
            })
            .map(|repo_id| {
                components::Button::new(format!("toast_error_retry_push_{id}"), "Retry push")
                    .style(components::ButtonStyle::Filled)
                    .on_click(theme, cx, move |this, _e, _w, cx| {
                        if let Some(root) = this.root_view.as_ref().and_then(WeakEntity::upgrade) {
                            root.read(cx).store.dispatch(Msg::GitFlow(
                                super::panels::GitFlowResume::RetryPush.message(repo_id),
                            ));
                        }
                        this.remove_toast(id, cx);
                    })
                    .debug_selector(move || format!("toast_error_retry_push_{id}"))
            });
        div()
            .flex()
            .flex_col()
            .gap(scaled_px(2.0))
            .child(
                // As tall as the badge, so a one-line title centres on it.
                div()
                    .min_h(scaled_px(components::TOAST_BADGE_PX))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .line_clamp(2)
                            .text_ellipsis()
                            .overflow_hidden()
                            .child(summary),
                    )
                    .when(notice.count > 1, |row| {
                        row.child(
                            div()
                                .debug_selector(move || format!("toast_error_count_{id}"))
                                .flex_none()
                                .px(scaled_px(7.0))
                                .rounded(px(999.0))
                                .bg(with_alpha(
                                    theme.colors.foreground.primary,
                                    if theme.is_dark { 0.10 } else { 0.07 },
                                ))
                                .text_color(theme.colors.foreground.secondary)
                                .text_size(theme.ui_text(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .child(format!("×{}", notice.count)),
                        )
                    }),
            )
            .when_some(notice.text.preview(), |body, preview| {
                body.child(
                    div()
                        .text_size(theme.ui_text(13.0))
                        .text_color(theme.colors.foreground.secondary)
                        .line_clamp(2)
                        .text_ellipsis()
                        .overflow_hidden()
                        .child(preview.to_string()),
                )
            })
            .child(
                div()
                    .pt(scaled_px(8.0))
                    .flex()
                    .items_center()
                    .gap_2()
                    .children(review)
                    .children(retry_push)
                    .child(show),
            )
    }

    /// Error toasts do not expire. Keep those pushed out of the stack reachable
    /// without collecting the entire list of hidden error IDs on each render.
    fn render_hidden_error_button(
        &self,
        visible: usize,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let mut hidden = self
            .toasts
            .iter()
            .rev()
            .skip(visible)
            .filter(|toast| matches!(toast.body, ToastBody::Error(_)));
        let first = hidden.next()?.id;
        let count = 1 + hidden.count();
        let label = if count == 1 {
            "+1 more error".to_string()
        } else {
            format!("+{count} more errors")
        };
        Some(
            div()
                .bg(theme.colors.surface.raised)
                .border_1()
                .border_color(theme.colors.stroke.default)
                .rounded(px(theme.radii.popover))
                .child(
                    components::Button::new("toast_more_errors", label)
                        .style(components::ButtonStyle::Transparent)
                        .on_click(theme, cx, move |this, _e, window, cx| {
                            this.open_error_details(first, window, cx);
                        }),
                )
                .into_any_element(),
        )
    }
}

impl Render for ToastHost {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        #[cfg(any(test, feature = "benchmarks"))]
        {
            self.render_count += 1;
        }
        let shows_hook_progress = |progress: &HookProgressToast| {
            progress.operation.command.is_none()
                && self.hook_activity_dialog_repo != Some(progress.repo_id)
        };
        // Decide "nothing to show" before cloning anything: this renders every
        // frame of the app's life, almost always empty.
        if self.toasts.is_empty()
            && self.clone_progress.is_none()
            && self.submodule_add_progress.is_empty()
            && !self.hook_progress.iter().any(&shows_hook_progress)
            && self.operation_progress.is_empty()
            && self.hosted_progress.is_empty()
            && self.maintenance_recommendations.is_empty()
            && self.prompts.is_empty()
        {
            return div().into_any_element();
        }
        let now = std::time::SystemTime::now();
        let hook_progress = self
            .hook_progress
            .iter()
            .filter(|progress| shows_hook_progress(progress))
            .cloned()
            .collect::<Vec<_>>();
        let theme = AppTheme::current(cx);
        let ui_scale_percent = crate::ui_scale::current(cx).percent;
        let scaled_px = crate::ui_scale::scaler(ui_scale_percent);

        let mut progress_toasts = Vec::new();
        if let Some(progress) = self.clone_progress.clone() {
            progress_toasts.push(self.render_clone_progress_toast(progress, window, cx));
        }
        progress_toasts.extend(self.submodule_add_progress.iter().enumerate().map(
            |(ix, progress)| self.render_submodule_add_progress_toast(ix as u64, progress, cx),
        ));
        if !hook_progress.is_empty() {
            progress_toasts.push(self.render_hook_progress_toast(&hook_progress, cx));
        }
        for recommendation in self.maintenance_recommendations.clone() {
            progress_toasts.push(self.render_maintenance_recommendation(&recommendation, cx));
        }
        for progress in self
            .operation_progress
            .iter()
            .filter(|progress| {
                progress.is_visible(now)
                    && (progress.command.is_none()
                        || self.hook_activity_dialog_repo != Some(progress.repo_id))
            })
            .cloned()
            .collect::<Vec<_>>()
        {
            progress_toasts.push(self.render_operation_progress_toast(&progress, now, window, cx));
        }
        for progress in self
            .hosted_progress
            .iter()
            .filter(|progress| !progress.is_released())
        {
            progress_toasts.push(self.render_hosted_progress_toast(progress, now, window, cx));
        }
        let (max_width, max_height) = Self::layer_room(window, ui_scale_percent);
        // Nearest the corner: the toasts the user has to act on.
        progress_toasts.extend(self.render_prompt_toasts(max_width, max_height, cx));
        let has_progress = !progress_toasts.is_empty();
        let max_other = if has_progress { 2 } else { 3 };
        let more_errors = self.render_hidden_error_button(max_other, theme, cx);
        let mut children = self
            .toasts
            .iter()
            .rev()
            .take(max_other)
            .map(move |t| {
                let toast_id = t.id;
                let dismiss_behavior = t.dismiss_behavior.clone();
                let close = components::Button::new(format!("toast_close_{}", t.id), "")
                    .start_slot(svg_icon(
                        "icons/generic_close.svg",
                        theme.colors.foreground.secondary,
                        scaled_px(12.0),
                    ))
                    .style(components::ButtonStyle::Transparent)
                    .on_click(theme, cx, move |this, _e: &ClickEvent, _w, cx| {
                        this.dismiss_toast(toast_id, dismiss_behavior.clone(), cx);
                    })
                    .gitcomet_tooltip(theme, "Dismiss notification".into());

                let body = match &t.body {
                    ToastBody::Text {
                        title,
                        input,
                        is_code_message,
                    } => Self::render_text_toast_body(
                        theme,
                        ui_scale_percent,
                        toast_id,
                        title.clone(),
                        input.clone(),
                        *is_code_message,
                        &t.actions,
                        cx,
                    ),
                    ToastBody::Error(notice) => {
                        Self::render_error_toast_body(theme, ui_scale_percent, toast_id, notice, cx)
                    }
                };
                Self::render_toast_frame(theme, ui_scale_percent, max_width, t, body, close)
            })
            .collect::<Vec<_>>();
        children.extend(more_errors);
        children.extend(progress_toasts);

        let stack = div()
            .id("toast_stack")
            .debug_selector(|| "toast_stack".to_owned())
            .on_any_mouse_down(|_e, _w, cx| cx.stop_propagation())
            .occlude()
            .flex()
            .flex_col()
            .items_start()
            .gap(scaled_px(12.0))
            .children(children);
        if self.root_view.is_none() {
            return stack.into_any_element();
        }
        Self::layer(ui_scale_percent)
            .child(stack)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests;
