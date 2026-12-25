//! Two versions of a merge beside each other, in place of the merge. They are
//! shown by a [`DiffRenderer`] of their own, so that everything a diff can do
//! works there too.

use super::super::DiffRendererInit;
use super::super::merge::{MergeVersion, MergeView, Pane, SideNames, VersionText};
use crate::ui_runtime::run_background_compute;
use crate::view::documents::buffers::DocumentOwner;
use crate::view::pane_store::PaneStore;
use crate::view::panes::diff::DiffRenderer;
use crate::view::panes::diff::helpers::state::DiffEngineOverride;
use crate::view::panes::diff::input::DiffPaneInput;
use crate::view::panes::diff::services::{DiffCommand, DiffCommands, DiffPreference, DiffServices};
use crate::view::{
    GitCometViewMode, RenderedPreviewKind, RenderedPreviewMode, RenderedPreviewModes,
    UiPreferences, preview_path_rendered_kind,
};
use gitcomet_core::domain::{DiffArea, DiffTarget, FileDiffImage, FileDiffText};
use gitcomet_core::file_diff::diff_texts;
use gitcomet_extension_api::{DiffLineSide, DiffPaneOptions, DiffPanePolicy};
use gitcomet_state::diff_session::DiffViewId;
use gitcomet_state::model::{DiffState, Loadable};
use gpui::context::AppContextEntity as _;
use gpui::{App, Context, Entity, SharedString, Task, WeakEntity, Window};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

/// Two versions to compare: the one on the left, and the one on the right.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) struct ComparedVersions {
    old: Pane,
    new: Pane,
}

impl ComparedVersions {
    /// Every two of them, what one side did since the base first.
    pub(in crate::view) const ALL: [Self; 6] = [
        Self::new(Pane::Base, Pane::Local),
        Self::new(Pane::Base, Pane::Remote),
        Self::new(Pane::Local, Pane::Remote),
        Self::new(Pane::Base, Pane::Result),
        Self::new(Pane::Local, Pane::Result),
        Self::new(Pane::Remote, Pane::Result),
    ];

    const fn new(old: Pane, new: Pane) -> Self {
        Self { old, new }
    }

    pub(in crate::view) fn needs_base(self) -> bool {
        self.old == Pane::Base
    }

    /// "Base and Local".
    pub(in crate::view) fn label(self) -> SharedString {
        format!("{} and {}", self.old.name(), self.new.name()).into()
    }

    /// "Base and Local (main)": with the branches or commits that they are.
    fn label_with(self, names: &SideNames) -> SharedString {
        let label = |pane: Pane| match names.of_pane(pane) {
            Some(name) => format!("{} ({name})", pane.name()),
            None => pane.name().to_string(),
        };
        format!("{} and {}", label(self.old), label(self.new)).into()
    }
}

/// The diff of two versions, on screen in place of the merge.
pub(super) struct Comparison {
    versions: ComparedVersions,
    pane: Entity<DiffRenderer>,
    /// The state of the merge that is compared.
    of: Option<MergeVersion>,
    /// How often the texts were compared.
    revision: u64,
    /// Compares the texts. Dropping it stops that.
    work: Option<Task<()>>,
    /// Which text of the merge had the keyboard, if one had.
    focus_before: Option<Pane>,
    /// The next frame gives it the keyboard.
    is_new: bool,
}

/// What the diff of two versions knows about the merge they are from.
#[derive(Clone, PartialEq)]
pub(in crate::view) struct ComparedMerge {
    /// The pane that shows the merge.
    pub(in crate::view) pane: WeakEntity<DiffRenderer>,
    pub(in crate::view) versions: ComparedVersions,
    /// Whether the menu of the versions is open.
    pub(in crate::view) is_menu_open: bool,
}

/// What opens the menu of the versions.
pub(in crate::view) const COMPARED_VERSIONS: &str = "merge_compared_versions";

/// Compares two texts as Git compares two versions of the file at `path`.
fn compared(path: PathBuf, old: VersionText, new: VersionText) -> DiffState {
    let (old, new) = (old.into_shared(), new.into_shared());
    let target = DiffTarget::working_tree(path.clone(), DiffArea::Unstaged);
    let diff = match diff_texts(target.clone(), &old, &new) {
        Some(diff) => Loadable::Ready(Arc::new(diff)),
        None => Loadable::Error("These versions differ in too many lines.".into()),
    };
    let diff_file_image = match preview_path_rendered_kind(&path) {
        // It is drawn from its text.
        Some(RenderedPreviewKind::Svg) => Loadable::Ready(Some(Arc::new(FileDiffImage {
            path: path.clone(),
            old: Some(old.as_bytes().to_vec()),
            new: Some(new.as_bytes().to_vec()),
            ..Default::default()
        }))),
        _ => Loadable::NotLoaded,
    };
    let texts = FileDiffText::new_shared(path, Some(old), Some(new));
    DiffState {
        diff_target: Some(target),
        diff,
        diff_file: Loadable::Ready(Some(Arc::new(texts))),
        diff_file_image,
        ..Default::default()
    }
}

/// Carries out what a diff of two versions asks for. Its settings are those of
/// the diff view, which the pane of the merge has as well.
fn commands_through(merge: WeakEntity<DiffRenderer>, commands: DiffCommands) -> DiffCommands {
    let dispatch = move |command: DiffCommand, cx: &mut App| {
        let (merge, commands) = (merge.clone(), commands.clone());
        // Either of the two panes may be at work now.
        cx.defer(move |cx| {
            if let DiffCommand::Preference(preference) = &command {
                let _ = merge.update(cx, |pane, cx| pane.take_over_setting(preference, cx));
            }
            commands.send(command, cx);
        });
    };
    DiffCommands {
        dispatch: Some(Rc::new(dispatch)),
        navigation: None,
    }
}

/// The pane that shows the merge.
impl DiffRenderer {
    /// The diff that is on screen in place of the merge.
    pub(in crate::view) fn comparison_pane(&self) -> Option<&Entity<Self>> {
        Some(&self.comparison()?.pane)
    }

    pub(in crate::view) fn compared_versions(&self) -> Option<ComparedVersions> {
        Some(self.comparison()?.versions)
    }

    fn comparison(&self) -> Option<&Comparison> {
        self.merge.as_ref()?.comparison.as_ref()
    }

    /// Two versions of this merge as a menu calls them.
    pub(in crate::view) fn compared_versions_label(
        &self,
        versions: ComparedVersions,
        cx: &App,
    ) -> SharedString {
        versions.label_with(&self.merge_side_names(cx))
    }

    /// Show a diff of two versions in place of the merge.
    pub(in crate::view) fn compare_versions(
        &mut self,
        versions: ComparedVersions,
        cx: &mut Context<Self>,
    ) {
        if self.compared_versions() == Some(versions) {
            return;
        }
        let Some(view) = self.merge_view().map(|view| view.read(cx)) else {
            return;
        };
        let opens_at = versions.selected_line(view, cx);
        let Some(pane) = self.new_comparison_pane(opens_at, cx) else {
            return;
        };
        let Some(merge) = &mut self.merge else {
            return;
        };
        let before = merge.comparison.take();
        merge.comparison = Some(Comparison {
            versions,
            pane,
            of: None,
            revision: 0,
            work: None,
            focus_before: before.and_then(|before| before.focus_before),
            is_new: true,
        });
        cx.notify();
    }

    fn new_comparison_pane(
        &self,
        opens_at: Option<(DiffLineSide, u32)>,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Self>> {
        let path = self.conflict_resolver.path.clone()?;
        // What was chosen for the two versions before goes on for these.
        let before = self.comparison_pane().map(|pane| pane.read(cx));
        let engine = match before {
            Some(pane) => pane.diff_engine_override,
            None => self.diff_engine_override().map(DiffEngineOverride::new),
        };
        let previews = match before {
            Some(pane) => pane.rendered_preview_modes,
            None => self.previews_as_in_merge(&path),
        };
        let state = DiffState {
            diff_target: Some(DiffTarget::working_tree(path.clone(), DiffArea::Unstaged)),
            diff: Loadable::Loading,
            diff_file: Loadable::Loading,
            ..Default::default()
        };
        let input = DiffPaneInput::from_snapshot(self.compared_path(path)?, state, 0);
        let services = DiffServices {
            store: PaneStore::read_only(),
            commands: commands_through(cx.weak_entity(), self.commands.clone()),
            documents: DocumentOwner::new(std::sync::Weak::new(), cx),
            tooltip: self.tooltip_host.clone(),
        };
        let init = DiffRendererInit {
            theme: self.theme,
            view_mode: GitCometViewMode::Normal,
            merge_files: None,
        };
        Some(cx.new(|cx| {
            let mut pane = Self::new(input, &UiPreferences::default(), services, init, cx);
            let mut policy = DiffPanePolicy::read_only();
            policy.search = true;
            policy.select_lines = true;
            let options = DiffPaneOptions {
                policy,
                ..Default::default()
            };
            pane.set_hosted_options(DiffViewId::next().0, options);
            pane.diff_engine_override = engine;
            pane.rendered_preview_modes = previews;
            pane.diff_autoscroll_pending = true;
            if let Some(decor) = &mut pane.hosted_decor {
                decor.opens_at = opens_at;
            }
            pane
        }))
    }

    /// A file that is merged as a text is compared as a text too.
    fn previews_as_in_merge(&self, path: &Path) -> RenderedPreviewModes {
        let mut modes = RenderedPreviewModes::default();
        let is_text = !self.is_conflict_rendered_preview_active();
        if let Some(kind) = preview_path_rendered_kind(path).filter(|_| is_text) {
            modes.set(kind, RenderedPreviewMode::Source);
        }
        modes
    }

    /// The file in the working tree, which gives the texts their name.
    fn compared_path(&self, path: PathBuf) -> Option<PathBuf> {
        Some(self.rendered_diff_workdir()?.join(path))
    }

    /// The diff that is on screen in place of the merge, following the merge
    /// and the settings.
    pub(in crate::view) fn prepare_comparison(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Self>> {
        if !self.compare_again(cx) {
            // The file was read again, and has no base now.
            self.leave_comparison(window, cx);
            return None;
        }
        let is_menu_open = self.active_context_menu_invoker.as_deref() == Some(COMPARED_VERSIONS);
        let merge = self.merge.as_mut()?;
        let comparison = merge.comparison.as_mut()?;
        let pane = comparison.pane.clone();
        if std::mem::take(&mut comparison.is_new) {
            let view = merge.view.read(cx);
            let has_keyboard = |pane: &Pane| {
                let input = view.input(*pane).read(cx);
                input.focus_handle().is_focused(window)
            };
            let focused = Pane::ALL.into_iter().find(has_keyboard);
            comparison.focus_before = focused.or(comparison.focus_before);
            let focus = pane.read(cx).diff_panel_focus_handle.clone();
            window.focus(&focus, cx);
        }
        let compared = ComparedMerge {
            pane: cx.weak_entity(),
            versions: comparison.versions,
            is_menu_open,
        };
        pane.update(cx, |pane, cx| {
            pane.follow_settings_of(self, cx);
            pane.set_compared_merge(compared, cx);
        });
        Some(pane)
    }

    /// Compare the versions unless what they say now is compared already.
    /// Returns whether both of them are there.
    fn compare_again(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(merge) = &mut self.merge else {
            return false;
        };
        let version = merge.version(cx);
        let Some(comparison) = &mut merge.comparison else {
            return false;
        };
        if comparison.of.as_ref() == Some(&version) {
            return true;
        }
        let (view, versions) = (merge.view.read(cx), comparison.versions);
        let texts = view
            .text_of(versions.old, cx)
            .zip(view.text_of(versions.new, cx));
        let Some(((old, new), path)) = texts.zip(self.conflict_resolver.path.clone()) else {
            return false;
        };
        comparison.of = Some(version);
        comparison.revision += 1;
        comparison.work = Some(run_background_compute(
            cx,
            move || compared(path, old, new),
            |this, cx, state| this.show_compared(state, cx),
        ));
        true
    }

    fn show_compared(&mut self, state: DiffState, cx: &mut Context<Self>) {
        let path = state.diff_target.as_ref().and_then(DiffTarget::file_path);
        let path = path.and_then(|path| self.compared_path(path.to_path_buf()));
        if let Some((comparison, path)) = self.comparison().zip(path) {
            let input = DiffPaneInput::from_snapshot(path, state, comparison.revision);
            comparison.pane.update(cx, |pane, cx| {
                pane.apply_input(input, cx);
            });
        }
    }

    /// Go back to the merge, which gets the keyboard as it had it before.
    /// Returns whether there was a way back.
    pub(in crate::view) fn leave_comparison(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(merge) = &mut self.merge else {
            return false;
        };
        let Some(comparison) = merge.comparison.take() else {
            return false;
        };
        // Whoever types somewhere else in the window goes on there.
        if self.diff_panel_focus_handle.contains_focused(window, cx) {
            let focus = match comparison.focus_before {
                Some(pane) => merge.view.read(cx).input(pane).read(cx).focus_handle(),
                None => self.diff_panel_focus_handle.clone(),
            };
            window.focus(&focus, cx);
        }
        cx.notify();
        true
    }

    /// Follow a setting that was changed in the diff of two versions.
    fn take_over_setting(&mut self, preference: &DiffPreference, cx: &mut Context<Self>) {
        match *preference {
            DiffPreference::Content(mode) => self.set_diff_content_mode(mode, cx),
            DiffPreference::Whitespace(mode) => self.set_diff_whitespace_mode(mode, cx),
            DiffPreference::Case(mode) => self.set_diff_case_mode(mode, cx),
            DiffPreference::RevealWhitespace(on) => self.set_diff_reveal_whitespace_chars(on, cx),
            DiffPreference::Wrap(on) => self.set_diff_word_wrap(on, cx),
            DiffPreference::LineNumbers(on) => self.set_diff_show_line_numbers(on, cx),
            DiffPreference::Layout(mode) => self.set_diff_view_mode(mode, cx),
            // These two are not about how two texts are shown.
            DiffPreference::Stream(_) | DiffPreference::Annotate(_) => {}
        }
    }
}

/// The pane that shows the two versions.
impl DiffRenderer {
    /// The merge that the two versions on screen are from. `None` for every
    /// other diff.
    pub(in crate::view) fn compared_merge(&self) -> Option<&ComparedMerge> {
        self.hosted_decor.as_ref()?.compared_merge.as_ref()
    }

    fn set_compared_merge(&mut self, merge: ComparedMerge, cx: &mut Context<Self>) {
        let own = self.hosted_decor.as_mut();
        let own = own.map(|decor| &mut decor.compared_merge);
        if let Some(own) = own
            && own.as_ref() != Some(&merge)
        {
            *own = Some(merge);
            cx.notify();
        }
    }

    /// Whether a setting changed here is a setting of the diff view.
    pub(in crate::view) fn keeps_settings(&self) -> bool {
        self.hosted_decor.is_none() || self.compared_merge().is_some()
    }

    /// Look like the diffs that another pane shows.
    fn follow_settings_of(&mut self, other: &Self, cx: &mut Context<Self>) {
        if self.theme != other.theme {
            self.set_theme(other.theme, cx);
        }
        let comparison = other.diff_comparison();
        self.set_remote_markdown_image_policy(other.remote_markdown_images.policy, cx);
        self.set_diff_view_mode(other.requested_diff_view_mode(), cx);
        self.set_diff_scroll_sync(other.diff_scroll_sync, cx);
        self.set_diff_content_mode(other.diff_content_mode, cx);
        self.set_diff_word_wrap(other.diff_word_wrap, cx);
        self.set_diff_show_line_numbers(other.diff_show_line_numbers, cx);
        self.set_diff_engine_default(other.diff_engine_default, cx);
        self.follow_diff_whitespace_mode(comparison.whitespace, cx);
        self.set_diff_case_mode(comparison.case, cx);
        self.set_diff_reveal_whitespace_chars(other.reveal_whitespace_chars, cx);
        self.set_default_tab_size(other.effective_tab_size().0, cx);
    }

    /// The change to open a diff at, of those that start at `entries`: the one
    /// that was selected in the merge or the next one, and otherwise the first.
    pub(in crate::view::panes::diff) fn change_to_open_at(
        &mut self,
        entries: &[usize],
    ) -> Option<usize> {
        let opens_at = self
            .hosted_decor
            .as_mut()
            .and_then(|decor| decor.opens_at.take());
        // A preview has no lines.
        let opens_at = opens_at.filter(|_| !self.is_rendered_markdown_diff_active());
        let Some((side, line)) = opens_at else {
            return entries.first().copied();
        };
        let is_reached = |row: &usize| {
            let (old, new) = self.hosted_source_line_numbers(*row);
            let own = match side {
                DiffLineSide::Old => old,
                DiffLineSide::New => new,
            };
            own.is_some_and(|own| own >= line)
        };
        let row = (0..self.diff_source_visible_len()).find(is_reached);
        let ends_below = |entry: &usize| {
            let change = self.change_at(*entry).zip(row);
            change.is_some_and(|(rows, row)| rows.end > row)
        };
        let next = entries.iter().copied().find(ends_below);
        next.or(entries.last().copied())
    }
}

impl ComparedVersions {
    /// Where one of the two versions has the change that is selected in the
    /// merge.
    fn selected_line(self, view: &MergeView, cx: &App) -> Option<(DiffLineSide, u32)> {
        let selected = view.selected()?;
        let lines = |side, pane| {
            let lines = view.lines_of_change(selected, pane, cx)?;
            let line = u32::try_from(lines.start + 1).ok()?;
            Some((side, line, lines.is_empty()))
        };
        let new = lines(DiffLineSide::New, self.new);
        let old = lines(DiffLineSide::Old, self.old);
        let has_text = |lines: &(DiffLineSide, u32, bool)| !lines.2;
        let (side, line, _) = new
            .filter(has_text)
            .or(old.filter(has_text))
            .or(new)
            .or(old)?;
        Some((side, line))
    }
}
