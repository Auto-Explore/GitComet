//! The ways out of a merge, in the bottom bar.

use super::super::*;
use crate::view::panes::diff::services::DiffCommand;
use gitcomet_core::conflict_session::ConflictResolverStrategy;
use gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE;
use std::path::PathBuf;

/// How wide the pane is at least when its bar shows the key that saves, and
/// when it has more than the saves.
const SAVE_KEY_WIDTH: f32 = 460.0;
const RESET_ACTIONS_WIDTH: f32 = 700.0;

/// A way to save the merge on screen.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::view) enum ConflictSave {
    /// Writes the file as it is, with markers around the conflicts that are
    /// left.
    Save,
    SaveAndStage,
    /// The mergetool window's save: writes the result for Git and exits.
    SaveAndClose,
}

impl ConflictSave {
    /// The bar's saves in order, the primary one last.
    fn for_view_mode(view_mode: GitCometViewMode) -> &'static [Self] {
        match view_mode {
            GitCometViewMode::Normal => &[Self::Save, Self::SaveAndStage],
            GitCometViewMode::FocusedMergetool => &[Self::SaveAndClose],
            // A difftool window shows a snapshot, never a conflict.
            GitCometViewMode::FocusedDiff => &[],
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Save => "conflict_save",
            Self::SaveAndStage => "conflict_save_stage",
            Self::SaveAndClose => "conflict_save_close",
        }
    }

    /// `goes_on` when the merge window opens another file after this one.
    fn label(self, goes_on: bool) -> &'static str {
        match self {
            Self::Save => "Save",
            Self::SaveAndStage => "Save & stage",
            Self::SaveAndClose if goes_on => "Save & next",
            Self::SaveAndClose => "Save & close",
        }
    }

    fn tooltip(self, open_conflicts: usize) -> &'static str {
        match self {
            Self::Save if open_conflicts > 0 => {
                "Save the file with conflict markers around the conflicts that are left"
            }
            Self::Save => "Save the resolved file",
            Self::SaveAndStage => "Save the resolved file and stage it",
            Self::SaveAndClose => "Save the resolved file and close",
        }
    }

    fn stages(self) -> bool {
        match self {
            Self::SaveAndStage => true,
            Self::Save | Self::SaveAndClose => false,
        }
    }

    /// Whether this says that the file is resolved.
    fn finishes(self) -> bool {
        match self {
            Self::Save => false,
            Self::SaveAndStage | Self::SaveAndClose => true,
        }
    }

    /// The primary save is framed with an icon, like Stage.
    fn primary_icon(self) -> Option<&'static str> {
        match self {
            Self::Save => None,
            Self::SaveAndStage => Some("icons/plus.svg"),
            Self::SaveAndClose => Some("icons/check.svg"),
        }
    }

    /// What is left to do in the merge before it can be saved this way.
    fn missing(self, check: conflict_resolver::ConflictStageSafetyCheck) -> Option<SharedString> {
        if !self.finishes() {
            return None;
        }
        match check.unresolved_blocks {
            0 if check.has_conflict_markers => {
                Some("Remove the conflict markers from the result first.".into())
            }
            0 => None,
            1 => Some("Resolve the remaining conflict first.".into()),
            n => Some(format!("Resolve the {n} remaining conflicts first.").into()),
        }
    }
}

impl DiffRenderer {
    /// The merge's saves for the bottom bar's action slot, primary last. Empty
    /// unless a loaded merge is on screen.
    pub(in crate::view::panels::main) fn conflict_save_bar_actions(
        &self,
        theme: AppTheme,
        scale: crate::ui_scale::UiScale,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        if let Some(export) = self.focused_retry_available() {
            return self.conflict_retry_actions(export, theme, scale, cx);
        }
        if self.text_conflict_save_target().is_none() {
            return Vec::new();
        }
        let check = self.conflict_save_check(cx);
        let mut actions = self.conflict_reset_actions(theme, scale, window, cx);
        let has_room = self.main_pane_content_width() >= scale.px(SAVE_KEY_WIDTH);
        let goes_on = self.merge_window_goes_on(cx);
        let for_key = self.conflict_save_for_key(check).filter(|_| has_room);
        let pane = cx.entity().downgrade();
        let saves = self.offered_conflict_saves().map(|save| {
            let pane = pane.clone();
            let mut button =
                components::ActionButton::new(save.id(), save.label(goes_on), move |(), cx| {
                    let _ = pane.update(cx, |pane, cx| {
                        pane.save_conflict_resolver_output(save, cx);
                    });
                })
                .disabled_reason(self.conflict_save_blocker(save, check))
                .with_tooltip(save.tooltip(check.unresolved_blocks));
            if for_key == Some(save) {
                button = button.with_shortcut("secondary-s");
            }
            match save.primary_icon() {
                Some(icon) => button.with_icon(icon).framed(),
                None => button,
            }
            .render(save.id(), (), theme, scale)
        });
        actions.extend(saves);
        actions
    }

    /// The buttons after a mergetool window could not write its result.
    fn conflict_retry_actions(
        &self,
        export: bool,
        theme: AppTheme,
        scale: crate::ui_scale::UiScale,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let pane = cx.entity().downgrade();
        let retry = components::ActionButton::new("conflict_save_retry", "Retry", move |(), cx| {
            let _ = pane.update(cx, |pane, cx| pane.retry_focused_save(cx));
        })
        .render("conflict_save_retry", (), theme, scale);
        if !export {
            return vec![retry];
        }
        let pane = cx.entity().downgrade();
        let copy =
            components::ActionButton::new("conflict_save_as", "Save As…", move |(), cx| {
                let _ = pane.update(cx, |pane, cx| pane.export_focused_save(cx));
            })
            .with_tooltip("Export a new file and keep this conflict open")
            .render("conflict_save_as", (), theme, scale);
        vec![copy, retry]
    }

    /// The ways back to an earlier state of the merge. A narrow pane leaves
    /// them to the menu of the merge.
    fn conflict_reset_actions(
        &self,
        theme: AppTheme,
        scale: crate::ui_scale::UiScale,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let mut actions = Vec::new();
        if self.main_pane_content_width() < scale.px(RESET_ACTIONS_WIDTH) {
            return actions;
        }
        if self.can_reload_resolution() {
            let id = "conflict_reload_disk";
            let pane = cx.entity().downgrade();
            let handle = window.window_handle();
            let reload = components::ActionButton::new(id, "Reload from disk…", move |(), cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    let _ = pane.update(cx, |pane, cx| pane.prompt_reload_resolution(window, cx));
                });
            })
            .with_tooltip("Discard this merge and load the file again");
            actions.push(reload.render(id, (), theme, scale));
        }
        let id = "conflict_reset_markers";
        let pane = cx.entity().downgrade();
        let reset = components::ActionButton::new(id, "Reset conflict markers", move |(), cx| {
            let _ = pane.update(cx, |pane, cx| pane.restart_merge(cx));
        })
        .with_tooltip("Open every conflict again and take back what was typed")
        .disabled_reason(
            (!self.can_restart_merge(cx)).then_some("There are no conflict markers to restore."),
        );
        actions.push(reset.render(id, (), theme, scale));
        actions
    }

    fn offered_conflict_saves(&self) -> impl Iterator<Item = ConflictSave> + '_ {
        ConflictSave::for_view_mode(self.view_mode)
            .iter()
            .copied()
            .filter(|save| self.store.admits_save(save.stages()))
    }

    /// Why the merge cannot be saved this way now. The bar and the click both
    /// ask, so an enabled save is never refused.
    fn conflict_save_blocker(
        &self,
        save: ConflictSave,
        check: conflict_resolver::ConflictStageSafetyCheck,
    ) -> Option<SharedString> {
        if self.conflict_save_pending() {
            return Some("Saving conflict…".into());
        }
        if self.active_repo().is_some_and(RepoState::is_bare) {
            return Some(WORKING_TREE_REQUIRED_MESSAGE.into());
        }
        save.missing(check)
    }

    /// What Ctrl+S does now: the furthest save the merge is ready for.
    fn conflict_save_for_key(
        &self,
        check: conflict_resolver::ConflictStageSafetyCheck,
    ) -> Option<ConflictSave> {
        self.offered_conflict_saves()
            .filter(|&save| self.conflict_save_blocker(save, check).is_none())
            .last()
    }

    /// Save the merge on screen with the keyboard, or say what is missing.
    pub(super) fn save_merge_with_key(&mut self, cx: &mut gpui::Context<Self>) -> bool {
        if self.text_conflict_save_target().is_none() {
            return false;
        }
        let check = self.conflict_save_check(cx);
        if let Some(save) = self.conflict_save_for_key(check) {
            self.save_conflict_resolver_output(save, cx);
        } else if let Some(reason) = self
            .offered_conflict_saves()
            .last()
            .and_then(|save| self.conflict_save_blocker(save, check))
        {
            self.commands.send(
                DiffCommand::Toast(components::ToastKind::Warning, reason),
                cx,
            );
        }
        true
    }

    /// Where the merge saves to: only while the pane shows a merge, loaded for
    /// the conflict on screen.
    pub(in crate::view) fn text_conflict_save_target(&self) -> Option<(RepoId, PathBuf)> {
        if self.conflict_resolver.is_binary_conflict
            || self.conflict_resolver.strategy != Some(ConflictResolverStrategy::FullTextResolver)
        {
            return None;
        }
        let repo_id = self.active_repo_id()?;
        let (path, _) = self.active_conflict_target()?;
        self.conflict_resolver
            .matches_target(repo_id, &path)
            .then_some((repo_id, path))
    }

    /// Write the merge to the conflict on screen, unless it is not ready.
    pub(in crate::view) fn save_conflict_resolver_output(
        &mut self,
        save: ConflictSave,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.active_repo().is_some_and(RepoState::is_bare) {
            self.commands.send(
                DiffCommand::Toast(
                    components::ToastKind::Warning,
                    WORKING_TREE_REQUIRED_MESSAGE.into(),
                ),
                cx,
            );
            return;
        }
        let Some((repo_id, path)) = self.text_conflict_save_target() else {
            return;
        };
        let check = self.conflict_save_check(cx);
        if self.conflict_save_blocker(save, check).is_some() {
            cx.notify();
            return;
        }
        match save {
            ConflictSave::SaveAndClose => self.focused_mergetool_save_and_exit(repo_id, path, cx),
            ConflictSave::Save | ConflictSave::SaveAndStage => {
                self.save_worktree_resolution(repo_id, path, save.stages(), cx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ConflictSave;
    use crate::view::GitCometViewMode;
    use crate::view::conflict_resolver::ConflictStageSafetyCheck;

    #[test]
    fn only_the_main_window_stages_and_only_a_mergetool_closes() {
        let labels = |mode| {
            ConflictSave::for_view_mode(mode)
                .iter()
                .map(|save| save.label(false))
                .collect::<Vec<_>>()
        };
        assert_eq!(labels(GitCometViewMode::Normal), ["Save", "Save & stage"]);
        assert_eq!(labels(GitCometViewMode::FocusedMergetool), ["Save & close"]);
        assert_eq!(ConflictSave::SaveAndClose.label(true), "Save & next");
        assert!(labels(GitCometViewMode::FocusedDiff).is_empty());
    }

    #[test]
    fn only_save_and_stage_stages() {
        let saves = [
            ConflictSave::Save,
            ConflictSave::SaveAndStage,
            ConflictSave::SaveAndClose,
        ];
        assert_eq!(saves.map(ConflictSave::stages), [false, true, false]);
    }

    #[test]
    fn a_plain_save_does_not_wait_for_the_conflicts_that_are_left() {
        let missing = |save: ConflictSave, unresolved_blocks, has_conflict_markers| {
            let reason = save.missing(ConflictStageSafetyCheck {
                has_conflict_markers,
                unresolved_blocks,
            });
            reason.map(|reason| reason.to_string())
        };
        assert_eq!(missing(ConflictSave::Save, 2, true), None);
        for save in [ConflictSave::SaveAndStage, ConflictSave::SaveAndClose] {
            assert_eq!(missing(save, 0, false), None);
            assert_eq!(
                missing(save, 1, false).as_deref(),
                Some("Resolve the remaining conflict first.")
            );
            assert_eq!(
                missing(save, 2, true).as_deref(),
                Some("Resolve the 2 remaining conflicts first.")
            );
            assert_eq!(
                missing(save, 0, true).as_deref(),
                Some("Remove the conflict markers from the result first.")
            );
        }
    }
}
