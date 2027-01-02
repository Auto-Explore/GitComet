//! Hosted controls and list-boundary projection for the shared diff renderer.
use super::helpers::state::CollapsedDiffVisibleRow;
use super::*;
use gitcomet_extension_api::{
    DiffAnnotations, DiffFileDecor, DiffGlyph, DiffGutterAction, DiffHostedView, DiffInset,
    DiffLineRange, DiffLineSide, DiffPaneOptions, DiffPlacement, DiffRowDecorProvider,
    DiffScrollAnchor, DiffSelectionAction,
};
use palette::IntoColor;
use std::rc::Rc;

/// The lane beside each row that draws its annotation or decoration.
const GUTTER_LANE_WIDTH: f32 = 12.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DisplayRow {
    Document(usize),
    Inset { inset: usize, line: usize },
    View { view: usize, row: usize },
}

/// A selection control decorates an existing separator or file line. It
/// never inserts rows or changes how the renderer compares the two texts.
#[derive(Clone, Copy)]
pub(in crate::view) enum PatchControlTarget {
    Hunk(usize),
    Lines { old: Option<u32>, new: Option<u32> },
}

type PatchControl = dyn Fn(&DiffRenderer, PatchControlTarget, &mut gpui::App) -> Option<gpui::Div>;

/// Draw the selection controls over the list's left padding. The list
/// provides the exact visible range and snapped pitch, so empty rows need
/// no wrappers and checkboxes never participate in sizing the text.
struct PatchControls {
    pane: Entity<DiffRenderer>,
    side: Option<DiffLineSide>,
    width: Pixels,
}

impl gpui::UniformListDecoration for PatchControls {
    fn compute(
        &self,
        visible: Range<usize>,
        _bounds: gpui::Bounds<Pixels>,
        offset: gpui::Point<Pixels>,
        pitch: Pixels,
        _count: usize,
        _window: &mut Window,
        app: &mut gpui::App,
    ) -> AnyElement {
        self.pane.update(app, |pane, cx| {
            let Some(control) = pane
                .hosted_decor
                .as_ref()
                .and_then(|decor| decor.patch_control.as_ref())
            else {
                return div().into_any_element();
            };
            let controls = visible.filter_map(|row| {
                let target = pane.patch_control_source(row, self.side)?;
                let lane = control(pane, target, cx)?;
                let scroll = match target {
                    PatchControlTarget::Hunk(_) => offset.x,
                    PatchControlTarget::Lines { .. } => px(0.0),
                };
                Some(
                    lane.absolute()
                        .left(-self.width - scroll)
                        .top(pitch * row)
                        .w(self.width)
                        .h(pitch),
                )
            });
            div()
                .relative()
                .size_full()
                .children(controls)
                .into_any_element()
        })
    }
}

/// What the owner gave for the file a renderer shows, as the renderer
/// reads it.
#[derive(Clone, Default)]
pub(in crate::view) struct FileDecor {
    annotations: Arc<DiffAnnotations>,
    insets: Arc<[DiffInset]>,
    views: Arc<[DiffHostedView]>,
    actions: FileActions,
}

/// What a file's rows and selections run, from its owner's decoration.
#[derive(Clone, Default)]
pub(in crate::view) struct FileActions {
    row_decor: Option<DiffRowDecorProvider>,
    on_gutter_click: Option<DiffGutterAction>,
    on_annotation_click: Option<DiffGutterAction>,
    selection_actions: Rc<[DiffSelectionAction]>,
    context_actions: Rc<[DiffSelectionAction]>,
}

impl From<DiffFileDecor> for FileDecor {
    fn from(decor: DiffFileDecor) -> Self {
        let mut seen = rustc_hash::FxHashSet::default();
        Self {
            annotations: decor.annotations,
            insets: decor.insets.into(),
            views: decor
                .views
                .into_iter()
                .filter(|view| seen.insert(view.view().entity_id()))
                .collect(),
            actions: FileActions {
                row_decor: decor.row_decor,
                on_gutter_click: decor.on_gutter_click,
                on_annotation_click: decor.on_annotation_click,
                selection_actions: decor.selection_actions.into(),
                context_actions: decor.context_actions.into(),
            },
        }
    }
}

/// The same view at the same place.
fn same_view(a: &DiffHostedView, b: &DiffHostedView) -> bool {
    a.anchor() == b.anchor()
        && a.placement() == b.placement()
        && a.view().entity_id() == b.view().entity_id()
}

#[derive(Default)]
pub(in crate::view) struct HostedDiffDecor {
    patch_control: Option<std::rc::Rc<PatchControl>>,
    pub view_id: u64,
    pub options: DiffPaneOptions,
    pub(super) stream_scroll: Option<gpui::ScrollHandle>,
    annotations: Arc<DiffAnnotations>,
    /// The most people one annotation names, which the rows make room for.
    most_people: Option<usize>,
    insets: Arc<[DiffInset]>,
    projected_insets: Arc<[DiffInset]>,
    pub(super) views: super::hosted_views::HostedViews,
    /// Each view's notifies, which measure it again before it next draws.
    view_observers: FxHashMap<gpui::EntityId, gpui::Subscription>,
    actions: FileActions,
    pub(super) row_height: Pixels,
    pub file_cache: Option<Arc<diff_cache::SharedFileDiffCache>>,
    pub(super) key: Option<(u64, u64, u64, usize, DiffViewMode, usize)>,
    display: Vec<DisplayRow>,
    /// Each document row's place in `display`.
    pub(super) document: Vec<usize>,
    /// Each file line's first and last document rows, by side.
    pub(super) line_rows: FxHashMap<(DiffLineSide, u32), (usize, usize)>,
    markers: Arc<Vec<(f32, gpui::Hsla)>>,
    pub(super) search_document: std::cell::RefCell<Option<diff_search::SourceSearchDocument>>,
    pub(super) stops: super::hosted_change_stops::ReportedStops,
    #[cfg(test)]
    pub(in crate::view) marker_builds: usize,
}

impl HostedDiffDecor {
    /// Whether rows other than the document's are listed: then the list's
    /// rows are the projection's, not the document's.
    fn projects(&self) -> bool {
        !self.insets.is_empty() || !self.views.is_empty()
    }
}

impl DiffRenderer {
    pub(in crate::view) fn set_patch_control(&mut self, control: std::rc::Rc<PatchControl>) {
        self.hosted_decor
            .as_mut()
            .expect("hosted diff")
            .patch_control = Some(control);
    }

    pub(in crate::view) fn has_patch_controls(&self) -> bool {
        self.hosted_decor
            .as_ref()
            .is_some_and(|decor| decor.patch_control.is_some())
    }

    pub(in crate::view) fn is_stream_section(&self) -> bool {
        self.stream_scroll().is_some()
    }

    pub(in crate::view) fn stream_scroll(&self) -> Option<&gpui::ScrollHandle> {
        self.hosted_decor.as_ref()?.stream_scroll.as_ref()
    }

    /// The height a stream section lays each row out at: the editor row
    /// height, snapped as gpui will snap it.
    pub(in crate::view) fn stream_section_row_pitch(
        &self,
        window: &Window,
        cx: &mut App,
    ) -> Pixels {
        let asked = self
            .theme
            .editor_row_height(ui_scale::UiScale::current(cx).percent());
        device_snapped(asked, window.scale_factor())
    }

    /// The hosted decoration when the list's rows are its projection's.
    fn hosted_projection(&self) -> Option<&HostedDiffDecor> {
        self.hosted_decor.as_ref().filter(|decor| decor.projects())
    }

    /// Where row `row` of the view with entity `id` is in the list.
    #[cfg(test)]
    pub(in crate::view) fn hosted_view_row_index(
        &mut self,
        id: gpui::EntityId,
        row: usize,
    ) -> Option<usize> {
        self.prepare_hosted_projection();
        let decor = self.hosted_decor.as_ref()?;
        let view = decor
            .views
            .views()
            .iter()
            .position(|view| view.view().entity_id() == id)?;
        decor
            .display
            .iter()
            .position(|item| *item == DisplayRow::View { view, row })
    }

    pub(in crate::view) fn hosted_context_actions(
        &self,
        visible: usize,
        region: DiffTextRegion,
        cx: &gpui::Context<Self>,
    ) -> Vec<gitcomet_extension_api::HostedAction> {
        let Some(decor) = &self.hosted_decor else {
            return Vec::new();
        };
        let (old, new) = self.hosted_line_numbers(visible);
        let clicked = match region {
            DiffTextRegion::SplitLeft => old.map(|line| (DiffLineSide::Old, line)),
            DiffTextRegion::SplitRight => new.map(|line| (DiffLineSide::New, line)),
            DiffTextRegion::Inline if self.inline_row_draws_old(visible) => {
                old.map(|line| (DiffLineSide::Old, line))
            }
            DiffTextRegion::Inline => new
                .map(|line| (DiffLineSide::New, line))
                .or_else(|| old.map(|line| (DiffLineSide::Old, line))),
        };
        let Some((side, line)) = clicked else {
            return Vec::new();
        };
        let range = self
            .hosted_selection()
            .filter(|range| range.contains(side, line))
            .unwrap_or(DiffLineRange {
                side,
                start: line,
                end: line,
            });
        let revision = (
            self.rendered_patch_diff_rev(),
            self.rendered_file_diff_rev(),
        );
        let target = self.rendered_diff_target().cloned();
        decor
            .actions
            .context_actions
            .iter()
            .map(|action| {
                let pane = cx.weak_entity();
                let run = action.run.clone();
                let target = target.clone();
                gitcomet_extension_api::HostedAction::new(action.label.clone(), move |cx| {
                    let current = pane
                        .update(cx, |pane, _| {
                            (
                                pane.rendered_patch_diff_rev(),
                                pane.rendered_file_diff_rev(),
                            ) == revision
                                && pane.rendered_diff_target() == target.as_ref()
                                && pane.hosted_decor.as_ref().is_some_and(|decor| {
                                    decor
                                        .actions
                                        .context_actions
                                        .iter()
                                        .any(|action| std::rc::Rc::ptr_eq(&action.run, &run))
                                })
                        })
                        .unwrap_or(false);
                    if current {
                        run(range, cx);
                    }
                })
            })
            .collect()
    }

    /// Whether the hosted rows are file-diff rows rather than patch rows.
    fn hosted_rows_are_file_rows(&self) -> bool {
        self.wants_file_diff_view(false) || self.is_collapsed_diff_projection_active()
    }

    pub(in crate::view) fn hosted_selected_text(&self, range: DiffLineRange) -> String {
        self.hosted_range_text(range).0
    }

    pub(in crate::view) fn hosted_text_for_range(&self, range: DiffLineRange) -> Option<String> {
        let (text, complete) = self.hosted_range_text(range);
        complete.then_some(text)
    }

    fn hosted_range_text(&self, range: DiffLineRange) -> (String, bool) {
        let full = self.hosted_rows_are_file_rows();
        let count = if full {
            self.file_diff_inline_row_len()
        } else {
            self.patch_diff_row_len()
        };
        let mut text = String::new();
        let mut first = true;
        let mut next = u64::from(range.start);
        let mut complete = true;
        for index in 0..count {
            let row = if full {
                self.file_diff_inline_row(index)
            } else {
                self.patch_diff_row(index)
            };
            let Some(row) = row else {
                continue;
            };
            let line = match range.side {
                DiffLineSide::Old => row.old_line,
                DiffLineSide::New => row.new_line,
            };
            if let Some(line) = line.filter(|line| range.contains(range.side, *line)) {
                complete &= u64::from(line) == next;
                next = u64::from(line) + 1;
                if !first {
                    text.push('\n');
                }
                first = false;
                // A one-row Difftastic pair draws one side; read the side asked for.
                let side_text = full
                    .then_some(self.file_diff_inline_row_provider.as_ref())
                    .flatten()
                    .and_then(|rows| rows.line_text(index, range.side == DiffLineSide::Old));
                match side_text {
                    Some(side_text) => text.push_str(side_text.as_ref()),
                    None => text
                        .push_str(crate::view::diff_utils::diff_content_line_text(&row).as_ref()),
                }
            }
        }
        (text, complete && next == u64::from(range.end) + 1)
    }

    fn inline_row_draws_old(&self, visible: usize) -> bool {
        self.hosted_rows_are_file_rows()
            && self
                .diff_mapped_ix_for_visible_ix(visible)
                .and_then(|row| self.file_diff_inline_render_data(row))
                .is_some_and(|row| row.kind == gitcomet_core::domain::DiffLineKind::Remove)
    }

    /// The theme diff rows paint with: a hosted pane's own row colours over
    /// the window's theme. A row the host recolours takes its line-number
    /// cells with it, so they do not keep the theme's tint.
    pub(in crate::view) fn row_theme(&self) -> AppTheme {
        let mut theme = self.theme;
        let Some(decor) = self.hosted_decor.as_ref() else {
            return theme;
        };
        let style = decor.options.style;
        let diff = &mut theme.colors.diff;
        for (set, background) in [
            (&mut diff.added, style.added_background),
            (&mut diff.removed, style.removed_background),
        ] {
            if let Some(color) = background {
                set.background = color.into_color();
                set.gutter_background = set.background;
            }
        }
        if let Some(color) = style.context_background {
            theme.colors.editor.background = color.into_color();
        }
        theme
    }

    pub(in crate::view) fn hosted_row_tint(
        &self,
        row: usize,
        side: Option<DiffLineSide>,
    ) -> Option<gpui::Rgba> {
        let decor = self.hosted_decor.as_ref()?;
        let provider = decor.actions.row_decor.as_ref()?;
        let (old, new) = self.hosted_line_numbers(row);
        let old = old.map(|line| (DiffLineSide::Old, line));
        let new = new.map(|line| (DiffLineSide::New, line));
        let (side, line) = match side {
            Some(DiffLineSide::Old) => old?,
            Some(DiffLineSide::New) => new?,
            // An inline row takes the tint of the side it draws.
            None if self.inline_row_draws_old(row) => old.or(new)?,
            None => new.or(old)?,
        };
        provider(side, line)?.tint.map(IntoColor::into_color)
    }

    pub(in crate::view) fn select_hosted_row(&mut self, row: usize, shift: bool) -> bool {
        if self.hosted_decor.is_none() {
            return false;
        }
        let anchor = if shift {
            self.diff_selection_anchor.unwrap_or(row)
        } else {
            row
        };
        self.clear_diff_text_selection_span();
        self.diff_selection_anchor = Some(anchor);
        self.diff_selection_range = Some((anchor.min(row), anchor.max(row)));
        true
    }
    pub(in crate::view) fn hosted_line_numbers(
        &self,
        visible: usize,
    ) -> (Option<u32>, Option<u32>) {
        self.diff_source_visible_ix_for_visible_ix(visible)
            .map_or((None, None), |source| {
                self.hosted_source_line_numbers(source)
            })
    }

    fn hosted_source_line_numbers(&self, source: usize) -> (Option<u32>, Option<u32>) {
        if self
            .rendered_diff_target()
            .and_then(DiffTarget::file_path)
            .is_none()
        {
            return (None, None);
        }
        if self.is_collapsed_diff_projection_active() {
            return self
                .collapsed_visible_row(source)
                .and_then(|row| row.row_ix())
                .and_then(|row| self.file_diff_row_line_numbers(row))
                .unwrap_or_default();
        }
        let Some(row) = self.diff_source_mapped_ix_for_visible_ix(source) else {
            return (None, None);
        };
        if self.is_file_diff_view_active() {
            return self.file_diff_row_line_numbers(row).unwrap_or_default();
        }
        match self.diff_view {
            DiffViewMode::Inline => self
                .patch_diff_row(row)
                .map(|line| (line.old_line, line.new_line))
                .unwrap_or_default(),
            DiffViewMode::Split => match self.patch_diff_split_row(row) {
                Some(PatchSplitRow::Aligned { row, .. }) => (row.old_line, row.new_line),
                Some(PatchSplitRow::Raw { src_ix, .. }) => self
                    .patch_diff_row(src_ix)
                    .map(|line| (line.old_line, line.new_line))
                    .unwrap_or_default(),
                None => (None, None),
            },
        }
    }

    pub(in crate::view) fn hosted_selection(&self) -> Option<DiffLineRange> {
        let (a, b, side) = if let (Some(a), Some(b)) = (self.diff_text_anchor, self.diff_text_head)
        {
            let side = match a.region {
                DiffTextRegion::SplitLeft => DiffLineSide::Old,
                DiffTextRegion::Inline
                    if self.inline_row_draws_old(
                        self.diff_visual_ix_for_source_visible_ix(a.source_visible_ix),
                    ) || self
                        .hosted_line_numbers(
                            self.diff_visual_ix_for_source_visible_ix(a.source_visible_ix),
                        )
                        .1
                        .is_none() =>
                {
                    DiffLineSide::Old
                }
                _ => DiffLineSide::New,
            };
            (
                self.diff_visual_ix_for_source_visible_ix(a.source_visible_ix),
                self.diff_visual_ix_for_source_visible_ix(b.source_visible_ix),
                side,
            )
        } else {
            let (a, b) = self
                .diff_selection_range
                .or_else(|| self.diff_selection_anchor.map(|i| (i, i)))?;
            let (old, new) = self.hosted_line_numbers(a);
            let side = if (new.is_none() && old.is_some())
                || (self.diff_view == DiffViewMode::Inline && self.inline_row_draws_old(a))
            {
                DiffLineSide::Old
            } else {
                DiffLineSide::New
            };
            (a, b, side)
        };
        let mut lines = (a.min(b)..=a.max(b)).filter_map(|row| {
            let (old, new) = self.hosted_line_numbers(row);
            match side {
                DiffLineSide::Old => old,
                DiffLineSide::New => new,
            }
        });
        let start = lines.next()?;
        let end = lines.last().unwrap_or(start);
        Some(DiffLineRange {
            side,
            start: start.min(end),
            end: start.max(end),
        })
    }

    pub(in crate::view) fn hosted_scroll_anchor(&self) -> Option<DiffScrollAnchor> {
        let display = self.hosted_scroll_top(&self.diff_scroll);
        let document = self
            .hosted_projection()
            .and_then(|d| d.display.get(display..))
            .and_then(|rows| {
                rows.iter().find_map(|row| match row {
                    DisplayRow::Document(ix) => Some(*ix),
                    _ => None,
                })
            })
            .unwrap_or(display);
        self.diff_line_anchor(document)
    }

    pub(super) fn diff_line_anchor(&self, row: usize) -> Option<DiffScrollAnchor> {
        let (old, new) = self.hosted_line_numbers(row);
        new.map(|line| DiffScrollAnchor {
            side: DiffLineSide::New,
            line,
        })
        .or_else(|| {
            old.map(|line| DiffScrollAnchor {
                side: DiffLineSide::Old,
                line,
            })
        })
    }

    /// The list's row at the top of `handle`'s column.
    fn hosted_scroll_top(&self, handle: &UniformListScrollHandle) -> usize {
        let height = self
            .hosted_decor
            .as_ref()
            .map_or(px(0.0), |decor| decor.row_height);
        if height <= px(0.0) {
            return 0;
        }
        let offset = handle.0.borrow().base_handle.offset().y;
        (-offset / height).floor().max(0.0) as usize
    }

    pub(in crate::view) fn hosted_reveal_at(
        &mut self,
        side: DiffLineSide,
        line: u32,
        top: bool,
    ) -> bool {
        self.ensure_diff_visible_indices();
        let Some(source) = (0..self.diff_source_visible_len()).find(|&source| {
            let (old, new) = self.hosted_source_line_numbers(source);
            (match side {
                DiffLineSide::Old => old,
                DiffLineSide::New => new,
            }) == Some(line)
        }) else {
            return false;
        };
        let strategy = if top {
            gpui::ScrollStrategy::Top
        } else {
            gpui::ScrollStrategy::Center
        };
        self.scroll_diff_to_source_row(source, strategy);
        true
    }

    pub(in crate::view) fn set_hosted_options(&mut self, view_id: u64, options: DiffPaneOptions) {
        self.store.set_policy(options.policy);
        self.diff_show_line_numbers = options.policy.line_numbers;
        let decor = self.hosted_decor.get_or_insert_with(Default::default);
        decor.view_id = view_id;
        decor.options = options;
    }

    /// Shows `file`'s decoration in place of the one shown. What is the same
    /// as before stays as it was: its rows are not placed again, and a view
    /// that stays keeps its measured size and focus.
    pub(in crate::view) fn set_file_decor(
        &mut self,
        file: FileDecor,
        cx: &mut gpui::Context<Self>,
    ) {
        let renderer = cx.weak_entity();
        let decor = self.hosted_decor.get_or_insert_with(Default::default);
        let FileDecor {
            annotations,
            insets,
            views,
            actions,
        } = file;
        if *decor.annotations != *annotations {
            decor.most_people = annotations
                .iter()
                .filter_map(|(_, _, annotation)| match &annotation.glyph {
                    Some(DiffGlyph::People(people)) if !people.is_empty() => Some(people.len()),
                    _ => None,
                })
                .max();
            decor.annotations = annotations;
        }
        let mut reset = false;
        if *decor.insets != *insets {
            decor.insets = insets;
            reset = true;
        }
        let shown = decor.views.views();
        if shown.len() != views.len()
            || !shown.iter().zip(views.iter()).all(|(a, b)| same_view(a, b))
        {
            let ids: rustc_hash::FxHashSet<_> =
                views.iter().map(|view| view.view().entity_id()).collect();
            decor.view_observers.retain(|id, _| ids.contains(id));
            for view in views.iter() {
                let id = view.view().entity_id();
                let renderer = renderer.clone();
                decor.view_observers.entry(id).or_insert_with(|| {
                    view.observe(
                        move |cx| {
                            let _ = renderer.update(cx, |renderer, cx| {
                                renderer.mark_hosted_view_notified(id);
                                cx.notify();
                            });
                        },
                        cx,
                    )
                });
            }
            reset |= decor.views.set(views);
        }
        decor.actions = actions;
        if reset {
            decor.key = None;
        }
        cx.notify();
    }

    /// The selection actions of the file shown.
    pub(in crate::view) fn hosted_selection_actions(&self) -> Option<Rc<[DiffSelectionAction]>> {
        self.hosted_decor
            .as_ref()
            .map(|decor| decor.actions.selection_actions.clone())
            .filter(|actions| !actions.is_empty())
    }

    // The hosted reads refresh the row index themselves: the host pane reads
    // them before this renderer's own render does.
    fn prepare_hosted_projection(&mut self) {
        self.ensure_diff_visible_indices();
        let Some(decor) = &self.hosted_decor else {
            return;
        };
        if decor.insets.is_empty()
            && decor.views.is_empty()
            && decor.annotations.is_empty()
            && decor.display.is_empty()
        {
            return;
        }
        let key = (
            self.diff_visible_projection_rev,
            self.rendered_patch_diff_rev(),
            self.rendered_file_diff_rev(),
            self.diff_visible_len(),
            self.diff_view,
            Arc::as_ptr(&decor.annotations) as usize,
        );
        if decor.key == Some(key) {
            return;
        }
        let mut after = FxHashMap::<usize, Vec<DisplayRow>>::default();
        // Each line's first and last rows: more than one when it wraps.
        let mut anchors = FxHashMap::<(DiffLineSide, u32), (usize, usize)>::default();
        for row in 0..self.diff_visible_len() {
            let (old, new) = self.hosted_line_numbers(row);
            for (side, line) in [(DiffLineSide::Old, old), (DiffLineSide::New, new)] {
                if let Some(line) = line {
                    anchors
                        .entry((side, line))
                        .and_modify(|(_, last)| *last = row)
                        .or_insert((row, row));
                }
            }
        }
        for (ix, inset) in decor.insets.iter().enumerate() {
            if let Some((_, row)) = anchors.get(&(inset.side, inset.line)) {
                after.entry(*row).or_default().extend(
                    (0..inset.lines.len()).map(|line| DisplayRow::Inset { inset: ix, line }),
                );
            }
        }
        // After the line's insets; the other views take no rows.
        for (ix, view) in decor.views.views().iter().enumerate() {
            match view.placement() {
                DiffPlacement::Block => {
                    if let Some((_, row)) = anchors.get(&(view.anchor().side, view.anchor().line)) {
                        after.entry(*row).or_default().extend(
                            (0..decor.views.rows(view))
                                .map(|row| DisplayRow::View { view: ix, row }),
                        );
                    }
                }
                DiffPlacement::EndOfLine | DiffPlacement::Over { .. } => {}
            }
        }
        let len = self.diff_visible_len();
        let saved = [&self.diff_scroll, &self.diff_split_right_scroll].map(|handle| {
            let top = self.hosted_scroll_top(handle);
            let anchor = decor
                .display
                .get(top)
                .copied()
                .and_then(|anchor| match anchor {
                    DisplayRow::View { view, row } => {
                        let view = decor.views.reprojected(view)?;
                        Some(DisplayRow::View { view, row })
                    }
                    DisplayRow::Inset { inset, line } => {
                        let previous = decor.projected_insets.get(inset)?;
                        let inset = decor.insets.iter().position(|inset| {
                            inset.side == previous.side
                                && inset.line == previous.line
                                && inset.lines == previous.lines
                        })?;
                        Some(DisplayRow::Inset { inset, line })
                    }
                    anchor => Some(anchor),
                });
            let following = decor.display.get(top..).and_then(|rows| {
                rows.iter().find_map(|row| match row {
                    DisplayRow::Document(index) => Some(*index),
                    _ => None,
                })
            });
            (handle.clone(), top, anchor, following)
        });
        let decor = self.hosted_decor.as_mut().unwrap();
        decor.display.clear();
        decor.views.project();
        decor.projected_insets = decor.insets.clone();
        decor.document.clear();
        for row in 0..len {
            decor.document.push(decor.display.len());
            decor.display.push(DisplayRow::Document(row));
            decor.display.extend(after.remove(&row).unwrap_or_default());
        }
        for (handle, top, anchor, following) in saved {
            let restored = anchor
                .and_then(|anchor| decor.display.iter().position(|row| *row == anchor))
                .or_else(|| following.and_then(|row| decor.document.get(row).copied()));
            if let Some(restored) = restored.filter(|restored| *restored != top) {
                let scroll = handle.0.borrow();
                if scroll.deferred_scroll_to_item.is_none() {
                    let mut offset = scroll.base_handle.offset();
                    offset.y += decor.row_height * (top as f32 - restored as f32);
                    scroll.base_handle.set_offset(offset);
                }
            }
        }
        #[cfg(test)]
        {
            decor.marker_builds += 1;
        }
        decor.markers = Arc::new(
            decor
                .annotations
                .iter()
                .filter_map(|(side, line, mark)| {
                    let (_, document) = *anchors.get(&(side, line))?;
                    let display = *decor.document.get(document)?;
                    Some((
                        display as f32 / decor.display.len().max(1) as f32,
                        mark.color,
                    ))
                })
                .collect(),
        );
        decor.line_rows = anchors;
        decor.key = Some(key);
        self.invalidate_marker_rows();
    }

    /// The column a hosted pane's rows start past.
    pub(in crate::view) fn hosted_gutter_width(&self, scale: ui_scale::UiScale) -> Pixels {
        if self.has_patch_controls() {
            // The hunk button shares a row with the first line button
            // when the comparison starts without a separator.
            return scale.px(
                if self.is_collapsed_diff_projection_active() && !self.structural_diff_active() {
                    44.0
                } else {
                    28.0
                },
            );
        }
        self.hosted_decor
            .as_ref()
            .and_then(|decor| decor.most_people)
            .map_or(px(0.0), |most| {
                super::hosted_people::people_column_width(scale, most)
            })
    }

    pub(in crate::view) fn hosted_markers(&mut self) -> Arc<Vec<(f32, gpui::Hsla)>> {
        self.prepare_hosted_projection();
        self.hosted_decor
            .as_ref()
            .filter(|decor| !decor.annotations.is_empty())
            .map(|decor| decor.markers.clone())
            .unwrap_or_default()
    }

    pub(in crate::view) fn diff_list_len(&mut self) -> usize {
        self.prepare_hosted_projection();
        self.hosted_projection()
            .map_or_else(|| self.diff_visible_len(), |d| d.display.len())
    }

    /// The document row at list row `list`, or the next one below a row that
    /// is not the document's.
    pub(in crate::view) fn diff_document_index_for_list_index(&self, list: usize) -> usize {
        self.hosted_projection()
            .and_then(|d| d.display.get(list..))
            .and_then(|rows| {
                rows.iter().find_map(|row| match row {
                    DisplayRow::Document(ix) => Some(*ix),
                    _ => None,
                })
            })
            .unwrap_or(list)
    }

    pub(in crate::view) fn diff_list_index(&self, document: usize) -> usize {
        self.hosted_projection()
            .and_then(|d| d.document.get(document))
            .copied()
            .unwrap_or(document)
    }

    pub(in crate::view) fn render_projected_inline(
        this: &mut Self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let _syntax_pass = this.viewport_syntax.file.inline.begin();
        Self::render_projected(this, range, None, window, cx)
    }
    pub(in crate::view) fn render_projected_left(
        this: &mut Self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let _syntax_pass = this.viewport_syntax.file.old.begin();
        Self::render_projected(this, range, Some(DiffLineSide::Old), window, cx)
    }
    pub(in crate::view) fn render_projected_right(
        this: &mut Self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let _syntax_pass = this.viewport_syntax.file.new.begin();
        Self::render_projected(this, range, Some(DiffLineSide::New), window, cx)
    }
    pub(in crate::view) fn has_collapsed_hunk_header(&self, src_ix: usize) -> bool {
        self.collapsed_diff_hunk_ix_by_src_ix
            .get(&src_ix)
            .and_then(|&ix| self.collapsed_diff_hunk_visible_indices.get(ix))
            .and_then(|&visible| self.collapsed_visible_row(visible))
            .and_then(|row| row.header_display_src_ix())
            == Some(src_ix)
    }

    fn patch_control_source(
        &self,
        visible: usize,
        side: Option<DiffLineSide>,
    ) -> Option<PatchControlTarget> {
        let source = self.diff_source_visible_ix_for_visible_ix(visible)?;
        if visible > 0 && self.diff_source_visible_ix_for_visible_ix(visible - 1) == Some(source) {
            return None;
        }
        if self.is_collapsed_diff_projection_active()
            && let Some(CollapsedDiffVisibleRow::HunkHeader { display_src_ix, .. }) =
                self.collapsed_visible_row(source)
        {
            // A structural block index is not a Git hunk. The trailing
            // disclosure arrow has no hunk of its own.
            return (side != Some(DiffLineSide::New) && !self.structural_diff_active())
                .then_some(PatchControlTarget::Hunk(display_src_ix?));
        }
        let (old, new) = self.hosted_source_line_numbers(source);
        Some(PatchControlTarget::Lines {
            old: old.filter(|_| side != Some(DiffLineSide::New)),
            new: new.filter(|_| side != Some(DiffLineSide::Old)),
        })
    }

    fn hosted_display_row(&self, display: usize) -> DisplayRow {
        self.hosted_projection()
            .and_then(|d| d.display.get(display))
            .copied()
            .unwrap_or(DisplayRow::Document(display))
    }

    pub(in crate::view) fn with_patch_controls(
        &self,
        list: gpui::UniformList,
        region: DiffTextRegion,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::UniformList {
        if !self.has_patch_controls() {
            return list;
        }
        let width = self.hosted_gutter_width(ui_scale::UiScale::current(cx));
        let side = match region {
            DiffTextRegion::Inline => None,
            DiffTextRegion::SplitLeft => Some(DiffLineSide::Old),
            DiffTextRegion::SplitRight => Some(DiffLineSide::New),
        };
        list.pl(width).with_decoration(PatchControls {
            pane: cx.entity(),
            side,
            width,
        })
    }

    fn render_projected(
        this: &mut Self,
        range: Range<usize>,
        side: Option<DiffLineSide>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let render = match side {
            None => Self::render_diff_rows,
            Some(DiffLineSide::Old) => Self::render_diff_split_left_rows,
            Some(DiffLineSide::New) => Self::render_diff_split_right_rows,
        };
        if this.hosted_decor.is_none() || this.has_patch_controls() {
            return render(this, range, window, cx);
        }
        this.forget_hosted_line_ends(side);
        let pane_id = this.hosted_decor.as_ref().unwrap().view_id;
        let original_theme = this.theme;
        this.theme = this.row_theme();
        let document_rows: Vec<_> = range
            .clone()
            .filter_map(|display| match this.hosted_display_row(display) {
                DisplayRow::Document(row) => Some(row),
                _ => None,
            })
            .collect();
        let mut rendered_rows = std::collections::VecDeque::new();
        let mut start = 0;
        while start < document_rows.len() {
            let mut end = start + 1;
            while end < document_rows.len() && document_rows[end] == document_rows[end - 1] + 1 {
                end += 1;
            }
            rendered_rows.extend(render(
                this,
                document_rows[start]..document_rows[end - 1] + 1,
                window,
                cx,
            ));
            start = end;
        }
        this.theme = original_theme;
        let first = range.start;
        range
            .map(|display| {
                match this.hosted_display_row(display) {
                    DisplayRow::View { view, row } => {
                        this.render_hosted_view_row(view, row, side, display == first, cx)
                    }
                    DisplayRow::Inset { inset, line } => {
                        use crate::kit::interaction::ControlInteractionExt as _;
                        let decor = this.hosted_decor.as_ref().unwrap();
                        let inset = &decor.insets[inset];
                        let own_side = side.is_none_or(|side| side == inset.side);
                        let action = inset.on_click.clone().filter(|_| own_side);
                        div()
                            .id(("hosted_inset", display))
                            .debug_selector(move || format!("hosted_diff_{pane_id}_row_{display}"))
                            .h(decor.row_height)
                            .w_full()
                            .overflow_hidden()
                            .bg(this.theme.colors.surface.raised)
                            .text_color(inset.color.unwrap_or_else(|| {
                                this.theme.colors.foreground.secondary.into_color()
                            }))
                            .child(if own_side {
                                inset.lines[line].clone()
                            } else {
                                "".into()
                            })
                            .when_some(action, |row, action| {
                                row.cursor_pointer().on_activate(
                                    false,
                                    crate::kit::interaction::ControlActivation::Action,
                                    move |_, _, cx| {
                                        cx.stop_propagation();
                                        action.invoke(cx);
                                    },
                                )
                            })
                            .into_any_element()
                    }
                    DisplayRow::Document(row) => {
                        use crate::kit::interaction::ControlInteractionExt as _;
                        // The row's own canvas takes its clicks.
                        let (old, new) = this.hosted_line_numbers(row);
                        let line_end = this.render_hosted_line_end(row, side, (old, new), cx);
                        let element = div()
                            .id(("hosted_row", display))
                            .debug_selector(move || format!("hosted_diff_{pane_id}_row_{display}"))
                            .child(
                                rendered_rows
                                    .pop_front()
                                    .unwrap_or_else(|| div().into_any_element()),
                            )
                            .into_any_element();
                        // After the row, so its canvas finds where the text
                        // ends before the views there are placed; beside it,
                        // so their ids do not follow the row's place.
                        let element = match line_end {
                            Some(line_end) => div()
                                .relative()
                                .child(element)
                                .child(line_end)
                                .into_any_element(),
                            None => element,
                        };
                        let anchor = match side {
                            Some(DiffLineSide::Old) => old.map(|n| (DiffLineSide::Old, n)),
                            Some(DiffLineSide::New) => new.map(|n| (DiffLineSide::New, n)),
                            None => new
                                .map(|n| (DiffLineSide::New, n))
                                .or_else(|| old.map(|n| (DiffLineSide::Old, n))),
                        };
                        let scale = ui_scale::UiScale::current(cx);
                        let column = this.hosted_gutter_width(scale);
                        let decor = this.hosted_decor.as_ref().unwrap();
                        let lane_width = scale.px(GUTTER_LANE_WIDTH);
                        let Some((side, line)) = anchor else {
                            return row_with_lane(element, None, column, lane_width);
                        };
                        let mark = decor
                            .actions
                            .row_decor
                            .as_ref()
                            .and_then(|provider| provider(side, line));
                        let annotation = decor.annotations.get(side, line);
                        if mark.is_none()
                            && annotation.is_none()
                            && decor.actions.on_gutter_click.is_none()
                        {
                            return row_with_lane(element, None, column, lane_width);
                        }
                        // The lane draws the annotation, so a click there is on it.
                        let on_annotation =
                            annotation.and(decor.actions.on_annotation_click.clone());
                        // The annotation's people or glyph in its colour, or its
                        // colour filling the lane; with none, the decoration's
                        // tint and gutter text. The annotation's label is the
                        // tooltip.
                        let (fill, glyph, people) = match annotation {
                            Some(a) => match &a.glyph {
                                Some(DiffGlyph::Row(glyph)) => {
                                    (None, Some((glyph.clone(), a.color)), None)
                                }
                                Some(DiffGlyph::People(people)) => {
                                    (None, None, Some((people.clone(), a.color)))
                                }
                                // A glyph kind added later draws nothing until
                                // it is handled here.
                                Some(_) => (None, None, None),
                                None => (Some(a.color), None, None),
                            },
                            None => (mark.as_ref().and_then(|m| m.tint), None, None),
                        };
                        let text = mark
                            .as_ref()
                            .and_then(|m| m.gutter.clone())
                            .filter(|_| glyph.is_none() && people.is_none());
                        let tooltip = annotation.and_then(|a| a.label.clone());
                        let theme = this.theme;
                        let action = on_annotation
                            .or_else(|| decor.actions.on_gutter_click.clone())
                            .filter(|_| decor.options.policy.line_action);

                        let lane = div()
                            .id(("hosted_gutter", display))
                            .debug_selector(move || {
                                format!("hosted_diff_{pane_id}_gutter_{display}")
                            })
                            // Beside a people column, a colour keeps to the
                            // lane's width at its start.
                            .when_some(fill, |lane, color| {
                                if column > px(0.0) {
                                    lane.relative().child(
                                        div()
                                            .debug_selector(move || {
                                                format!(
                                                    "hosted_diff_{pane_id}_gutter_fill_{display}"
                                                )
                                            })
                                            .absolute()
                                            .left_0()
                                            .top_0()
                                            .bottom_0()
                                            .w(lane_width)
                                            .bg(color),
                                    )
                                } else {
                                    lane.bg(color)
                                }
                            })
                            .when_some(text, |lane, text| lane.child(text))
                            .when_some(glyph, |lane, (glyph, color)| {
                                lane.flex().items_center().justify_center().child(
                                    div()
                                        .debug_selector(move || {
                                            format!("hosted_diff_{pane_id}_gutter_glyph_{display}")
                                        })
                                        .flex()
                                        .text_size(theme.ui_text(10.0))
                                        .child(crate::view::hosted::row_glyph(
                                            &glyph, color, lane_width,
                                        )),
                                )
                            })
                            .when_some(people, |lane, (people, color)| {
                                // From the column's padding, so the circles line
                                // up from row to row.
                                lane.flex()
                                    .items_center()
                                    .pl(super::hosted_people::people_column_padding(scale))
                                    .child(
                                        div()
                                            .debug_selector(move || {
                                                format!(
                                                    "hosted_diff_{pane_id}_gutter_glyph_{display}"
                                                )
                                            })
                                            .flex()
                                            .child(super::hosted_people::people_glyph(
                                                &people, color, scale, theme,
                                            )),
                                    )
                            })
                            .when_some(tooltip, |lane, tooltip| {
                                lane.gitcomet_tooltip(theme, tooltip)
                            })
                            .when_some(action, |lane, action| {
                                lane.cursor_pointer().on_activate(
                                    false,
                                    crate::kit::interaction::ControlActivation::Action,
                                    move |_, _, cx| {
                                        cx.stop_propagation();
                                        let action = action.clone();
                                        cx.defer(move |cx| action(side, line, cx));
                                    },
                                )
                            });
                        row_with_lane(element, Some(lane), column, lane_width)
                    }
                }
            })
            .collect()
    }
}

/// A row with its lane: in a column of its own before the row when the pane
/// makes room for people, so the row starts past it; else over the start of
/// the row's line numbers, where the row does not move.
fn row_with_lane(
    element: AnyElement,
    lane: Option<gpui::Stateful<gpui::Div>>,
    column: Pixels,
    lane_width: Pixels,
) -> AnyElement {
    if column > px(0.0) {
        let lane = match lane {
            Some(lane) => lane.flex_none().w(column).into_any_element(),
            None => div().flex_none().w(column).into_any_element(),
        };
        return div()
            .flex()
            .w_full()
            .child(lane)
            .child(div().flex_grow(1.0).child(element))
            .into_any_element();
    }
    let Some(lane) = lane else {
        return element;
    };
    div()
        .relative()
        .child(element)
        .child(lane.absolute().left_0().top_0().bottom_0().w(lane_width))
        .into_any_element()
}
