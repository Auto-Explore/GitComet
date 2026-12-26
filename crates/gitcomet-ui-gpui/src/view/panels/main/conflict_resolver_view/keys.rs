//! The keys of a merge.

use super::super::*;
use crate::view::conflict_resolver::document::{MergeAction, MergeSide};
use crate::view::panes::diff::merge::{MergeStep, MergeView};

/// What a letter decides about the selected conflict. As in KDiff3, A is the
/// base, B is Local and C is Remote.
fn action_for_letter(key: &str) -> Option<MergeAction> {
    Some(match key {
        "a" => MergeAction::TakeBase,
        "b" => MergeAction::TakeOnly(MergeSide::Local),
        "c" => MergeAction::TakeOnly(MergeSide::Remote),
        "d" => MergeAction::TakeBoth {
            first: MergeSide::Local,
        },
        "u" => MergeAction::Reopen,
        _ => return None,
    })
}

/// What a digit decides together with Ctrl or Cmd.
fn action_for_digit(key: &str) -> Option<MergeAction> {
    match key {
        "1" => action_for_letter("a"),
        "2" => action_for_letter("b"),
        "3" => action_for_letter("c"),
        _ => None,
    }
}

fn is_command(mods: gpui::Modifiers) -> bool {
    (mods.control || mods.platform) && !mods.alt && !mods.function
}

impl DiffRenderer {
    /// The merge the keys are for. A rendered preview hides it, and so does a
    /// diff of two versions. Nobody decides what they cannot see.
    fn merge_on_screen(&self) -> Option<&Entity<MergeView>> {
        let is_hidden =
            self.is_conflict_rendered_preview_active() || self.comparison_pane().is_some();
        self.merge_view().filter(|_| !is_hidden)
    }

    /// Stop aligning lines, or else close the card with the base of a change.
    /// Returns whether there was something to leave.
    pub(in crate::view::panels::main) fn escape_in_merge(
        &self,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.merge_on_screen().cloned().is_some_and(|view| {
            view.update(cx, |view, cx| {
                view.stop_aligning(cx) || view.close_base_card(cx)
            })
        })
    }

    /// Whether the keyboard writes into the result of the merge on screen.
    pub(in crate::view::panels::main) fn is_typing_in_merge(
        &self,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.merge_result_input(cx)
            .is_some_and(|input| input.read(cx).focus_handle().is_focused(window))
    }

    /// The keys that work everywhere in a merge. While typing in the result
    /// they are the only ones, since no text needs them: every other key
    /// belongs to the editor. Those the editor has itself, such as F2 and F3,
    /// come back as actions.
    pub(in crate::view::panels::main) fn handle_merge_chord(
        &mut self,
        keystroke: &gpui::Keystroke,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !self.is_conflict_resolver_active() {
            return false;
        }
        let (key, mods) = (keystroke.key.as_str(), keystroke.modifiers);
        if key == "escape" && !mods.modified() {
            return self.escape_in_merge(cx);
        }
        if is_command(mods) && key == "y" {
            let Some(view) = self.merge_on_screen().cloned() else {
                return false;
            };
            view.update(cx, |view, cx| {
                if mods.shift {
                    view.clear_alignments(cx);
                } else {
                    view.align(cx);
                }
            });
            return true;
        }
        if is_command(mods) {
            if let Some(action) = action_for_digit(key) {
                if self.merge_on_screen().is_none() {
                    return false;
                }
                return if mods.shift {
                    self.merge_pick_everywhere(action, cx)
                } else {
                    self.merge_pick(action, cx)
                };
            }
            return key == "s" && !mods.shift && self.save_merge_with_key(cx);
        }
        // Between the conflicts that are left. A search open at the same time
        // has the keys without Shift.
        let step = match key {
            "f2" => MergeStep::PreviousOpen,
            "f3" => MergeStep::NextOpen,
            _ => return false,
        };
        let is_shift = mods.shift && mods.number_of_modifiers() == 1;
        if !is_shift || self.merge_on_screen().is_none() {
            return false;
        }
        self.merge_step(step, cx);
        true
    }

    /// The keys that only work while no text field needs them.
    pub(in crate::view::panels::main) fn handle_merge_key(
        &mut self,
        keystroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(view) = self.merge_on_screen().cloned() else {
            return false;
        };
        let (key, mods) = (keystroke.key.as_str(), keystroke.modifiers);
        if !mods.modified() {
            return action_for_letter(key).is_some_and(|action| self.merge_pick(action, cx));
        }
        if !is_command(mods) {
            return false;
        }
        match (key, mods.shift) {
            ("home", false) => self.merge_step(MergeStep::FirstChange, cx),
            ("end", false) => self.merge_step(MergeStep::LastChange, cx),
            // A button beside a change does not take the keyboard, and what it
            // did can be taken back all the same.
            ("z", false) => view.update(cx, |view, cx| view.undo(window, cx)),
            ("z", true) => view.update(cx, |view, cx| view.redo(window, cx)),
            _ => return false,
        }
        true
    }
}
