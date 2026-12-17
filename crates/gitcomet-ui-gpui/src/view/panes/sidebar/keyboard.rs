use super::{SidebarPaneView, sticky};
use crate::kit::interaction as controls;
use crate::theme::AppTheme;
use crate::view::branch_sidebar::{self, BranchSidebarRow};
use crate::view::sidebar_details::DetailsToggle;
use crate::view::sidebar_sticky::header_fold;
use crate::view::{repo_open, sidebar_presentation};
use gpui::prelude::*;
use gpui::{AnyElement, MouseButton, SharedString, Window, div};

pub(super) struct Cursor {
    key: SharedString,
    pub(super) index: usize,
    keyboard: bool,
}

impl Cursor {
    pub(super) fn restore(&mut self, keys: &[SharedString]) -> bool {
        if keys.get(self.index) == Some(&self.key) {
            return true;
        }
        let Some(ix) = keys.iter().position(|key| *key == self.key) else {
            return false;
        };
        self.index = ix;
        true
    }
}

fn navigable(row: &BranchSidebarRow) -> bool {
    header_fold(row).is_some()
        || matches!(
            row,
            BranchSidebarRow::Branch { .. }
                | BranchSidebarRow::WorktreeItem { .. }
                | BranchSidebarRow::StashItem { .. }
                | BranchSidebarRow::TagItem { .. }
                | BranchSidebarRow::SubmoduleItem { .. }
                | BranchSidebarRow::ContributionItem { .. }
        )
}

impl SidebarPaneView {
    fn focused_branch_index(&self, rows: &[BranchSidebarRow]) -> Option<usize> {
        self.keyboard_row
            .as_ref()
            .map(|cursor| cursor.index)
            .or_else(|| rows.iter().position(navigable))
    }

    fn destination(&self, rows: &[BranchSidebarRow], key: &str) -> Option<usize> {
        let ix = self.focused_branch_index(rows)?;
        Some(match key {
            "home" => rows.iter().position(navigable)?,
            "end" => rows.iter().rposition(navigable)?,
            "up" => rows[..ix].iter().rposition(navigable).unwrap_or(ix),
            "down" => (ix + 1..rows.len())
                .find(|&i| navigable(&rows[i]))
                .unwrap_or(ix),
            _ => ix,
        })
    }

    pub(in crate::view) fn branch_row_focus(
        &self,
        rows: &[BranchSidebarRow],
        window: &Window,
    ) -> Option<usize> {
        if self.sidebar_focus.is_focused(window)
            && (self
                .keyboard_row
                .as_ref()
                .is_some_and(|cursor| cursor.keyboard)
                || crate::kit::window_focus::keyboard_focus_shown())
        {
            self.focused_branch_index(rows)
        } else {
            None
        }
    }

    pub(in crate::view) fn focus_sidebar_row(
        &mut self,
        index: usize,
        key: SharedString,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.keyboard_row = Some(Cursor {
            index,
            key,
            keyboard: false,
        });
        window.focus(&self.sidebar_focus, cx);
        cx.notify();
    }

    pub(in crate::view) fn branch_row_surface(
        element: AnyElement,
        row: &BranchSidebarRow,
        key: Option<&SharedString>,
        ix: usize,
        focused: bool,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let key = key.filter(|_| navigable(row)).cloned();
        if key.is_none() && !focused {
            return element;
        }
        div()
            .relative()
            .size_full()
            .when_some(key, |line, key| {
                line.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.focus_sidebar_row(ix, key.clone(), window, cx);
                    }),
                )
            })
            .child(element)
            .when(focused, |line| {
                line.child(
                    div()
                        .absolute()
                        .inset_0()
                        .debug_selector(move || format!("sidebar_keyboard_focus_{ix}"))
                        .shadow(vec![controls::focus_outline(
                            AppTheme::current(cx).colors.interaction.focus_ring,
                        )]),
                )
            })
            .into_any_element()
    }

    pub(super) fn on_branch_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        if event.keystroke.modifiers.modified()
            || !self.sidebar_focus.is_focused(window)
            || !matches!(
                key,
                "up" | "down" | "home" | "end" | "left" | "right" | "space" | "enter"
            )
        {
            return;
        }
        let Some(list) = self.branch_sidebar_presentation_cached() else {
            return;
        };
        let Some(ix) = self.destination(&list.rows, key) else {
            return;
        };
        cx.stop_propagation();
        if event.is_held && matches!(key, "enter" | "space") {
            return;
        }
        let row = &list.rows[ix];
        let row_key = &list.row_keys[ix];
        self.keyboard_row = Some(Cursor {
            key: row_key.clone(),
            index: ix,
            keyboard: true,
        });
        self.clear_sidebar_click_target();
        self.sidebar_scroll_animation = None;
        self.pending_sidebar_navigation = Some(sticky::NavigationTarget::Keyboard {
            center_if_hidden: matches!(key, "up" | "down"),
        });
        cx.notify();
        if matches!(key, "up" | "down" | "home" | "end") {
            return;
        }
        if let Some((id, collapsed)) = header_fold(row) {
            if matches!((key, collapsed), ("left", true) | ("right", false)) {
                return;
            }
            let stuck = key == "enter" && self.sidebar_row_stuck(ix);
            if let BranchSidebarRow::ContributionHeader { section, .. } = row
                && key == "enter"
                && !stuck
                && !collapsed
                && let Some(action) = self.contributed_section_header_action(*section)
            {
                action.invoke(cx);
            } else if branch_sidebar::is_top_level_collapse_key(id) {
                self.activate_section_header(id, collapsed, stuck, cx);
            } else if stuck {
                self.navigate_sidebar_row(ix, cx);
            } else {
                self.toggle_active_repo_collapse_key(id.clone(), cx);
                // A pinned copy expands with its tree group. Follow the
                // focused copy to its restored position in the new list.
                self.pending_sidebar_navigation = Some(sticky::NavigationTarget::Keyboard {
                    center_if_hidden: false,
                });
            }
            return;
        }
        if let BranchSidebarRow::ContributionItem {
            section,
            group,
            row,
            ..
        } = row
        {
            if key == "enter"
                && let Some(data) = self.contributed_row_data(*section, *group, *row)
            {
                data.line.action.invoke(cx);
            }
            return;
        }
        if let Some(overrides) = self.sidebar_overrides()
            && let Some(data) = sidebar_presentation::row_replacement(&overrides, row)
        {
            if key == "enter" {
                data.line.action.invoke(cx);
            }
            return;
        }
        if key == "enter" {
            if let BranchSidebarRow::SubmoduleItem {
                path,
                status,
                checked_out_head,
                ..
            } = row
            {
                self.select_submodule(path, cx);
                if repo_open::submodule_can_open(*status)
                    && let (Some(repo), Some(commit)) = (self.active_repo(), checked_out_head)
                {
                    let path = repo.spec.workdir.join(path);
                    let commit = commit.clone();
                    let root = self.root_view.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = root.update(cx, |root, cx| {
                            root.open_submodule_log(path, commit, window, cx)
                        });
                    });
                }
                return;
            }
            let pin_key = (ix < list.pins.len()).then(|| row_key.clone());
            let navigation = self.reveal_sidebar_item(row, pin_key, cx);
            let root = self.root_view.clone();
            window.defer(cx, move |window, cx| {
                let _ = root.update(cx, |root, cx| {
                    root.show_history_view(window, cx);
                    root.navigate_review(navigation, window, cx);
                });
            });
        } else if let Some(toggle) = DetailsToggle::for_row(ix, row_key, row) {
            let open = matches!(
                list.rows.get(ix + 1),
                Some(BranchSidebarRow::ItemDetails { .. })
            );
            if !matches!((key, open), ("left", false) | ("right", true)) {
                self.click_row_details(&toggle, cx);
            }
        }
    }
}
