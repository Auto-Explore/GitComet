#![expect(
    clippy::disallowed_methods,
    reason = "decides from what sits at a path whether a file preview applies"
)]
use super::*;

#[cfg(test)]
thread_local! {
    // Surface resolutions since the last take. Each one stats the previewed
    // path, so a frame should make a handful, not one per row.
    static SURFACE_RESOLUTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Surface resolutions since the last call, which resets the count.
#[cfg(test)]
pub(in crate::view) fn take_file_preview_active_checks_for_tests() -> usize {
    SURFACE_RESOLUTIONS.with(|checks| checks.replace(0))
}

/// The body the diff panel draws, in the order the panel picks it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum DiffBody {
    SubmoduleSummary,
    /// An untracked directory: a notice instead of content.
    DirectoryNotice,
    FileEditor,
    /// A whole-file preview: untracked, added, deleted, or opened content.
    FilePreview,
    /// The merge tool, or its compare view.
    Conflict,
    /// The file's diff: text, image, or rendered markdown.
    FileDiff,
    Patch,
    /// Every file of the selection's list, drawn by the stream.
    Stream,
}

/// What the main pane shows, resolved in one place so the body, the toolbar,
/// search, and the per-row helpers all agree on it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct DiffSurface {
    pub(in crate::view) body: DiffBody,
    pub(in crate::view) submodule_summary: bool,
    pub(in crate::view) inline_submodule_diff: bool,
    pub(in crate::view) directory_notice: bool,
    /// A whole-file preview applies to the target, whatever covers it.
    pub(in crate::view) file_preview_target: bool,
    /// ...and nothing covers it, though the editor may still win the body.
    pub(in crate::view) file_preview: bool,
    /// The editor is open on the target and nothing covers it.
    pub(in crate::view) file_editor: bool,
    pub(in crate::view) supports_diff_content_toggle: bool,
    pub(in crate::view) wants_file_diff: bool,
    pub(in crate::view) wants_collapsed_diff: bool,
    /// The Preview/Source toggle the toolbar offers, if any.
    pub(in crate::view) toggle_kind: Option<RenderedPreviewKind>,
    /// The rendered markdown preview — of the file or of its diff — is the body.
    pub(in crate::view) markdown_preview: bool,
}

/// A resolved surface and what it was resolved from. Everything else it reads
/// is in the app state, and the disk is re-read once a frame.
pub(in crate::view) struct DiffSurfaceMemo {
    input: DiffPaneInput,
    modes: RenderedPreviewModes,
    content_mode: DiffContentMode,
    surface: DiffSurface,
}

impl DiffRenderer {
    pub(super) fn invalidate_diff_surface(&mut self) {
        self.diff_surface_memo.get_mut().take();
    }

    /// What the pane shows. Asked from per-row paint, so it is resolved once a
    /// frame, or again when the state or a mode it depends on changes.
    pub(in crate::view) fn diff_surface(&self) -> DiffSurface {
        {
            let memo = self.diff_surface_memo.borrow();
            if let Some(memo) = memo.as_ref()
                && memo.input.same_snapshot(&self.input)
                && memo.modes == self.rendered_preview_modes
                && memo.content_mode == self.diff_content_mode
            {
                return memo.surface;
            }
        }
        let surface = self.resolve_diff_surface();
        *self.diff_surface_memo.borrow_mut() = Some(DiffSurfaceMemo {
            input: self.input.clone(),
            modes: self.rendered_preview_modes,
            content_mode: self.diff_content_mode,
            surface,
        });
        surface
    }

    /// Reuse the file arrows' list lookup. A hosted pane follows its own
    /// list, even before its first file loads.
    pub(in crate::view) fn diff_stream_toggle_state(&self, has_file_list: bool) -> Option<bool> {
        use stream::source::ShownWhen;

        let stream = self.stream.attached.as_ref()?;
        if self.view_mode != GitCometViewMode::Normal {
            return None;
        }
        let hosted_list = stream.stands_in_for_the_body == ShownWhen::TheStreamModeIsOn;
        let surface = self.diff_surface();
        let available = match surface.body {
            DiffBody::Stream => true,
            DiffBody::FileDiff | DiffBody::FilePreview => {
                (has_file_list || hosted_list)
                    && !surface.inline_submodule_diff
                    && !self.input.diff()?.content_preview
            }
            DiffBody::Patch => hosted_list,
            _ => false,
        };
        available.then_some(ShownWhen::TheStreamModeIsOn.holds_in(self.input.repository_state()?))
    }

    /// The stream, while it stands in for this pane's body.
    pub(in crate::view) fn stream_body(&self) -> Option<&Entity<stream::DiffStreamView>> {
        let stream = self.stream.attached.as_ref()?;
        self.input
            .repository_state()
            .is_some_and(|state| stream.stands_in_for_the_body.holds_in(state))
            .then_some(&stream.view)
    }

    pub(in crate::view) fn attach_stream(
        &mut self,
        view: Entity<stream::DiffStreamView>,
        cx: &mut gpui::Context<Self>,
    ) {
        let _bar_changes = cx.subscribe(&view, |pane, _, _: &stream::StreamBarChanged, cx| {
            if pane.stream_body().is_some() {
                cx.notify();
            }
        });
        self.stream.attached = Some(AttachedStream {
            stands_in_for_the_body: view.read(cx).shown_when(),
            view,
            _bar_changes,
        });
        self.invalidate_diff_surface();
        cx.notify();
    }

    pub(in crate::view) fn detach_stream(&mut self, cx: &mut gpui::Context<Self>) {
        if self.stream.attached.take().is_some() {
            self.invalidate_diff_surface();
            cx.notify();
        }
    }

    fn resolve_diff_surface(&self) -> DiffSurface {
        #[cfg(test)]
        SURFACE_RESOLUTIONS.with(|checks| checks.set(checks.get() + 1));
        if self.stream_body().is_some() {
            // No one file is on screen, so nothing about the selected one applies.
            return DiffSurface {
                body: DiffBody::Stream,
                submodule_summary: false,
                inline_submodule_diff: false,
                directory_notice: false,
                file_preview_target: false,
                file_preview: false,
                file_editor: false,
                supports_diff_content_toggle: true,
                wants_file_diff: false,
                wants_collapsed_diff: false,
                toggle_kind: None,
                markdown_preview: false,
            };
        }
        // A replacement on disk can turn the target into a directory.
        // Keep the draft and its reload controls on screen after a failed read.
        let holding_resolution = self.holds_resolver_output();
        let file_preview_target = !holding_resolution && self.file_preview_target();
        let inline_submodule_diff = self.is_inline_submodule_diff_active();
        let submodule_summary = self.active_repo().is_some_and(|repo| {
            !matches!(
                self.bound_diff_state(repo).submodule_summary,
                Loadable::NotLoaded
            )
        });
        let directory_notice = !holding_resolution
            && !submodule_summary
            && !inline_submodule_diff
            && self.untracked_directory_notice().is_some();
        // What a notice or a submodule covers is not on screen.
        let uncovered = !directory_notice && !submodule_summary && !inline_submodule_diff;
        let file_preview = file_preview_target && uncovered;
        let supports_diff_content_toggle = (inline_submodule_diff || !submodule_summary)
            && self.supports_diff_content_mode_toggle(file_preview);
        let rendered_preview_kind = crate::view::diff_target_rendered_preview_kind(
            self.rendered_diff_target(),
        )
        .filter(|kind| {
            *kind != RenderedPreviewKind::Diagram
                || inline_submodule_diff
                || self.conflicted_worktree_target().is_none()
        });
        let wants_file_diff =
            supports_diff_content_toggle && self.wants_file_diff_view(file_preview);
        let wants_collapsed_diff =
            supports_diff_content_toggle && self.wants_collapsed_diff_view(file_preview);
        let toggle_kind = crate::view::main_diff_rendered_preview_toggle_kind(
            wants_file_diff,
            wants_collapsed_diff,
            file_preview,
            rendered_preview_kind,
        );

        let file_editor = self.is_file_editor_active() && uncovered;
        let body = if submodule_summary && !inline_submodule_diff {
            DiffBody::SubmoduleSummary
        } else if directory_notice {
            DiffBody::DirectoryNotice
        } else if file_editor {
            DiffBody::FileEditor
        } else if file_preview {
            DiffBody::FilePreview
        } else if !inline_submodule_diff && self.conflicted_worktree_target().is_some() {
            DiffBody::Conflict
        } else if wants_file_diff || wants_collapsed_diff {
            DiffBody::FileDiff
        } else {
            DiffBody::Patch
        };
        let markdown_rendered = self
            .rendered_preview_modes
            .get(RenderedPreviewKind::Markdown)
            == RenderedPreviewMode::Rendered;
        let markdown_preview = markdown_rendered
            && match body {
                DiffBody::FilePreview => toggle_kind == Some(RenderedPreviewKind::Markdown),
                // As the file diff draws it: the Full diff only.
                DiffBody::FileDiff => {
                    self.effective_diff_content_mode() == DiffContentMode::Full
                        && rendered_preview_kind == Some(RenderedPreviewKind::Markdown)
                }
                _ => false,
            };

        DiffSurface {
            body,
            submodule_summary,
            inline_submodule_diff,
            directory_notice,
            file_preview_target,
            file_preview,
            file_editor,
            supports_diff_content_toggle,
            wants_file_diff,
            wants_collapsed_diff,
            toggle_kind,
            markdown_preview,
        }
    }

    /// Whether a whole-file preview applies to the target: an untracked,
    /// added, or deleted file, or content opened from the file browser.
    fn file_preview_target(&self) -> bool {
        // Snapshots supply their own contents. Their relative paths do not
        // name files in the application's current working directory.
        if matches!(self.input, DiffPaneInput::Snapshot { .. }) {
            return false;
        }
        // Hosted source rows carry the owner's line actions and comment views.
        if self.hosted_decor.is_some()
            && self.one_sided_layout()
            && matches!(
                self.rendered_file_diff_loadable(),
                Some(Loadable::Ready(Some(_)))
            )
        {
            return false;
        }
        // Judged by the side's own source: a blob copy has text whatever now
        // sits at the path in the checkout; only a live source can be a folder.
        let preview_text_file_available = self.active_repo().is_some_and(|repo| {
            match &self.bound_diff_state(repo).diff_preview_text_file {
                Loadable::Loading | Loadable::Error(_) => true,
                Loadable::Ready(Some(file)) => !file.path.is_dir(),
                Loadable::Ready(None) | Loadable::NotLoaded => false,
            }
        });
        // A picture keeps the image view; an SVG's Code view is its text.
        let shows_text = |path: &std::path::Path| !self.preview_is_picture(path);
        let has_untracked_preview = self
            .untracked_worktree_preview_path()
            .is_some_and(|p| shows_text(&p) && p.is_file());
        let has_added_preview = self
            .added_file_preview_abs_path()
            .is_some_and(|p| shows_text(&p) && (p.is_file() || preview_text_file_available));
        let has_deleted_preview = self
            .deleted_file_preview_abs_path()
            .is_some_and(|p| shows_text(&p) && preview_text_file_available);
        // File-browser "open content" forces a full-content preview for any file.
        let has_content_preview = self.content_preview_abs_path().is_some_and(|p| {
            !self.preview_is_picture(&p)
                && !p.is_dir()
                && (p.is_file() || preview_text_file_available)
        });
        has_untracked_preview || has_added_preview || has_deleted_preview || has_content_preview
    }

    /// The unstaged working-tree target, when it is a conflicted file.
    pub(in crate::view) fn conflicted_worktree_target(
        &self,
    ) -> Option<(
        std::path::PathBuf,
        Option<gitcomet_core::domain::FileConflictKind>,
    )> {
        if self.holds_resolver_output() {
            return Some((
                self.conflict_resolver.path.clone()?,
                self.conflict_resolver.conflict_kind,
            ));
        }
        if self.is_stream_section() || self.stream_body().is_some() {
            return None;
        }
        let repo = self.active_repo()?;
        let DiffTarget::WorkingTree { path, area, .. } =
            self.bound_diff_state(repo).diff_target.as_ref()?
        else {
            return None;
        };
        if *area != DiffArea::Unstaged {
            return None;
        }
        let conflict = self
            .input
            .status_entry_for_path(DiffArea::Unstaged, path.as_path())
            .filter(|entry| entry.kind == FileStatusKind::Conflicted)?;
        Some((path.clone(), conflict.conflict))
    }
}
