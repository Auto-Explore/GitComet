//! The merge tool's part of the header: what is left to decide, and the way
//! there.

use super::super::*;
use crate::kit::interaction::{
    ControlActivation, ControlInteractionExt as _, InteractionState, InteractionStyle,
};
use crate::theme::{StatusColorSet, layer_over, with_alpha};
use crate::view::conflict_resolver::document::{MergeDocument, SimpleRule};
use crate::view::panes::diff::merge::{MERGE_SIMPLE, MergeStep, NO_BASE, merge_simple_label};
use crate::view::preferences::patch::MergeSetting;
use std::cell::Cell;
use std::rc::Rc;

/// The count of the conflicts left, and what the list below it is opened by.
const CONFLICTS_LEFT: &str = "merge_conflicts_left";

/// "1 conflict left", "5 conflicts left".
fn counted(count: usize, one: &str, many: &str) -> SharedString {
    match count {
        1 => format!("1 {one}").into(),
        count => format!("{count} {many}").into(),
    }
}

/// How many conflicts are left, in as many words as there is room for.
fn conflicts_left(open: usize, is_short: bool) -> SharedString {
    match open {
        open if is_short => format!("{open} left").into(),
        0 => "No conflicts left".into(),
        open => counted(open, "conflict left", "conflicts left"),
    }
}

/// What the count of conflicts says when it is pointed at.
fn conflict_count_tooltip(document: &MergeDocument) -> SharedString {
    let (all, open) = (document.conflict_count(), document.open_conflict_count());
    if open == 0 {
        return "Every conflict is decided. Each decision can be undone beside its change.".into();
    }
    let whitespace = (0..open)
        .filter_map(|position| document.open_conflict(position))
        .filter_map(|index| document.change(index))
        .filter(|change| change.whitespace_only)
        .count();
    let decided = format!("{} of {all} decided", all - open);
    match whitespace {
        0 => decided.into(),
        1 => format!("{decided}. In one of those left only whitespace differs.").into(),
        count => format!("{decided}. In {count} of those left only whitespace differs.").into(),
    }
}

/// What the header of a merge has room for.
pub(in crate::view::panels) struct MergeHeaderRoom {
    /// The name of the file and the arrows are in one row, everything else is
    /// in another.
    pub(in crate::view::panels) in_two_rows: bool,
    /// "Merge simple", the layouts, and the counts in full.
    pub(in crate::view::panels) details: bool,
    /// How many changes needed no decision.
    applied: bool,
    /// The arrows can stand in the middle, with as much room on both sides.
    pub(in crate::view::panels) centers_arrows: bool,
}

/// A count in the header.
fn pill(
    id: &'static str,
    colors: StatusColorSet,
    theme: AppTheme,
    scale: crate::ui_scale::UiScale,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex_none()
        .px(scale.px(8.0))
        .py(scale.px(1.0))
        .rounded(px(theme.radii.pill))
        .border_1()
        .border_color(colors.border)
        .bg(colors.background)
        .text_size(theme.ui_text(12.0))
        .text_color(colors.foreground)
        .whitespace_nowrap()
}

impl DiffRenderer {
    /// What a merge needs in the header of its pane.
    pub(in crate::view::panels::main) fn merge_toolbar_controls(
        &self,
        controls: gpui::Div,
        theme: AppTheme,
        scale: crate::ui_scale::UiScale,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let counts = self.merge_counts(theme, scale, cx);
        let simple = self.merge_simple_button(theme, scale, cx);
        let base = self.merge_base_toggle(theme, scale, cx);
        let layout = self.merge_layout_button(theme, scale, cx);
        let preview = self.conflict_preview_toggle(theme, cx);
        controls
            .children(counts)
            .children(simple)
            .children(base)
            .children(layout)
            .children(preview)
    }

    /// Resolves the conflicts where each side changed other words. The menu
    /// beside it has the rules for other simple conflicts.
    fn merge_simple_button(
        &self,
        theme: AppTheme,
        scale: crate::ui_scale::UiScale,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::Div> {
        let merge = self.merge_view()?.clone();
        let counts = merge.read(cx).simple_counts();
        if self.is_conflict_rendered_preview_active()
            || !self.merge_header_room(scale).details
            || counts.iter().all(|&count| count == 0)
        {
            return None;
        }
        let words = counts[SimpleRule::Words as usize];
        let color = theme.colors.foreground.secondary;
        let main = components::Button::new("merge_simple", merge_simple_label(words))
            .style(components::ButtonStyle::Transparent)
            .start_slot(svg_icon("icons/git_merge.svg", color, scale.px(14.0)))
            .disabled_when(
                words == 0,
                "The other rules are in the menu beside this button.",
            )
            .no_focus()
            .tooltip(MERGE_SIMPLE);
        let invoker = "merge_simple_menu";
        let menu = components::Button::new(invoker, "")
            .style(components::ButtonStyle::Transparent)
            .start_slot(svg_icon("icons/chevron_down.svg", color, scale.px(10.0)))
            .open(self.active_context_menu_invoker.as_deref() == Some(invoker))
            .no_focus()
            .tooltip("Other simple conflicts");
        let button = components::SplitButton::action_menu(
            main,
            menu,
            theme,
            cx,
            move |_, _, _, cx| {
                merge.update(cx, |merge, cx| merge.merge_simple(SimpleRule::Words, cx));
            },
            move |this, _, bounds, window, cx| {
                let menu = PopoverKind::MergeHeaderMenu(MergeHeaderMenu::Simple);
                this.open_popover_for_bounds(menu.invoked_by(invoker.into()), bounds, window, cx);
            },
        );
        let style = components::SplitButtonStyle::Borderless;
        Some(button.style(style).render(theme, scale).flex_none())
    }

    /// Shows the base in a pane of its own, and hides it.
    fn merge_base_toggle(
        &self,
        theme: AppTheme,
        scale: crate::ui_scale::UiScale,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        self.merge_view()?;
        if self.is_conflict_rendered_preview_active() {
            return None;
        }
        let has_base = self.merge_has_base(cx);
        let is_shown = has_base && self.merge_tool.show_base;
        let color = if is_shown {
            theme.colors.accent.foreground
        } else {
            theme.colors.foreground.secondary
        };
        let tooltip = if is_shown {
            "Hide the version both sides started from"
        } else {
            "Show the version both sides started from"
        };
        let toggle = components::Button::new("merge_show_base", "Base")
            .style(components::ButtonStyle::Transparent)
            .start_slot(svg_icon("icons/layers.svg", color, scale.px(14.0)))
            .selected(is_shown)
            .selected_bg(theme.colors.interaction.selected_background)
            .disabled_when(!has_base, NO_BASE)
            .no_focus()
            .tooltip(tooltip)
            .on_click(theme, cx, move |this, _, _, cx| {
                this.change_merge_setting(MergeSetting::ShowBase(!is_shown), cx);
            });
        Some(toggle)
    }

    /// Opens the ways to arrange the texts, and shows which one it is now.
    fn merge_layout_button(
        &self,
        theme: AppTheme,
        scale: crate::ui_scale::UiScale,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let view = self.merge_view()?;
        if self.is_conflict_rendered_preview_active() || !self.merge_header_room(scale).details {
            return None;
        }
        let icon = svg_icon(
            view.read(cx).layout().icon(),
            theme.colors.foreground.secondary,
            scale.px(14.0),
        );
        let invoker = "merge_layout";
        let button = components::Button::new(invoker, "")
            .style(components::ButtonStyle::Transparent)
            .start_slot(icon)
            .open(self.active_context_menu_invoker.as_deref() == Some(invoker))
            .no_focus()
            .tooltip("Arrange the texts")
            .on_click(theme, cx, move |this, event, window, cx| {
                let menu = PopoverKind::MergeHeaderMenu(MergeHeaderMenu::Layout)
                    .invoked_by(invoker.into());
                this.open_popover_at(menu, event.position(), window, cx);
            });
        Some(button)
    }

    /// Where the file on screen is among those of the merge window, which
    /// opens the list of them. Not shown for a single file.
    pub(in crate::view::panels::main) fn merge_files_button(
        &self,
        theme: AppTheme,
        scale: crate::ui_scale::UiScale,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let files = self.merge_files.as_ref()?.read(cx);
        let open = files.open_index()?;
        let total = files.files().len() + files.to_come(self.active_repo()).count();
        if total < 2 {
            return None;
        }
        let label = if self.main_pane_content_width() < scale.px(500.0) {
            format!("{}/{total}", open + 1)
        } else {
            format!("File {} of {total}", open + 1)
        };
        let invoker = "merge_files";
        let color = theme.colors.foreground.secondary;
        let button = components::Button::new(invoker, label)
            .style(components::ButtonStyle::Transparent)
            .end_slot(svg_icon("icons/chevron_down.svg", color, scale.px(10.0)))
            .open(self.active_context_menu_invoker.as_deref() == Some(invoker))
            .no_focus()
            .tooltip("The files that Git merges in this window")
            .on_click(theme, cx, move |this, event, window, cx| {
                let menu =
                    PopoverKind::MergeHeaderMenu(MergeHeaderMenu::Files).invoked_by(invoker.into());
                this.open_popover_at(menu, event.position(), window, cx);
            });
        Some(button.debug_selector(|| "merge_files".to_string()))
    }

    /// What the header of a merge has room for. The menus and the list of
    /// conflicts have the rest.
    pub(in crate::view::panels) fn merge_header_room(
        &self,
        scale: crate::ui_scale::UiScale,
    ) -> MergeHeaderRoom {
        let previews = if self.conflict_preview_kind().is_some() {
            120.0
        } else {
            0.0
        };
        let width = self.main_pane_content_width() - scale.px(previews);
        let fits = |needed| width >= scale.px(needed);
        let in_two_rows = !fits(760.0);
        MergeHeaderRoom {
            in_two_rows,
            details: fits(500.0),
            applied: fits(if in_two_rows { 640.0 } else { 900.0 }),
            centers_arrows: fits(1520.0 + previews),
        }
    }

    /// How many conflicts are left, and how many changes need no decision.
    fn merge_counts(
        &self,
        theme: AppTheme,
        scale: crate::ui_scale::UiScale,
        cx: &gpui::Context<Self>,
    ) -> Option<gpui::Div> {
        let document = self.merge_view()?.read(cx).document()?;
        let conflicts = (document.conflict_count() > 0)
            .then(|| self.merge_conflict_count(document, theme, scale, cx));
        let applied = document.applied_change_count();
        let applied = (applied > 0 && self.merge_header_room(scale).applied).then(|| {
            let plain = StatusColorSet {
                foreground: theme.colors.foreground.secondary,
                background: theme.colors.surface.canvas,
                border: theme.colors.stroke.default,
            };
            pill("merge_changes_applied", plain, theme, scale)
                .child(counted(applied, "change applied", "changes applied"))
                .gitcomet_tooltip(
                    theme,
                    "Changes that did not need a decision. Each can be undone beside it.".into(),
                )
        });
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .children(conflicts)
                .children(applied),
        )
    }

    /// The count of the conflicts left, which opens the list of them.
    fn merge_conflict_count(
        &self,
        document: &MergeDocument,
        theme: AppTheme,
        scale: crate::ui_scale::UiScale,
        cx: &gpui::Context<Self>,
    ) -> gpui::Div {
        let status = &theme.colors.status;
        let open = document.open_conflict_count();
        let label = conflicts_left(open, !self.merge_header_room(scale).details);
        let colors = if open == 0 {
            status.success
        } else {
            status.danger
        };
        let tint = |strength| {
            let tint = with_alpha(colors.foreground, strength);
            layer_over(colors.background, tint)
        };
        let fill = |strength| gpui::StyleRefinement::default().bg(tint(strength));
        let style = InteractionStyle::new(theme)
            .hover(fill(0.12))
            .pressed(fill(0.2))
            .persistent_background(tint(0.2));
        let is_open = self.active_context_menu_invoker.as_deref() == Some(CONFLICTS_LEFT);
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let painted = Rc::clone(&bounds);
        let chevron = svg_icon("icons/chevron_down.svg", colors.foreground, scale.px(10.0));
        let count = pill(CONFLICTS_LEFT, colors, theme, scale)
            .flex()
            .items_center()
            .gap(scale.px(4.0))
            .child(label)
            .child(chevron)
            .control_interaction(style, InteractionState::default().open(is_open))
            .gitcomet_tooltip(theme, conflict_count_tooltip(document))
            .on_activate(
                false,
                ControlActivation::PreserveFocus,
                cx.listener(move |this, _, window, cx| {
                    // Whoever types in the result goes on there.
                    let focus = window.focused(cx);
                    let focus = focus.unwrap_or_else(|| this.diff_panel_focus_handle.clone());
                    let list = PopoverKind::MergeConflicts
                        .invoked_by(CONFLICTS_LEFT.into())
                        .returning_focus_to(focus);
                    this.open_popover_for_bounds(list, bounds.get(), window, cx);
                }),
            );
        div()
            .flex_none()
            .on_children_prepainted(move |children, _, _| {
                if let Some(count) = children.first() {
                    painted.set(*count);
                }
            })
            .child(count)
    }

    /// The arrows to the previous and the next conflict.
    pub(in crate::view::panels::main) fn merge_navigation(
        &self,
        scale: crate::ui_scale::UiScale,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        self.merge_view()?;
        if self.is_conflict_rendered_preview_active() {
            return None;
        }
        let theme = self.theme;
        let arrow = |id: &'static str,
                     icon: &'static str,
                     step: MergeStep,
                     label: &'static str,
                     keys: Vec<SharedString>,
                     disabled_reason: &'static str,
                     cx: &mut gpui::Context<Self>| {
            let disabled_reason = (!self.merge_can_step(step, cx)).then_some(disabled_reason);
            components::nav_arrow_button(id, icon, theme, scale, disabled_reason)
                .no_focus()
                .tooltip_keyed(label, keys)
                .on_click(theme, cx, move |this, _, _, cx| this.merge_step(step, cx))
        };
        let previous = arrow(
            "conflict_prev",
            "icons/arrow_up.svg",
            MergeStep::PreviousConflict,
            "Previous conflict",
            crate::view::shortcut_labels::previous_change_shortcuts(),
            "There is no previous conflict.",
            cx,
        );
        let next = arrow(
            "conflict_next",
            "icons/arrow_down.svg",
            MergeStep::NextConflict,
            "Next conflict",
            crate::view::shortcut_labels::next_change_shortcuts(),
            "There is no next conflict.",
            cx,
        );
        Some(
            div()
                .id("merge_navigation")
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .child(previous)
                .child(next),
        )
    }

    /// How the file of the merge can be rendered.
    fn conflict_preview_kind(&self) -> Option<RenderedPreviewKind> {
        let path = self.conflict_resolver.path.as_ref()?;
        preview_path_rendered_kind(path).filter(|kind| *kind != RenderedPreviewKind::Diagram)
    }

    /// Switches between the texts and how people read them, for a file that
    /// can be rendered.
    fn conflict_preview_toggle(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let kind = self.conflict_preview_kind()?;
        let mode = match self.conflict_resolver.resolver_preview_mode {
            ConflictResolverPreviewMode::Text => RenderedPreviewMode::Source,
            ConflictResolverPreviewMode::Preview => RenderedPreviewMode::Rendered,
        };
        Some(crate::view::rendered_preview::mode_toggle(
            kind,
            mode,
            None,
            theme,
            cx,
            |this, mode, _, cx| {
                let mode = match mode {
                    RenderedPreviewMode::Source => ConflictResolverPreviewMode::Text,
                    RenderedPreviewMode::Rendered => ConflictResolverPreviewMode::Preview,
                };
                this.show_conflict_as(mode, cx);
            },
        ))
    }

    /// The header of a conflict that is not about text: how much is decided.
    /// The choices themselves are in the pane.
    pub(in crate::view::panels::main) fn conflict_toolbar_simple_controls(
        &self,
        controls: gpui::Div,
        theme: AppTheme,
    ) -> gpui::Div {
        let Some(session) = self.conflict_session() else {
            return controls;
        };
        let (all, resolved) = (session.total_regions(), session.solved_count());
        if all == 0 {
            return controls;
        }
        let unresolved = all.saturating_sub(resolved);
        let count = |color, label: String| {
            div()
                .text_size(theme.ui_text(12.0))
                .text_color(color)
                .child(label)
        };
        let color = if unresolved == 0 {
            theme.colors.status.success.foreground
        } else {
            theme.colors.foreground.secondary
        };
        controls
            .child(count(color, format!("Resolved {resolved}/{all}")))
            .when(unresolved > 0, |controls| {
                let danger = theme.colors.status.danger.foreground;
                controls.child(count(danger, format!("{unresolved} unresolved")))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::conflicts_left;

    #[test]
    fn the_count_of_conflicts_is_shorter_where_there_is_little_room() {
        for (open, long, short) in [
            (0, "No conflicts left", "0 left"),
            (1, "1 conflict left", "1 left"),
            (12, "12 conflicts left", "12 left"),
        ] {
            assert_eq!(conflicts_left(open, false).as_ref(), long);
            assert_eq!(conflicts_left(open, true).as_ref(), short);
        }
    }
}
