use super::super::{checkbox_mark, popover_detail, popover_rule};
use super::selection::selectable_rows;
use super::{DiffArea, DiffRenderer, Draft, PopoverHost, components};
use crate::kit::interaction::{ControlActivation, ControlInteractionExt as _};
use crate::theme::AppTheme;
use crate::view::documents::buffers::DocumentOwner;
use crate::view::pane_store::PaneStore;
use crate::view::panes::diff::DiffRendererInit;
use crate::view::panes::diff::input::DiffPaneInput;
use crate::view::panes::diff::services::DiffServices;
use crate::view::{DiffContentMode, DiffViewMode, GitCometViewMode, TooltipHost, UiPreferences};
use gitcomet_core::diff::{AnnotatedDiffLine, annotate_unified};
use gitcomet_core::diff_engine::DiffEngine;
use gitcomet_core::services::CancellationToken;
use gitcomet_core::stash::{StashDiff, StashLines, StashSelection};
use gitcomet_extension_api::{DiffPaneOptions, DiffPanePolicy};
use gitcomet_state::diff_session::DiffViewId;
use gitcomet_state::model::Loadable;
use gpui::{ClickEvent, Div, Entity, Stateful, WeakEntity, Window, div, prelude::*, px};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

pub(super) struct Preview {
    diff: Arc<StashDiff>,
    all: StashLines,
    area: DiffArea,
    rows: Vec<AnnotatedDiffLine>,
    renderer: Entity<DiffRenderer>,
}

impl PopoverHost {
    pub(super) fn open_stash_file(
        &mut self,
        path: PathBuf,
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
        draft.preview_cancel.cancel();
        draft.preview = Loadable::NotLoaded;
        cx.notify();
        if draft.active.as_ref() == Some(&path) {
            draft.active = None;
            return;
        }
        draft.active = Some(path.clone());
        let file = draft.snapshot.files[&path].clone();
        if !file.supports_lines() {
            let explanation =
                if file.unstaged == Some(gitcomet_core::domain::FileStatusKind::Untracked) {
                    "Untracked files are stashed whole. Use the file checkbox to include this file."
                } else {
                    "Use the file checkbox to stash this change as a whole."
                };
            draft.preview = Loadable::Error(explanation.into());
            return;
        }
        let cached = match draft.selection.files.get(&path) {
            Some(StashSelection::Partial { diff, .. }) => Some(Arc::clone(diff)),
            _ => None,
        };
        draft.preview_cancel = CancellationToken::new().with_parent(state.cancellation.clone());
        let cancellation = draft.preview_cancel.clone();
        draft.preview = Loadable::Loading;
        let repo = self.store.repository(state.repo_id, state.lifetime);
        cx.spawn_in(window, async move |host, cx| {
            let token = cancellation.clone();
            let result = crate::ui_runtime::background_compute(move || {
                let diff = match cached {
                    Some(diff) => diff,
                    None => {
                        let repo = repo.ok_or_else(|| "Repository unavailable.".to_string())?;
                        Arc::new(
                            StashDiff::load(repo.as_ref(), &path, &file, &token)
                                .map_err(|error| error.to_string())?,
                        )
                    }
                };
                let lines = diff.all_lines().map_err(|error| error.to_string())?;
                Ok::<_, String>((diff, lines))
            })
            .await;
            let _ = host.update_in(cx, |host, window, cx| {
                if cancellation.is_cancelled() {
                    return;
                }
                let tooltip = host.tooltip_host.clone();
                let Some(state) = host.stash_prompt.as_mut() else {
                    return;
                };
                let Loadable::Ready(draft) = &mut state.draft else {
                    return;
                };
                draft.preview = match result {
                    Ok((diff, all)) => {
                        let area = if diff.unstaged.is_some() {
                            DiffArea::Unstaged
                        } else {
                            DiffArea::Staged
                        };
                        Loadable::Ready(Preview::new(diff, all, area, tooltip, window, cx))
                    }
                    Err(error) => Loadable::Error(format!(
                        "{error} Use the file checkbox to stash the entire file."
                    )),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn switch_stash_area(
        &mut self,
        area: DiffArea,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let tooltip = self.tooltip_host.clone();
        let Some(draft) = self.editing_stash() else {
            return;
        };
        let Loadable::Ready(preview) = &mut draft.preview else {
            return;
        };
        if preview.area == area || preview.diff.area(area).is_none() {
            return;
        }
        *preview = Preview::new(
            Arc::clone(&preview.diff),
            std::mem::take(&mut preview.all),
            area,
            tooltip,
            window,
            cx,
        );
        cx.notify();
    }

    fn stash_patch_control(
        &self,
        source: usize,
        cx: &mut gpui::Context<Self>,
    ) -> Option<Stateful<Div>> {
        let draft = self.stash_prompt.as_ref()?.draft.ready()?;
        let path = draft.active.as_ref()?;
        let preview = draft.preview.ready()?;
        let rows = selectable_rows(&preview.rows, source)?;
        let mark = draft.selection.row_state(path, preview.area, rows);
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
                        let Some(path) = draft.active.as_ref() else {
                            return;
                        };
                        let Some(rows) = selectable_rows(&preview.rows, source) else {
                            return;
                        };
                        draft.selection.toggle_rows(
                            path,
                            &preview.diff,
                            &preview.all,
                            preview.area,
                            rows,
                        );
                        draft.notify_preview(cx);
                        cx.notify();
                    }),
                ),
        )
    }
}

impl Preview {
    fn new(
        diff: Arc<StashDiff>,
        all: StashLines,
        area: DiffArea,
        tooltip: WeakEntity<TooltipHost>,
        window: &mut Window,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> Self {
        let patch = &diff.area(area).expect("selected stash comparison").diff;
        let rows = annotate_unified(patch);
        let path = patch
            .target
            .file_path()
            .expect("working tree path")
            .to_owned();
        let input = DiffPaneInput::snapshot(path, Some(Arc::new(patch.clone())), None, 1);
        let mut preferences = UiPreferences::default();
        preferences.diff.content_mode = DiffContentMode::Collapsed;
        preferences.diff.view_mode = DiffViewMode::Inline;
        preferences.diff.engine = DiffEngine::LineByLine;
        preferences.diff.word_wrap = true;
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
            pane.hosted_decor.as_mut().unwrap().patch_control =
                Some(Rc::new(move |source, app| {
                    owner
                        .update(app, |host, cx| host.stash_patch_control(source, cx))
                        .ok()
                        .flatten()
                }));
            pane.diff_autoscroll_pending = false;
            pane
        });
        Self {
            diff,
            all,
            area,
            rows,
            renderer,
        }
    }
}

impl Draft {
    pub(super) fn notify_preview(&self, cx: &mut gpui::Context<PopoverHost>) {
        self.list.update(cx, |_, cx| cx.notify());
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
                    .update(cx, |pane, _| pane.hosted_content_width = Some(width));
                let mut tabs = div().flex().items_center().gap_1().p_1();
                for (area, id, label) in [
                    (DiffArea::Staged, "stash_staged", "Staged"),
                    (DiffArea::Unstaged, "stash_unstaged", "Unstaged"),
                ] {
                    if preview.diff.area(area).is_none() {
                        continue;
                    }
                    let style = if area == preview.area {
                        components::ButtonStyle::Filled
                    } else {
                        components::ButtonStyle::Subtle
                    };
                    tabs = tabs.child(components::Button::new(id, label).style(style).on_click(
                        theme,
                        cx,
                        move |host, _, window, cx| host.switch_stash_area(area, window, cx),
                    ));
                }
                panel
                    .child(tabs)
                    .child(popover_rule(theme))
                    .child(preview.renderer.clone())
            }
            Loadable::Error(error) => panel.child(popover_detail(theme, error.clone())),
            _ => panel.child(popover_detail(theme, "Loading changes…")),
        }
    }
}
