//! The menus of the merge tool. That of a right click says what to do with the
//! change there, and with the selected text.

use super::*;
use crate::kit::components::secondary_shortcut;
use crate::view::conflict_resolver::document::{
    MergeAction, MergeChange, MergeDocument, MergeInput, MergeSide,
};
use crate::view::panels::MergeMenuAction;
use crate::view::panes::diff::merge::{MergeView, NO_BASE, Pane, change_name};
use crate::view::preferences::patch::MergeSetting;

pub(super) fn model(
    host: &PopoverHost,
    kind: &PopoverKind,
    cx: &gpui::Context<PopoverHost>,
) -> Option<ContextMenuModel> {
    match kind {
        PopoverKind::MergeMenu { pane, change } => change_menu(host, *pane, *change, cx),
        PopoverKind::MergeHeaderMenu(menu) => {
            let pane = host.diff_renderer.read(cx);
            Some(match menu {
                MergeHeaderMenu::Layout => merge_layout::model(pane, cx),
                MergeHeaderMenu::Simple => merge_simple::model(pane, cx),
                MergeHeaderMenu::Files => merge_files::model(pane, cx),
                MergeHeaderMenu::Versions => merge_compare::model(pane, cx),
            })
        }
        PopoverKind::MergetoolSettingsMenu => Some(mergetool_settings::model(host, cx)),
        _ => None,
    }
}

impl PopoverHost {
    /// The changes of the merge on screen.
    fn merge_changes(&self, cx: &gpui::App) -> Option<Arc<[MergeChange]>> {
        let merge = self.diff_renderer.read(cx).merge_view()?;
        Some(Arc::clone(merge.read(cx).document()?.changes()))
    }

    /// Close the menu of a change once the merge has other changes, as when a
    /// long file was compared. The number it knows its own by is another's then.
    pub(in crate::view::panels::popover) fn close_with_merge_changes(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let own = self.merge_changes(cx);
        let renderer = self.diff_renderer.clone();
        let changed = cx.observe_in(&renderer, window, move |this, _, window, cx| {
            let now = this.merge_changes(cx);
            let is_same = own.as_ref().zip(now.as_ref());
            if !is_same.is_some_and(|(own, now)| Arc::ptr_eq(own, now)) {
                this.close_popover_and_restore_focus(window, cx);
            }
        });
        self.diff_settings_subscription = Some(changed);
    }
}

fn change_menu(
    host: &PopoverHost,
    pane: Pane,
    change: Option<usize>,
    cx: &gpui::App,
) -> Option<ContextMenuModel> {
    let view = host.diff_renderer.read(cx).merge_view()?.read(cx);
    let mut items = Vec::new();
    if let Some(change) = change
        && let Some(decisions) = decisions(view.document()?, change, view.both_edits(change))
    {
        items.extend(decisions);
        items.push(base_card_entry(view, change, cx));
        items.push(ContextMenuItem::Separator);
        items.extend(regrouping(view, change, cx));
    }
    let selected = view.selected_text(pane, cx);
    items.extend(aligning(view, pane, selected.is_some()));
    if !items.is_empty() {
        items.push(ContextMenuItem::Separator);
    }
    items.extend(clipboard(pane, selected));
    Some(ContextMenuModel::new(items))
}

/// What can be decided about a change, with a check on what was. `both_edits`
/// puts the edits of both sides together, when they allow it.
fn decisions(
    document: &MergeDocument,
    index: usize,
    both_edits: Option<&MergeAction>,
) -> Option<Vec<ContextMenuItem>> {
    let (change, decision) = (document.change(index)?, document.decision(index)?);
    let title = change_name(document, index)?;
    // A text that was typed is none of these.
    let used = (decision.is_resolved() && !decision.edited)
        .then(|| decision.applied().collect::<Vec<_>>());
    let is_used = |sides: &[MergeSide]| match &used {
        None => false,
        Some(used) if change.is_conflict() => used == sides,
        // The side without a change says what the base says.
        Some(used) => {
            let changes_text = sides.iter().any(|&side| change.origin.includes(side));
            changes_text != used.is_empty()
        }
    };
    let decide = |action| {
        Box::new(ContextMenuAction::Merge(MergeMenuAction::Decide {
            change: index,
            action,
        }))
    };
    let entry = |label: &'static str,
                 icon: &'static str,
                 shortcut: Option<&'static str>,
                 sides: &[MergeSide],
                 disabled_reason: Option<&'static str>,
                 action: MergeAction| {
        let icon = if is_used(sides) {
            "icons/check.svg"
        } else {
            icon
        };
        ContextMenuItem::Entry {
            label: label.into(),
            icon: Some(icon.into()),
            shortcut: shortcut.map(Into::into),
            disabled_reason: disabled_reason.map(Into::into),
            action: decide(action),
        }
    };
    use MergeSide::{Local, Remote};
    let has_base = document.inputs().text(MergeInput::Base).is_some();
    let mut items = vec![
        ContextMenuItem::Header(title.into()),
        entry(
            "Use Base",
            "icons/box.svg",
            Some("A / Ctrl+1"),
            &[],
            (!has_base).then_some(NO_BASE),
            MergeAction::TakeBase,
        ),
        entry(
            "Use Local",
            "icons/computer.svg",
            Some("B / Ctrl+2"),
            &[Local],
            None,
            MergeAction::TakeOnly(Local),
        ),
        entry(
            "Use Remote",
            "icons/cloud.svg",
            Some("C / Ctrl+3"),
            &[Remote],
            None,
            MergeAction::TakeOnly(Remote),
        ),
    ];
    if change.is_conflict() {
        let is_merged = decision.edited && decision.rule.is_some();
        let nothing = MergeAction::Reopen;
        items.extend([
            ContextMenuItem::Entry {
                label: "Merge both edits".into(),
                icon: Some(
                    if is_merged {
                        "icons/check.svg"
                    } else {
                        "icons/git_merge.svg"
                    }
                    .into(),
                ),
                shortcut: None,
                disabled_reason: both_edits
                    .is_none()
                    .then_some("The sides changed the same words.".into()),
                action: decide(both_edits.unwrap_or(&nothing).clone()),
            },
            entry(
                "Use both, Local first",
                "icons/copy.svg",
                Some("D"),
                &[Local, Remote],
                None,
                MergeAction::TakeBoth { first: Local },
            ),
            entry(
                "Use both, Remote first",
                "icons/copy.svg",
                None,
                &[Remote, Local],
                None,
                MergeAction::TakeBoth { first: Remote },
            ),
        ]);
    }
    let is_undecided = document.is_undecided(index);
    items.extend([
        ContextMenuItem::Separator,
        ContextMenuItem::Entry {
            label: "Unresolve".into(),
            icon: Some("icons/undo.svg".into()),
            shortcut: Some("U".into()),
            disabled_reason: is_undecided.then_some("Nothing is decided here yet.".into()),
            action: decide(MergeAction::Reopen),
        },
    ]);
    Some(items)
}

/// Opens the card with the base of a change, or closes it.
fn base_card_entry(view: &MergeView, change: usize, cx: &gpui::App) -> ContextMenuItem {
    let is_open = view.shows_base_of(change);
    ContextMenuItem::Entry {
        label: if is_open { "Hide base" } else { "Show base" }.into(),
        icon: Some("icons/layers.svg".into()),
        shortcut: None,
        disabled_reason: view.base_unavailable(change, cx).map(Into::into),
        action: Box::new(ContextMenuAction::Merge(MergeMenuAction::ToggleBase {
            change,
        })),
    }
}

/// Which lines a decision is about.
fn regrouping(view: &MergeView, change: usize, cx: &gpui::App) -> Vec<ContextMenuItem> {
    let document = view.document();
    let is_conflict = document
        .and_then(|document| document.change(change))
        .is_some_and(|change| change.is_conflict());
    let split = is_conflict.then(|| ContextMenuItem::Entry {
        label: "Split selection into own conflict".into(),
        icon: Some("icons/unlink.svg".into()),
        shortcut: None,
        disabled_reason: view.split_unavailable(change, cx).map(Into::into),
        action: Box::new(ContextMenuAction::Merge(MergeMenuAction::Split {
            conflict: change,
        })),
    });
    let join = |label: &'static str, is_below, nothing: &'static str| {
        let changes = view.with_neighbour(change, is_below);
        ContextMenuItem::Entry {
            label: label.into(),
            icon: Some("icons/link.svg".into()),
            shortcut: None,
            disabled_reason: changes.is_none().then_some(nothing.into()),
            action: Box::new(ContextMenuAction::Merge(MergeMenuAction::Join {
                changes: changes.unwrap_or_default(),
            })),
        }
    };
    split
        .into_iter()
        .chain([
            join(
                "Join with previous",
                false,
                "There is no conflict further up.",
            ),
            join("Join with next", true, "There is no conflict further down."),
        ])
        .collect()
}

/// Which lines the texts are compared by.
fn aligning(view: &MergeView, pane: Pane, is_selected: bool) -> Vec<ContextMenuItem> {
    let entry = |label: String, icon: &'static str, key, action| ContextMenuItem::Entry {
        label: label.into(),
        icon: Some(icon.into()),
        shortcut: Some(secondary_shortcut(key).into()),
        disabled_reason: None,
        action: Box::new(ContextMenuAction::Merge(action)),
    };
    let align = view.align_label(pane).map(|label| {
        let mut align = entry(label, "icons/swap.svg", "Y", MergeMenuAction::Align);
        if let ContextMenuItem::Entry {
            disabled_reason, ..
        } = &mut align
        {
            *disabled_reason = (!is_selected).then_some("Select the lines first.".into());
        }
        align
    });
    let clear = view.has_alignments().then(|| {
        entry(
            "Clear manual alignments".into(),
            "icons/undo.svg",
            "Shift+Y",
            MergeMenuAction::ClearAlignments,
        )
    });
    align.into_iter().chain(clear).collect()
}

fn clipboard(pane: Pane, selected: Option<String>) -> Vec<ContextMenuItem> {
    let nothing = selected.is_none().then_some(match pane {
        Pane::Result => "Select text in the result first.",
        Pane::Local | Pane::Remote | Pane::Base => "Select text first.",
    });
    let selected = selected.unwrap_or_default();
    let entry =
        |label: &'static str, key, reason: Option<&'static str>, action| ContextMenuItem::Entry {
            label: label.into(),
            icon: None,
            shortcut: Some(secondary_shortcut(key).into()),
            disabled_reason: reason.map(Into::into),
            action: Box::new(action),
        };
    let copy = ContextMenuAction::copy_text("Selected text", selected.clone());
    let mut items = vec![entry("Copy", "C", nothing, copy)];
    if pane == Pane::Result {
        let cut = MergeMenuAction::Cut { text: selected };
        items.push(entry("Cut", "X", nothing, ContextMenuAction::Merge(cut)));
        let paste = ContextMenuAction::Merge(MergeMenuAction::Paste);
        items.push(entry("Paste", "V", None, paste));
    }
    items
}

fn update_merge(
    host: &PopoverHost,
    cx: &mut gpui::App,
    change: impl FnOnce(&mut MergeView, &mut gpui::Context<MergeView>),
) {
    if let Some(merge) = host.diff_renderer.read(cx).merge_view().cloned() {
        merge.update(cx, change);
    }
}

/// Do what an entry says. Returns whether the menu closes: it stays open to
/// switch more than one option on or off.
pub(super) fn activate(
    host: &mut PopoverHost,
    action: MergeMenuAction,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) -> bool {
    let window_id = host.window_id;
    let renderer = host.diff_renderer.clone();
    match action {
        MergeMenuAction::Decide { change, action } => update_merge(host, cx, |merge, cx| {
            merge.pick(change, action, cx);
        }),
        MergeMenuAction::Cut { text } => {
            update_merge(host, cx, |merge, cx| merge.cut(text, window_id, cx));
        }
        MergeMenuAction::Paste => {
            if let Some(text) = crate::clipboard::read_text(cx) {
                update_merge(host, cx, |merge, cx| merge.paste(&text, cx));
            }
        }
        MergeMenuAction::ShowFile { index } => {
            let pane = renderer.read(cx);
            // The list says that, but may have been drawn before.
            let is_saving = pane.conflict_save_pending();
            let files = pane.merge_files.clone().filter(|_| !is_saving);
            if let Some(files) = files {
                files.update(cx, |files, cx| files.show(index, cx));
            }
        }
        MergeMenuAction::MergeSimple(rule) => {
            update_merge(host, cx, |merge, cx| merge.merge_simple(rule, cx));
        }
        MergeMenuAction::Restart => renderer.update(cx, |pane, cx| pane.restart_merge(cx)),
        MergeMenuAction::Reload => {
            renderer.update(cx, |pane, cx| pane.prompt_reload_resolution(window, cx));
        }
        MergeMenuAction::ToggleBase { change } => {
            update_merge(host, cx, |merge, cx| merge.toggle_base_of(change, cx));
        }
        MergeMenuAction::Split { conflict } => {
            update_merge(host, cx, |merge, cx| merge.split(conflict, cx));
        }
        MergeMenuAction::Join { changes } => {
            update_merge(host, cx, |merge, cx| merge.join(changes, cx));
        }
        MergeMenuAction::Align => update_merge(host, cx, MergeView::align),
        MergeMenuAction::ClearAlignments => {
            update_merge(host, cx, MergeView::clear_alignments);
        }
        MergeMenuAction::Compare(versions) => {
            renderer.update(cx, |pane, cx| pane.compare_versions(versions, cx));
        }
        MergeMenuAction::ToggleBlame => {
            renderer.update(cx, |pane, cx| pane.toggle_blame(cx));
            cx.notify();
            return false;
        }
        MergeMenuAction::Set(setting) => {
            renderer.update(cx, |pane, cx| pane.change_merge_setting(setting, cx));
            cx.notify();
            return matches!(setting, MergeSetting::Layout(_));
        }
    }
    true
}

#[cfg(test)]
mod tests;
