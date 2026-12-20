//! The checklist of repositories found inside another repository's working
//! folder. Confirming opens each checked one as a tab beside the parent.

use super::{
    ConfirmDialog, DIALOG_440_WIDTH, PopoverHost, checkbox_row, dialog_cancel_button,
    popover_ui_scale,
};
use crate::kit::interaction::{self as controls, ControlInteractionExt as _};
use crate::theme::AppTheme;
use crate::view::NestedReposChoice;
use crate::view::components;
use crate::view::gitcomet_view_requests::{RootRequest, RootRequests as _};
use gitcomet_ui_kit::focus_order;
use gpui::{
    ClickEvent, InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, div,
};
use std::path::PathBuf;
use std::sync::Arc;

impl PopoverHost {
    /// Every row starts checked, with a focus stop of its own.
    pub(super) fn reset_nested_repos_choice(
        &mut self,
        choice: &NestedReposChoice,
        cx: &mut gpui::Context<Self>,
    ) {
        self.nested_repos_unchecked.clear();
        self.nested_repos_row_focus = choice
            .repos
            .iter()
            .map(|_| focus_order::field(cx))
            .collect();
        self.picker_prompt_scroll.set_offset(Default::default());
    }

    /// The checked rows' paths, in list order.
    pub(super) fn checked_nested_repos(&self, choice: &NestedReposChoice) -> Vec<PathBuf> {
        choice
            .repos
            .iter()
            .filter(|row| !self.nested_repos_unchecked.contains(&row.path))
            .map(|row| row.path.clone())
            .collect()
    }
}

pub(super) fn panel(
    this: &mut PopoverHost,
    choice: Arc<NestedReposChoice>,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let scale = popover_ui_scale(cx);
    let rows: Vec<_> = choice
        .repos
        .iter()
        .enumerate()
        .filter_map(|(ix, row)| {
            let focus = this.nested_repos_row_focus.get(ix)?.clone();
            let path = row.path.clone();
            let checked = !this.nested_repos_unchecked.contains(&path);
            Some(
                checkbox_row(
                    ("nested_repo_row", ix),
                    format!("nested_repo_row_{ix}"),
                    row.relative_path.clone(),
                    checked,
                    &focus,
                    theme,
                    cx,
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                        if !this.nested_repos_unchecked.remove(&path) {
                            this.nested_repos_unchecked.insert(path.clone());
                        }
                        cx.notify();
                    }),
                ),
            )
        })
        .collect();
    let scroll = this.picker_prompt_scroll.clone();
    let list = div()
        .id("nested_repos_list")
        .debug_selector(|| "nested_repos_list".into())
        .flex()
        .flex_col()
        .min_h_0()
        .max_h(scale.px(240.0))
        .pr(components::Scrollbar::visible_gutter(
            &scroll,
            components::ScrollbarAxis::Vertical,
        ))
        .track_scroll(&scroll)
        .overflow_y_scroll()
        .children(rows);
    let scrollbar = components::Scrollbar::new("nested_repos_scrollbar", scroll).render(theme);
    let count = this.checked_nested_repos(&choice).len();
    let confirm_label = match count {
        1 => "Open 1 repository".to_string(),
        count => format!("Open {count} repositories"),
    };
    let mut dialog = ConfirmDialog::new(
        format!("Repositories inside {}", choice.parent_name),
        DIALOG_440_WIDTH,
    )
    .text(
        theme,
        "Each checked repository opens in its own tab. Nothing on disk changes.",
    )
    .section(div().relative().child(list).child(scrollbar));
    if choice.truncated {
        dialog = dialog.note(theme, crate::view::nested_repos::NESTED_SCAN_TRUNCATED);
    }
    let parent = choice.repo_id;
    dialog.render(
        theme,
        dialog_cancel_button("nested_repos_cancel", "nested_repos_cancel_hint", theme, cx),
        components::Button::new("nested_repos_open", confirm_label)
            .style(components::ButtonStyle::Filled)
            .disabled_reason((count == 0).then_some("Check at least one repository."))
            .on_click(theme, cx, move |this, _, window, cx| {
                let paths = this.checked_nested_repos(&choice);
                let root = this.root_view.clone();
                this.close_popover_and_restore_focus(window, cx);
                cx.defer(move |cx| {
                    let _ = root.request(RootRequest::OpenNestedRepos { parent, paths }, None, cx);
                });
            }),
        cx,
    )
}
