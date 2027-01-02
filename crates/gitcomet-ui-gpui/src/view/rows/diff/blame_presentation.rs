use super::super::diff_canvas;
use super::super::*;
use gitcomet_core::domain::DiffPreviewTextSide;
use std::rc::Rc;

/// Per-view memo behind [`BlameRenderCtx`]. Relative times are keyed by
/// timestamp within a ten-second bucket of "now", so a label is formatted once
/// per bucket rather than once per run-start row per frame.
#[derive(Default)]
pub(in crate::view) struct BlameLabelCache {
    when_bucket: i64,
    when: FxHashMap<i64, SharedString>,
    initials: FxHashMap<std::sync::Arc<str>, SharedString>,
}

impl BlameRenderCtx {
    fn relative_time_label(&self, author_time_unix: i64) -> SharedString {
        let now_secs = self
            .now
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let bucket = now_secs / 10;
        let mut cache = self.labels.borrow_mut();
        if cache.when_bucket != bucket {
            cache.when_bucket = bucket;
            cache.when.clear();
        }
        cache
            .when
            .entry(author_time_unix)
            .or_insert_with(|| {
                crate::view::date_time::format_relative_time(author_time_unix, self.now).into()
            })
            .clone()
    }

    fn initials_label(&self, author: &std::sync::Arc<str>) -> SharedString {
        let mut cache = self.labels.borrow_mut();
        if let Some(label) = cache.initials.get(author) {
            return label.clone();
        }
        if cache.initials.len() >= 4_096 {
            cache.initials.clear();
        }
        let label: SharedString = super::blame::author_initials(author).into();
        cache
            .initials
            .insert(std::sync::Arc::clone(author), label.clone());
        label
    }
}

/// Snapshot of blame data needed to render the annotation column for one diff
/// render pass. Owns its data (an `Arc` clone of the loaded blame plus the
/// recency range and a single `now` timestamp) so it does not borrow the view.
#[derive(Clone)]
pub(in crate::view) struct BlameRenderCtx {
    side: DiffPreviewTextSide,
    run: Option<BlameRun>,
    stream_top: Option<Pixels>,
    lines: std::sync::Arc<Vec<gitcomet_core::services::BlameLine>>,
    range: Option<(i64, i64)>,
    now: std::time::SystemTime,
    /// Relative-time and initials labels, shared with the view across frames:
    /// every run-start row formatted both per frame.
    labels: std::rc::Rc<std::cell::RefCell<BlameLabelCache>>,
    path: std::sync::Arc<std::path::Path>,
    /// The commit currently being viewed (when blaming a specific revision), used
    /// to hide the "view file at this commit" action on lines from that commit.
    viewed_commit: Option<std::sync::Arc<str>>,
    /// The working-tree area being blamed (`Some` for staged/unstaged diffs),
    /// used to classify uncommitted lines as staged vs unstaged. `None` when
    /// blaming a committed revision, where that distinction has no meaning.
    area: Option<gitcomet_core::domain::DiffArea>,
}

impl BlameRenderCtx {
    fn label(
        &self,
        starts_run: bool,
        make: impl FnOnce() -> diff_canvas::BlameLabel,
    ) -> Rc<diff_canvas::BlameLabel> {
        if !starts_run && let Some(run) = &self.run {
            return Rc::clone(&run.label);
        }
        Rc::new(diff_canvas::BlameLabel {
            stream_top: self.stream_top,
            ..make()
        })
    }

    /// How many lines the blamed revision has.
    ///
    /// The editor compares this against its buffer to work out how far unsaved
    /// edits have slid the attribution below them.
    pub(in crate::view) fn line_count(&self) -> usize {
        self.lines.len()
    }
}

/// Staged vs unstaged classification for an uncommitted blame row when blaming a
/// working-tree area.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum LocalChange {
    Staged,
    Unstaged,
}

/// Classify an uncommitted (or removal) blame row as staged vs unstaged from
/// whether it is a genuine *context* line and the blamed [`DiffArea`].
///
/// `Staged` area: every local line is staged. `Unstaged` area: an unchanged
/// *context* line (identical in index and worktree but differing from `HEAD`) is
/// a *staged* change; any actual change on the new side — an add or a
/// modification — is an *unstaged* change, which therefore overrides staged when
/// a line carries both staged and unstaged edits. Removals are also changes and
/// are classified with `is_context == false`. Views without diff sidedness (full
/// file content) pass `is_context == false`, yielding the area default
/// (`Staged → Staged`, `Unstaged → Unstaged`).
fn classify_local_change(area: gitcomet_core::domain::DiffArea, is_context: bool) -> LocalChange {
    use gitcomet_core::domain::DiffArea;
    match area {
        DiffArea::Staged => LocalChange::Staged,
        DiffArea::Unstaged if is_context => LocalChange::Staged,
        DiffArea::Unstaged => LocalChange::Unstaged,
    }
}

/// Run-grouping identity for a blamed row. Consecutive rows in the same group
/// collapse into one attribution run (the textual label is painted only on the
/// run start). Local lines all share the all-zero commit id, so the
/// staged/unstaged kind is part of the group to break a run at a staged↔unstaged
/// boundary.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BlameGroup {
    Committed,
    /// A local change; `None` when blaming a revision (legacy "Now" rendering).
    Local(Option<LocalChange>),
}

#[derive(Clone)]
struct BlameRun {
    line: Option<u32>,
    group: BlameGroup,
    label: Rc<diff_canvas::BlameLabel>,
}

/// Border color for a local-change group, reusing the diff add/remove palette.
fn local_change_color(theme: AppTheme, local: Option<LocalChange>) -> gpui::Rgba {
    match local {
        Some(LocalChange::Staged) => crate::theme::blame_staged_color(theme),
        Some(LocalChange::Unstaged) => crate::theme::blame_unstaged_color(theme),
        None => crate::theme::blame_local_change_color(theme.is_dark),
    }
}

/// Run-start label for a local-change group.
fn local_change_label(local: Option<LocalChange>) -> &'static str {
    match local {
        Some(LocalChange::Staged) => "Staged",
        Some(LocalChange::Unstaged) => "Unstaged",
        None => "Now",
    }
}

pub(in crate::view) fn build_row_blame_paint(
    ctx: &mut BlameRenderCtx,
    is_context: bool,
    old_line: Option<u32>,
    new_line: Option<u32>,
    theme: AppTheme,
) -> Option<diff_canvas::RowBlamePaint> {
    let line = match ctx.side {
        DiffPreviewTextSide::Old => old_line.or(new_line),
        DiffPreviewTextSide::New => new_line,
    };
    let Some((paint, group)) = build_row_blame_paint_inner(ctx, is_context, old_line, line, theme)
    else {
        ctx.run = None;
        return None;
    };
    ctx.run = Some(BlameRun {
        line: line.or_else(|| ctx.run.as_ref().and_then(|run| run.line)),
        group,
        label: Rc::clone(&paint.label),
    });
    Some(paint)
}

fn build_row_blame_paint_inner(
    ctx: &BlameRenderCtx,
    is_context: bool,
    old_line: Option<u32>,
    line_number: Option<u32>,
    theme: AppTheme,
) -> Option<(diff_canvas::RowBlamePaint, BlameGroup)> {
    let prev = ctx.run.as_ref();
    // A pure removal (no new-side line) has no `BlameLine` to attribute, but in a
    // working-tree blame it is still a local change worth a colored bar so a
    // deleted chunk is visible in the annotation column. A removal is a change,
    // so it never counts as context.
    if line_number.is_none() {
        let area = ctx.area?;
        old_line?;
        let local = classify_local_change(area, false);
        let group = BlameGroup::Local(Some(local));
        let is_run_start = prev.is_none_or(|run| run.group != group);
        return Some((removal_blame_paint(ctx, local, is_run_start, theme), group));
    }

    let previous_line = prev.and_then(|run| run.line);
    let annotation = super::blame::blame_for_new_line(&ctx.lines, line_number, previous_line)?;
    let line = annotation.line;
    // Working-tree blame surfaces not-yet-committed lines with an empty or
    // all-zero object id. These render as a distinct local-change row: a
    // staged/unstaged-colored bar, the matching label, no author initials, no
    // summary, and no action icons.
    let uncommitted = gitcomet_core::domain::is_uncommitted_commit_id(&line.commit_id);
    let group = if uncommitted {
        BlameGroup::Local(ctx.area.map(|area| classify_local_change(area, is_context)))
    } else {
        BlameGroup::Committed
    };
    let is_run_start = prev.is_none_or(|run| run.group != group)
        || (annotation.is_run_start && line_number != previous_line);

    let border = match group {
        BlameGroup::Local(local) => local_change_color(theme, local),
        BlameGroup::Committed => {
            let t = match (line.author_time_unix, ctx.range) {
                (Some(ts), Some(range)) => super::blame::blame_recency_t(ts, range),
                _ => 1.0,
            };
            crate::theme::blame_heat_color(theme.is_dark, t)
        }
    };
    let label = ctx.label(is_run_start, || match group {
        BlameGroup::Local(local) => diff_canvas::BlameLabel {
            when: local_change_label(local).into(),
            ..Default::default()
        },
        BlameGroup::Committed => diff_canvas::BlameLabel {
            when: line
                .author_time_unix
                .map(|ts| ctx.relative_time_label(ts))
                .unwrap_or_else(|| "unknown".into()),
            initials: ctx.initials_label(&line.author),
            summary: SharedString::from(line.summary.clone()),
            body: line.body.clone().map(SharedString::from),
            ..Default::default()
        },
    });
    let source_path = line.source_path.as_deref().map(std::sync::Arc::from);
    let prior_revision = line.previous_revision.as_deref().cloned().or_else(|| {
        line.prior_commit
            .as_ref()
            .map(|base| gitcomet_core::services::BlameRevision {
                commit_id: gitcomet_core::domain::CommitId(base.clone()),
                path: source_path.clone().unwrap_or_else(|| ctx.path.clone()),
            })
    });
    let paint = diff_canvas::RowBlamePaint {
        border,
        label,
        commit_id: gitcomet_core::domain::CommitId(line.commit_id.clone()),
        path: std::sync::Arc::clone(&ctx.path),
        source_path,
        prior_exists: line.prior_exists,
        prior_revision,
        is_viewed_commit: ctx.viewed_commit.as_deref() == Some(line.commit_id.as_ref()),
    };
    Some((paint, group))
}

/// Build the annotation paint for a pure-removal row, which has no `BlameLine`:
/// just a colored bar plus the staged/unstaged label on the run start.
fn removal_blame_paint(
    ctx: &BlameRenderCtx,
    local: LocalChange,
    is_run_start: bool,
    theme: AppTheme,
) -> diff_canvas::RowBlamePaint {
    diff_canvas::RowBlamePaint {
        border: local_change_color(theme, Some(local)),
        label: ctx.label(is_run_start, || diff_canvas::BlameLabel {
            when: local_change_label(Some(local)).into(),
            ..Default::default()
        }),
        commit_id: gitcomet_core::domain::CommitId(std::sync::Arc::from("")),
        path: std::sync::Arc::clone(&ctx.path),
        source_path: None,
        prior_exists: false,
        prior_revision: None,
        is_viewed_commit: false,
    }
}

impl DiffRenderer {
    /// Test-only reader for the blame lines behind that context.
    ///
    /// `blame_render_ctx` needs `&mut self` to memoize its time range, which a
    /// `read`-borrowed pane cannot give it.
    #[cfg(test)]
    pub(in crate::view) fn blame_render_ctx_for_test(
        &self,
    ) -> Option<&std::sync::Arc<Vec<gitcomet_core::services::BlameLine>>> {
        if !self.annotation_active() || !self.blame_matches_rendered_target() {
            return None;
        }
        match &self.bound_diff_state(self.active_repo()?).blame {
            gitcomet_state::model::Loadable::Ready(lines) => Some(lines),
            _ => None,
        }
    }

    /// Build a blame render context when annotate is enabled and blame for the
    /// current target is loaded; otherwise `None`.
    ///
    /// While the same target reloads, falls back to the annotations retained by
    /// the store (`retained_blame_while_loading`) so the column keeps its
    /// contents instead of blanking on every refresh. The retained value is
    /// dropped when blame re-targets, so it always describes `blame_path`.
    pub(in crate::view) fn blame_render_ctx(&mut self, scale: u32) -> Option<BlameRenderCtx> {
        if !self.annotation_active() || !self.blame_matches_rendered_target() {
            return None;
        }
        let repo = self.active_repo()?;
        let lines = match &self.bound_diff_state(repo).blame {
            gitcomet_state::model::Loadable::Ready(lines) => lines,
            gitcomet_state::model::Loadable::NotLoaded
            | gitcomet_state::model::Loadable::Loading => self
                .bound_diff_state(repo)
                .retained_blame_while_loading
                .as_ref()?,
            gitcomet_state::model::Loadable::Error(_) => return None,
        };
        let path: std::sync::Arc<std::path::Path> =
            std::sync::Arc::from(self.bound_diff_state(repo).blame_path.as_deref()?);
        // When blaming a specific commit, that commit is the one currently being
        // viewed; "view file at this commit" on its own lines would be a no-op.
        let viewed_commit = match &self.bound_diff_state(repo).blame_source {
            Some(gitcomet_core::domain::BlameSource::Revision(Some(rev))) => {
                Some(std::sync::Arc::<str>::from(rev.as_str()))
            }
            _ => None,
        };
        // The blamed working-tree area, used to classify uncommitted lines as
        // staged vs unstaged. `None` for revision blame (no such distinction).
        let area = match &self.bound_diff_state(repo).blame_source {
            Some(gitcomet_core::domain::BlameSource::WorkingTree(area)) => Some(*area),
            _ => None,
        };
        let lines = std::sync::Arc::clone(lines);
        let labels = std::rc::Rc::clone(&self.blame_label_cache);
        // The time range never changes for a given loaded blame, so memoize it by
        // the blame Arc's identity instead of rescanning every frame. Compare by
        // `ptr_eq` against a held Arc clone: keeping the cached allocation alive
        // means a reloaded blame can't reuse the same address and alias a stale
        // range (an ABA hazard a bare pointer key would have).
        let range = match &self.blame_time_range_cache {
            Some((cached, range)) if std::sync::Arc::ptr_eq(cached, &lines) => *range,
            _ => {
                let range = super::blame::blame_time_range(&lines);
                self.blame_time_range_cache = Some((std::sync::Arc::clone(&lines), range));
                range
            }
        };
        Some(BlameRenderCtx {
            stream_top: self
                .stream_text_viewport(crate::ui_scale::UiScale::from_percent(scale))
                .map(|viewport| viewport.top()),
            side: self.blame_side(),
            run: None,
            lines,
            labels,
            range,
            now: std::time::SystemTime::now(),
            path,
            viewed_commit,
            area,
        })
    }
}

#[cfg(test)]
mod tests;
