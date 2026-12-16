use super::super::diff_search::{DiffSearchMatcher, DiffSearchOptions};
use super::targets::{STREAM_DEFERRED_CHANGED_LINES, changed_lines};
use super::{DiffStreamView, StreamBody, StreamSection};
use crate::view::{DiffCaseMode, DiffContentMode, DiffViewMode, DiffWhitespaceMode, components};
use gitcomet_core::diff_engine::DiffEngine;
use gitcomet_state::model::{RepoState, StreamScope};
use gitcomet_state::msg::Msg;
use gpui::{App, Context, SharedString};
use rustc_hash::FxHashMap;
use smallvec::SmallVec;
use std::path::{Path, PathBuf};

const SEARCH_WINDOW: usize = 8;

impl StreamSection {
    fn preview_without_text(&self) -> bool {
        self.entry.key.extension().is_some() && self.display.uses_media_viewport()
    }
}

/// A query over every file of the stream.
pub(super) struct StreamSearch {
    query: SharedString,
    options: DiffSearchOptions,
    /// The query is a regular expression that does not compile.
    invalid: bool,
    /// Matches per file, for each file searched so far. A count stands for
    /// the content and display it was taken under: `forget_counts` and
    /// `follow_worktree` drop the ones a change made stale.
    counts: FxHashMap<PathBuf, usize>,
    next: usize,
    total: usize,
    matching_files: usize,
    counted_under: Option<SearchDisplay>,
    /// The repository's worktree-change, local-write and diff-base
    /// revisions at the last look.
    worktree: Option<[u64; 3]>,
    /// A file stepped into for its first match, or its last, once it has
    /// loaded and been searched.
    pub(super) landing: Option<(PathBuf, bool)>,
}

/// The settings that decide which rows a file draws, and so what a search
/// of it counts.
#[derive(Clone, Copy, PartialEq)]
struct SearchDisplay {
    view_mode: DiffViewMode,
    content_mode: DiffContentMode,
    word_wrap: bool,
    whitespace_mode: DiffWhitespaceMode,
    case_mode: DiffCaseMode,
    engine: DiffEngine,
}

impl StreamSearch {
    /// Every file is read again.
    pub(super) fn forget_counts(&mut self) {
        self.counts.clear();
        self.next = 0;
        self.total = 0;
        self.matching_files = 0;
        self.landing = None;
    }

    #[cfg(test)]
    pub(super) fn counted_files(&self) -> usize {
        self.counts.len()
    }

    fn record(&mut self, path: &Path, matches: usize) {
        if let Some(previous) = self.counts.get_mut(path) {
            if *previous == matches {
                return;
            }
            self.total -= *previous;
            self.matching_files -= usize::from(*previous > 0);
            *previous = matches;
        } else {
            self.counts.insert(path.to_owned(), matches);
        }
        self.total += matches;
        self.matching_files += usize::from(matches > 0);
    }

    pub(super) fn forget(&mut self, path: &Path) {
        if let Some(matches) = self.counts.remove(path) {
            self.next = 0;
            self.total -= matches;
            self.matching_files -= usize::from(matches > 0);
        }
    }

    pub(super) fn retain(&mut self, keep: impl Fn(&Path) -> bool) {
        self.next = 0;
        self.counts.retain(|key, _| keep(key));
        self.total = self.counts.values().sum();
        self.matching_files = self.counts.values().filter(|&&n| n > 0).count();
    }

    /// Drops the counts of the files the working tree or the index changed
    /// since the last look, when `scope` reads either.
    pub(super) fn follow_worktree(&mut self, repo: &RepoState, scope: &StreamScope) {
        let follows = matches!(
            scope,
            StreamScope::Worktree { .. } | StreamScope::Range { to: None, .. }
        );
        if !follows {
            return;
        }
        let now = [
            repo.worktree_change_rev,
            repo.local_worktree_write_rev,
            repo.diff_base_rev,
        ];
        let Some(seen) = self.worktree.replace(now) else {
            return;
        };
        if seen == now {
            return;
        }
        // Our own write and an index change name no path; neither does a
        // worktree change too broad or too far back to list.
        match repo.worktree_paths_changed_since(seen[0]).paths() {
            Some(paths) if seen[1..] == now[1..] => {
                let changed = gitcomet_state::msg::ChangedPaths::Known(paths.into());
                self.retain(|path| !changed.may_have_changed(path));
            }
            _ => self.forget_counts(),
        }
    }
}

impl DiffStreamView {
    /// Starts, changes or ends the search the pane's bar asks for.
    pub(in crate::view) fn set_search(
        &mut self,
        search: Option<(SharedString, DiffSearchOptions)>,
        cx: &mut Context<Self>,
    ) {
        let unchanged = match (&self.search, &search) {
            (None, None) => true,
            (Some(current), Some((query, options))) => {
                current.query == *query && current.options == *options
            }
            _ => false,
        };
        if unchanged {
            return;
        }
        self.search = search.map(|(query, options)| {
            // Checked once here: an expression that does not compile reads
            // no file and reports itself, not "no matches" from each file.
            let invalid = DiffSearchMatcher::new(query.as_ref(), options)
                .regex_error()
                .is_some();
            StreamSearch {
                query,
                options,
                invalid,
                counts: FxHashMap::default(),
                next: 0,
                total: 0,
                matching_files: 0,
                counted_under: None,
                worktree: None,
                landing: None,
            }
        });
        for renderer in self.live_renderers() {
            renderer.update(cx, |pane, cx| {
                pane.stream_search_clear();
                cx.notify();
            });
        }
        cx.notify();
    }

    fn pending_search_files(&self) -> impl Iterator<Item = usize> + '_ {
        self.search
            .iter()
            .filter(|search| !search.invalid)
            .flat_map(move |search| {
                (search.next..self.sections.len()).filter(move |&ix| {
                    let section = &self.sections[ix];
                    !matches!(
                        section.entry.body,
                        StreamBody::Conflict | StreamBody::Submodule
                    ) && !section.preview_without_text()
                        && !search.counts.contains_key(&section.entry.key)
                })
            })
    }

    pub(super) fn search_scan_target(&self) -> Option<usize> {
        self.pending_search_files().next()
    }

    pub(super) fn search_window(&self) -> SmallVec<[usize; SEARCH_WINDOW]> {
        let mut batch = SmallVec::new();
        let mut lines = 0u32;
        for ix in self.pending_search_files().take(SEARCH_WINDOW) {
            lines = lines.saturating_add(changed_lines(self.sections[ix].entry.stats.as_ref()));
            if !batch.is_empty() && lines > STREAM_DEFERRED_CHANGED_LINES {
                break;
            }
            batch.push(ix);
        }
        batch
    }

    /// Searches every loaded file for the query and records its matches.
    /// True when a file was read for the first time, so the next one can be.
    pub(super) fn search_live_sections(
        &mut self,
        preferences: &super::DiffPreferences,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(search) = self.search.as_mut().filter(|search| !search.invalid) else {
            return false;
        };
        // Rows are what is counted, and the display decides the rows.
        let display = SearchDisplay {
            view_mode: preferences.view_mode,
            content_mode: preferences.content_mode,
            word_wrap: preferences.word_wrap,
            whitespace_mode: preferences.whitespace_mode,
            case_mode: preferences.case_mode,
            engine: preferences.engine,
        };
        if search.counted_under.replace(display) != Some(display) {
            search.forget_counts();
        }
        let read_before = search.counts.len();
        for &ix in &self.live {
            let section = &self.sections[ix];
            let Some(renderer) = section.renderer() else {
                continue;
            };
            let matches = if section.preview_without_text() {
                Some(0)
            } else {
                renderer.update(cx, |pane, cx| {
                    pane.stream_search_count(&search.query, search.options, cx)
                })
            };
            if let Some(matches) = matches {
                search.record(&section.entry.key, matches);
            }
        }
        // A file stepped into shows its first or last match once searched.
        if let Some((key, last)) = search.landing.clone()
            && let Some(&matches) = search.counts.get(&key)
        {
            search.landing = None;
            if matches > 0
                && let Some(renderer) = self
                    .positions
                    .get(&key)
                    .and_then(|&ix| self.sections[ix].renderer())
            {
                let ix = if last { matches - 1 } else { 0 };
                renderer.update(cx, |pane, cx| {
                    pane.stream_search_select(ix);
                    cx.notify();
                });
            }
        }
        let advanced = search.counts.len().saturating_sub(read_before);
        #[cfg(test)]
        {
            self.search_files_read += advanced;
        }
        if advanced > 0 {
            let next = self.search_scan_target().unwrap_or(self.sections.len());
            if let Some(search) = &mut self.search {
                search.next = next;
            }
        }
        advanced > 0
    }

    /// The bar's label: the focused match over all files, how many there
    /// are, and in how many files.
    pub(in crate::view) fn search_status(&self, cx: &App) -> components::QuickSearchStatus {
        use components::QuickSearchStatus;
        let Some(search) = &self.search else {
            return QuickSearchStatus::Empty;
        };
        if search.invalid {
            return QuickSearchStatus::InvalidRegex;
        }
        let complete = self.search_scan_target().is_none();
        let total = search.total;
        if total == 0 {
            return if complete {
                QuickSearchStatus::NoMatches
            } else {
                QuickSearchStatus::Searching
            };
        }
        // The focused match is the viewed file's; those before it count first.
        let viewed = self.viewed_section();
        let current = self
            .sections
            .get(viewed)
            .and_then(StreamSection::renderer)
            .and_then(|renderer| renderer.read(cx).diff_search_match_ix)
            .map(|ix| {
                let before: usize = self.sections[..viewed]
                    .iter()
                    .filter_map(|section| search.counts.get(&section.entry.key))
                    .sum();
                before + ix
            });
        QuickSearchStatus::Stream {
            current,
            total,
            files: search.matching_files,
            complete,
        }
    }

    /// Whether a step has a match to go to: the pane's previous and next
    /// follow the stream's files, not the pane's own renderer.
    pub(in crate::view) fn search_can_step(&self) -> bool {
        self.search.as_ref().is_some_and(|search| search.total > 0)
    }

    /// Steps to the next or previous match, on into the next file that has
    /// one, wrapping at the ends.
    pub(in crate::view) fn step_search(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(search) = &self.search else {
            return;
        };
        let viewed = self.viewed_section();
        let Some(section) = self.sections.get(viewed) else {
            return;
        };
        // Inside the viewed file while it has a match that way.
        let within = section.renderer().and_then(|renderer| {
            if search
                .counts
                .get(&section.entry.key)
                .copied()
                .unwrap_or_default()
                == 0
            {
                return None;
            }
            let pane = renderer.read(cx);
            let matches = pane.diff_search_matches.len();
            match pane.diff_search_match_ix {
                _ if matches == 0 => None,
                None => Some(if forward { 0 } else { matches - 1 }),
                Some(ix) if forward => (ix + 1 < matches).then_some(ix + 1),
                Some(ix) => ix.checked_sub(1),
            }
        });
        if let (Some(ix), Some(renderer)) = (within, section.renderer()) {
            renderer.update(cx, |pane, cx| {
                pane.stream_search_select(ix);
                cx.notify();
            });
            self.active = Some(section.entry.key.clone());
            cx.notify();
            return;
        }
        // The next file with a match, around the ends and back to this one.
        let files = self.sections.len();
        let order = (1..=files).map(|step| {
            if forward {
                (viewed + step) % files
            } else {
                (viewed + files - step) % files
            }
        });
        let Some(next) = order.map(|ix| &self.sections[ix]).find(|section| {
            search
                .counts
                .get(&section.entry.key)
                .is_some_and(|n| *n > 0)
        }) else {
            return;
        };
        let (key, target) = (next.entry.key.clone(), next.entry.target.clone());
        // A match behind a long diff's card: the step asks for the diff.
        if next.entry.body == StreamBody::Deferred {
            self.shown.insert(key.clone());
            self.dimensions = None;
        }
        let Some(stream) = &self.key else {
            return;
        };
        self.store.dispatch(Msg::SelectDiff {
            repo_id: stream.repo_id,
            target,
        });
        if let Some(ix) = self.section_ix(&key) {
            self.follow_in_file_list(ix, cx);
        }
        self.active = Some(key.clone());
        if let Some(search) = &mut self.search {
            // The file may have unloaded since it was read: search it again.
            search.forget(&key);
            search.landing = Some((key, !forward));
        }
        cx.notify();
    }
}
