use super::SettingsWindowView;
use crate::theme::AppTheme;
use crate::view::{GitCometTooltipExt, components, path_display, repository_names};
use gitcomet_state::model::RepositoryKey;
use gitcomet_state::session::{self, Workspace, WorkspaceId};
use gpui::prelude::*;
use gpui::{Context, Div, Entity, SharedString, Window, div, px};
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::{Path, PathBuf};

pub(super) struct Editor {
    workspace: WorkspaceId,
    key: PathBuf,
    input: Entity<components::TextInput>,
    reveal: bool,
    _subscription: gpui::Subscription,
}

struct Group<'a> {
    key: &'a Path,
    label: repository_names::TabGroupLabel<'a>,
    count: usize,
}

impl Group<'_> {
    fn detail(&self, index: usize, counts_ready: bool, theme: AppTheme) -> gpui::Stateful<Div> {
        let path = path_display::home_relative_display(self.label.path(self.key));
        div()
            .id("tab_group_path")
            .flex()
            .items_center()
            .gap_1()
            .text_size(theme.ui_text(12.))
            .line_height(theme.ui_text(16.))
            .text_color(theme.colors.foreground.secondary)
            .when(counts_ready, |row| {
                let count = match self.count {
                    0 => "Saved group ·".to_owned(),
                    1 => "1 tab ·".to_owned(),
                    n => format!("{n} tabs ·"),
                };
                row.child(
                    div()
                        .flex_none()
                        .debug_selector(|| {
                            format!("workspace_tab_group_{index}_count_{}", self.count)
                        })
                        .child(count),
                )
            })
            .child(
                div()
                    .debug_selector(move || format!("workspace_tab_group_{index}_path"))
                    .min_w(px(0.))
                    .truncate()
                    .text_ellipsis_start()
                    .child(path.clone()),
            )
            .gitcomet_tooltip(theme, path)
    }
}

fn groups<'a>(
    workspace: &'a Workspace,
    names: &'a repository_names::RepositoryNames,
    editing: Option<&'a Path>,
) -> (Vec<Group<'a>>, bool) {
    let mut groups = Vec::new();
    let mut positions = FxHashMap::default();
    let mut counts_ready = true;
    let paths = workspace.repositories.iter().collect::<FxHashSet<_>>();
    let mut attached = FxHashMap::<&Path, usize>::default();
    let checkouts =
        workspace.repositories.iter().filter_map(|path| {
            if names.target(path).is_none() && !names.unavailable(path) {
                counts_ready = false;
                return None;
            }
            let mut root = path;
            while let Some(parent) = names.superprojects(root).iter().find(|parent| {
                *parent != root && root.starts_with(parent) && paths.contains(parent)
            }) {
                root = parent;
            }
            let target = names.target(root)?;
            let RepositoryKey::CommonDir(key) = &target.key else {
                return None;
            };
            if root != path {
                *attached.entry(key.as_path()).or_default() += 1;
                return None;
            }
            Some((key.as_path(), Some(target)))
        });
    let saved = workspace
        .tab_group_names
        .keys()
        .map(PathBuf::as_path)
        .chain(editing)
        .map(|key| (key, None));
    for (key, target) in checkouts.chain(saved) {
        let index = *positions.entry(key).or_insert_with(|| {
            groups.push(Group {
                key,
                label: Default::default(),
                count: 0,
            });
            groups.len() - 1
        });
        if let Some(target) = target {
            let group = &mut groups[index];
            group.label.include(
                &target.workdir,
                target.custom_name.as_deref(),
                target.linked,
            );
            group.count += 1;
        }
    }
    groups.retain(|group| {
        group.count > 1
            || editing == Some(group.key)
            || workspace.tab_group_names.contains_key(group.key)
    });
    for group in &mut groups {
        group.count += attached.get(group.key).copied().unwrap_or_default();
    }
    (groups, counts_ready)
}

impl SettingsWindowView {
    pub(super) fn edit_group_name(
        &mut self,
        workspace: WorkspaceId,
        key: PathBuf,
        title: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = &mut self.tab_group_editor
            && editor.workspace == workspace
            && editor.key == key
        {
            editor.reveal = true;
            window.focus(&editor.input.read(cx).focus_handle(), cx);
            cx.notify();
            return;
        }
        let Some(name) = crate::workspaces::with_workspace(cx, workspace, |ws| {
            ws.tab_group_names.get(&key).cloned().unwrap_or_default()
        }) else {
            return;
        };
        let input = cx.new(|cx| {
            let mut input = components::TextInput::new(
                components::TextInputOptions {
                    placeholder: if name.is_empty() {
                        title
                    } else {
                        "Automatic name".into()
                    },
                    ..Default::default()
                },
                cx,
            );
            input.set_submit_on_enter(true);
            input.set_text(name, cx);
            input.select_all_text(window, cx);
            input
        });
        window.focus(&input.read(cx).focus_handle(), cx);
        let subscription = cx.observe(&input, |this, input, cx| {
            let (enter, escape) = input.update(cx, |input, _| {
                (input.take_enter_pressed(), input.take_escape_pressed())
            });
            if enter {
                return this.save_group_name(cx);
            }
            if escape {
                this.tab_group_editor = None;
            }
            cx.notify();
        });
        self.tab_group_editor = Some(Editor {
            workspace,
            key,
            input,
            reveal: true,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn reveal_group_editor(&mut self, row: gpui::Bounds<gpui::Pixels>, window: &mut Window) {
        let Some(editor) = &mut self.tab_group_editor else {
            return;
        };
        if !std::mem::take(&mut editor.reveal) {
            return;
        }
        let viewport = self.settings_window_scroll.bounds();
        if row.top() < viewport.top() || row.bottom() > viewport.bottom() {
            let mut offset = self.settings_window_scroll.offset();
            offset.y += viewport.center().y - row.center().y;
            self.settings_window_scroll.set_offset(offset);
            window.request_animation_frame();
        }
    }

    fn save_group_name(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = self.tab_group_editor.take() {
            let name = editor.input.read(cx).text().to_owned();
            Self::set_group_name(editor.workspace, &editor.key, &name, cx);
        }
    }

    fn set_group_name(id: WorkspaceId, key: &Path, name: &str, cx: &mut Context<Self>) {
        if crate::workspaces::set_tab_group_name(cx, id, key, name) {
            crate::app::notify_workspace_changed_from_view(cx, id);
        }
        cx.notify();
    }

    pub(super) fn tab_group_list(
        &self,
        workspace: &Workspace,
        theme: AppTheme,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let names = repository_names::RepositoryNames::snapshot(cx);
        let editing = self
            .tab_group_editor
            .as_ref()
            .map(|editor| editor.key.as_path());
        let (groups, counts_ready) = groups(workspace, &names, editing);
        if groups.is_empty() {
            return None;
        }
        let mut list = self.detail_container("workspace_tab_group_list", theme);
        for (index, group) in groups.into_iter().enumerate() {
            let key = group.key;
            let name = workspace.tab_group_names.get(key).map(String::as_str);
            let automatic = group.label.automatic_name(key);
            let mut row = div()
                .id(SharedString::from(format!(
                    "workspace_tab_group_{}",
                    session::path_storage_key(key)
                )))
                .debug_selector(move || format!("workspace_tab_group_{index}"))
                .w_full()
                .min_w(px(0.))
                .flex_none()
                .min_h(components::SettingsOptionLayout::TwoLines.height(self.row_scale(theme)))
                .px_2()
                .py_1()
                .flex()
                .gap_2()
                .items_center();
            let info = div().min_w(px(0.)).flex_1().flex().flex_col().gap_0p5();
            let detail = group.detail(index, counts_ready, theme);
            if let Some(editor) = self
                .tab_group_editor
                .as_ref()
                .filter(|editor| editor.key == key)
            {
                let view = cx.weak_entity();
                row = row
                    .child(gitcomet_ui_kit::paint_hook::on_prepaint(
                        move |bounds, window, cx| {
                            let _ = view.update(cx, |this, _| {
                                this.reveal_group_editor(bounds, window);
                            });
                        },
                    ))
                    .child(info.child(editor.input.clone()).child(detail))
                    .child(
                        components::Button::new("workspace_tab_group_cancel", "Cancel").on_click(
                            theme,
                            cx,
                            |this, _, _, cx| {
                                this.tab_group_editor = None;
                                cx.notify();
                            },
                        ),
                    )
                    .child(
                        components::Button::new("workspace_tab_group_save", "Save")
                            .style(components::ButtonStyle::Filled)
                            .disabled_when(
                                editor.input.read(cx).text().trim() == name.unwrap_or_default(),
                                "The group name has not changed.",
                            )
                            .on_click(theme, cx, |this, _, _, cx| this.save_group_name(cx)),
                    );
            } else {
                let id = workspace.id;
                let label = name
                    .map(SharedString::new)
                    .unwrap_or_else(|| automatic.clone());
                let title = div()
                    .truncate()
                    .text_size(theme.ui_text(14.))
                    .line_height(theme.ui_text(20.))
                    .child(label);
                row = row.child(info.child(title).child(detail));
                if name.is_some() {
                    let reset_key = key.to_owned();
                    row = row.child(
                        components::Button::new(
                            format!("workspace_tab_group_reset_{index}"),
                            "Reset",
                        )
                        .on_click(theme, cx, move |_, _, _, cx| {
                            Self::set_group_name(id, &reset_key, "", cx)
                        })
                        .gitcomet_tooltip(theme, "Use the repository name".into()),
                    );
                }
                let key = key.to_owned();
                row = row.child(
                    components::Button::new(
                        format!("workspace_tab_group_rename_{index}"),
                        "Rename",
                    )
                    .style(components::ButtonStyle::Outlined)
                    .on_click(theme, cx, move |this, _, window, cx| {
                        this.edit_group_name(id, key.clone(), automatic.clone(), window, cx)
                    }),
                );
            }
            list = list.child(row);
        }
        Some(
            div()
                .w_full()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap_2()
                .child(self.subsection_heading("workspace_tab_groups", "Tab groups", theme))
                .child(list)
                .child(
                    div()
                        .px_2()
                        .text_size(theme.ui_text(13.))
                        .text_color(theme.colors.foreground.secondary)
                        .child("Tab group names apply only to this workspace."),
                ),
        )
    }
}
