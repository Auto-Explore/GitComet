//! The merge of the conflicted file on screen: puts the file into a
//! [`MergeView`], and does there what the keys, menus and toolbar of this pane
//! ask for.

use super::super::DiffRenderer;
use super::super::merge::{
    MergeDisplay, MergeEvent, MergeStep, MergeVersion, MergeView, Pane, SideNames,
};
use super::ConflictStageSafetyCheck;
use super::comparing::Comparison;
use super::searching::MergeSearch;
use crate::kit::TextInput;
use crate::theme::AppTheme;
use crate::view::conflict_resolver::document::{
    MarkerStyle, MergeAction, MergeDocument, MergeSide,
};
use crate::view::merge_files::MergeFiles;
use crate::view::preferences::patch::MergeSetting;
use crate::view::{PopoverKind, rows};
use gitcomet_core::conflict_session::ConflictSession;
use gitcomet_state::model::{ConflictFile, Loadable};
use gpui::context::AppContextEntity as _;
use gpui::{App, Context, Entity, FocusHandle, SharedString, Subscription, Window};

/// A merge on screen, or one that waits in a draft until its file is opened
/// again.
pub(in crate::view) struct ShownMerge {
    pub(super) view: Entity<MergeView>,
    pub(super) search: MergeSearch,
    /// Two of its versions, on screen instead.
    pub(super) comparison: Option<Comparison>,
    _events: Subscription,
}

impl ShownMerge {
    fn new(theme: AppTheme, cx: &mut Context<DiffRenderer>) -> Self {
        let view = cx.new(|cx| MergeView::new(theme, cx));
        let events = cx.subscribe(&view, DiffRenderer::merge_event);
        Self {
            view,
            search: MergeSearch::default(),
            comparison: None,
            _events: events,
        }
    }

    /// The merge as it waits for its file to be opened again.
    pub(in crate::view::panes::diff) fn put_aside(mut self) -> Self {
        self.comparison = None;
        self
    }

    pub(in crate::view::panes::diff) fn version(&self, cx: &App) -> MergeVersion {
        self.view.read(cx).version(cx)
    }
}

/// A name that says more about a side than which one it is.
fn telling(name: &str) -> Option<&str> {
    let plain = ["", "HEAD", "LOCAL", "REMOTE", "OURS", "THEIRS"];
    let is_plain = plain.iter().any(|own| name.eq_ignore_ascii_case(own));
    (!is_plain).then_some(name)
}

impl DiffRenderer {
    /// The merge on screen. `None` for a file that is not in conflict, and for
    /// one whose conflict is not about its text.
    pub(in crate::view) fn merge_view(&self) -> Option<&Entity<MergeView>> {
        self.merge.as_ref().map(|merge| &merge.view)
    }

    /// The editor of the merge's result.
    pub(in crate::view) fn merge_result_input<'a>(
        &self,
        cx: &'a App,
    ) -> Option<&'a Entity<TextInput>> {
        Some(self.merge_view()?.read(cx).input(Pane::Result))
    }

    pub(in crate::view::panes::diff) fn merge_version(&self, cx: &App) -> Option<MergeVersion> {
        self.merge.as_ref().map(|merge| merge.version(cx))
    }

    /// What the store knows about the open conflict.
    pub(in crate::view) fn conflict_session(&self) -> Option<&ConflictSession> {
        let path = self.conflict_resolver.path.as_ref()?;
        let session = self.active_repo()?.conflict_state.conflict_session.as_ref();
        session.filter(|session| session.path == *path)
    }

    /// Show the merge of a text conflict. Unsaved work on the same file goes
    /// along into the new one.
    pub(super) fn show_merge(
        &mut self,
        session: Option<&ConflictSession>,
        file: &ConflictFile,
        is_same_conflict: bool,
        cx: &mut Context<Self>,
    ) {
        let current = session.and_then(|session| session.current.as_ref());
        let on_disk = current
            .and_then(|current| current.as_shared_text().cloned())
            .or_else(|| file.current.clone());
        if let Some(style) = on_disk.as_deref().and_then(MarkerStyle::of) {
            self.conflict_resolver.marker_style = Some(style);
        }
        self.conflict_edits.source_format =
            session.and_then(|session| session.output_format.or(session.current_format));

        let unsaved = (is_same_conflict && self.conflict_edits.modified)
            .then(|| self.merge_text_for_save(cx))
            .flatten();
        let text = unsaved.as_deref().or(on_disk.as_deref());
        let (document, result) = session
            .and_then(|session| MergeDocument::from_session(session, text))
            .unwrap_or_else(|| MergeDocument::from_markers(text.unwrap_or_default()));
        let language = rows::diff_syntax_language_for_path(&file.path);
        let merge = self
            .merge
            .take_if(|_| is_same_conflict)
            .unwrap_or_else(|| ShownMerge::new(self.theme, cx));
        merge.view.update(cx, |view, cx| {
            view.replace(document, result, language, cx);
        });
        if unsaved.is_none() {
            // The text says what the file does. What was unsaved never does,
            // since no version of this merge can be the saved one.
            self.conflict_edits.saved = Some(merge.version(cx));
            self.conflict_edits.modified = false;
        }
        self.merge = Some(merge);
        self.invalidate_diff_surface();
    }

    fn merge_event(&mut self, view: Entity<MergeView>, event: &MergeEvent, cx: &mut Context<Self>) {
        if self.merge_view() != Some(&view) {
            // It waits in a draft.
            return;
        }
        match event {
            MergeEvent::Changed => self.merge_changed(cx),
            MergeEvent::HideBasePane => {
                self.change_merge_setting(MergeSetting::ShowBase(false), cx);
            }
            &MergeEvent::BordersMoved(borders) => {
                self.change_merge_setting(MergeSetting::Borders(borders), cx);
            }
            MergeEvent::ShowCommit(commit) => self.show_blamed_commit(commit.clone()),
            &MergeEvent::Menu {
                pane,
                change,
                position,
                window,
            } => self.open_popover_in(
                PopoverKind::MergeMenu { pane, change },
                position,
                window,
                cx,
            ),
        }
    }

    /// Note whether the merge says something else than its file.
    pub(super) fn note_merge_version(&mut self, cx: &App) {
        let version = self.merge_version(cx);
        let saved = self.conflict_edits.saved.as_ref();
        self.conflict_edits.modified = saved.is_some() && saved != version.as_ref();
    }

    fn merge_changed(&mut self, cx: &mut Context<Self>) {
        self.note_merge_version(cx);
        self.invalidate_diff_surface();
        self.note_merge_texts(cx);
        cx.notify();
    }

    /// The merge on screen, following the settings and the window's size. It
    /// has the keyboard if the merge before it had.
    pub(in crate::view) fn prepare_merge(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<MergeView>> {
        let view = self.merge_view()?.clone();
        let display = MergeDisplay {
            theme: self.theme,
            width: self.main_pane_content_width(),
            line_numbers: self.merge_tool.show_line_numbers,
            tab_size: self.display_tab_width,
            auto_advance: self.merge_tool.auto_advance,
            base_pane: self.merge_tool.show_base,
            layout: self.merge_tool.layout,
            collapse_unchanged: self.merge_tool.collapse_unchanged,
            ignored: self.diff_comparison().ignored(),
            reveal_whitespace: self.reveal_whitespace_chars,
            word_wrap: self.diff_word_wrap,
            borders: self.merge_tool.borders,
            blame: self.shows_blame_of_sides(),
            has_history: self.has_history(),
        };
        let names = self.merge_side_names(cx);
        let blames = MergeSide::ALL.map(|side| (side, self.blame_of_side(side)));
        let handles: Vec<FocusHandle> = view.update(cx, |view, cx| {
            view.show_as(display, cx);
            view.set_names(names, cx);
            for (side, lines) in blames {
                view.set_blame(side, lines, cx);
            }
            let handle = |pane: &Pane| view.input(*pane).read(cx).focus_handle();
            Pane::ALL.iter().map(handle).collect()
        });
        let before = std::mem::replace(&mut self.merge_focus, handles);
        let focused = before.iter().position(|handle| handle.is_focused(window));
        if let Some(handle) = focused.and_then(|pane| self.merge_focus.get(pane))
            && !handle.is_focused(window)
        {
            window.focus(handle, cx);
        }
        self.show_merge_search(window, cx);
        Some(view)
    }

    /// What the titles call the sides: as the tool that opened the window says,
    /// or as the conflict markers do. Git calls the branch it merges into HEAD.
    pub(super) fn merge_side_names(&self, cx: &App) -> SideNames {
        let files = self.merge_files.as_ref().map(|files| files.read(cx));
        let config = files.and_then(MergeFiles::open_config);
        let style = self.conflict_resolver.marker_style.as_ref();
        let branch = self.active_repo().and_then(|repo| match &repo.head_branch {
            Loadable::Ready(branch) => telling(branch),
            _ => None,
        });
        let local = config
            .and_then(|config| telling(&config.label_local))
            .or_else(|| telling(&style?.local))
            .or(branch);
        let remote = config
            .and_then(|config| telling(&config.label_remote))
            .or_else(|| telling(&style?.remote));
        let name = |name: &str| SharedString::from(name.to_string());
        SideNames {
            local: local.map(name),
            remote: remote.map(name),
        }
    }

    /// The merge, if it can do `action`: without a base nobody can choose it.
    fn merge_view_for(&self, action: &MergeAction, cx: &App) -> Option<Entity<MergeView>> {
        let can_do = *action != MergeAction::TakeBase || self.merge_has_base(cx);
        self.merge_view().filter(|_| can_do).cloned()
    }

    /// Do something with the change that is selected.
    pub(in crate::view) fn merge_pick(
        &mut self,
        action: MergeAction,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.merge_view_for(&action, cx) else {
            return false;
        };
        view.update(cx, |view, cx| match view.selected() {
            Some(change) => view.pick(change, action, cx),
            None => false,
        })
    }

    /// Decide every change at once, in one step to undo.
    pub(in crate::view) fn merge_pick_everywhere(
        &mut self,
        action: MergeAction,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.merge_view_for(&action, cx) else {
            return false;
        };
        view.update(cx, |view, cx| view.pick_everywhere(action, cx))
    }

    /// Whether the open merge knows what the file said before both sides
    /// changed it.
    pub(in crate::view) fn merge_has_base(&self, cx: &App) -> bool {
        self.merge_view()
            .is_some_and(|view| view.read(cx).has_base())
    }

    pub(in crate::view) fn merge_step(&mut self, step: MergeStep, cx: &mut Context<Self>) {
        if let Some(view) = self.merge_view().cloned() {
            view.update(cx, |view, cx| view.step(step, cx));
        }
    }

    pub(in crate::view) fn merge_can_step(&self, step: MergeStep, cx: &App) -> bool {
        self.merge_view()
            .is_some_and(|view| view.read(cx).can_step(step))
    }

    /// Whether there are conflicts to go back to.
    pub(in crate::view) fn can_restart_merge(&self, cx: &App) -> bool {
        let document = self.merge_view().and_then(|view| view.read(cx).document());
        document.is_some_and(|document| document.conflict_count() > 0)
    }

    /// Open every conflict again, and take back what was typed.
    pub(in crate::view) fn restart_merge(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.merge_view().cloned() else {
            return;
        };
        let document = view.read(cx).document();
        let on_disk = || {
            let file = self.conflict_resolver.loaded_file.as_ref();
            file.and_then(|file| file.current.as_deref())
        };
        let start = self
            .conflict_session()
            .zip(document)
            .and_then(|(session, document)| document.restarted(session))
            .or_else(|| on_disk().map(MergeDocument::from_markers));
        if let Some((document, result)) = start {
            view.update(cx, |view, cx| view.start_over(document, result, cx));
        }
    }

    /// What keeps the result from being staged.
    pub(in crate::view) fn conflict_save_check(&self, cx: &App) -> ConflictStageSafetyCheck {
        let view = self.merge_view().map(|view| view.read(cx));
        ConflictStageSafetyCheck {
            has_conflict_markers: view.is_some_and(|view| view.says_markers(cx)),
            unresolved_blocks: view
                .and_then(MergeView::document)
                .map_or(0, MergeDocument::open_conflict_count),
        }
    }

    /// The result as it goes into the file, with markers around the conflicts
    /// that are left.
    pub(in crate::view::panes::diff) fn merge_text_for_save(&self, cx: &App) -> Option<String> {
        let view = self.merge_view()?.read(cx);
        let mut style = self
            .conflict_resolver
            .marker_style
            .clone()
            .unwrap_or_default();
        let is_undecided = view
            .document()
            .is_some_and(|document| document.open_conflict_count() > 0);
        if is_undecided && let Some(session) = self.conflict_session() {
            // No line of the file may read like a marker.
            style.size = style.size.max(session.collision_free_marker_size());
        }
        Some(view.text_with_markers(&style, cx))
    }
}
