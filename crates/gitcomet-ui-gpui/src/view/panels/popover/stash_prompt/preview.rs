use super::super::{checkbox_mark, popover_detail};
use super::selection::{Patch, selectable_rows};
use super::{DiffArea, DiffRenderer, Draft, PopoverHost};
use crate::kit::interaction::{ControlActivation, ControlInteractionExt as _};
use crate::theme::AppTheme;
use crate::view::documents::buffers::DocumentOwner;
use crate::view::pane_store::PaneStore;
use crate::view::panes::diff::DiffRendererInit;
use crate::view::panes::diff::input::DiffPaneInput;
use crate::view::panes::diff::services::DiffServices;
use crate::view::{DiffContentMode, GitCometViewMode, TooltipHost, UiPreferences};
use gitcomet_core::diff::{AnnotatedDiffLine, annotate_unified};
use gitcomet_core::diff_engine::DiffEngine;
use gitcomet_core::domain::{DiffTarget, FileDiffText};
use gitcomet_core::services::CancellationToken;
use gitcomet_extension_api::{DiffPaneOptions, DiffPanePolicy};
use gitcomet_state::diff_session::DiffViewId;
use gitcomet_state::model::Loadable;
use gpui::{ClickEvent, Div, Entity, Stateful, WeakEntity, Window, div, prelude::*, px};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

enum Source {
    Selectable(Patch),
    Whole(Arc<FileDiffText>),
}

pub(super) struct Preview {
    pub patch: Option<Patch>,
    rows: Vec<AnnotatedDiffLine>,
    renderer: Entity<DiffRenderer>,
}

impl PopoverHost {
    pub(in crate::view) fn showing_stash_prompt(&self) -> bool {
        matches!(
            self.popover,
            Some(super::super::PopoverKind::StashPrompt(_))
        )
    }

    pub(in crate::view) fn stash_preview_renderer(&self) -> Option<&Entity<DiffRenderer>> {
        if self.picker_row_menu.is_some() {
            return None;
        }
        let draft = self.stash_prompt.as_ref()?.draft.ready()?;
        Some(&draft.preview.ready()?.renderer)
    }

    pub(in super::super) fn dismiss_stash_search(
        &self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.stash_preview_renderer().is_some_and(|renderer| {
            renderer.update(cx, |pane, cx| pane.dismiss_diff_search(window, cx))
        })
    }

    pub(super) fn open_stash_file(
        &mut self,
        path: PathBuf,
        area: DiffArea,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(state) = self.stash_prompt.as_mut() else {
            return;
        };
        if state.submitting {
            return;
        }
        let Loadable::Ready(draft) = &mut state.draft else {
            return;
        };
        let cached = draft.selection.patch(&path).cloned().or_else(|| {
            draft
                .active
                .as_ref()
                .filter(|(active, _)| *active == path)?;
            draft.preview.ready()?.patch.clone()
        });
        draft.clear_preview(cx);
        cx.notify();
        if draft
            .active
            .as_ref()
            .is_some_and(|(active, side)| *active == path && *side == area)
        {
            draft.active = None;
            return;
        }
        draft.active = Some((path.clone(), area));
        let file = draft.snapshot.files[&path].clone();
        draft.preview_cancel = CancellationToken::new().with_parent(state.cancellation.clone());
        let cancellation = draft.preview_cancel.clone();
        draft.preview = Loadable::Loading;
        let repo = self.store.repository(state.repo_id, state.lifetime);
        cx.spawn_in(window, async move |host, cx| {
            let token = cancellation.clone();
            let result = crate::ui_runtime::background_compute(move || {
                if let Some(patch) = cached {
                    return Ok(Source::Selectable(patch));
                }
                let repo = repo.ok_or_else(|| "Repository unavailable.".to_string())?;
                if !file.supports_lines() {
                    let target = DiffTarget::working_tree(path, area);
                    return repo
                        .diff_file_text(&target, None, &token)
                        .map_err(|error| error.to_string())?
                        .map(|file| Source::Whole(Arc::new(file)))
                        .ok_or_else(|| "No text preview available.".to_string());
                }
                Patch::load(repo.as_ref(), &path, &file, &token).map(Source::Selectable)
            })
            .await;
            let _ = host.update_in(cx, |host, window, cx| {
                if cancellation.is_cancelled() {
                    return;
                }
                let tooltip = host.tooltip_host.clone();
                let mut preferences = host
                    .root_view
                    .upgrade()
                    .map(|view| view.read(cx).ui_model.read(cx).preferences.clone())
                    .unwrap_or_default();
                let Some(state) = host.stash_prompt.as_mut() else {
                    return;
                };
                let Loadable::Ready(draft) = &mut state.draft else {
                    return;
                };
                preferences.diff.view_mode = draft.view_mode;
                draft.preview = match result {
                    Ok(source) => Loadable::Ready(Preview::new(
                        source,
                        area,
                        preferences,
                        tooltip,
                        window,
                        cx,
                    )),
                    Err(error) => Loadable::Error(format!(
                        "{error} Use the file checkbox to stash the entire file."
                    )),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn stash_patch_control(
        &self,
        source: usize,
        cx: &mut gpui::Context<Self>,
    ) -> Option<Stateful<Div>> {
        let draft = self.stash_prompt.as_ref()?.draft.ready()?;
        let (path, area) = draft.active.as_ref()?;
        let preview = draft.preview.ready()?;
        let rows = selectable_rows(&preview.rows, source)?;
        let mark = draft.selection.row_state(path, *area, rows);
        let renderer = preview.renderer.entity_id();
        Some(
            div()
                .id(("stash_patch", source))
                .debug_selector(move || format!("stash_patch_{source}"))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(checkbox_mark(mark, AppTheme::current(cx), cx))
                .on_activate(
                    false,
                    ControlActivation::Action,
                    cx.listener(move |host, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        let Some(draft) = host.editing_stash() else {
                            return;
                        };
                        let Some(preview) = draft
                            .preview
                            .ready()
                            .filter(|preview| preview.renderer.entity_id() == renderer)
                        else {
                            return;
                        };
                        let Some((path, area)) = draft.active.as_ref() else {
                            return;
                        };
                        let Some(patch) = preview.patch.as_ref() else {
                            return;
                        };
                        let Some(rows) = selectable_rows(&preview.rows, source) else {
                            return;
                        };
                        draft.selection.toggle_rows(path, patch, *area, rows);
                        draft.notify_preview(cx);
                        cx.notify();
                    }),
                ),
        )
    }
}

impl Preview {
    fn new(
        source: Source,
        area: DiffArea,
        mut preferences: UiPreferences,
        tooltip: WeakEntity<TooltipHost>,
        window: &mut Window,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> Self {
        let (input, patch, rows) = match source {
            Source::Selectable(patch) => {
                let diff = &patch
                    .diff
                    .area(area)
                    .expect("selected stash comparison")
                    .diff;
                let rows = annotate_unified(diff);
                let path = diff
                    .target
                    .file_path()
                    .expect("working tree path")
                    .to_owned();
                let input = DiffPaneInput::snapshot(path, Some(Arc::new(diff.clone())), None, 1);
                preferences.diff.content_mode = DiffContentMode::Collapsed;
                (input, Some(patch), rows)
            }
            Source::Whole(file) => {
                preferences.diff.content_mode = DiffContentMode::Full;
                let input = DiffPaneInput::snapshot(file.path.clone(), None, Some(file), 1);
                (input, None, Vec::new())
            }
        };
        preferences.diff.engine = DiffEngine::LineByLine;
        preferences.diff.whitespace_mode = Default::default();
        preferences.diff.case_mode = Default::default();
        preferences.diff.annotate_enabled = false;
        let services = DiffServices {
            store: PaneStore::read_only(),
            commands: Default::default(),
            documents: DocumentOwner::new(std::sync::Weak::new(), cx),
            tooltip,
        };
        let owner = cx.weak_entity();
        let renderer = cx.new(|cx| {
            let mut pane = DiffRenderer::new(
                input,
                &preferences,
                services,
                DiffRendererInit {
                    theme: AppTheme::current(cx),
                    view_mode: GitCometViewMode::Normal,
                    focused_mergetool_labels: None,
                    focused_mergetool_exit_code: None,
                },
                window,
                cx,
            );
            let mut policy = DiffPanePolicy::read_only();
            policy.engine_label = false;
            policy.line_numbers = preferences.diff.show_line_numbers;
            policy.search = true;
            policy.select_lines = true;
            pane.set_hosted_decor(
                DiffViewId::next().0,
                DiffPaneOptions {
                    policy,
                    ..Default::default()
                },
                Arc::default(),
                Arc::from([]),
                Arc::from([]),
            );
            if patch.is_some() {
                pane.hosted_decor.as_mut().unwrap().patch_control =
                    Some(Rc::new(move |source, app| {
                        owner
                            .update(app, |host, cx| host.stash_patch_control(source, cx))
                            .ok()
                            .flatten()
                    }));
            } else {
                pane.ensure_file_diff_cache(cx);
            }
            pane.diff_autoscroll_pending = false;
            pane
        });
        Self {
            patch,
            rows,
            renderer,
        }
    }
}

impl Draft {
    pub(super) fn clear_preview(&mut self, cx: &gpui::App) {
        self.preview_cancel.cancel();
        if let Some(preview) = self.preview.ready() {
            self.view_mode = preview.renderer.read(cx).diff_view;
        }
        self.preview = Loadable::NotLoaded;
    }

    pub(super) fn notify_preview(&self, cx: &mut gpui::Context<PopoverHost>) {
        for section in &self.sections {
            section.list.update(cx, |_, cx| cx.notify());
        }
        if let Some(preview) = self.preview.ready() {
            preview.renderer.update(cx, |_, cx| cx.notify());
        }
    }

    pub(super) fn preview_panel(
        &self,
        theme: AppTheme,
        narrow: bool,
        width: gpui::Pixels,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> Div {
        let panel = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .overflow_hidden()
            .border_color(theme.colors.stroke.default)
            .when(narrow, |panel| panel.border_t_1())
            .when(!narrow, |panel| panel.border_l_1());
        match &self.preview {
            Loadable::Ready(preview) => {
                preview
                    .renderer
                    .update(cx, |pane, _| pane.measured_content_width = Some(width));
                panel
                    .when(preview.patch.is_none(), |panel| {
                        panel.child(popover_detail(
                            theme,
                            "Use the file checkbox to stash this file as a whole.",
                        ))
                    })
                    .child(preview.renderer.clone())
            }
            Loadable::Error(error) => panel.child(popover_detail(theme, error.clone())),
            _ => panel.child(popover_detail(theme, "Loading changes…")),
        }
    }
}
