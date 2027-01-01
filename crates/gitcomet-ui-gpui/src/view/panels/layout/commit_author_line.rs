//! Who the commit will be from, under the commit message.

use super::DetailsPaneView;
use crate::theme::AppTheme;
use crate::view::GitCometTooltipExt as _;
use crate::view::components::{TextTruncationProfile, TruncatedText};
use gitcomet_core::commit_identity::{CommitAuthorSource, CommitAuthors, CommitIdentity};
use gitcomet_state::model::{AppState, RepoState};
use gpui::prelude::*;
use gpui::{Context, Div, SharedString, Stateful, div, px};
use std::{cell::Cell, rc::Rc};

/// What the line says for one commit.
#[derive(Debug, Eq, PartialEq)]
struct CommitAuthorLine {
    text: SharedString,
    /// What the text leaves out. `None` when it says everything.
    details: Option<SharedString>,
    /// Git would refuse to commit.
    missing: bool,
}

impl CommitAuthorLine {
    fn new(authors: &CommitAuthors, amend: bool) -> Self {
        let commit = match authors.for_commit(amend) {
            Ok(commit) => commit,
            Err(reason) => {
                return Self {
                    text: "Set user.name and user.email to commit".into(),
                    details: Some(
                        format!(
                            "Git needs a name and an email for every commit. Set them in \
                             Git's configuration.\nGit says: {reason}"
                        )
                        .into(),
                    ),
                    missing: true,
                };
            }
        };
        let author = format!("Author: {}", identity_text(commit.author));
        let kept = match commit.source {
            CommitAuthorSource::User => None,
            CommitAuthorSource::AmendedCommit => {
                Some("Amending keeps the previous commit's author.")
            }
            CommitAuthorSource::PickedCommit => {
                Some("The cherry-pick keeps the picked commit's author.")
            }
        };
        let committer = (commit.committer != commit.author)
            .then(|| format!("Committer: {}", identity_text(commit.committer)));
        let details = (kept.is_some() || committer.is_some()).then(|| {
            let lines = [kept, Some(author.as_str()), committer.as_deref()];
            let lines: Vec<&str> = lines.into_iter().flatten().collect();
            lines.join("\n").into()
        });
        Self {
            text: author.into(),
            details,
            missing: false,
        }
    }
}

fn identity_text(identity: &CommitIdentity) -> String {
    format!("{} <{}>", identity.name, identity.email)
}

/// Where the line goes. It keeps its height while there is nothing to say, so
/// that an answer does not move what is around it.
pub(in crate::view::panels) struct CommitAuthorSlot(Option<CommitAuthorLine>);

impl CommitAuthorSlot {
    /// `None` when a product chooses the identity.
    pub(in crate::view::panels) fn for_commit(
        state: &AppState,
        repo: Option<&RepoState>,
        amend: bool,
    ) -> Option<Self> {
        (!state.commit_identity_resolver_installed).then(|| {
            Self(
                repo.and_then(|repo| repo.commit_authors.as_deref())
                    .map(|authors| CommitAuthorLine::new(authors, amend)),
            )
        })
    }

    /// The caller sets the inset, to line up with its message.
    pub(in crate::view::panels) fn render<V: 'static>(
        self,
        id: &'static str,
        theme: AppTheme,
        cx: &Context<V>,
    ) -> Stateful<Div> {
        let suffix = if self.0.is_some() { "" } else { "_empty" };
        let line = self.0.unwrap_or_else(|| CommitAuthorLine {
            text: "\u{a0}".into(),
            details: None,
            missing: false,
        });
        let color = if line.missing {
            theme.colors.status.warning.foreground
        } else {
            theme.colors.foreground.secondary
        };
        let cut = Rc::new(Cell::new(false));
        // Cut in the middle: the domain tells one person's accounts apart.
        let text = TruncatedText::new(line.text.clone(), theme.ui_text(12.0))
            .profile(TextTruncationProfile::Middle)
            .text_color(color)
            .report_truncation(Rc::clone(&cut));
        div()
            .id(id)
            .debug_selector(move || format!("{id}{suffix}"))
            .flex()
            .w_full()
            .min_w(px(0.0))
            .child(text.render(cx))
            .gitcomet_live_tooltip(theme, move || {
                let cut_text = || cut.get().then(|| line.text.clone());
                line.details.clone().or_else(cut_text)
            })
    }
}

impl DetailsPaneView {
    pub(super) fn commit_author_line(
        &self,
        amend: bool,
        theme: AppTheme,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let slot = CommitAuthorSlot::for_commit(&self.state, self.active_repo(), amend)?;
        Some(slot.render("commit_author_line", theme, cx).px_3())
    }
}

#[cfg(test)]
mod tests {
    use super::{CommitAuthorLine, CommitAuthors, CommitIdentity};
    use gitcomet_core::commit_identity::CommitIdentityState;

    fn identity(name: &str) -> CommitIdentity {
        CommitIdentity {
            name: name.into(),
            email: format!("{name}@example.invalid"),
        }
    }

    #[test]
    fn the_details_say_why_an_author_is_kept_and_who_commits() {
        let mut authors = CommitAuthors {
            author: CommitIdentityState::Known(identity("me")),
            committer: CommitIdentityState::Known(identity("me")),
            picked: None,
            amended: Some(identity("other")),
        };
        let line = CommitAuthorLine::new(&authors, false);
        assert_eq!(line.text.as_ref(), "Author: me <me@example.invalid>");
        assert_eq!(line.details, None, "the line says it all");
        let line = CommitAuthorLine::new(&authors, true);
        assert_eq!(line.text.as_ref(), "Author: other <other@example.invalid>");
        assert_eq!(
            line.details.unwrap().as_ref(),
            "Amending keeps the previous commit's author.\n\
             Author: other <other@example.invalid>\n\
             Committer: me <me@example.invalid>"
        );
        authors.picked = Some(identity("picked"));
        assert!(
            CommitAuthorLine::new(&authors, false)
                .details
                .unwrap()
                .starts_with("The cherry-pick keeps the picked commit's author.\nAuthor: picked ")
        );
    }
}
