//! The result list: a flat row index over the search's chunks, and the rows
//! drawn from it.
//!
//! Results arrive in chunks the store only ever appends to, so the index grows
//! with them instead of being rebuilt on every update.

use super::DeepSearchView;
use crate::kit::interaction::{self as controls, ControlInteractionExt as _};
use crate::theme::AppTheme;
use crate::ui_scale;
use crate::view::components;
use gitcomet_core::deep_search::{
    DeepSearchChangeSide, DeepSearchChunk, DeepSearchGroup, DeepSearchHit, DeepSearchSource,
};
use gitcomet_state::deep_search::DeepSearchResults;
use gpui::prelude::*;
use gpui::{AnyElement, FontWeight, HighlightStyle, SharedString, Window, div, px};
use palette::IntoColor;
use std::ops::Range;
use std::sync::Arc;

/// Height of every row, headers and hits alike: the list is uniform.
pub(super) const ROW_HEIGHT_PX: f32 = 26.0;

/// One row of the list, by position in the results.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ResultRow {
    /// A file, a commit, or a file in a commit.
    Group { chunk: u32, group: u32 },
    /// A matching line under its group.
    Hit { chunk: u32, group: u32, hit: u32 },
}

#[derive(Default)]
pub(super) struct ResultRows {
    rows: Vec<ResultRow>,
    /// How many chunks the rows cover, and the last of them, to tell more of
    /// the same results from another search's.
    chunks: usize,
    last_chunk: Option<Arc<DeepSearchChunk>>,
    filter: Option<DeepSearchSource>,
}

impl ResultRows {
    pub(super) fn len(&self) -> usize {
        self.rows.len()
    }

    pub(super) fn get(&self, ix: usize) -> Option<&ResultRow> {
        self.rows.get(ix)
    }

    /// The first row that is a match, else the first row.
    pub(super) fn first_hit(&self) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| matches!(row, ResultRow::Hit { .. }))
            .or_else(|| (!self.rows.is_empty()).then_some(0))
    }

    /// Brings the rows up to `results`; true when they changed.
    pub(super) fn sync(
        &mut self,
        results: &DeepSearchResults,
        filter: Option<DeepSearchSource>,
    ) -> bool {
        let continues = self.filter == filter
            && results.chunks.len() >= self.chunks
            && match (&self.last_chunk, self.chunks.checked_sub(1)) {
                (Some(seen), Some(last)) => Arc::ptr_eq(seen, &results.chunks[last]),
                (None, None) => true,
                _ => false,
            };
        if continues && results.chunks.len() == self.chunks {
            return false;
        }
        if !continues {
            self.rows.clear();
            self.chunks = 0;
            self.filter = filter;
        }
        for (chunk_ix, chunk) in results.chunks.iter().enumerate().skip(self.chunks) {
            push_chunk_rows(&mut self.rows, chunk_ix as u32, chunk, filter);
        }
        self.chunks = results.chunks.len();
        self.last_chunk = results.chunks.last().cloned();
        true
    }
}

fn push_chunk_rows(
    rows: &mut Vec<ResultRow>,
    chunk_ix: u32,
    chunk: &DeepSearchChunk,
    filter: Option<DeepSearchSource>,
) {
    for (group_ix, group) in chunk.groups.iter().enumerate() {
        if filter.is_some_and(|filter| filter != group.source) {
            continue;
        }
        let group_ix = group_ix as u32;
        rows.push(ResultRow::Group {
            chunk: chunk_ix,
            group: group_ix,
        });
        // A path match is its own header: the path is the matching line.
        if group.source == DeepSearchSource::Path {
            continue;
        }
        rows.extend(group.hits.clone().map(|hit| ResultRow::Hit {
            chunk: chunk_ix,
            group: group_ix,
            hit,
        }));
    }
}

/// A short commit id.
pub(super) fn short_id(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

/// The badge a group leads with.
fn source_badge(source: DeepSearchSource) -> &'static str {
    match source {
        DeepSearchSource::Path => "Path",
        DeepSearchSource::Message => "Commit",
        DeepSearchSource::Content => "File",
        DeepSearchSource::Change => "Change",
    }
}

/// A source's name in the result filters.
pub(super) fn short_source(source: DeepSearchSource) -> &'static str {
    match source {
        DeepSearchSource::Path => "Paths",
        DeepSearchSource::Message => "Commits",
        DeepSearchSource::Content => "Files",
        DeepSearchSource::Change => "Changes",
    }
}

/// Match highlights for a snippet, merged over its syntax colours.
fn snippet_highlights(
    theme: AppTheme,
    text: &str,
    matches: &[Range<u32>],
    path: Option<&std::path::Path>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let matched = HighlightStyle {
        color: Some(theme.colors.accent.foreground.into_color()),
        background_color: Some(
            crate::theme::with_alpha(
                theme.colors.accent.foreground,
                if theme.is_dark { 0.22 } else { 0.16 },
            )
            .into_color(),
        ),
        font_weight: Some(FontWeight::BOLD),
        ..HighlightStyle::default()
    };
    let matches = matches
        .iter()
        .map(|range| range.start as usize..(range.end as usize).min(text.len()))
        .filter(|range| range.start < range.end && text.is_char_boundary(range.start))
        .filter(|range| text.is_char_boundary(range.end))
        .map(|range| (range, matched));
    let syntax = path
        .and_then(crate::view::rows::diff_syntax_language_for_path)
        .map(|language| {
            crate::view::rows::syntax_highlights_for_line(
                theme,
                text,
                language,
                crate::view::rows::DiffSyntaxMode::HeuristicOnly,
            )
        })
        .unwrap_or_default();
    gpui::combine_highlights(syntax, matches).collect()
}

impl DeepSearchView {
    pub(super) fn render_rows(
        &mut self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        range
            .filter_map(|ix| {
                let row = *self.rows.get(ix)?;
                let selected = self.selected == Some(ix);
                let element = match row {
                    ResultRow::Group { chunk, group } => {
                        let chunk = self.search.results.chunks.get(chunk as usize)?.clone();
                        let group = chunk.groups.get(group as usize)?;
                        self.render_group_row(&chunk, group, cx)
                    }
                    ResultRow::Hit { chunk, group, hit } => {
                        let chunk = self.search.results.chunks.get(chunk as usize)?.clone();
                        let group = chunk.groups.get(group as usize)?;
                        let hit = chunk.hits.get(hit as usize)?;
                        self.render_hit_row(&chunk, group, hit, cx)
                    }
                };
                Some(self.row_frame(ix, selected, element, cx))
            })
            .collect()
    }

    fn row_frame(
        &self,
        ix: usize,
        selected: bool,
        content: AnyElement,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = AppTheme::current(cx);
        let scaled_px = crate::ui_scale::scaler(ui_scale::UiScale::current(cx));
        div()
            .id(("deep_search_row", ix))
            .debug_selector(move || format!("deep_search_row_{ix}"))
            .h(scaled_px(ROW_HEIGHT_PX))
            .w_full()
            .px(scaled_px(6.0))
            .child(
                div()
                    .id(("deep_search_row_fill", ix))
                    .h_full()
                    .w_full()
                    .flex()
                    .items_center()
                    .px(scaled_px(8.0))
                    .rounded(px(theme.radii.row))
                    .control_interaction(
                        controls::InteractionStyle::new(theme),
                        controls::InteractionState::default()
                            .selected(selected, theme.active_overlay()),
                    )
                    .child(content),
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                    this.selected = Some(ix);
                    this.activate_row(ix, window, cx);
                }),
            )
            .into_any_element()
    }

    fn render_group_row(
        &self,
        chunk: &DeepSearchChunk,
        group: &DeepSearchGroup,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = AppTheme::current(cx);
        let scaled_px = crate::ui_scale::scaler(ui_scale::UiScale::current(cx));
        let secondary = theme.colors.foreground.secondary;
        let path = group.path.as_ref().map(|path| path.display().to_string());
        let label: AnyElement = match group.source {
            DeepSearchSource::Path => match chunk.group_hits(group).first() {
                Some(hit) => self.snippet_text(chunk, hit, None, theme, cx),
                None => self.plain_text(path.unwrap_or_default(), theme, cx),
            },
            DeepSearchSource::Content => self.plain_text(path.unwrap_or_default(), theme, cx),
            DeepSearchSource::Message | DeepSearchSource::Change => {
                let commit = group.commit.as_ref();
                let summary = commit.map(|commit| commit.summary.to_string());
                let text = match (group.source, path) {
                    (DeepSearchSource::Change, Some(path)) => path,
                    _ => summary.clone().unwrap_or_default(),
                };
                self.plain_text(text, theme, cx)
            }
        };
        let commit_detail = group.commit.as_ref().map(|commit| {
            let mut detail = short_id(commit.id.as_ref()).to_owned();
            if group.source == DeepSearchSource::Change {
                detail.push_str("  ");
                detail.push_str(&commit.summary);
            } else if !commit.author.is_empty() {
                detail.push_str("  ");
                detail.push_str(&commit.author);
            }
            SharedString::from(detail)
        });
        let worktree = self.worktree_label(group);
        let count = group.hits.end - group.hits.start;
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .items_center()
            .gap(scaled_px(8.0))
            .child(
                div()
                    .flex_none()
                    .w(scaled_px(54.0))
                    .text_size(theme.ui_text(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(secondary)
                    .child(source_badge(group.source)),
            )
            .child(div().flex_1().min_w(px(0.0)).child(label))
            .when_some(worktree, |row, worktree| {
                row.child(
                    div()
                        .flex_none()
                        .text_size(theme.ui_text(11.0))
                        .text_color(secondary)
                        .child(worktree),
                )
            })
            .when_some(commit_detail, |row, detail| {
                row.child(
                    div()
                        .flex_none()
                        .max_w(scaled_px(260.0))
                        .overflow_hidden()
                        .truncate()
                        .font_family(crate::view::UI_MONOSPACE_FONT_FAMILY)
                        .text_size(theme.ui_text(11.0))
                        .text_color(secondary)
                        .child(detail),
                )
            })
            .when(group.source != DeepSearchSource::Path, |row| {
                row.child(
                    div()
                        .flex_none()
                        .text_size(theme.ui_text(11.0))
                        .text_color(secondary)
                        .child(count.to_string()),
                )
            })
            .into_any_element()
    }

    fn render_hit_row(
        &self,
        chunk: &DeepSearchChunk,
        group: &DeepSearchGroup,
        hit: &DeepSearchHit,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = AppTheme::current(cx);
        let scaled_px = crate::ui_scale::scaler(ui_scale::UiScale::current(cx));
        let (marker, marker_color) = match hit.side {
            Some(DeepSearchChangeSide::Added) => ("+", theme.colors.status.success.foreground),
            Some(DeepSearchChangeSide::Removed) => ("−", theme.colors.status.danger.foreground),
            None => ("", theme.colors.foreground.secondary),
        };
        let syntax_path = match group.source {
            DeepSearchSource::Content | DeepSearchSource::Change => group.path.as_deref(),
            _ => None,
        };
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .items_center()
            .gap(scaled_px(6.0))
            .font_family(crate::view::UI_MONOSPACE_FONT_FAMILY)
            .child(
                div()
                    .flex_none()
                    .w(scaled_px(54.0))
                    .flex()
                    .justify_end()
                    .text_size(theme.ui_text(11.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(hit.line.to_string()),
            )
            .child(
                div()
                    .flex_none()
                    .w(scaled_px(10.0))
                    .text_size(theme.ui_text(12.0))
                    .text_color(marker_color)
                    .child(marker),
            )
            .child(div().flex_1().min_w(px(0.0)).child(self.snippet_text(
                chunk,
                hit,
                syntax_path,
                theme,
                cx,
            )))
            .into_any_element()
    }

    fn snippet_text(
        &self,
        chunk: &DeepSearchChunk,
        hit: &DeepSearchHit,
        syntax_path: Option<&std::path::Path>,
        theme: AppTheme,
        cx: &gpui::Context<Self>,
    ) -> AnyElement {
        let text = chunk.snippet(hit);
        let matches = chunk.match_ranges(hit);
        let highlights = snippet_highlights(theme, text, matches, syntax_path);
        let focus = matches
            .first()
            .map(|range| range.start as usize..range.end as usize)
            .filter(|range| range.end <= text.len());
        let mut label = components::TruncatedText::new(text.to_owned(), theme.ui_text(12.0))
            .profile(components::TextTruncationProfile::End)
            .text_color(theme.colors.foreground.primary)
            .focus_range(focus);
        if !highlights.is_empty() {
            label = label.highlights(highlights);
        }
        label.render(cx).into_any_element()
    }

    fn plain_text(&self, text: String, theme: AppTheme, cx: &gpui::Context<Self>) -> AnyElement {
        components::TruncatedText::new(text, theme.ui_text(13.0))
            .profile(components::TextTruncationProfile::Middle)
            .text_color(theme.colors.foreground.primary)
            .render(cx)
            .into_any_element()
    }

    /// The other checkout a group is in, by folder name; none for the tab's own.
    fn worktree_label(&self, group: &DeepSearchGroup) -> Option<SharedString> {
        if self.workdir.as_deref() == Some(&*group.worktree) {
            return None;
        }
        let name = group.worktree.file_name()?.to_string_lossy().into_owned();
        Some(name.into())
    }
}
