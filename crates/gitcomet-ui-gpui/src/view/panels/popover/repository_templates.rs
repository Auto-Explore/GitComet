//! Adds the user's own templates to `.gitignore` and `.gitattributes`.

use super::{
    AppTheme, CheckState, ConfirmDialog, DIALOG_540_WIDTH, Loadable, Msg, PopoverAnchor,
    PopoverHost, RepoId, SharedString, Window, checkbox_mark, components, dialog_cancel_button,
    div, hotkey_hint, px, unsaved_edits_warning,
};
use crate::kit::interaction::{ControlActivation, ControlInteractionExt as _, focus_outline};
use crate::view::path_display::home_relative_display;
use crate::view::platform_open::{Launch, launch_later};
use crate::view::repository_templates::folder;
use gitcomet_core::repository_templates::{
    ListedTemplate, MAX_TEMPLATE_BYTES, Template, TemplateFile, TemplateRefusal, list,
};
use gitcomet_ui_kit::focus_order;
use gpui::{
    AnyElement, Entity, FocusHandle, FontWeight, KeyDownEvent, ListAlignment, ListSizingBehavior,
    ListState, Rems, Subscription, Task, prelude::*, rems,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(super) struct RepositoryTemplates {
    repo_id: RepoId,
    lifetime: u64,
    folder: Option<PathBuf>,
    listed: Loadable<Vec<Listed>>,
    /// Dropping it stops an older read.
    reading: Task<()>,
    filter: Entity<components::TextInput>,
    rows: Vec<Row>,
    /// The row the arrow keys are on, always one that can be checked.
    cursor: Option<usize>,
    scroll: ListState,
    /// How high the list was before the filter, which it keeps while filtered.
    unfiltered_height: Option<Rems>,
    focus: FocusHandle,
    _subscriptions: [Subscription; 2],
}

struct Listed {
    template: ListedTemplate,
    checked: bool,
}

/// What the list shows after filtering.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Row {
    Heading(TemplateFile),
    /// An index into the listed templates.
    Template(usize),
}

fn refusal_text(refusal: TemplateRefusal) -> String {
    match refusal {
        TemplateRefusal::Name => "Its name has characters that can't be used".into(),
        TemplateRefusal::Unreadable => "Can't be read".into(),
        TemplateRefusal::TooLarge => format!("Larger than {} KiB", MAX_TEMPLATE_BYTES / 1024),
        TemplateRefusal::NotText => "Not text that Git can read, such as UTF-16".into(),
        TemplateRefusal::Empty => "Empty".into(),
    }
}

impl RepositoryTemplates {
    fn listed(&self) -> &[Listed] {
        self.listed.ready().map_or(&[], Vec::as_slice)
    }

    fn chosen(&self) -> impl Iterator<Item = &Arc<Template>> {
        let checked = self.listed().iter().filter(|listed| listed.checked);
        checked.filter_map(|listed| listed.template.template.as_ref().ok())
    }

    /// Takes what was just read. Checks stay on templates that are still there.
    fn replace(&mut self, templates: Vec<ListedTemplate>, query: &str) {
        let was_checked = |template: &ListedTemplate| {
            template.template.is_ok()
                && self.listed().iter().any(|old| {
                    old.checked
                        && old.template.file == template.file
                        && old.template.name == template.name
                })
        };
        let listed = templates.into_iter().map(|template| Listed {
            checked: was_checked(&template),
            template,
        });
        self.listed = Loadable::Ready(listed.collect());
        self.rebuild_rows(query);
    }

    /// Returns whether other rows are shown now.
    fn rebuild_rows(&mut self, query: &str) -> bool {
        let query = query.to_lowercase();
        let matches = |name: &str| {
            let name = name.to_lowercase();
            query.split_whitespace().all(|word| name.contains(word))
        };
        let mut rows = Vec::new();
        for (index, listed) in self.listed().iter().enumerate() {
            if !matches(&listed.template.name) {
                continue;
            }
            let heading = Row::Heading(listed.template.file);
            if !rows.contains(&heading) {
                rows.push(heading);
            }
            rows.push(Row::Template(index));
        }
        let changed = rows != self.rows;
        if changed {
            self.scroll.reset(rows.len());
            self.rows = rows;
        }
        if changed || !self.cursor.is_some_and(|row| self.can_check(row)) {
            self.cursor = (0..self.rows.len()).find(|row| self.can_check(*row));
        }
        changed
    }

    fn can_check(&self, row: usize) -> bool {
        let Some(Row::Template(index)) = self.rows.get(row) else {
            return false;
        };
        let listed = self.listed().get(*index);
        listed.is_some_and(|listed| listed.template.template.is_ok())
    }

    fn toggle(&mut self, row: usize) {
        if self.can_check(row)
            && let Some(Row::Template(index)) = self.rows.get(row)
            && let Loadable::Ready(listed) = &mut self.listed
        {
            listed[*index].checked = !listed[*index].checked;
        }
    }

    /// Moves to the first row in `rows` that can be checked.
    fn step(&mut self, mut rows: impl Iterator<Item = usize>) {
        let Some(row) = rows.find(|row| self.can_check(*row)) else {
            return;
        };
        self.cursor = Some(row);
        // The heading and the refused rows beside it have no stop of their own.
        let before = (0..row).rev().take_while(|row| !self.can_check(*row));
        let after = (row + 1..self.rows.len()).take_while(|row| !self.can_check(*row));
        for beside in [before.last(), after.last(), Some(row)]
            .into_iter()
            .flatten()
        {
            self.scroll.scroll_to_reveal_item(beside);
        }
    }

    fn move_cursor(&mut self, key: &str) -> bool {
        let rows = self.rows.len();
        match (key, self.cursor) {
            ("up", Some(cursor)) => self.step((0..cursor).rev()),
            ("down", Some(cursor)) => self.step(cursor + 1..rows),
            ("home", _) => self.step(0..rows),
            ("end", _) => self.step((0..rows).rev()),
            _ => return false,
        }
        true
    }
}

impl PopoverHost {
    pub(super) fn open_repository_templates(
        &mut self,
        repo_id: RepoId,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.popover_anchor = Some(PopoverAnchor::Centered);
        let Some(repo) = self.state.repos.iter().find(|repo| repo.id == repo_id) else {
            return;
        };
        let filter = components::TextInput::single_line("Filter templates…", cx);
        let filtered = cx.observe_in(&filter, window, |this, filter, window, cx| {
            this.filter_repository_templates(filter, window, cx);
        });
        let activated = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.read_repository_templates(window, cx);
            }
        });
        self.repository_templates = Some(Box::new(RepositoryTemplates {
            repo_id,
            lifetime: repo.lifetime(),
            folder: folder(cx),
            listed: Loadable::Loading,
            reading: Task::ready(()),
            filter,
            rows: Vec::new(),
            cursor: None,
            // The first layout measures the rows within the overdraw.
            scroll: ListState::new(0, ListAlignment::Top, window.viewport_size().height),
            unfiltered_height: None,
            focus: focus_order::field(cx),
            _subscriptions: [filtered, activated],
        }));
        window.focus(self.tab_scope.container(), cx);
        self.read_repository_templates(window, cx);
    }

    fn read_repository_templates(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let Some(templates) = self.repository_templates.as_mut() else {
            return;
        };
        let Some(folder) = templates.folder.clone() else {
            templates.listed = Loadable::Error("Its location is unknown.".into());
            return;
        };
        let read = cx.background_spawn(async move { list(&folder) });
        templates.reading = cx.spawn_in(window, async move |host, cx| {
            let read = read.await;
            let _ = host.update_in(cx, |host, window, cx| {
                let Some(templates) = host.repository_templates.as_mut() else {
                    return;
                };
                match read {
                    Ok(listed) => {
                        let query = templates.filter.read(cx).text().to_owned();
                        templates.replace(listed, &query);
                        // The filter is drawn once there is something to filter,
                        // and leaving the window took the focus from the dialog.
                        let container = host.tab_scope.container();
                        let idle = |focus| {
                            focus == *container
                                || focus == templates.focus && templates.cursor.is_none()
                        };
                        if !templates.listed().is_empty() && window.focused(cx).is_none_or(idle) {
                            window.focus(&templates.filter.read(cx).focus_handle(), cx);
                        }
                    }
                    Err(error) => templates.listed = Loadable::Error(error.to_string()),
                }
                cx.notify();
            });
        });
    }

    fn filter_repository_templates(
        &mut self,
        filter: Entity<components::TextInput>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let keys = filter.update(cx, |filter, _| {
            super::picker_nav::PickerNavKeys::take(filter)
        });
        let Some(templates) = self.repository_templates.as_mut() else {
            return;
        };
        let query = filter.read(cx).text();
        if query.trim().is_empty() {
            templates.unfiltered_height = None;
        } else if templates.unfiltered_height.is_none() {
            let height = templates.scroll.viewport_bounds().size.height;
            templates.unfiltered_height = Some(rems(height / window.rem_size()));
        }
        let changed = templates.rebuild_rows(query);
        let to_list = keys.arrow_down && templates.cursor.is_some();
        if to_list {
            window.focus(&templates.focus, cx);
        }
        if changed || to_list {
            cx.notify();
        }
        if keys.enter {
            self.submit_repository_templates(window, cx);
        }
    }

    /// Closes the dialog with its repository.
    pub(super) fn sync_repository_templates(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(templates) = self.repository_templates.as_ref() else {
            return;
        };
        let is_open = self
            .state
            .repos
            .iter()
            .any(|repo| repo.id == templates.repo_id && repo.lifetime() == templates.lifetime);
        if !is_open {
            self.close_resolved_popover(cx);
        }
    }

    fn open_templates_folder(&mut self, cx: &mut gpui::Context<Self>) {
        let folder = self.repository_templates.as_ref();
        let Some(folder) = folder.and_then(|templates| templates.folder.clone()) else {
            return;
        };
        let host = cx.weak_entity();
        let failed = move |error, cx: &mut gpui::App| {
            let _ = host.update(cx, |host, cx| host.report_templates_folder(&error, cx));
        };
        if let Err(error) = launch_later(Launch::UserFolder(folder), failed, cx) {
            self.report_templates_folder(&error, cx);
        }
    }

    fn report_templates_folder(&mut self, error: &std::io::Error, cx: &mut gpui::Context<Self>) {
        self.push_toast(
            components::ToastKind::Error,
            format!("The templates folder could not be opened: {error}"),
            cx,
        );
    }

    fn submit_repository_templates(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let Some(templates) = self.repository_templates.as_ref() else {
            return;
        };
        let chosen: Arc<[_]> = templates.chosen().cloned().collect();
        if chosen.is_empty() {
            return;
        }
        self.store.dispatch(Msg::AddRepositoryTemplates {
            repo_id: templates.repo_id,
            templates: chosen,
        });
        self.close_popover_and_restore_focus(window, cx);
    }

    fn repository_templates_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(templates) = self.repository_templates.as_mut() else {
            return;
        };
        if event.keystroke.modifiers.modified() {
            return;
        }
        match (event.keystroke.key.as_str(), templates.cursor) {
            ("enter", _) => self.submit_repository_templates(window, cx),
            ("space", Some(cursor)) => templates.toggle(cursor),
            (key, _) => {
                if !templates.move_cursor(key) {
                    return;
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
}

fn row(
    this: &PopoverHost,
    row: usize,
    window: &Window,
    cx: &mut gpui::Context<PopoverHost>,
) -> AnyElement {
    let theme = AppTheme::current(cx);
    let Some(templates) = this.repository_templates.as_deref() else {
        return div().into_any_element();
    };
    let index = match templates.rows.get(row) {
        Some(Row::Template(index)) => *index,
        Some(Row::Heading(file)) => return heading(theme, *file).into_any_element(),
        None => return div().into_any_element(),
    };
    let Some(listed) = templates.listed().get(index) else {
        return div().into_any_element();
    };
    let refusal = listed.template.template.as_ref().err().copied();
    let state = if listed.checked {
        CheckState::Checked
    } else {
        CheckState::Clear
    };
    let on_cursor = templates.cursor == Some(row) && templates.focus.is_focused(window);
    let secondary = theme.colors.foreground.secondary;
    let name = components::TruncatedText::new(listed.template.name.clone(), theme.ui_text(14.0))
        .id(("repository_template_name", row))
        .text_color(if refusal.is_some() {
            secondary
        } else {
            theme.colors.foreground.primary
        })
        .full_text_tooltip(this.tooltip_host.clone())
        .render(cx)
        .into_any_element();
    div()
        .id(("repository_template", row))
        .debug_selector(move || format!("repository_template_{row}"))
        .w_full()
        .px_2()
        .py_1()
        .flex()
        .items_center()
        .gap_2()
        .rounded(px(theme.radii.row))
        .control_interaction(
            components::InteractionStyle::new(theme),
            components::InteractionState::default().disabled(refusal.is_some()),
        )
        .when(on_cursor, |row| {
            row.shadow(vec![focus_outline(theme.colors.interaction.focus_ring)])
        })
        .child(
            checkbox_mark(state, theme, cx)
                // Nothing to check; the row says why.
                .when(refusal.is_some(), |mark| mark.invisible()),
        )
        .child(div().flex().flex_1().min_w_0().child(name))
        .children(refusal.map(|refusal| {
            div()
                .flex_none()
                .text_size(theme.ui_text(12.0))
                .text_color(secondary)
                .child(refusal_text(refusal))
        }))
        .on_activate(
            refusal.is_some(),
            ControlActivation::PreserveFocus,
            cx.listener(move |this, _, window, cx| {
                if let Some(templates) = this.repository_templates.as_mut() {
                    templates.cursor = Some(row);
                    templates.toggle(row);
                    window.focus(&templates.focus, cx);
                    cx.notify();
                }
            }),
        )
        .into_any_element()
}

fn heading(theme: AppTheme, file: TemplateFile) -> gpui::Div {
    div()
        .px_2()
        .pt_1()
        .text_size(theme.ui_text(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.colors.foreground.secondary)
        .child(file.name())
}

fn template_list(
    templates: &RepositoryTemplates,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let scroll = templates.scroll.clone();
    let rows = gpui::list(
        scroll.clone(),
        cx.processor(|this, index, window, cx| row(this, index, window, cx)),
    )
    .with_sizing_behavior(ListSizingBehavior::Infer)
    .w_full()
    .min_h(px(0.0));
    let gutter =
        components::Scrollbar::visible_gutter(&scroll, components::ScrollbarAxis::Vertical);
    div()
        .relative()
        .mb_2()
        .flex()
        .flex_col()
        .min_h(px(0.0))
        .when_some(templates.unfiltered_height, |list, height| list.h(height))
        .child(
            div()
                .id("repository_templates_list")
                .debug_selector(|| "repository_templates_list".into())
                // With nothing to check, Tab passes the list by.
                .track_focus(&templates.focus.clone().tab_stop(templates.cursor.is_some()))
                .on_key_down(cx.listener(PopoverHost::repository_templates_key))
                .flex()
                .flex_col()
                .min_h(px(0.0))
                .w_full()
                .pr(gutter)
                .child(rows),
        )
        .child(components::Scrollbar::new("repository_templates_scrollbar", scroll).render(theme))
}

/// The status line beside the button that opens the folder.
fn header(
    templates: &RepositoryTemplates,
    theme: AppTheme,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let status: SharedString = match &templates.listed {
        Loadable::NotLoaded | Loadable::Loading => "Reading the templates folder…".into(),
        Loadable::Error(error) => format!("The templates folder could not be read. {error}").into(),
        Loadable::Ready(listed) if listed.is_empty() => {
            "There are no templates yet. Put files such as Rust.gitignore or \
             Unity.gitattributes in the templates folder."
                .into()
        }
        Loadable::Ready(_) if templates.rows.is_empty() => "No template matches.".into(),
        Loadable::Ready(_) => "Choose what to add to this repository.".into(),
    };
    div()
        .px_2()
        .py_1()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .debug_selector(|| "repository_templates_status".into())
                .flex_1()
                .min_w_0()
                .text_size(theme.ui_text(14.0))
                .text_color(theme.colors.foreground.secondary)
                .child(status),
        )
        .child(
            components::Button::new("repository_templates_folder", "Open templates folder")
                .style(components::ButtonStyle::Outlined)
                .disabled_when(templates.folder.is_none(), "Its location is unknown.")
                .on_click(theme, cx, |this, _, _, cx| this.open_templates_folder(cx))
                .debug_selector(|| "repository_templates_folder".into()),
        )
}

pub(super) fn panel(this: &mut PopoverHost, cx: &mut gpui::Context<PopoverHost>) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let Some(templates) = this.repository_templates.as_deref() else {
        return div();
    };
    let mut dialog = ConfirmDialog::new("Add ignore or attributes template", DIALOG_540_WIDTH)
        .section(header(templates, theme, cx));
    if templates.listed().is_empty() {
        if let Some(folder) = &templates.folder {
            dialog = dialog.mono_value(theme, home_relative_display(folder));
        }
    } else {
        dialog = dialog
            .section(div().px_2().py_1().child(templates.filter.clone()))
            .section(template_list(templates, theme, cx))
            .note(
                theme,
                "A template goes at the end of the file, so its lines win where they \
                 disagree with the ones above it.",
            );
    }
    for file in TemplateFile::ALL {
        // Whatever is checked, so that checking a row moves nothing.
        let usable =
            |listed: &Listed| listed.template.file == file && listed.template.template.is_ok();
        let renderer = this.diff_renderer.read(cx);
        if templates.listed().iter().any(usable)
            && renderer.file_edits_are_unsaved_for(templates.repo_id, Path::new(file.name()))
        {
            dialog = dialog.section(unsaved_edits_warning(theme, file.name()));
        }
    }
    let label = match templates.chosen().count() {
        0 => "Add templates".to_owned(),
        1 => "Add 1 template".to_owned(),
        count => format!("Add {count} templates"),
    };
    let none_chosen = templates.chosen().next().is_none();
    dialog.render(
        theme,
        dialog_cancel_button(
            "repository_templates_cancel",
            "repository_templates_cancel_hint",
            theme,
            cx,
        ),
        components::Button::new("repository_templates_go", label)
            .style(components::ButtonStyle::Filled)
            .disabled_when(none_chosen, "Check the templates to add.")
            .separated_end_slot(hotkey_hint(theme, "repository_templates_go_hint", "Enter"))
            .on_click(theme, cx, |this, _, window, cx| {
                this.submit_repository_templates(window, cx);
            })
            .debug_selector(|| "repository_templates_go".into()),
        cx,
    )
}

#[cfg(test)]
mod tests;
