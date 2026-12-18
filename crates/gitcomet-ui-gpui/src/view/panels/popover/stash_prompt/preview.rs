use super::super::{checkbox_mark, popover_detail};
use super::selection::{Patch, selectable_rows};
use super::{
    CheckState, DiffArea, DiffEngineOverride, DiffPreferences, DiffRenderer, Draft, PopoverHost,
};
use crate::kit::interaction::{ControlActivation, ControlInteractionExt as _};
use crate::theme::AppTheme;
use crate::view::documents::buffers::DocumentOwner;
use crate::view::pane_store::PaneStore;
use crate::view::panes::diff::input::DiffPaneInput;
use crate::view::panes::diff::services::DiffServices;
use crate::view::panes::diff::{DiffRendererInit, PatchControlTarget};
use crate::view::{
    DiffContentMode, GitCometTooltipExt as _, GitCometViewMode, TooltipHost, UiPreferences,
};
use gitcomet_core::diff::{AnnotatedDiffLine, annotate_unified};
use gitcomet_core::diff_engine::DiffEngine;
use gitcomet_core::domain::{DiffLineKind, DiffTarget, FileDiffText, FileStatusKind};
use gitcomet_core::services::{CancellationToken, GitRepository};
use gitcomet_core::stash::StashFile;
use gitcomet_extension_api::{DiffPaneOptions, DiffPanePolicy};
use gitcomet_state::diff_session::{DiffViewId, load_snapshot_image};
use gitcomet_state::model::{DiffState, Loadable};
use gpui::{ClickEvent, Div, Entity, Stateful, WeakEntity, Window, div, prelude::*, px};
use rustc_hash::FxHashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

/// Only changed lines get controls. Index them once off the UI thread so
/// scrolling the entire file never scans the patch for each visible row.
#[derive(Default)]
struct PatchLines {
    old: FxHashMap<u32, usize>,
    new: FxHashMap<u32, usize>,
    hunk_by_first_edit: FxHashMap<usize, usize>,
}

impl PatchLines {
    fn index(rows: &[AnnotatedDiffLine]) -> Self {
        let mut lines = Self::default();
        let mut hunk = None;
        for (index, row) in rows.iter().enumerate() {
            match (row.kind, row.old_line, row.new_line) {
                (DiffLineKind::Hunk, _, _) => {
                    hunk = Some(index);
                    continue;
                }
                (DiffLineKind::Remove, Some(line), _) => lines.old.insert(line, index),
                (DiffLineKind::Add, _, Some(line)) => lines.new.insert(line, index),
                _ => continue,
            };
            if let Some(header) = hunk.take() {
                lines.hunk_by_first_edit.insert(index, header);
            }
        }
        lines
    }

    fn resolve(&self, target: PatchControlTarget) -> Option<(usize, Option<usize>)> {
        match target {
            PatchControlTarget::Hunk(index) => Some((index, None)),
            PatchControlTarget::Lines { old, new } => {
                let old = old.and_then(|line| self.old.get(&line).copied());
                let new = new.and_then(|line| self.new.get(&line).copied());
                // A structural inline row can represent both changed lines.
                match old {
                    Some(index) => Some((index, new)),
                    None => Some((new?, None)),
                }
            }
        }
    }

    fn controls(
        &self,
        owner: &WeakEntity<PopoverHost>,
        pane: &DiffRenderer,
        target: PatchControlTarget,
        app: &mut gpui::App,
    ) -> Option<Div> {
        let (source, paired) = self.resolve(target)?;
        // A hunk at the start of the file or after a fully revealed gap
        // has no separator. Offer its checkbox beside the first edit.
        let extra_hunk = self.hunk_by_first_edit.get(&source).copied().filter(|&ix| {
            pane.is_collapsed_diff_projection_active()
                && !pane.structural_diff_active()
                && !pane.has_collapsed_hunk_header(ix)
        });
        owner
            .update(app, |host, cx| {
                let theme = AppTheme::current(cx);
                let size = crate::ui_scale::UiScale::current(cx).px(22.);
                let mut lane = div().flex().items_center();
                let header = matches!(target, PatchControlTarget::Hunk(_));
                if header {
                    lane = lane
                        .bg(theme.colors.surface.canvas)
                        .block_mouse_except_scroll();
                } else {
                    lane = lane.justify_end();
                }
                if let Some(ix) = extra_hunk
                    && let Some(hunk) = host.stash_patch_control(ix, None, cx)
                {
                    lane = lane.child(
                        hunk.w(size)
                            .h_full()
                            .gitcomet_tooltip(theme, "Select hunk".into()),
                    );
                }
                let control = host
                    .stash_patch_control(source, paired, cx)?
                    .w(size)
                    .h_full();
                let control = if header {
                    control.gitcomet_tooltip(theme, "Select hunk".into())
                } else if extra_hunk.is_some() {
                    control.gitcomet_tooltip(theme, "Select line".into())
                } else {
                    control
                };
                Some(lane.child(control))
            })
            .ok()
            .flatten()
    }
}

struct Source {
    input: DiffPaneInput,
    patch: Option<Patch>,
    rows: Vec<AnnotatedDiffLine>,
    lines: PatchLines,
}

impl Source {
    fn load(
        repo: &dyn GitRepository,
        path: PathBuf,
        area: DiffArea,
        file: &StashFile,
        cached: Option<Patch>,
        token: &CancellationToken,
    ) -> Result<Self, String> {
        let target = DiffTarget::working_tree(path.clone(), area);
        let svg = crate::view::is_svg_path(&path);
        let mut state = DiffState {
            diff_target: Some(target.clone()),
            ..Default::default()
        };
        // Status and file mode alone cannot distinguish a tracked image from text.
        if (cached.is_none() || svg)
            && let Some(image) =
                load_snapshot_image(repo, &target, token).map_err(|error| error.to_string())?
        {
            if path.extension().is_none() {
                state.content_image_target = Some(target.clone());
            }
            state.diff_file_image = Loadable::Ready(Some(Arc::new(image)));
        }
        let mut patch = None;
        let mut rows = Vec::new();
        let mut lines = PatchLines::default();
        if state.diff_file_image.ready().is_none() || svg {
            patch = match cached {
                Some(patch) => Some(patch),
                None => Patch::load(repo, &path, file, token)?,
            };
            if let Some(patch) = &patch {
                let snapshot = patch.diff.area(area).expect("selected stash comparison");
                rows = annotate_unified(&snapshot.diff);
                state.diff = Loadable::Ready(Arc::new(snapshot.diff.clone()));
                let status = match area {
                    DiffArea::Staged => file.staged,
                    DiffArea::Unstaged => file.unstaged,
                };
                // Use the same snapshot for presentation and selection. A
                // missing side is distinct from an existing, empty file.
                state.diff_file = Loadable::Ready(Some(Arc::new(FileDiffText::new_shared(
                    path.clone(),
                    (status != Some(FileStatusKind::Added)).then(|| snapshot.old.clone()),
                    (status != Some(FileStatusKind::Deleted)).then(|| snapshot.new.clone()),
                ))));
                lines = PatchLines::index(&rows);
            } else {
                // A whole-file preview is still useful when Git cannot split the change.
                state.diff_file = Loadable::Ready(
                    repo.diff_file_text(&target, None, token)
                        .map_err(|error| error.to_string())?
                        .map(Arc::new),
                );
            }
        }
        state.one_sided_side = state.loaded_file_side();
        Ok(Self {
            input: DiffPaneInput::from_snapshot(repo.spec().workdir.join(path), state, 1),
            patch,
            rows,
            lines,
        })
    }
}

pub(super) struct Preview {
    pub patch: Option<Patch>,
    rows: Vec<AnnotatedDiffLine>,
    hunk_marks: FxHashMap<usize, CheckState>,
    renderer: Entity<DiffRenderer>,
}

/// At most one preview waits behind a running read. Repeated navigation
/// replaces that request before it can reach the store worker.
#[derive(Default)]
pub(super) struct PreviewQueue {
    running: Option<CancellationToken>,
    next: Option<PreviewRequest>,
}

struct PreviewRequest {
    path: PathBuf,
    area: DiffArea,
    cached: Option<Patch>,
}

impl PopoverHost {
    pub(super) fn stash_diff_preferences(&self, cx: &gpui::App) -> DiffPreferences {
        let mut diff = self
            .root_view
            .upgrade()
            .map(|view| view.read(cx).ui_model.read(cx).preferences.diff.clone())
            .unwrap_or_default();
        diff.view_mode = self
            .primary_diff_renderer
            .read(cx)
            .requested_diff_view_mode();
        // Start on Git's exact hunks with every selectable edit visible.
        diff.content_mode = DiffContentMode::Collapsed;
        diff.engine = DiffEngine::LineByLine;
        diff.whitespace_mode = Default::default();
        diff.case_mode = Default::default();
        diff.annotate_enabled = false;
        diff
    }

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

    pub(in super::super) fn open_stash_file(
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
        for section in &draft.sections {
            section.notify_rows(cx);
        }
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
        draft.preview_cancel = CancellationToken::new().with_parent(state.cancellation.clone());
        draft.preview = Loadable::Loading;
        draft.preview_queue.next = Some(PreviewRequest { path, area, cached });
        self.load_stash_preview(window, cx);
    }

    fn load_stash_preview(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let Some(state) = self.stash_prompt.as_mut() else {
            return;
        };
        let Loadable::Ready(draft) = &mut state.draft else {
            return;
        };
        if draft.preview_queue.running.is_some() {
            return;
        }
        let Some(PreviewRequest { path, area, cached }) = draft.preview_queue.next.take() else {
            return;
        };
        let file = draft.snapshot.files[&path].clone();
        let cancellation = draft.preview_cancel.clone();
        draft.preview_queue.running = Some(cancellation.clone());
        let request = self.store.repository_read(state.repo_id, state.lifetime);
        cx.spawn_in(window, async move |host, cx| {
            let result = request
                .run(cancellation.clone(), move |repo, token| {
                    let repo = repo.ok_or_else(|| "Repository unavailable.".to_string())?;
                    Source::load(repo, path, area, &file, cached, token)
                })
                .await;
            let _ = host.update_in(cx, |host, window, cx| {
                let Some(state) = host.stash_prompt.as_mut() else {
                    return;
                };
                let Loadable::Ready(draft) = &mut state.draft else {
                    return;
                };
                // Refresh replaces the prompt token, but the same draft's
                // queue still owns this read. Release its slot even when
                // cancelled. A reopened prompt owns a different queue.
                if !draft
                    .preview_queue
                    .running
                    .as_ref()
                    .is_some_and(|active| active.same_request(&cancellation))
                {
                    return;
                }
                draft.preview_queue.running = None;
                if cancellation.is_cancelled() {
                    host.load_stash_preview(window, cx);
                    return;
                }
                let Some(result) = result else { return };
                let tooltip = host.tooltip_host.clone();
                let mut preferences = host
                    .root_view
                    .upgrade()
                    .map(|view| view.read(cx).ui_model.read(cx).preferences.clone())
                    .unwrap_or_default();
                preferences.diff = draft.diff_preferences.clone();
                draft.preview = match result {
                    Ok(source) => Loadable::Ready(Preview::new(
                        source,
                        preferences,
                        draft.engine_override,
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
        &mut self,
        source: usize,
        paired: Option<usize>,
        cx: &mut gpui::Context<Self>,
    ) -> Option<Stateful<Div>> {
        let Loadable::Ready(draft) = &mut self.stash_prompt.as_mut()?.draft else {
            return None;
        };
        let (path, area) = draft.active.as_ref()?;
        let Loadable::Ready(preview) = &mut draft.preview else {
            return None;
        };
        // The visible header of a large hunk can cover thousands of offscreen
        // rows. Inspect them once per selection, not on every scroll step.
        let mark = if let Some(&mark) = preview.hunk_marks.get(&source) {
            mark
        } else {
            let rows = selectable_rows(&preview.rows, source, paired)?;
            let mark = draft.selection.row_state(path, *area, &rows);
            if preview.rows[source].kind == DiffLineKind::Hunk {
                preview.hunk_marks.insert(source, mark);
            }
            mark
        };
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
                        let Some(rows) = selectable_rows(&preview.rows, source, paired) else {
                            return;
                        };
                        draft.selection.toggle_rows(path, patch, *area, &rows);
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
        preferences: UiPreferences,
        engine_override: Option<DiffEngineOverride>,
        tooltip: WeakEntity<TooltipHost>,
        window: &mut Window,
        cx: &mut gpui::Context<PopoverHost>,
    ) -> Self {
        let Source {
            input,
            patch,
            rows,
            lines,
        } = source;
        let services = DiffServices {
            store: PaneStore::read_only(),
            commands: super::menus::diff_commands(cx.weak_entity()),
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
            pane.diff_engine_override = engine_override;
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
                pane.set_patch_control(Rc::new(move |pane, target, app| {
                    lines.controls(&owner, pane, target, app)
                }));
            }
            if pane.needs_file_diff_rows()
                && matches!(
                    pane.rendered_file_diff_loadable(),
                    Some(Loadable::Ready(Some(_)))
                )
            {
                pane.ensure_file_diff_cache(cx);
            }
            pane.diff_autoscroll_pending = false;
            pane
        });
        Self {
            patch,
            rows,
            hunk_marks: Default::default(),
            renderer,
        }
    }
}

impl Draft {
    pub(super) fn clear_preview(&mut self, cx: &gpui::App) {
        self.preview_cancel.cancel();
        self.preview_queue.next = None;
        if let Some(preview) = self.preview.ready() {
            let pane = preview.renderer.read(cx);
            self.engine_override = pane.diff_engine_override;
            let diff = &mut self.diff_preferences;
            diff.view_mode = pane.requested_diff_view_mode();
            diff.content_mode = pane.diff_content_mode;
            diff.whitespace_mode = pane.diff_comparison().whitespace;
            diff.case_mode = pane.diff_comparison().case;
            diff.reveal_whitespace_chars = pane.reveal_whitespace_chars;
            diff.word_wrap = pane.diff_word_wrap;
            diff.show_line_numbers = pane.diff_show_line_numbers;
        }
        self.preview = Loadable::NotLoaded;
    }

    pub(super) fn notify_preview(&mut self, cx: &mut gpui::Context<PopoverHost>) {
        for section in &mut self.sections {
            section.update_selection(&self.selection);
            section.notify_rows(cx);
        }
        if let Loadable::Ready(preview) = &mut self.preview {
            preview.hunk_marks.clear();
            preview.renderer.update(cx, |_, cx| cx.notify());
        }
    }

    pub(super) fn preview_panel(&self, theme: AppTheme, narrow: bool) -> Div {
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
            Loadable::Ready(preview) => panel
                .when(preview.patch.is_none(), |panel| {
                    panel.child(popover_detail(
                        theme,
                        "Use the file checkbox to stash this file as a whole.",
                    ))
                })
                .child(
                    div()
                        .flex_1()
                        .min_h(px(0.0))
                        .min_w(px(0.0))
                        .child(DiffRenderer::measured_view(preview.renderer.clone())),
                ),
            Loadable::Error(error) => panel.child(popover_detail(theme, error.clone())),
            _ => panel.child(popover_detail(theme, "Loading changes…")),
        }
    }
}
