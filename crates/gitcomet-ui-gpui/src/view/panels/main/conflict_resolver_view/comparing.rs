//! The title and the keys of a diff of two versions of a merge.

use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use crate::view::components::{Button, ButtonStyle};
use crate::view::icons::svg_icon;
use crate::view::panes::diff::{COMPARED_VERSIONS, ComparedMerge, DiffRenderer};
use crate::view::{MergeHeaderMenu, PopoverKind};
use gpui::prelude::*;
use gpui::{AnyElement, Context, Keystroke, Window, div, px};

/// How wide the pane is at least when the way back says where it leads.
const BACK_LABEL_WIDTH: f32 = 900.0;

impl DiffRenderer {
    /// A key for the diff that is in place of the merge. Escape leads back to
    /// the merge. The pane of the merge has the keys that are not about what
    /// is on screen, such as those that save or go to another file.
    pub(in crate::view::panels::main) fn handle_comparison_key(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(diff) = self.comparison_pane().cloned() else {
            return false;
        };
        // What was pressed in it was its own already.
        let focus = diff.read(cx).diff_panel_focus_handle.clone();
        let is_handled = !focus.contains_focused(window, cx)
            && diff.update(cx, |diff, cx| {
                let is_handled = diff.handle_diff_shortcut(keystroke, window, cx);
                if is_handled {
                    cx.notify();
                }
                is_handled
            });
        is_handled
            || (keystroke.key == "escape"
                && !keystroke.modifiers.modified()
                && self.leave_comparison(window, cx))
    }

    /// The `title` of the file, behind the way back to the merge and the
    /// versions that are compared.
    pub(in crate::view::panels::main) fn comparison_title(
        &self,
        merge: &ComparedMerge,
        title: AnyElement,
        theme: AppTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = UiScale::current(cx);
        let color = theme.colors.foreground.secondary;
        let icon = |path, size| svg_icon(path, color, scale.px(size));
        let is_wide = self.main_pane_content_width() >= scale.px(BACK_LABEL_WIDTH);
        let label = if is_wide { "Back to merge" } else { "" };
        let pane = merge.pane.clone();
        let back = Button::new("merge_compare_back", label)
            .style(ButtonStyle::Transparent)
            .start_slot(icon("icons/arrow_left.svg", 14.0))
            .no_focus()
            .tooltip_keyed("Back to merge", vec!["Esc".into()])
            .on_click(theme, cx, move |_, _, window, cx| {
                let _ = pane.update(cx, |pane, cx| pane.leave_comparison(window, cx));
            });
        let pane = merge.pane.clone();
        let versions = Button::new(COMPARED_VERSIONS, merge.versions.label())
            .style(ButtonStyle::Transparent)
            .truncate_label()
            .end_slot(icon("icons/chevron_down.svg", 10.0))
            .open(merge.is_menu_open)
            .no_focus()
            .tooltip("Choose the versions to compare")
            .on_click(theme, cx, move |_, event, window, cx| {
                let menu = PopoverKind::MergeHeaderMenu(MergeHeaderMenu::Versions)
                    .invoked_by(COMPARED_VERSIONS.into());
                let _ = pane.update(cx, |pane, cx| {
                    pane.open_popover_at(menu, event.position(), window, cx);
                });
            });
        // Where there is little room the title goes first. The list of files
        // has it as well.
        let mut title = div().min_w(px(0.0)).overflow_hidden().child(title);
        title.style().flex_shrink = Some(1000.0);
        div()
            .flex()
            .items_center()
            .gap_1()
            .min_w(px(0.0))
            .child(back.flex_none())
            .child(versions.min_w(px(0.0)))
            .child(title)
            .into_any_element()
    }
}
