//! The user's templates for `.gitignore` and `.gitattributes`: where they are,
//! and the offer to add one to a repository that was just initialized.

use super::extension_host::entry_decision;
use super::mod_helpers::ToastAction;
use super::repo_open::{Awaited, AwaitedRepository};
use super::{GitCometView, RepoId};
use gitcomet_core::repository_templates::{ListedTemplate, list};
use gitcomet_extension_api::{EntryOrigin, GateDecision};
use gpui::App;
use gpui::context::AppContextTask as _;
use std::path::{Path, PathBuf};

/// The folder the templates are in, or `None` where its location is unknown.
/// Set at launch.
pub(crate) struct TemplatesFolder(pub(crate) Option<PathBuf>);

gitcomet_ui_kit::global_state!(TemplatesFolder);

pub(super) fn folder(cx: &App) -> Option<PathBuf> {
    cx.try_read_global::<TemplatesFolder>()?.0.clone()
}

impl GitCometView {
    /// Offers a template once the new repository at `workdir` is open.
    pub(super) fn offer_templates_when_open(&mut self, workdir: &Path, cx: &App) {
        let workdir = super::normalize_bootstrap_repo_path(workdir.to_path_buf());
        // A denied open never reports back, so nothing would end the wait.
        let allowed = entry_decision(&workdir, EntryOrigin::Chooser, cx) == GateDecision::Allow;
        self.after_opening.template_offer =
            allowed.then(|| AwaitedRepository::new(workdir, &self.store));
    }

    pub(super) fn sync_template_offer(&mut self, switched: bool, cx: &mut gpui::Context<Self>) {
        let Some(repository) = &self.after_opening.template_offer else {
            return;
        };
        match repository.progress(&self.state, switched) {
            Awaited::Opening => return,
            Awaited::Open(repo_id) => self.offer_templates(repo_id, cx),
            Awaited::Gone => {}
        }
        self.after_opening.template_offer = None;
    }

    fn offer_templates(&mut self, repo_id: RepoId, cx: &mut gpui::Context<Self>) {
        let Some(folder) = folder(cx) else {
            return;
        };
        let usable = cx.background_spawn(async move {
            let usable = |listed: &ListedTemplate| listed.template.is_ok();
            list(&folder).is_ok_and(|listed| listed.iter().any(usable))
        });
        cx.spawn(async move |view, cx| {
            if !usable.await {
                return;
            }
            let _ = view.update(cx, |view, cx| {
                if view.state.repos.iter().any(|repo| repo.id == repo_id) {
                    view.toast_host.update(cx, |host, cx| {
                        host.push_offer(
                            repo_id,
                            "Start this repository with your ignore or attributes templates?"
                                .to_owned(),
                            ToastAction::AddRepositoryTemplates { repo_id },
                            cx,
                        );
                    });
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests;
