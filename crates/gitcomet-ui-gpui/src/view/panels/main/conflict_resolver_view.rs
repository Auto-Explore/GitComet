//! What the diff pane shows for a conflicted file.
//!
//! A conflict in a text is merged by the [merge view](crate::view::panes::diff::merge).
//! This puts it on screen, with its saves in the bottom bar and its counts in
//! the header, and shows the choices there are for the other kinds of
//! conflicts.

mod comparing;
mod keys;
mod previews;
mod saving;
mod toolbar;

use super::*;
use crate::view::panes::diff::services::DiffCommand;
use gitcomet_core::conflict_session::ConflictResolverStrategy;
use gitcomet_core::domain::FileConflictKind;
use gitcomet_core::services::ConflictSide;
use std::path::PathBuf;

/// Header strip above a side's body in the binary / rendered-preview panels. Sits
/// between `CONTROL_HEIGHT_PX` and `CONTROL_HEIGHT_MD_PX`, so it gets its own token
/// rather than borrowing a control height it does not match.
const CONFLICT_PANEL_HEADER_HEIGHT_PX: f32 = 24.0;

fn scaled_panel_header_height(ui_scale_percent: u32) -> Pixels {
    crate::ui_scale::design_px_from_percent(CONFLICT_PANEL_HEADER_HEIGHT_PX, ui_scale_percent)
}

impl DiffRenderer {
    pub(super) fn launch_external_merge(
        &self,
        repo_id: RepoId,
        path: PathBuf,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Err(message) =
            crate::view::external_tools::launch_merge(&self.store, repo_id, path, cx)
        {
            self.commands.send(
                DiffCommand::Toast(components::ToastKind::Warning, message.into()),
                cx,
            );
        }
    }

    /// Take `version` for the whole file. The merge window writes it as the
    /// result, and elsewhere Git checks it out and stages it.
    pub(super) fn take_whole_version(
        &mut self,
        repo_id: RepoId,
        path: PathBuf,
        version: ThreeWayColumn,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.view_mode == GitCometViewMode::FocusedMergetool {
            self.focused_mergetool_write_side_and_exit(repo_id, &path, version, cx);
            return;
        }
        let side = match version {
            ThreeWayColumn::Base => None,
            ThreeWayColumn::Ours => Some(ConflictSide::Ours),
            ThreeWayColumn::Theirs => Some(ConflictSide::Theirs),
        };
        let msg = match side {
            Some(side) => Msg::CheckoutConflictSide {
                repo_id,
                path,
                side,
            },
            None => Msg::CheckoutConflictBase { repo_id, path },
        };
        self.dispatch_open_file_change(msg, cx);
    }

    /// Delete the file, as at least one side did.
    pub(super) fn accept_deletion(
        &mut self,
        repo_id: RepoId,
        path: PathBuf,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.view_mode == GitCometViewMode::FocusedMergetool {
            self.focused_mergetool_delete_and_exit(repo_id, &path, cx);
        } else {
            self.dispatch_open_file_change(Msg::AcceptConflictDeletion { repo_id, path }, cx);
        }
    }

    /// Binary, keep/delete and decision-only conflicts act inside their own
    /// panels; only a text conflict has a merge.
    pub(super) fn conflict_resolver_is_simple_strategy(&self) -> bool {
        self.conflict_resolver
            .strategy
            .is_some_and(|strategy| strategy != ConflictResolverStrategy::FullTextResolver)
    }

    /// The body of the pane for a conflicted file.
    pub(super) fn render_conflict_resolver_pane(
        &mut self,
        path: PathBuf,
        theme: AppTheme,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let _perf_scope =
            crate::view::perf::span(crate::view::perf::ViewPerfSpan::RenderConflictResolverPane);
        let title: SharedString =
            format!("Resolve conflict: {}", self.cached_path_display(&path)).into();
        let Some(repo) = self.active_repo() else {
            return components::empty_state(theme, title, "No repository.").into_any_element();
        };
        let repo_id = repo.id;
        let empty = |message: SharedString| {
            components::empty_state(theme, title.clone(), message).into_any_element()
        };
        let file = match renderable_conflict_file(repo, &self.conflict_resolver, &path) {
            RenderableConflictFile::Loading => return empty("Loading conflict data…".into()),
            RenderableConflictFile::Error(error) => return empty(error),
            RenderableConflictFile::Missing => return empty("No conflict data.".into()),
            RenderableConflictFile::File(file) => file,
        };
        let frame = ConflictFrame {
            theme,
            title: title.clone(),
        };
        if self.conflict_resolver.uses_side_picker() || conflict_file_is_binary(&file) {
            return self.render_binary_conflict_resolver(frame, repo_id, path, &file, window, cx);
        }
        if let Some(diff) = self.prepare_comparison(window, cx) {
            return Self::measured_view(diff);
        }
        match self.conflict_resolver.strategy {
            Some(ConflictResolverStrategy::TwoWayKeepDelete) => {
                let kind = self
                    .conflict_resolver
                    .conflict_kind
                    .unwrap_or(FileConflictKind::DeletedByUs);
                self.render_keep_delete_conflict_resolver(frame, repo_id, path, &file, kind, cx)
            }
            Some(ConflictResolverStrategy::DecisionOnly) => {
                self.render_decision_conflict_resolver(frame, repo_id, path, &file, cx)
            }
            _ => match self.conflict_rendered_preview_kind() {
                Some(RenderedPreviewKind::Svg) => {
                    self.render_conflict_resolver_svg_preview(theme, window, cx)
                }
                Some(_) => self.render_conflict_resolver_markdown_preview(theme, cx),
                None => match self.prepare_merge(window, cx) {
                    Some(merge) => merge.into_any_element(),
                    None => empty("Loading conflict data…".into()),
                },
            },
        }
    }
}
