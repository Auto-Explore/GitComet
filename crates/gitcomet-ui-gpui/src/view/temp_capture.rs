// TEMP-CAPTURE: opens a popover or toast for screenshots; never committed.
use super::*;

impl GitCometView {
    pub(crate) fn temp_capture(window: &mut Window, cx: &mut gpui::Context<Self>) {
        let Ok(which) = std::env::var("GITCOMET_TEMP_POPOVER") else {
            return;
        };
        let mark = std::env::var("GITCOMET_TEMP_MARK").ok();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(500))
                    .await;
                let done = this
                    .update_in(cx, |this, window, cx| {
                        let Some(repo) = this.active_repo() else {
                            return false;
                        };
                        if !matches!(repo.branches, Loadable::Ready(_))
                            || !matches!(repo.git_flow, Loadable::Ready(_))
                            || !matches!(repo.status, Loadable::Ready(_))
                        {
                            return false;
                        }
                        let id = repo.id;
                        let (arg_kind, arg) = which.split_once(':').unwrap_or((which.as_str(), ""));
                        let kind = match arg_kind {
                            "none" => None,
                            "undo-toast" => {
                                let summary =
                                    std::env::var("GITCOMET_TEMP_SUMMARY").unwrap_or_default();
                                this.toast_host.update(cx, |host, cx| {
                                    host.push_success_toast(
                                        summary.replace("\\n", "\n"),
                                        vec![ToastAction::UndoGitFlowFinish { repo_id: id }],
                                        cx,
                                    )
                                });
                                None
                            }
                            "setup" => Some(GitFlowPopoverKind::Setup),
                            "settings" => Some(GitFlowPopoverKind::Settings),
                            "menu" => Some(GitFlowPopoverKind::NextActionMenu),
                            "abort" => Some(GitFlowPopoverKind::AbortConfirm),
                            "undo" => Some(GitFlowPopoverKind::UndoConfirm),
                            "finish" => Some(GitFlowPopoverKind::Finish {
                                branch: arg.to_owned(),
                            }),
                            "update" => Some(GitFlowPopoverKind::Update {
                                branch: arg.to_owned(),
                            }),
                            "integrate" => Some(GitFlowPopoverKind::Integrate {
                                branch: arg.to_owned(),
                            }),
                            "start" => {
                                let config = match &repo.git_flow {
                                    Loadable::Ready(s) => s.config.clone(),
                                    _ => None,
                                };
                                let Some(config) = config else { return true };
                                let (type_id, name) = arg.split_once('=').unwrap_or((arg, ""));
                                let Some(topic) = config.topics.iter().find(|t| t.id == type_id)
                                else {
                                    return true;
                                };
                                Some(GitFlowPopoverKind::start(topic, name.to_owned()))
                            }
                            _ => None,
                        };
                        if let Some(kind) = kind {
                            this.open_popover_centered(PopoverKind::git_flow(id, kind), window, cx);
                        }
                        if let Some(mark) = &mark {
                            let _ = std::fs::write(mark, "ready");
                        }
                        true
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        })
        .detach();
    }
}
