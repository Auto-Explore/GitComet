//! Commit metadata in the details pane: author row, find highlights and the
//! linkified message.

use super::*;
use crate::view::commit_message_text::{
    TextHighlights, commit_link_style, commit_message_summary_highlights,
};
use crate::view::panes::history::find::{
    CommitDetailsFindHighlights, history_find_detail_highlights,
};

type MessageLinks = Arc<[components::MessageLink]>;
type CommitMessageLinkHighlights = (TextHighlights, MessageLinks);

/// The name the author row shows: the author's name, or the email without one.
pub(super) fn commit_details_author_display_name(
    details: &gitcomet_core::domain::CommitDetails,
) -> &str {
    if details.author_name.is_empty() {
        &details.author_email
    } else {
        &details.author_name
    }
}

/// The signature chip shown beside the commit author.
///
/// Needs its own `.id()`: a stateless div computes the hover style and throws
/// it away, and the tooltip would never attach.
pub(super) fn commit_details_signature_badge(
    theme: AppTheme,
    signature: &gitcomet_core::domain::CommitSignature,
) -> gpui::Stateful<Div> {
    let badge = crate::view::commit_signature::signature_badge(theme, signature);
    div()
        .id("commit_details_signature_badge")
        .debug_selector(|| "commit_details_signature_badge".to_string())
        .flex()
        .flex_none()
        .items_center()
        .gap_1()
        .px_1()
        .rounded(px(theme.radii.control))
        .border_1()
        .border_color(badge.palette.border)
        .bg(badge.palette.background)
        .child(
            gpui::svg()
                .path(badge.icon)
                .size(theme.ui_text(12.0))
                .flex_shrink_0()
                .text_color(badge.palette.foreground)
                .debug_selector(|| "commit_details_signature_icon".to_string()),
        )
        .child(
            div()
                .text_size(theme.ui_text(12.0))
                .text_color(badge.palette.foreground)
                .whitespace_nowrap()
                .child(badge.label),
        )
        .gitcomet_tooltip(theme, badge.tooltip)
}

fn commit_message_link_highlights(
    message: &str,
    theme: AppTheme,
    max_id_len: usize,
) -> CommitMessageLinkHighlights {
    use crate::text_selection::MessageLinkKind;

    let style = commit_link_style(theme);
    let found = crate::text_selection::commit_message_link_ranges(message, max_id_len);
    let highlights = found
        .iter()
        .map(|link| (link.range.clone(), style))
        .collect::<Vec<_>>();
    let links = found
        .into_iter()
        .map(|link| {
            let text = &message[link.range.clone()];
            let target = match link.kind {
                MessageLinkKind::CommitSha => components::LinkTarget::Commit {
                    commit_id: CommitId(text.to_ascii_lowercase().into()),
                },
                MessageLinkKind::Url => components::LinkTarget::Url(text.to_owned().into()),
            };
            components::MessageLink {
                range: link.range,
                target,
            }
        })
        .collect::<Vec<_>>();

    (highlights, Arc::from(links))
}

impl DetailsPaneView {
    /// The history card has its own demand for stash actions, independent
    /// of whether the sidebar section is open or visible.
    pub(in crate::view) fn request_selected_stash(&self) {
        if let Some(repo) = self.active_repo()
            && matches!(repo.open, Loadable::Ready(()))
            && matches!(repo.stashes, Loadable::NotLoaded)
            && let Some(id) = &repo.history_state.selected_commit
            && self.commit_is_stash(id)
        {
            self.store.dispatch(Msg::LoadStashes { repo_id: repo.id });
        }
    }

    /// The listed stash whose commit is `id`.
    pub(super) fn listed_stash(&self, id: &CommitId) -> Option<&gitcomet_core::domain::StashEntry> {
        match &self.active_repo()?.stashes {
            Loadable::Ready(stashes) => stashes.iter().find(|stash| &stash.id == id),
            _ => None,
        }
    }

    /// Whether commit `id` is a stash: listed, or, before the list loads,
    /// shaped like one, as the history rows decide.
    pub(super) fn commit_is_stash(&self, id: &CommitId) -> bool {
        self.listed_stash(id).is_some()
            || self.active_repo().is_some_and(|repo| {
                matches!(
                    &repo.history_state.commit_details,
                    Loadable::Ready(details) if &details.id == id
                        && gitcomet_core::history_find::is_probable_stash_summary(
                            details.parent_ids.len(),
                            details.message.split('\n').next().unwrap_or_default(),
                        )
                )
            })
    }

    /// What the history find query matched in `details`. The row is matched on
    /// its displayed summary, so the ranges are found there and mapped back
    /// into the raw message the pane shows.
    pub(super) fn commit_details_find_highlights(
        &self,
        details: &gitcomet_core::domain::CommitDetails,
    ) -> CommitDetailsFindHighlights {
        let summary = details.message.split('\n').next().unwrap_or_default();
        let listed = self
            .listed_stash(&details.id)
            .map(|stash| stash.message.as_ref());
        let row_summary = if listed.is_some()
            || gitcomet_core::history_find::is_probable_stash_summary(
                details.parent_ids.len(),
                summary,
            ) {
            gitcomet_core::history_find::stash_row_summary(listed, summary)
        } else {
            summary
        };
        history_find_detail_highlights(
            self.history_find_query.as_ref(),
            details.id.as_ref(),
            &details.message,
            commit_details_author_display_name(details),
            row_summary,
        )
        .unwrap_or_default()
    }

    pub(super) fn sync_commit_details_message_input(
        &mut self,
        message: &str,
        max_id_len: usize,
        theme: AppTheme,
        repo_id: RepoId,
        find_matches: &[std::ops::Range<usize>],
        cx: &mut gpui::Context<Self>,
    ) {
        let (mut highlights, links) = commit_message_link_highlights(message, theme, max_id_len);
        let mut merged = commit_message_summary_highlights(message, theme, &highlights);
        merged.append(&mut highlights);
        merged.sort_by_key(|(range, _)| range.start);
        let merged = crate::text_runs::overlay_highlights(
            merged,
            find_matches,
            crate::view::rows::query_highlight_style(theme),
        );
        self.commit_details_message_input.update(cx, |input, cx| {
            if input.text() != message {
                input.set_text(message.to_string(), cx);
            }
            input.set_highlights(merged, cx);
        });
        self.commit_details_message_link_menu
            .update(cx, |menu, cx| {
                menu.sync(
                    self.commit_details_message_input.clone(),
                    repo_id,
                    links,
                    "commit_details_message_link_menu",
                    cx,
                );
            });
    }

    pub(super) fn sync_retained_commit_details_message_input(
        &mut self,
        message: &str,
        find_matches: &[std::ops::Range<usize>],
        cx: &mut gpui::Context<Self>,
    ) {
        let theme = AppTheme::current(cx);
        let highlights = crate::text_runs::overlay_highlights(
            commit_message_summary_highlights(message, theme, &[]),
            find_matches,
            crate::view::rows::query_highlight_style(theme),
        );
        self.commit_details_message_input.update(cx, |input, cx| {
            if input.text() != message {
                input.set_text(message.to_string(), cx);
            }
            input.set_highlights(highlights, cx);
        });
        self.commit_details_message_link_menu
            .update(cx, |menu, cx| {
                menu.sync(
                    self.commit_details_message_input.clone(),
                    RepoId(0),
                    Arc::<[components::MessageLink]>::from([]),
                    "commit_details_message_link_menu",
                    cx,
                );
            });
    }

    /// Commit message shown in the details pane: a scrollable block whose
    /// summary line is emphasized and whose SHA references are linkified.
    pub(super) fn commit_details_message_view(
        &self,
        theme: AppTheme,
        repo_id: RepoId,
    ) -> AnyElement {
        components::ScrollContainer::vertical(
            ("commit_details_message_scroll_surface", repo_id.0),
            ("commit_details_message_scrollbar", repo_id.0),
            self.commit_scroll.clone(),
            self.ui_scale().px(COMMIT_DETAILS_MESSAGE_MAX_HEIGHT_PX),
        )
        .container_id(("commit_details_message_container", repo_id.0))
        .debug_selector("commit_details_message_scroll_surface")
        .render(theme, self.commit_details_message_link_menu.clone())
    }
}
