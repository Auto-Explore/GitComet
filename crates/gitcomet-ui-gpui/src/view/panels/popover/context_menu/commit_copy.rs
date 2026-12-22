use super::{PopoverHost, RepoId, components};
use gitcomet_core::services::{CancellationToken, GitRepository};

struct PendingCommitCopy {
    cancellation: CancellationToken,
    _on_close: gpui::Subscription,
}
gitcomet_ui_kit::global_state!(PendingCommitCopy);

impl Drop for PendingCommitCopy {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

impl PopoverHost {
    /// Reads text from the repository in the background and copies it, unless
    /// something else was copied or another commit copy started meanwhile.
    pub(super) fn copy_from_commits(
        &mut self,
        repo_id: RepoId,
        subject: &'static str,
        failure: &'static str,
        read: impl FnOnce(&dyn GitRepository, &CancellationToken) -> anyhow::Result<String>
        + Send
        + 'static,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(repo) = self.state.repos.iter().find(|repo| repo.id == repo_id) else {
            self.warn_repository_gone(cx);
            return;
        };
        let lifetime = repo.lifetime();
        let request = self.store.repository_read(repo_id, lifetime);
        let cancellation = CancellationToken::new();
        let on_close = cx.on_release(|_, cx| {
            gitcomet_ui_kit::globals::remove::<PendingCommitCopy>(cx);
        });
        gitcomet_ui_kit::globals::set(
            cx,
            PendingCommitCopy {
                cancellation: cancellation.clone(),
                _on_close: on_close,
            },
        );
        let clipboard_before = crate::clipboard::snapshot(cx);
        cx.spawn(async move |host, cx| {
            let Some(result) = request
                .run(cancellation.clone(), move |repo, token| {
                    let repo = repo.ok_or_else(|| anyhow::anyhow!("The repository was closed."))?;
                    read(repo, token)
                })
                .await
            else {
                return;
            };
            let _ = host.update(cx, |host, cx| {
                if cancellation.is_cancelled() {
                    return;
                }
                gitcomet_ui_kit::globals::remove::<PendingCommitCopy>(cx);
                if !host
                    .state
                    .repos
                    .iter()
                    .any(|repo| repo.id == repo_id && repo.lifetime() == lifetime)
                {
                    return;
                }
                match result {
                    Ok(text) => clipboard_before.copy_text_if_unchanged(
                        host.window_id,
                        text,
                        crate::clipboard::CopySource::ContextMenu,
                        subject,
                        cx,
                    ),
                    Err(error) if clipboard_before.is_current(cx) => host.push_toast(
                        components::ToastKind::Error,
                        format!("{failure} {error}"),
                        cx,
                    ),
                    Err(_) => {}
                }
            });
        })
        .detach();
    }
}
