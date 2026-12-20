use super::{
    AppTheme, CancellationToken, CheckState, DiffArea, Draft, Loadable, PopoverHost, Selection,
    StashSnapshot, Window, components,
};
use gpui::{Div, div, prelude::*, px};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(super) struct Watch {
    revision: Option<u64>,
    checking: bool,
    notice: Option<Notice>,
}

impl Watch {
    pub(super) fn new(revision: u64) -> Self {
        Self {
            revision: Some(revision),
            checking: false,
            notice: None,
        }
    }
}

enum Notice {
    Unavailable(String),
    Updated {
        snapshot: StashSnapshot,
        paths: BTreeSet<PathBuf>,
    },
}

impl Notice {
    fn compare(old: &StashSnapshot, snapshot: StashSnapshot) -> Option<Self> {
        if *old == snapshot {
            return None;
        }
        let paths: BTreeSet<_> = old
            .files
            .iter()
            .filter_map(|(path, file)| (snapshot.files.get(path) != Some(file)).then_some(path))
            .chain(
                snapshot
                    .files
                    .keys()
                    .filter(|path| !old.files.contains_key(*path)),
            )
            .cloned()
            .collect();
        Some(Self::Updated { snapshot, paths })
    }
}

impl PopoverHost {
    pub(in super::super) fn sync_stash_changes(&mut self, cx: &mut gpui::Context<Self>) {
        self.check_stash_changes(false, cx);
    }

    pub(super) fn recheck_stash_changes(&mut self, cx: &mut gpui::Context<Self>) {
        self.check_stash_changes(true, cx);
    }

    fn check_stash_changes(&mut self, force: bool, cx: &mut gpui::Context<Self>) {
        let Some(state) = self.stash_prompt.as_mut() else {
            return;
        };
        let Some(revision) = state
            .repo(&self.state)
            .map(|repo| repo.external_checkout_rev)
        else {
            return;
        };
        let Loadable::Ready(draft) = &mut state.draft else {
            return;
        };
        if force {
            draft.watch.revision = None;
        }
        if state.submitting || draft.watch.checking || draft.watch.revision == Some(revision) {
            return;
        }
        draft.watch.checking = true;
        draft.watch.revision = Some(revision);
        if draft.watch.notice.is_some() {
            cx.notify();
        }
        let request = self.store.repository_read(state.repo_id, state.lifetime);
        let cancellation = state.cancellation.clone();
        let previous = Arc::clone(&draft.snapshot);
        let commit = state.commit.is_some();
        cx.spawn(async move |host, cx| {
            let Some(notice) = request
                .run(cancellation.clone(), move |repository, token| {
                    let Some(repo) = repository else {
                        return Some(Notice::Unavailable("Repository unavailable.".into()));
                    };
                    let snapshot = if commit {
                        repo.commit_selection_snapshot(token)
                    } else {
                        repo.stash_snapshot(token)
                    };
                    match snapshot {
                        Ok(snapshot) => Notice::compare(&previous, snapshot),
                        Err(error) => Some(Notice::Unavailable(error.to_string())),
                    }
                })
                .await
            else {
                return;
            };
            let _ = host.update(cx, |host, cx| {
                if cancellation.is_cancelled() {
                    return;
                }
                let Some(state) = host.stash_prompt.as_mut() else {
                    return;
                };
                let latest = state
                    .repo(&host.state)
                    .map(|repo| repo.external_checkout_rev);
                let Loadable::Ready(draft) = &mut state.draft else {
                    return;
                };
                draft.watch.checking = false;
                if draft.watch.revision != latest {
                    host.sync_stash_changes(cx);
                } else if !state.submitting && (notice.is_some() || draft.watch.notice.is_some()) {
                    draft.watch.notice = notice;
                    draft.notify_preview(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(in super::super) fn refresh_stash(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(state) = self.stash_prompt.as_mut() else {
            return;
        };
        let Loadable::Ready(draft) = &mut state.draft else {
            return;
        };
        if state.submitting || draft.watch.checking {
            return;
        }
        if matches!(draft.watch.notice, Some(Notice::Unavailable(_))) {
            self.recheck_stash_changes(cx);
            return;
        }
        let Some(Notice::Updated { snapshot, paths }) = draft.watch.notice.take() else {
            return;
        };
        state.cancellation.cancel();
        state.cancellation = CancellationToken::new();
        state.error = None;
        draft.checking = false;
        let reopen = draft.refresh(snapshot, &paths, cx);
        if let Some((path, area)) = reopen {
            self.open_stash_file(path, area, window, cx);
        }
        self.check_stash_sides(cx);
        cx.notify();
    }
}

impl Draft {
    pub(super) fn has_change_notice(&self) -> bool {
        self.watch.notice.is_some()
    }

    pub(super) fn path_changed(&self, path: &Path) -> bool {
        matches!(&self.watch.notice, Some(Notice::Updated { paths, .. }) if paths.contains(path))
    }

    pub(super) fn stale_selection_reason(&self) -> Option<&'static str> {
        match self.watch.notice.as_ref()? {
            Notice::Unavailable(_) => Some("Retry the check for changes before stashing."),
            Notice::Updated { snapshot, paths } => (snapshot.head != self.snapshot.head
                || paths
                    .iter()
                    .any(|path| self.selection.file_state(path) != CheckState::Clear))
            .then_some("Refresh the changed files and review the selection."),
        }
    }

    fn refresh(
        &mut self,
        snapshot: StashSnapshot,
        paths: &BTreeSet<PathBuf>,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> Option<(PathBuf, DiffArea)> {
        let head_changed = snapshot.head != self.snapshot.head;
        if head_changed {
            self.selection = Selection::default();
        } else {
            for path in paths {
                self.selection.remove(path);
            }
        }
        self.snapshot = Arc::new(snapshot);
        self.populate_sections();
        self.notify_preview(cx);
        let (path, _) = self.active.as_ref()?;
        if !head_changed && !paths.contains(path) && self.preview.ready().is_some() {
            return None;
        }
        self.clear_preview(cx);
        let (path, area) = self.active.take()?;
        let file = self.snapshot.files.get(&path)?;
        let area = match (file.staged, file.unstaged) {
            (Some(_), Some(_)) => area,
            (Some(_), None) => DiffArea::Staged,
            (None, Some(_)) => DiffArea::Unstaged,
            (None, None) => return None,
        };
        Some((path, area))
    }
}

impl Notice {
    fn message(&self, draft: &Draft) -> (Option<&Path>, String) {
        let (paths, snapshot) = match self {
            Self::Unavailable(error) => {
                return (None, format!("Could not check for changes. {error}"));
            }
            Self::Updated { paths, snapshot } => (paths, snapshot),
        };
        if snapshot.head != draft.snapshot.head {
            return (
                None,
                "HEAD changed. Refresh will clear all selections.".into(),
            );
        }
        if paths.len() == 1
            && let Some(path) = paths.first()
        {
            let message = if !draft.snapshot.files.contains_key(path) {
                "has new changes. Refresh to review them."
            } else if !snapshot.files.contains_key(path) {
                "has no pending changes. Refresh to update the list."
            } else if draft.stale_selection_reason().is_some() {
                "changed on disk. Refresh will uncheck this file."
            } else {
                "changed on disk. Refresh to review it."
            };
            return (Some(path), message.into());
        }
        let mut message = format!("{} files changed on disk.", paths.len());
        if draft.stale_selection_reason().is_some() {
            message.push_str(" Refresh will uncheck the affected files.");
        } else {
            message.push_str(" Refresh to review them.");
        }
        (None, message)
    }
}

impl PopoverHost {
    pub(super) fn stash_change_notice(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Option<Div> {
        let state = self.stash_prompt.as_deref()?;
        let draft = state.draft.ready()?;
        let notice = draft.watch.notice.as_ref()?;
        let action = match notice {
            Notice::Unavailable(_) => "Retry",
            Notice::Updated { .. } => "Refresh",
        };
        let (path, message) = notice.message(draft);
        let text = div()
            .min_w(px(0.0))
            .flex_1()
            .flex()
            .items_center()
            .gap_1()
            .when_some(path, |row, path| {
                row.child(
                    components::TruncatedText::path(
                        path.display().to_string(),
                        theme.ui_text(13.0),
                    )
                    .id("stash_external_path")
                    .text_color(theme.colors.foreground.primary)
                    .flex(components::TruncatedTextFlex::Shrink)
                    .full_text_tooltip(self.tooltip_host.clone())
                    .render(cx),
                )
            })
            .child(
                div()
                    .when(path.is_some(), |label| label.flex_none())
                    .line_clamp(2)
                    .overflow_hidden()
                    .child(message),
            );
        Some(
            div()
                .debug_selector(|| "stash_external_notice".to_owned())
                .mx_2()
                .my_1()
                .px_2()
                .py_1()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .bg(theme.colors.notice.background)
                .border_1()
                .border_color(theme.colors.notice.border)
                .rounded(px(theme.radii.panel))
                .text_size(theme.ui_text(13.0))
                .child(text)
                .child(
                    components::Button::new("stash_refresh", action)
                        .style(components::ButtonStyle::Outlined)
                        .disabled_reason(if state.submitting {
                            Some(super::STASH_IN_PROGRESS)
                        } else {
                            draft
                                .watch
                                .checking
                                .then_some("Wait for Git to finish checking for changes.")
                        })
                        .on_click(theme, cx, |host, _, window, cx| {
                            host.refresh_stash(window, cx)
                        }),
                ),
        )
    }
}
