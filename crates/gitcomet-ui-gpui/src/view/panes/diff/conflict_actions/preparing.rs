//! Makes the merge of a conflicted file. Short texts are merged at once. A long
//! merge is made ready on another thread, and what is on screen stays until
//! then.

use super::super::DiffRenderer;
use super::super::merge::{MergeResult, MergeVersion, Pane, PreparedMerge};
use super::sync::{lacks_sides, same_on_disk, same_stages};
use crate::ui_runtime::run_background_compute;
use crate::view::conflict_resolver::document::{MarkerStyle, MergeDocument};
use gitcomet_core::conflict_session::{ConflictPayload, ConflictSession};
use gitcomet_state::model::{
    ConflictFile, ConflictFileLoadMode, ConflictState, Loadable, RepoId, RepoState,
};
use gpui::{Context, Task};
use std::path::Path;
use std::sync::Arc;

/// So many bytes, of all versions together, are merged in less time than a
/// frame has.
const AT_ONCE: usize = 1 << 20;

/// The result as it goes into its file. Putting that together takes a while for
/// a long one.
pub(super) struct TextToSave {
    pub(super) result: MergeResult,
    pub(super) style: MarkerStyle,
    pub(super) session: Option<Arc<ConflictSession>>,
}

impl TextToSave {
    pub(super) fn put_together(&self) -> String {
        let mut style = self.style.clone();
        if self.result.has_open_conflicts()
            && let Some(session) = &self.session
        {
            // No line of the file may read like a marker.
            style.size = style.size.max(session.collision_free_marker_size());
        }
        self.result.text_with_markers(&style)
    }
}

/// What a merge is made of.
struct Versions {
    session: Option<Arc<ConflictSession>>,
    on_disk: Option<Arc<str>>,
    /// Work that is not saved, which goes along into the merge.
    unsaved: Option<TextToSave>,
    /// The merge on screen, if it says what is on disk and has the conflicts
    /// that are marked there.
    on_screen: Option<MergeDocument>,
    tab_size: usize,
}

impl Versions {
    fn len(&self) -> usize {
        let text = |payload: &ConflictPayload| payload.as_text().map_or(0, str::len);
        let sides = self.session.as_ref().map_or(0, |session| {
            text(&session.base) + text(&session.ours) + text(&session.theirs)
        });
        let unsaved = self.unsaved.as_ref().map(|unsaved| unsaved.result.len());
        let on_disk = self.on_disk.as_ref().map_or(0, |text| text.len());
        sides + on_disk + unsaved.unwrap_or_default()
    }

    fn merge(self) -> ReadyMerge {
        let session = self.session.as_deref();
        let unsaved = self.unsaved.as_ref().map(TextToSave::put_together);
        let is_unsaved = unsaved.is_some();
        // Nobody chose Local's text where Git left it without a merge.
        let starts_anew = !is_unsaved && session.is_some_and(|session| session.is_left_unmerged);
        let text = unsaved.as_deref().or(self.on_disk.as_deref());
        // The merge that goes on: it says that text, and knows more about it.
        let before = match &self.unsaved {
            Some(unsaved) => Some(unsaved.result.document()),
            None => self.on_screen.as_ref().filter(|_| !starts_anew),
        };
        let (document, result, marked) = match before.zip(text) {
            Some((before, text)) => before.reopened(session, text),
            None => session
                .and_then(|session| {
                    MergeDocument::from_session(session, text.filter(|_| !starts_anew))
                })
                .unwrap_or_else(|| {
                    let marker_size = session.map(|session| session.marker_size);
                    let text = text.unwrap_or_default();
                    MergeDocument::from_markers(text, marker_size.unwrap_or_default())
                }),
        };
        let marker_style = marked.style().cloned();
        let marked = before.is_some().then_some(marked);
        ReadyMerge {
            has_conflicts: document.conflict_count() > 0,
            merge: PreparedMerge::new(document, &result, marked, self.tab_size),
            marker_style,
            session: self.session,
            is_unsaved,
        }
    }
}

/// A merge that can be shown, with what the pane has to know about it.
pub(super) struct ReadyMerge {
    has_conflicts: bool,
    pub(super) merge: PreparedMerge,
    pub(super) session: Option<Arc<ConflictSession>>,
    /// How its file marks conflicts, if it does.
    pub(super) marker_style: Option<MarkerStyle>,
    /// Whether it has unsaved work in it.
    pub(super) is_unsaved: bool,
}

/// A merge that is being made ready, because it is long or lacks its sides.
pub(in crate::view::panes::diff) struct Preparation {
    repo: (RepoId, u64),
    /// What the store had read. It may be reading the file again by now.
    conflict: ConflictState,
    /// The unsaved work that goes along, as it was.
    unsaved: Option<MergeVersion>,
    merge: Option<ReadyMerge>,
    _work: Task<()>,
}

impl Preparation {
    /// Whether `file` and its sides say what this one is made of.
    fn is_of(&self, file: &ConflictFile, session: Option<&Arc<ConflictSession>>) -> bool {
        let is_planned = |session: Option<&Arc<ConflictSession>>| {
            session.is_some_and(|session| session.merge_plan.is_some())
        };
        let Loadable::Ready(Some(own)) = &self.conflict.conflict_file else {
            return false;
        };
        same_stages(own, file)
            && same_on_disk(own, file)
            && is_planned(self.conflict.conflict_session.as_ref()) == is_planned(session)
    }
}

/// Why a merge has nothing but the conflicts that its file marks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum MissingSides {
    /// They are read and compared now.
    OnTheirWay,
    /// They are too long to be compared.
    TooLong,
}

/// The text of the file on disk.
fn text_on_disk(session: Option<&Arc<ConflictSession>>, file: &ConflictFile) -> Option<Arc<str>> {
    let current = session.and_then(|session| session.current.as_ref());
    current
        .and_then(|current| current.as_shared_text().cloned())
        .or_else(|| file.current.clone())
}

impl DiffRenderer {
    /// What the store had read of the file at `path` before it started to read
    /// it again, if a merge of that is being made ready. What is about another
    /// file is given up.
    pub(super) fn read_before(&mut self, repo: &RepoState, path: &Path) -> Option<ConflictState> {
        let own = (repo.id, repo.lifetime());
        let preparation = &mut self.conflict_edits.preparation;
        preparation.take_if(|preparation| {
            let file = preparation.conflict.conflict_file_path.as_deref();
            preparation.repo != own || file != Some(path)
        });
        let is_reading = repo.conflict_state.conflict_file.is_loading();
        let preparation = preparation.as_ref().filter(|_| is_reading)?;
        Some(preparation.conflict.clone())
    }

    /// The store's revision of the conflict whose merge is being made ready.
    #[cfg(test)]
    pub(in crate::view) fn prepared_revision(&self) -> Option<u64> {
        let preparation = self.conflict_edits.preparation.as_ref();
        preparation.map(|preparation| preparation.conflict.conflict_rev)
    }

    /// Why the merge on screen has only conflicts, if there is something to say
    /// about it: the sides of a short file are there within a few frames.
    pub(in crate::view) fn missing_sides(&self) -> Option<MissingSides> {
        let merge = self.merge.as_ref()?;
        let file = self.conflict_resolver.loaded_file.as_ref()?;
        if merge.planned_session().is_some() {
            return None;
        }
        if !lacks_sides(file) {
            return merge.session.is_some().then_some(MissingSides::TooLong);
        }
        let repo = self.active_repo()?;
        let is_reading = repo.conflict_state.conflict_file.is_loading();
        let on_disk = file.current.as_ref().map_or(0, |text| text.len());
        let takes_a_while = on_disk.saturating_mul(Pane::ALL.len()) > AT_ONCE;
        let is_coming = is_reading || self.conflict_edits.preparation.is_some();
        (is_coming && takes_a_while).then_some(MissingSides::OnTheirWay)
    }

    /// The merge of what the store has read. `None` while it is made ready,
    /// after which the pane looks at the store again.
    ///
    /// A file that marks no conflict waits for its sides. Either somebody
    /// resolved it, or Git left it without a merge, and only they tell.
    pub(super) fn ready_merge(
        &mut self,
        repo_id: RepoId,
        file: &ConflictFile,
        session: Option<&Arc<ConflictSession>>,
        conflict: &ConflictState,
        cx: &mut Context<Self>,
    ) -> Option<ReadyMerge> {
        let gets_sides = lacks_sides(file)
            && conflict.conflict_file_load_mode == ConflictFileLoadMode::CurrentOnly;
        let can_be_shown = |merge: &ReadyMerge| merge.has_conflicts || !gets_sides;
        let is_unsaved = self.conflict_edits.modified;
        let unsaved = self.merge_version(cx).filter(|_| is_unsaved);
        let preparation = self.conflict_edits.preparation.take();
        if let Some(mut own) = preparation.filter(|own| own.is_of(file, session)) {
            let Some(merge) = own.merge.take_if(|merge| can_be_shown(merge)) else {
                self.conflict_edits.preparation = Some(own);
                return None;
            };
            // Somebody may have gone on with the merge on screen.
            if own.unsaved == unsaved {
                return Some(merge);
            }
        }

        let on_screen = self.merge.as_ref();
        let loaded = self.conflict_resolver.loaded_file.as_ref();
        let versions = Versions {
            session: session.cloned(),
            on_disk: text_on_disk(session, file),
            unsaved: self.text_to_save(cx).filter(|_| is_unsaved),
            on_screen: on_screen
                .filter(|merge| merge.planned_session().is_none())
                .filter(|_| loaded.is_some_and(|loaded| same_on_disk(loaded, file)))
                .and_then(|merge| merge.view.read(cx).document().cloned()),
            tab_size: self.display_tab_width,
        };
        let lifetime = self.active_repo()?.lifetime();
        let (merge, work) = if versions.len() <= AT_ONCE {
            let merge = versions.merge();
            if can_be_shown(&merge) {
                return Some(merge);
            }
            (Some(merge), Task::ready(()))
        } else {
            let work = run_background_compute(
                cx,
                move || versions.merge(),
                |this, cx, merge| {
                    if let Some(preparation) = &mut this.conflict_edits.preparation {
                        preparation.merge = Some(merge);
                        this.sync_conflict_resolver(cx);
                        cx.notify();
                    }
                },
            );
            (None, work)
        };
        self.conflict_edits.preparation = Some(Preparation {
            repo: (repo_id, lifetime),
            conflict: conflict.clone(),
            unsaved,
            merge,
            _work: work,
        });
        self.request_conflict_sides(file);
        None
    }
}
