use super::*;

pub(crate) fn preview_path_uses_scale_down(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("ico"))
}

pub(crate) fn preview_render_image_bounds(
    bounds: gpui::Bounds<gpui::Pixels>,
    image_size: gpui::Size<gpui::DevicePixels>,
    scale_factor: f32,
    scale_down: bool,
) -> gpui::Bounds<gpui::Pixels> {
    let scale_factor = scale_factor.max(f32::EPSILON);
    let image_width = gpui::px(u32::from(image_size.width) as f32 / scale_factor);
    let image_height = gpui::px(u32::from(image_size.height) as f32 / scale_factor);
    if image_width <= gpui::px(0.0)
        || image_height <= gpui::px(0.0)
        || bounds.size.width <= gpui::px(0.0)
        || bounds.size.height <= gpui::px(0.0)
    {
        return gpui::Bounds {
            origin: bounds.origin,
            size: gpui::size(gpui::px(0.0), gpui::px(0.0)),
        };
    }

    let mut fit = (bounds.size.width / image_width).min(bounds.size.height / image_height);
    if scale_down {
        fit = fit.min(1.0);
    }
    let fitted = gpui::size(image_width * fit, image_height * fit);
    gpui::Bounds {
        origin: gpui::point(
            bounds.origin.x + (bounds.size.width - fitted.width) / 2.0,
            bounds.origin.y + (bounds.size.height - fitted.height) / 2.0,
        ),
        size: fitted,
    }
}

pub(crate) fn preview_render_image_element(
    image: Arc<gpui::RenderImage>,
    frame_index: usize,
    scale_down: bool,
) -> gpui::Canvas<gpui::Bounds<gpui::Pixels>> {
    let frame_index = frame_index.min(image.frame_count().saturating_sub(1));
    let image_for_layout = Arc::clone(&image);
    gpui::canvas(
        move |bounds, window, _cx| {
            preview_render_image_bounds(
                bounds,
                image_for_layout.size(frame_index),
                window.scale_factor(),
                scale_down,
            )
        },
        move |bounds, image_bounds, window, _cx| {
            let _ = window.paint_image(
                bounds,
                image_bounds,
                gpui::Corners::default(),
                0.0,
                image,
                frame_index,
                false,
            );
        },
    )
}

#[derive(Clone, Debug)]
pub(crate) enum ConflictPreviewImage {
    Encoded(Arc<gpui::Image>),
    Rendered(Arc<gpui::RenderImage>),
}

pub(crate) type LoadableImagePreview = Loadable<Option<ConflictPreviewImage>>;

#[derive(Clone, Debug)]
pub(crate) struct ConflictResolverMarkdownPreviewState {
    pub(crate) source_hash: Option<u64>,
    pub(crate) documents: ThreeWaySides<LoadableMarkdownDoc>,
    /// What each rendered column keeps between frames.
    pub(in crate::view) columns: ThreeWaySides<ConflictMarkdownColumn>,
}

impl Default for ConflictResolverMarkdownPreviewState {
    fn default() -> Self {
        Self {
            source_hash: None,
            documents: ThreeWaySides {
                base: Loadable::NotLoaded,
                ours: Loadable::NotLoaded,
                theirs: Loadable::NotLoaded,
            },
            columns: ThreeWaySides::default(),
        }
    }
}

impl ConflictResolverMarkdownPreviewState {
    pub(crate) fn document(&self, side: ThreeWayColumn) -> &LoadableMarkdownDoc {
        &self.documents[side]
    }
}

/// A rendered conflict column's state between frames, as the file preview
/// keeps its own.
#[derive(Clone, Default)]
pub(in crate::view) struct ConflictMarkdownColumn {
    pub(in crate::view) blocks: crate::view::rows::MarkdownDocumentBlockCache,
    pub(in crate::view) layout: crate::view::rows::MarkdownDocumentLayoutCache,
    pub(in crate::view) block_scrolls: crate::view::rows::MarkdownDocumentBlockScrolls,
    /// A row the search wants brought into view in this column.
    pub(in crate::view) reveal: crate::view::rows::MarkdownPreviewRevealRequest,
}

impl std::fmt::Debug for ConflictMarkdownColumn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConflictMarkdownColumn")
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ConflictResolverImagePreviewState {
    pub(crate) sources: [Option<Arc<crate::view::image_preview::Source>>; 3],
    pub(crate) source_hash: Option<u64>,
    pub(crate) path: Option<std::path::PathBuf>,
    pub(crate) conflict_rev: u64,
    pub(crate) images: ThreeWaySides<LoadableImagePreview>,
}

impl Default for ConflictResolverImagePreviewState {
    fn default() -> Self {
        Self {
            sources: Default::default(),
            source_hash: None,
            path: None,
            conflict_rev: 0,
            images: ThreeWaySides {
                base: Loadable::NotLoaded,
                ours: Loadable::NotLoaded,
                theirs: Loadable::NotLoaded,
            },
        }
    }
}

impl ConflictResolverImagePreviewState {
    pub(crate) fn image(&self, side: ThreeWayColumn) -> &LoadableImagePreview {
        &self.images[side]
    }
}

/// The conflicted file on screen, beside the merge that is edited in its
/// [`MergeView`](crate::view::panes::diff::merge::MergeView).
#[derive(Clone, Debug, Default)]
pub(crate) struct ConflictResolverUiState {
    pub(crate) repo_id: Option<RepoId>,
    pub(crate) path: Option<std::path::PathBuf>,
    pub(crate) loaded_file: Option<gitcomet_state::model::ConflictFile>,
    /// Tells a file that says something else now from one that was only read
    /// again.
    pub(crate) source_hash: Option<u64>,
    /// The store has a newer file that must wait: a save is running, or it
    /// would replace unsaved work.
    pub(crate) refresh_deferred: bool,
    /// True when any conflict side contains non-UTF8 binary data.
    pub(crate) is_binary_conflict: bool,
    /// The resolver strategy for the current conflict (set during sync).
    pub(crate) strategy: Option<gitcomet_core::conflict_session::ConflictResolverStrategy>,
    /// The conflict kind for the current file (set during sync).
    pub(crate) conflict_kind: Option<gitcomet_core::domain::FileConflictKind>,
    /// A pending conversion belongs only to this loaded conflict.
    pub(crate) output_save_format: Option<gitcomet_core::text_format::TextFormat>,
    /// The encoding written in this session, after consuming a save choice.
    pub(crate) output_saved_format: Option<gitcomet_core::text_format::SideTextFormat>,
    /// The store's revision of the conflict that was looked at last.
    pub(crate) conflict_rev: u64,
    /// How the file marked its conflicts, to write those that are left the
    /// same way.
    pub(crate) marker_style: Option<conflict_resolver::document::MarkerStyle>,
    /// The lines that were pinned to each other in the merge that is shown.
    pub(crate) manual_alignments: gitcomet_core::merge::ManualAlignmentList,
    /// Cached rendered markdown previews for the merge-input sides.
    pub(crate) markdown_preview: ConflictResolverMarkdownPreviewState,
    /// Cached image previews for the merge-input sides.
    pub(crate) image_preview: ConflictResolverImagePreviewState,
    /// Whether the texts or rendered previews of the sides are shown.
    pub(crate) resolver_preview_mode: ConflictResolverPreviewMode,
}

impl ConflictResolverUiState {
    pub(crate) fn uses_side_picker(&self) -> bool {
        self.is_binary_conflict
            || self.strategy
                == Some(gitcomet_core::conflict_session::ConflictResolverStrategy::BinarySidePick)
    }

    pub(crate) fn matches_target(&self, repo_id: RepoId, path: &std::path::Path) -> bool {
        self.repo_id == Some(repo_id) && self.path.as_deref() == Some(path)
    }

    pub(crate) fn cached_loaded_file_for_target(
        &self,
        repo_id: RepoId,
        path: &std::path::Path,
    ) -> Option<&gitcomet_state::model::ConflictFile> {
        self.matches_target(repo_id, path)
            .then_some(self.loaded_file.as_ref())
            .flatten()
    }
}
