use super::diff_view_helpers::stream_panel_title;
use super::*;
use crate::kit::interaction as controls;
use crate::view::components::{ControlInteractionExt, InteractionState, InteractionStyle};
use crate::view::panes::diff::diff_search::DiffSearchOptions;
use crate::view::panes::diff::services::{DiffCommand, DiffPreference};
use crate::view::panes::diff::{DiffBody, DiskSurface, EngineNotice, FileList};
use gpui::Focusable;

/// The search input's line height; it grows to three lines as newlines are
/// typed, then scrolls, while the bar's controls stay on the first row.
const DIFF_SEARCH_LINE_HEIGHT_PX: f32 = 18.0;
const DIFF_SEARCH_MAX_LINES: f32 = 3.0;

fn diff_body_frame(flowing: bool) -> gpui::Div {
    let frame = div().w_full().min_h(px(0.0));
    if flowing {
        frame.flex_none()
    } else {
        frame.h_full().flex_1()
    }
}

struct DiffSearchOverlayLayer {
    child: AnyElement,
}

impl IntoElement for DiffSearchOverlayLayer {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for DiffSearchOverlayLayer {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let _ = self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        // Diff text rows paint in their own layers, so layer the search UI as a unit.
        window.paint_layer(bounds, |window| self.child.paint(window, cx));
    }
}

impl Focusable for DiffRenderer {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.diff_panel_focus_handle.clone()
    }
}

/// The keys a stream section leaves to the pane around it: the file keys,
/// the change keys and the scroll keys `handle_diff_shortcut` matches below,
/// and the chords that act on the viewed file or the whole stream.
fn is_stream_pane_key(keystroke: &gpui::Keystroke) -> bool {
    let key = keystroke.key.as_str();
    let mods = keystroke.modifiers;
    let alt_only = mods.alt && !mods.control && !mods.platform;
    // Stage, unstage and discard (Ctrl/Cmd+S, Ctrl/Cmd+U) and the editor
    // (Alt+E, Ctrl/Cmd+E) belong to the file the pane's bar acts on. A section running
    // them on its own session would select the next file into it, or open
    // an editor in a section that unloads as it scrolls away.
    let pane_chord = !mods.shift
        && !mods.function
        && match key {
            "s" | "e" => ((mods.control || mods.platform) && !mods.alt) || alt_only,
            "u" => (mods.control || mods.platform) && !mods.alt,
            "i" | "b" => alt_only,
            "escape" => !mods.alt && !mods.control && !mods.platform,
            _ => false,
        };
    pane_chord
        || matches!(
            key,
            "f1" | "f2"
                | "f3"
                | "f4"
                | "f7"
                | "up"
                | "down"
                | "pageup"
                | "pagedown"
                | "home"
                | "end"
                // Staging a file: the pane stages the viewed one, and the
                // stream closes the gap. A section's own flow would
                // retarget itself.
                | "space"
        )
}

impl DiffRenderer {
    /// A thin vertical drag handle at the annotation column's right edge that
    /// resizes the column. Positioned absolutely; the caller's container must
    /// be `relative()`.
    pub(in crate::view) fn annotate_resize_handle(
        &self,
        ui_scale_percent: u32,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::AnyElement {
        let annot_w = self.annotate_column_width_px(ui_scale_percent);
        let per_unit = f32::from(crate::ui_scale::design_px_from_percent(
            1.0,
            ui_scale_percent,
        ))
        .max(0.01);
        let handle_w = px(7.0);
        let group = gpui::SharedString::from(format!(
            "annotate_resize_{}",
            cx.entity().entity_id().as_u64()
        ));
        div()
            .id("annotate_resize_handle")
            .debug_selector(|| "annotate_resize_handle".to_string())
            .group(group.clone())
            .block_mouse_except_scroll()
            .absolute()
            .left((annot_w - handle_w / 2.0).max(px(0.0)))
            .top(px(0.0))
            .h_full()
            .w(handle_w)
            .cursor(CursorStyle::ResizeLeftRight)
            .child(components::resize_grip(
                theme,
                ui_scale_percent,
                group,
                components::ResizeGripAxis::Vertical,
                self.annotate_resize.is_some(),
                None,
            ))
            .on_resize_drag(AnnotateResizeHandle::Divider)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _w, cx| {
                    cx.stop_propagation();
                    crate::press_gesture::claim_press(cx);
                    crate::text_selection_owner::preserve(cx);
                    this.annotate_resize = Some(AnnotateResizeState {
                        start_x: e.position.x,
                        start_width: f32::from(annot_w) / per_unit,
                    });
                }),
            )
            .on_drag_move(cx.listener(
                move |this, e: &gpui::DragMoveEvent<AnnotateResizeHandle>, _w, cx| {
                    let Some(state) = this.annotate_resize else {
                        return;
                    };
                    if *e.drag(cx) != AnnotateResizeHandle::Divider {
                        return;
                    }
                    let dx_design = f32::from(e.event.position.x - state.start_x) / per_unit;
                    let (min, max) = this.annotate_column_limits(ui_scale_percent);
                    this.annotate_column_width = (state.start_width + dx_design).clamp(min, max);
                    this.invalidate_diff_wrap_visible_cache();
                    cx.notify();
                },
            ))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.annotate_resize = None;
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.annotate_resize = None;
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// Stages the shown working-tree file, or unstages it, and opens the next
    /// file of its section: Space, and the bottom bar's Stage button. A
    /// multi-file status selection wins over the shown file, and conflict
    /// markers ask first. `false` when the shown diff is not a working-tree
    /// file, or the file is open read-only.
    pub(in crate::view) fn toggle_stage_shown_file(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.is_inline_submodule_diff_active() {
            return false;
        }
        let Some(repo_id) = self.active_repo_id() else {
            return false;
        };
        let Some(repo) = self.active_repo() else {
            return false;
        };
        let diff_state = self.bound_diff_state(repo);
        if diff_state.content_preview {
            return false;
        }
        let target_revision = diff_state.diff_target_rev;
        let Some(diff_target) = self.file_action_target(cx).cloned() else {
            return false;
        };
        let DiffTarget::WorkingTree { path, area, .. } = &diff_target else {
            return false;
        };
        let path = path.clone();
        let area = *area;
        let selected = self.status_selection_for_shortcut(repo_id, area, &path, cx);
        let multi = selected.is_some();
        let consumes_selection =
            multi || self.status_single_selection_for_shortcut(repo_id, area, &path, cx);
        let paths = selected.unwrap_or_else(|| vec![path.clone()]);
        let finish = move |this: &mut Self,
                           paths: Vec<std::path::PathBuf>,
                           check: crate::view::conflict_markers::MarkerCheck,
                           window: &mut Window,
                           cx: &mut gpui::Context<Self>| {
            let Some(repo) = this.active_repo() else {
                return;
            };
            if this.file_action_target(cx) != Some(&diff_target)
                || this.bound_diff_state(repo).diff_target_rev != target_revision
            {
                return;
            }
            let status_ready =
                !this.shows_linked_worktree() && repo.status_entries_for_area(area).is_some();
            let next_path = if status_ready && !multi {
                let tracking = this.active_change_tracking_view(cx);
                let order = this.active_status_section_order(repo_id, tracking, cx);
                status_nav::status_navigation_context_for_repo(
                    repo,
                    &diff_target,
                    tracking,
                    order.as_deref(),
                )
                .and_then(|navigation| navigation.next_or_prev_path())
            } else {
                None
            };
            let clear_selection = consumes_selection
                && if multi {
                    this.status_selection_for_shortcut(repo_id, area, &path, cx)
                        .as_ref()
                        == Some(&paths)
                } else {
                    this.status_single_selection_for_shortcut(repo_id, area, &path, cx)
                };
            let guard = match check {
                crate::view::conflict_markers::MarkerCheck::Clear(guard) => guard,
                crate::view::conflict_markers::MarkerCheck::Marked(unresolved) => {
                    let anchor = crate::view::conflict_markers::centered_dialog_anchor(window);
                    this.open_popover_at(
                        PopoverKind::StageConflictMarkersConfirm {
                            repo_id,
                            paths,
                            unresolved,
                            clear_selection,
                        },
                        anchor,
                        window,
                        cx,
                    );
                    cx.notify();
                    return;
                }
            };
            if clear_selection {
                this.clear_status_selection_for_shortcut(repo_id, cx);
            }
            let selection = if multi {
                gitcomet_state::msg::StageSelection::Paths(paths.into())
            } else {
                gitcomet_state::msg::StageSelection::Path(path)
            };
            crate::view::status_actions::toggle_checked_stage(
                &this.store,
                repo_id,
                area,
                selection,
                guard,
            );
            // In the stream the next file takes the staged one's place.
            if !multi && status_ready && this.stream_body().is_none() {
                if let Some(next_path) = next_path {
                    this.store.dispatch(Msg::SelectDiff {
                        repo_id,
                        target: DiffTarget::working_tree(next_path, area),
                    });
                } else {
                    this.clear_diff_selection_or_exit(repo_id, cx);
                }
            }
            this.rebuild_diff_cache(cx);
        };
        if area == DiffArea::Unstaged {
            crate::view::conflict_markers::check(
                self,
                repo_id,
                paths,
                crate::view::conflict_markers::StageIntent::Diff {
                    target_revision,
                    multi,
                    consumes_selection,
                },
                window,
                cx,
                finish,
            );
        } else {
            finish(
                self,
                paths,
                crate::view::conflict_markers::MarkerCheck::Clear(None),
                window,
                cx,
            );
        }
        true
    }

    pub(crate) fn handle_diff_shortcut(
        &mut self,
        keystroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let key = keystroke.key.as_str();
        let mods = keystroke.modifiers;

        // The pane around the stream steps files and changes for its sections.
        if self.is_stream_section() && is_stream_pane_key(keystroke) {
            return false;
        }
        let review_keys_focused = self.review_keys_focused(window, cx);

        let mut handled = false;

        let buffer_focused = self
            .file_editor_input
            .read(cx)
            .focus_handle()
            .is_focused(window);
        // While the editor is open, Ctrl/Cmd+S is its Save wherever focus is,
        // and returns to the originating view. Outside the editor it stages.
        if (buffer_focused || self.is_file_editor_active())
            && (mods.control || mods.platform)
            && !mods.alt
            && !mods.shift
            && !mods.function
            && key == "s"
        {
            self.save_file_editor_buffer_and_exit(window, cx);
            return true;
        }

        // While the editable buffer has focus every other keystroke belongs to it.
        if buffer_focused {
            if key == "escape" && !mods.control && !mods.alt && !mods.platform && !mods.function {
                self.toggle_file_editor(window, cx);
                return true;
            }
            // Deliberately *not* Alt+E: on macOS Option+E is the acute-accent
            // dead key, and swallowing it here would stop the buffer composing
            // `é`. Escape above is the way out from inside the editor; Alt+E
            // only enters it, from a view where nothing is being typed.
            return false;
        }

        // An extension's view in the diff owns the keys typed in it.
        if self.hosted_view_focused(window, cx) {
            return false;
        }

        // When the editable resolved-output pane is focused the user is typing
        // free text: every text-producing keystroke (space, a/b/c/d, etc.)
        // belongs to that editor, not to the diff/conflict shortcut table.
        // Letting them through here staged the conflict file on the first space
        // typed (StagePath → the file leaves Conflicted → the resolver closes
        // mid-edit). Three deliberate carve-outs:
        //   * Ctrl+1/2/3 pick aliases are chords with no text-input collision,
        //     so they stay live while editing (kdiff3 parity).
        //   * Shift+F2/F3 (previous/next unresolved conflict) likewise: an
        //     F-key produces no text and the editor binds only the unmodified
        //     `f2`/`f3`, so the chord is free here — and jumping to the next
        //     open conflict is exactly what you want *while* editing the
        //     merged result, which is why it is not left outside.
        //   * GitComet's Ctrl+Home/End resolver bindings are intentionally NOT
        //     handled here, so the editor keeps them for cursor movement.
        if self
            .conflict_resolver_input
            .read(cx)
            .focus_handle()
            .is_focused(window)
        {
            if self.is_conflict_resolver_active()
                && (mods.control || mods.platform)
                && !mods.alt
                && !mods.function
                && let Some(choice) = conflict_resolver::conflict_ctrl_pick_choice_for_key(
                    key,
                    self.conflict_resolver.view_mode,
                )
            {
                if mods.shift {
                    self.conflict_resolver_choose_everywhere(choice, cx);
                    return true;
                }
                if self.conflict_resolver_has_active_pick_target() {
                    self.conflict_resolver_pick_active_conflict(choice, cx);
                    return true;
                }
            }
            if self.is_conflict_resolver_active()
                && matches!(key, "f2" | "f3")
                && mods.shift
                && !mods.control
                && !mods.alt
                && !mods.platform
                && !mods.function
                && !self.conflict_resolver.nav_targets.is_empty()
            {
                if key == "f2" {
                    self.conflict_jump_prev_unresolved(cx);
                } else {
                    self.conflict_jump_next_unresolved(cx);
                }
                return true;
            }
            return false;
        }

        // kdiff3 manual diff help: Escape abandons pending alignment marks
        // before reaching the resolver's other escape behaviors, so a
        // mis-marked line does not cost the user their selection or view.
        if key == "escape"
            && !mods.control
            && !mods.alt
            && !mods.platform
            && !mods.function
            && self.conflict_resolver_clear_alignment_marks(cx)
        {
            return true;
        }

        if key == "escape" && !mods.control && !mods.alt && !mods.platform && !mods.function {
            if self.dismiss_diff_search(window, cx) {
                return true;
            }
            if self.is_inline_submodule_diff_active()
                && let Some(repo_id) = self.active_repo_id()
            {
                self.store
                    .dispatch(Msg::CloseInlineSubmoduleDiff { repo_id });
                handled = true;
            }
            if !handled {
                handled = self.escape_from_diff(window, cx);
            }
        }

        if !handled && mods.secondary() && mods.number_of_modifiers() == 1 && key == "f" {
            handled = self.open_search_for_active_view(window, cx);
        }

        // Shift+F2/F3 step between *unresolved* conflicts — the resolved ones
        // are skipped, which is what separates this from plain F2/F3.
        //
        // It sits ahead of the diff-search block below deliberately: this is a
        // distinct chord, so letting it become "previous/next search match"
        // whenever the search box happens to be open would be surprising. The
        // resolver guard keeps that scoped — outside the conflict resolver
        // Shift+F2/F3 falls through and means exactly what it always did.
        if !handled
            && matches!(key, "f2" | "f3")
            && mods.shift
            && !mods.control
            && !mods.alt
            && !mods.platform
            && !mods.function
            && self.is_conflict_resolver_active()
            && !self.conflict_resolver.nav_targets.is_empty()
        {
            if key == "f2" {
                self.conflict_jump_prev_unresolved(cx);
            } else {
                self.conflict_jump_next_unresolved(cx);
            }
            handled = true;
        }

        if !handled
            && self.diff_search_active
            && matches!(key, "f2" | "f3")
            && !mods.control
            && !mods.alt
            && !mods.platform
            && !mods.function
        {
            if key == "f2" {
                self.diff_search_prev_match();
            } else {
                self.diff_search_next_match();
            }
            handled = true;
        }

        // Stage leaves the bar while editing or viewing a file read-only, and
        // its key goes with it.
        if !handled
            && key == "space"
            && !mods.control
            && !mods.alt
            && !mods.platform
            && !mods.function
            && !self.is_file_editor_active()
            && !self
                .diff_raw_input
                .read(cx)
                .focus_handle()
                .is_focused(window)
            && !self
                .diff_search_input
                .read(cx)
                .focus_handle()
                .is_focused(window)
        {
            handled = self.toggle_stage_shown_file(window, cx);
        }

        if !handled
            && (key == "f1" || key == "f4")
            && !mods.control
            && !mods.alt
            && !mods.platform
            && !mods.function
            && let Some(repo_id) = self.active_repo_id()
        {
            let direction = if key == "f1" { -1 } else { 1 };
            handled = self.try_select_adjacent_diff_file(repo_id, direction, window, cx);
        }

        if !handled
            && review_keys_focused
            && mods.alt
            && mods.number_of_modifiers() == 1
            && matches!(key, "up" | "down")
        {
            handled = self.review_adjacent_file(if key == "up" { -1 } else { 1 }, window, cx);
        }

        if !handled && review_keys_focused && !mods.modified() && matches!(key, "up" | "down") {
            handled = self.review_adjacent_change(key == "up", window, cx);
        }

        if !handled
            && review_keys_focused
            && !mods.modified()
            && !self.is_conflict_resolver_active()
        {
            handled = self.review_scroll_key(key, cx);
        }

        if !handled
            && !self.is_inline_submodule_diff_active()
            && (mods.control || mods.platform)
            && !mods.alt
            && !mods.function
            && !self
                .diff_raw_input
                .read(cx)
                .focus_handle()
                .is_focused(window)
            && !self
                .diff_search_input
                .read(cx)
                .focus_handle()
                .is_focused(window)
            && let Some(repo_id) = self.active_repo_id()
            && let Some(repo) = self.active_repo()
            && !self.bound_diff_state(repo).content_preview
            && let Some(diff_target) = self.file_action_target(cx).cloned()
            && let DiffTarget::WorkingTree { path, area, .. } = &diff_target
        {
            let path = path.clone();
            let area = *area;
            match key {
                "s" if area == DiffArea::Unstaged && !mods.shift => {
                    handled = self.toggle_stage_shown_file(window, cx);
                }
                "u" if area == DiffArea::Staged && !mods.shift => {
                    handled = self.toggle_stage_shown_file(window, cx);
                }
                // Ctrl/Cmd+U discards in an unstaged diff (unstage, above, is
                // the staged diff's); Ctrl/Cmd+D no longer does, D being next to S.
                "u" if area == DiffArea::Unstaged && !mods.shift => {
                    let anchor = crate::view::conflict_markers::centered_dialog_anchor(window);
                    self.open_popover_at(
                        PopoverKind::DiscardChangesConfirm {
                            repo_id,
                            area,
                            path: Some(path),
                        },
                        anchor,
                        window,
                        cx,
                    );
                    handled = true;
                }
                "e" if !mods.shift && self.external_editor_available() => {
                    let full_path = repo.spec.workdir.join(&path);
                    if self.hosted_decor.is_none() {
                        self.commands
                            .defer(DiffCommand::OpenExternal(full_path), cx);
                    }
                    handled = true;
                }
                "c" if mods.shift => {
                    crate::clipboard::copy_text(
                        window.window_handle().window_id(),
                        path.display().to_string(),
                        crate::clipboard::CopySource::FilePathShortcut,
                        "Relative path",
                        cx,
                    );
                    handled = true;
                }
                _ => {}
            }
        }

        if !handled
            && !self.is_inline_submodule_diff_active()
            && (mods.control || mods.platform)
            && !mods.alt
            && !mods.function
            && !self
                .diff_raw_input
                .read(cx)
                .focus_handle()
                .is_focused(window)
            && !self
                .diff_search_input
                .read(cx)
                .focus_handle()
                .is_focused(window)
            && let Some(repo_id) = self.active_repo_id()
            && let Some(repo) = self.active_repo()
            && let Some(diff_target) = self.file_action_target(cx).cloned()
        {
            let path = match &diff_target {
                DiffTarget::WorkingTree { path, .. } | DiffTarget::Commit { path, .. } => {
                    Some(path.clone())
                }
                DiffTarget::CommitRange { path, .. } => path.clone(),
            };
            if let Some(path) = path {
                match key {
                    "h" if !mods.shift => {
                        self.commands.defer(
                            DiffCommand::OpenFileHistory {
                                repo: repo_id,
                                path: path.clone(),
                            },
                            cx,
                        );
                        handled = true;
                    }

                    "e" if !mods.shift && self.external_editor_available() => {
                        let full_path = repo.spec.workdir.join(&path);
                        if self.hosted_decor.is_none() {
                            self.commands
                                .defer(DiffCommand::OpenExternal(full_path), cx);
                        }
                        handled = true;
                    }
                    _ => {}
                }
            }
        }

        // Ahead of the file-preview early return below, which would otherwise
        // swallow it: the toggle has to work from the content view as well as
        // from a diff. Behind the focused-editor carve-out above, so it never
        // competes with what the buffer is composing.
        // Not while a text field owns the keyboard: on macOS Option+E is the
        // acute-accent dead key, and the search and raw-diff inputs compose with
        // it exactly as the buffer does. The Ctrl/Cmd branch below excludes the
        // same two inputs for the same reason.
        let text_input_focused = self
            .diff_search_input
            .read(cx)
            .focus_handle()
            .is_focused(window)
            || self
                .diff_raw_input
                .read(cx)
                .focus_handle()
                .is_focused(window);
        if mods.alt
            && !mods.control
            && !mods.platform
            && !mods.function
            && !mods.shift
            && key == "e"
            && !text_input_focused
            && !self.is_conflict_resolver_active()
            && !self.is_markdown_preview_active()
            && self.editable_path_for_current_target(cx).is_some()
        {
            self.toggle_file_editor(window, cx);
            return true;
        }

        let copy_target_is_focused = self
            .diff_raw_input
            .read(cx)
            .focus_handle()
            .is_focused(window);
        let is_file_preview = self.is_file_preview_active();
        let conflict_resolver_active = self.is_conflict_resolver_active();
        let markdown_preview_active = self.is_markdown_preview_active();
        let conflict_preview_active = self.is_conflict_rendered_preview_active();

        if mods.alt && !mods.control && !mods.platform && !mods.function {
            if matches!(key, "i" | "s" | "b")
                && let Some(stream) = self.stream_body().cloned()
            {
                return stream.update(cx, |stream, cx| stream.file_shortcut(key, cx));
            }
            match key {
                "i" | "s" if !conflict_resolver_active => {
                    let conflict = self.active_conflict_target().is_some();
                    if conflict || (!is_file_preview && !self.one_sided_layout()) {
                        let mode = if conflict || key == "s" {
                            DiffViewMode::Split
                        } else {
                            DiffViewMode::Inline
                        };
                        self.choose_diff_layout(mode, cx);
                        handled = true;
                    }
                }
                "w" if !is_file_preview && !markdown_preview_active && !conflict_preview_active => {
                    self.toggle_reveal_whitespace_chars(cx);
                    handled = true;
                }
                "b" if !markdown_preview_active && !conflict_preview_active => {
                    let next = !self.annotate_enabled;
                    if !self.store.policy.allow_annotate || self.displays_converted_payload() {
                        return false;
                    }
                    self.set_annotate_enabled(next, cx);
                    handled = true;
                    if self.hosted_decor.is_none() {
                        self.commands
                            .defer(DiffCommand::Preference(DiffPreference::Annotate(next)), cx);
                    }
                }
                _ => {}
            }
        }

        if is_file_preview {
            if !handled
                && !copy_target_is_focused
                && (mods.control || mods.platform)
                && !mods.alt
                && !mods.function
                && !mods.shift
                && key == "c"
                && self.diff_text_has_selection()
            {
                self.copy_selected_diff_text_to_clipboard(window.window_handle().window_id(), cx);
                handled = true;
            }

            if !handled
                && !copy_target_is_focused
                && (mods.control || mods.platform)
                && !mods.alt
                && !mods.function
                && !mods.shift
                && key == "a"
            {
                self.select_all_diff_text(window, cx);
                handled = true;
            }

            return handled;
        }

        if !handled
            && matches!(key, "f2" | "f3" | "f7")
            && !mods.control
            && !mods.alt
            && !mods.platform
            && !mods.function
        {
            match key {
                "f2" => {
                    let _ = self.navigate_prev_search_match_or_diff_change(cx);
                }
                "f3" => {
                    let _ = self.navigate_next_search_match_or_diff_change(cx);
                }
                "f7" if mods.shift => {
                    let _ = self.navigate_prev_diff_change(cx);
                }
                "f7" => {
                    let _ = self.navigate_next_diff_change(cx);
                }
                _ => {}
            }
            self.focus_diff_after_navigation(window, cx);
            handled = true;
        }

        // The diff editor menu shows S and U beside its line entries; the
        // bare letters stage, unstage or discard the selected lines with the
        // menu closed as well. Only while the diff itself holds focus, as it
        // does after a click, a drag or the menu: plain letters also arrive
        // through the window-wide fallback and bubble up from the panel's
        // text fields, and neither may discard lines selected here.
        if !handled
            && !conflict_resolver_active
            && let Some(action) = self.diff_line_action_for_key(keystroke)
            && self.diff_panel_focus_handle.is_focused(window)
        {
            handled = self.apply_diff_line_action(action, cx);
        }

        if !handled
            && conflict_resolver_active
            && !mods.control
            && !mods.alt
            && !mods.platform
            && !mods.function
            && !copy_target_is_focused
            && !self
                .conflict_resolver_input
                .read(cx)
                .focus_handle()
                .is_focused(window)
            // Single-letter picks must not swallow characters typed into the
            // search box (e.g. "d" would otherwise pick Both).
            && !self
                .diff_search_input
                .read(cx)
                .focus_handle()
                .is_focused(window)
            && self.conflict_resolver_has_active_pick_target()
        {
            if let Some(choice) = conflict_resolver::conflict_quick_pick_choice_for_key(
                key,
                self.conflict_resolver.view_mode,
            ) {
                self.conflict_resolver_pick_active_conflict(choice, cx);
                handled = true;
            } else if key == "u" {
                // U un-resolves the active conflict (pick or auto-solve).
                self.conflict_resolver_unresolve_active_conflict(cx);
                handled = true;
            }
        }

        // KDiff3-compatible Ctrl+Shift+1/2/3: choose A/B/C on every delta,
        // including blocks that were selected automatically and have no
        // conflict markers.
        if !handled
            && conflict_resolver_active
            && (mods.control || mods.platform)
            && mods.shift
            && !mods.alt
            && !mods.function
            && let Some(choice) = conflict_resolver::conflict_ctrl_pick_choice_for_key(
                key,
                self.conflict_resolver.view_mode,
            )
        {
            self.conflict_resolver_choose_everywhere(choice, cx);
            handled = true;
        }

        // Kdiff3-compatible Ctrl+1/2/3 pick aliases. When the output
        // editor is focused these are handled by the carve-out at the top of this
        // fn; this block covers the case where focus is elsewhere.
        if !handled
            && conflict_resolver_active
            && (mods.control || mods.platform)
            && !mods.alt
            && !mods.function
            && !mods.shift
            && self.conflict_resolver_has_active_pick_target()
            && let Some(choice) = conflict_resolver::conflict_ctrl_pick_choice_for_key(
                key,
                self.conflict_resolver.view_mode,
            )
        {
            self.conflict_resolver_pick_active_conflict(choice, cx);
            handled = true;
        }

        // kdiff3 manual diff help: Ctrl+Y pins the lines marked in the source
        // columns onto one another; Ctrl+Shift+Y drops every pin and returns
        // the file to its automatic alignment.
        if !handled
            && conflict_resolver_active
            && (mods.control || mods.platform)
            && !mods.alt
            && !mods.function
            && key == "y"
        {
            handled = if mods.shift {
                self.conflict_resolver_clear_manual_alignments(cx)
            } else {
                self.conflict_resolver_align_manually(cx)
            };
        }

        // GitComet resolver navigation: Ctrl+Home/End jump to the first/last
        // delta. (Previous/next *unresolved* conflict is Shift+F2/F3, handled
        // above — Ctrl+PgUp/PgDn belongs to the repository tabs.)
        if !handled
            && conflict_resolver_active
            && (mods.control || mods.platform)
            && !mods.alt
            && !mods.function
            && !mods.shift
            && !self.conflict_resolver.nav_targets.is_empty()
        {
            match key {
                "home" => {
                    self.conflict_jump_first(cx);
                    handled = true;
                }
                "end" => {
                    self.conflict_jump_last(cx);
                    handled = true;
                }
                _ => {}
            }
        }

        if !handled
            && !copy_target_is_focused
            && (mods.control || mods.platform)
            && !mods.alt
            && !mods.function
            && !mods.shift
            && key == "c"
            && self.diff_text_has_selection()
        {
            self.copy_selected_diff_text_to_clipboard(window.window_handle().window_id(), cx);
            handled = true;
        }

        if !handled
            && !copy_target_is_focused
            && (mods.control || mods.platform)
            && !mods.alt
            && !mods.function
            && !mods.shift
            && key == "a"
        {
            self.select_all_diff_text(window, cx);
            handled = true;
        }

        handled
    }

    fn toggle_reveal_whitespace_chars(&mut self, cx: &mut gpui::Context<Self>) {
        self.set_diff_reveal_whitespace_chars_and_persist(!self.reveal_whitespace_chars, cx);
    }

    fn activate_diff_search(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if crate::view::diff_target_rendered_preview_kind(self.rendered_diff_target())
            == Some(RenderedPreviewKind::Diagram)
        {
            self.rendered_preview_modes
                .set(RenderedPreviewKind::Diagram, RenderedPreviewMode::Source);
        }
        // Search used to drop every rendered preview back to Source here so there
        // was plain text to scan. It scans the rendered markdown rows instead,
        // so opening the search box no longer changes what you are looking at —
        // except over a rendered *picture*, which has no text at all and would
        // otherwise leave search with nothing to find.
        if self.is_conflict_rendered_preview_active()
            && !self.is_conflict_rendered_markdown_preview_active()
        {
            self.conflict_resolver.resolver_preview_mode = ConflictResolverPreviewMode::Text;
        }
        let was_search_active = self.diff_search_active;
        self.diff_search_active = true;
        self.clear_diff_text_query_overlay_cache();
        self.worktree_preview_segments_cache_path = None;
        self.worktree_preview_segments_cache.clear();
        self.clear_conflict_diff_query_overlay_caches();
        self.diff_search_cancel_pending_query_recompute();
        if was_search_active {
            self.diff_search_recompute_matches();
        } else {
            self.diff_search_recompute_matches_and_scroll_to_first();
        }
        let focus = self.diff_search_input.read(cx).focus_handle();
        window.focus(&focus, cx);
        self.diff_search_input
            .update(cx, |input, cx| input.select_all_text(window, cx));
    }

    fn deactivate_diff_search(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.diff_search_cancel_pending_query_recompute();
        self.diff_search_active = false;
        self.diff_search_document = None;
        self.diff_search_query = SharedString::default();
        self.diff_search_regex_error = None;
        self.diff_search_matches.clear();
        self.diff_search_match_ix = None;
        self.diff_search_input
            .update(cx, |input, cx| input.set_text("", cx));
        self.diff_search_scroll.set_offset(point(px(0.0), px(0.0)));
        self.clear_diff_text_query_overlay_cache();
        self.clear_worktree_preview_segments_cache();
        self.clear_conflict_diff_query_overlay_caches();
        self.markdown_interaction.reveal.clear();
        // Hand the buffer back, caret still on the match. The panel focus handle
        // every other view returns to would drop the user out of the text.
        if self.is_file_editor_active() {
            self.file_editor_search_clear();
            let focus = self.file_editor_input.read(cx).focus_handle();
            window.focus(&focus, cx);
            return;
        }
        window.focus(&self.diff_panel_focus_handle, cx);
    }

    fn focus_diff_search_input(&self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let focus = self.diff_search_input.read(cx).focus_handle();
        window.focus(&focus, cx);
    }

    fn refresh_diff_search_after_option_change(&mut self, cx: &mut gpui::Context<Self>) {
        let query = self.diff_search_query.clone();
        self.invalidate_diff_text_query_overlay_cache(query.as_ref(), self.diff_search_options);
        self.clear_worktree_preview_segments_cache();
        self.clear_conflict_diff_query_overlay_caches();
        self.diff_search_cancel_pending_query_recompute();
        self.diff_search_schedule_query_recompute(self.diff_search_query.clone(), cx);
    }

    fn set_diff_search_options(
        &mut self,
        next: DiffSearchOptions,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.diff_search_options != next {
            self.diff_search_options = next;
            self.refresh_diff_search_after_option_change(cx);
        }
        self.focus_diff_search_input(window, cx);
        cx.notify();
    }

    /// The search bar's match label: "Type to search", "Invalid regex",
    /// "No matches" or "{current}/{total}".
    fn diff_search_status(&self) -> components::QuickSearchStatus {
        use components::QuickSearchStatus;
        let total = self.diff_search_matches.len();
        if self.diff_search_query.is_empty() {
            QuickSearchStatus::Empty
        } else if self.diff_search_regex_error.is_some() {
            QuickSearchStatus::InvalidRegex
        } else if total == 0 {
            QuickSearchStatus::NoMatches
        } else {
            let current = self.diff_search_match_ix.unwrap_or(0).min(total - 1);
            QuickSearchStatus::Position {
                current: Some(current),
                total,
                complete: true,
            }
        }
    }

    fn insert_diff_search_line_break(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.diff_search_input.update(cx, |input, cx| {
            input.replace_selection_utf8("\n", cx);
        });
        self.focus_diff_search_input(window, cx);
        cx.notify();
    }

    pub(in crate::view) fn restore_diff_panel_focus_after_toolbar_action(
        &self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let focus = self.diff_panel_focus_handle.clone();
        window.focus(&focus, cx);
        cx.focus_self(window);
        let focus = self.diff_panel_focus_handle.clone();
        window.on_next_frame(move |window, cx| {
            window.focus(&focus, cx);
        });
    }

    fn show_diff_close_button(&self, window: &Window) -> bool {
        // Closing the native external window already clears this diff.
        // An embedded diff still needs a way to close just the panel.
        self.store.policy.close_button
            && !(self.effective_placement() == DiffPlacement::ExternalWindow
                && crate::linux_gui_env::LinuxGuiEnvironment::has_native_title_bar(window))
    }

    /// Opens the menu that places the diff; its icon shows the placement.
    fn diff_placement_button(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Option<impl IntoElement> {
        if self.hosted_decor.is_some()
            || self.store.binding.is_some()
            || self.view_mode != GitCometViewMode::Normal
        {
            return None;
        }
        let placement = self.placement;
        let scale = crate::ui_scale::UiScale::current(cx);
        let invoker: SharedString = "diff_placement".into();
        let menu_open = self.active_context_menu_invoker.as_ref() == Some(&invoker);
        Some(
            components::Button::new("diff_placement", "")
                .start_slot(
                    svg_icon(
                        placement.icon(),
                        theme.colors.foreground.secondary,
                        scale.px(14.0),
                    )
                    .debug_selector(move || format!("diff_placement_{}", placement.key())),
                )
                .style(components::ButtonStyle::Transparent)
                .open(menu_open)
                .selected_bg(theme.colors.interaction.pressed_background)
                .on_click(theme, cx, move |this, e, window, cx| {
                    this.open_popover_at(
                        PopoverKind::DiffMenu(DiffMenu::Placement).invoked_by(invoker.clone()),
                        e.position(),
                        window,
                        cx,
                    );
                })
                .debug_selector(|| "diff_placement".to_string())
                .gitcomet_tooltip(theme, format!("Diff panel: {}", placement.label()).into()),
        )
    }

    /// The "Blame" toggle button, shared by the diff toolbar and the file
    /// content view so annotations can be toggled in either.
    pub(in crate::view) const CONVERTED_BLAME_REASON: &str =
        "Blame needs the original lines stored by Git. This view shows converted content.";

    pub(in crate::view) fn blame_button(
        &self,
        id: impl Into<SharedString>,
        theme: AppTheme,
        selected_bg: gpui::Rgba,
    ) -> components::Button {
        use gitcomet_state::model::Loadable;
        // Reflect blame load status on the toggle so a failed or slow blame is not
        // a silently blank annotation column: the column is only drawn from `blame`
        // Ready, so when it is Loading/Error this control is the user-facing
        // feedback. Toggling off then on retries (see request_blame_for_current_target).
        let blame_status = self
            .annotate_enabled
            .then(|| {
                self.active_repo()
                    .map(|repo| &self.bound_diff_state(repo).blame)
            })
            .flatten();
        // Blame annotates stored lines. Like the Edit toggle beside it, the
        // control says so itself instead of leaving an empty column.
        let unavailable = self.displays_converted_payload();
        let mut shortcuts: Vec<SharedString> = Vec::new();
        let (tooltip, errored): (SharedString, bool) = match blame_status {
            _ if unavailable => (Self::CONVERTED_BLAME_REASON.into(), false),
            Some(Loadable::Loading) => ("Loading blame…".into(), false),
            Some(Loadable::Error(message)) => (
                format!("Blame failed: {message}\nToggle off and on to retry").into(),
                true,
            ),
            _ => {
                shortcuts.push(crate::kit::components::alt_shortcut("B").into());
                ("Toggle blame annotations".into(), false)
            }
        };
        let selected_bg = if errored {
            with_alpha(
                theme.colors.status.danger.foreground,
                if theme.is_dark { 0.30 } else { 0.20 },
            )
        } else {
            selected_bg
        };
        components::Button::new(id, "Blame")
            .borderless()
            .style(components::ButtonStyle::Subtle)
            .disabled_when(unavailable, tooltip.clone())
            .tooltip_keyed(tooltip, shortcuts)
            .selected(self.annotate_enabled && !unavailable)
            .selected_bg(selected_bg)
    }

    fn diff_annotate_toggle_button(
        &self,
        theme: AppTheme,
        selected_bg: gpui::Rgba,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        self.blame_button("diff_annotate", theme, selected_bg)
            .on_click(theme, cx, |this, _e, window, cx| {
                let next = !this.annotate_enabled;
                if !this.store.policy.allow_annotate {
                    return;
                }
                this.set_annotate_enabled(next, cx);
                cx.notify();
                this.restore_diff_panel_focus_after_toolbar_action(window, cx);
                if this.hosted_decor.is_none() {
                    this.commands
                        .defer(DiffCommand::Preference(DiffPreference::Annotate(next)), cx);
                }
                cx.notify();
            })
            .debug_selector(|| "diff_annotate".to_string())
    }

    fn file_edit_disabled_reason(&self, cx: &gpui::App) -> Option<&'static str> {
        if self.editable_path_for_current_target(cx).is_some() {
            return None;
        }
        if let Some(reason) = self.inline_diff_read_only_reason() {
            return Some(reason);
        }
        if self.active_repo().is_some_and(RepoState::is_bare) {
            return Some(gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE);
        }
        let target = self.rendered_diff_target();
        if target
            .and_then(DiffTarget::file_path)
            .is_some_and(|path| self.preview_is_picture(path))
        {
            return Some("This editor only supports text files.");
        }
        if matches!(target, Some(DiffTarget::CommitRange { .. })) {
            return Some("Open a working-tree file to edit it outside this comparison.");
        }
        if matches!(target, Some(DiffTarget::WorkingTree { .. }))
            && self.one_sided_change_side() == Some(gitcomet_core::domain::DiffPreviewTextSide::Old)
        {
            return Some("This side shows a deleted file.");
        }
        Some("This view has no working-tree file to edit.")
    }

    /// The "Edit" toggle, shared by the diff toolbar and the file content view.
    ///
    /// Turning it on always goes through `OpenFileEditor`, which re-targets the
    /// working tree — so pressing Edit on a commit's diff or content opens the
    /// workspace copy of that file, which is the only copy that can be written.
    fn file_edit_toggle_button(
        &self,
        theme: AppTheme,
        selected_bg: gpui::Rgba,
        editing: bool,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let dirty = editing && self.file_editor_is_dirty();
        let button = components::Button::new("diff_edit", if dirty { "Edit •" } else { "Edit" })
            .borderless()
            .style(components::ButtonStyle::Subtle)
            .disabled_reason(self.file_edit_disabled_reason(cx));
        let button = if dirty {
            button.tooltip(format!(
                "Unsaved changes — {} saves",
                crate::kit::components::secondary_shortcut("S")
            ))
        } else {
            button.tooltip_keyed(
                "Edit the working-tree file",
                vec![crate::kit::components::alt_shortcut("E").into()],
            )
        };
        button
            .selected(editing)
            .selected_bg(selected_bg)
            .on_click(theme, cx, move |this, _e, window, cx| {
                this.toggle_file_editor(window, cx);
            })
            .debug_selector(|| "diff_edit".to_string())
    }

    /// The header's Diff mode menu: Full or Collapsed, and the stream's toggle.
    fn diff_content_mode_menu(
        &self,
        scale: ui_scale::UiScale,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::AnyElement {
        let theme = self.theme;
        let width = self.main_pane_content_width();
        let label = self.diff_content_mode.label();
        let diff_mode_invoker: SharedString = "diff_content_mode_header".into();
        let diff_mode_active = self
            .active_context_menu_invoker
            .as_ref()
            .is_some_and(|id| id == &diff_mode_invoker);
        div()
            .id("diff_content_mode_header")
            .debug_selector(|| "diff_content_mode_header".to_string())
            .min_w(scale.px(24.))
            .overflow_hidden()
            .flex()
            .items_center()
            .gap_1()
            .px_1()
            .h(components::control_height(scale))
            .rounded(px(theme.radii.row))
            .tab_index(0)
            .control_interaction(
                InteractionStyle::header(theme),
                InteractionState::default().open(diff_mode_active),
            )
            .when(width >= scale.px(265.), |button| {
                let text = if self.stream_body().is_some() && width >= scale.px(600.) {
                    format!("Default · {label}")
                } else {
                    label.to_owned()
                };
                button.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(theme.ui_text(14.0))
                        .child(text),
                )
            })
            .child(svg_icon(
                "icons/chevron_down.svg",
                theme.colors.foreground.secondary,
                scale.px(12.0),
            ))
            .gitcomet_tooltip(theme, format!("Diff content: {label}").into())
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(move |this, e: &ClickEvent, window, cx| {
                    this.open_popover_at(
                        PopoverKind::DiffMenu(DiffMenu::ContentMode)
                            .invoked_by(diff_mode_invoker.clone()),
                        e.position(),
                        window,
                        cx,
                    );
                }),
            )
            .into_any_element()
    }

    fn choose_diff_layout(&mut self, mode: DiffViewMode, cx: &mut gpui::Context<Self>) {
        self.set_diff_view_mode(mode, cx);
        if self.hosted_decor.is_none() {
            self.commands
                .defer(DiffCommand::Preference(DiffPreference::Layout(mode)), cx);
        }
    }

    fn preview_has_diff_controls(&self) -> bool {
        let surface = self.diff_surface();
        surface.file_preview
            && !surface.file_editor
            && self.hosted_decor.is_none()
            && !self
                .active_repo()
                .is_some_and(|repo| self.bound_diff_state(repo).content_preview)
    }

    /// Enter or leave the editor for the file on screen.
    pub(in crate::view) fn toggle_file_editor(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.active_repo().is_some_and(RepoState::is_bare) {
            self.commands.send(
                DiffCommand::Toast(
                    components::ToastKind::Warning,
                    gitcomet_core::domain::WORKING_TREE_REQUIRED_MESSAGE.into(),
                ),
                cx,
            );
            return;
        }
        let Some(repo_id) = self.active_repo_id() else {
            return;
        };
        if self.is_file_editor_active() {
            // With auto-save on, leaving is a save; one that cannot be written
            // keeps the editor open instead of hiding the edits in the stash.
            if self.auto_save_file_edits
                && self.file_editor_dirty()
                && !self.file_editor_loading()
                && !self.file_disk_notice_awaits_editor()
                && !self.save_file_editor_buffer(cx)
            {
                cx.notify();
                return;
            }
            // Whatever is unsaved is either written or kept, never dropped.
            self.flush_file_editor_buffer(cx);
            self.store.dispatch(Msg::ExitDiffEditMode { repo_id });
            self.restore_diff_panel_focus_after_toolbar_action(window, cx);
            cx.notify();
            return;
        }
        let Some(path) = self.editable_path_for_current_target(cx) else {
            return;
        };
        self.store.dispatch(Msg::OpenFileEditor {
            repo_id,
            path: path.to_path_buf(),
        });
        // The buffer is seeded a frame later, so focus has to wait for it.
        let input = self.file_editor_input.clone();
        window.on_next_frame(move |window, cx| {
            let handle = input.read(cx).focus_handle().clone();
            window.focus(&handle, cx);
            input.update(cx, |_, cx| cx.notify());
        });
        cx.notify();
    }

    /// Throw the buffer away and restore the view that opened the editor.
    ///
    /// The Cancel action abandons only the unsaved buffer. Deliberately not
    /// routed through `toggle_file_editor`, whose exit path flushes the buffer
    /// and would stash the very edits this is dropping.
    pub(in crate::view) fn discard_file_editor_buffer_and_exit(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // Discarding blanks the buffer, and with it the place it was at.
        let leaving = self.editor_place();
        self.discard_file_editor_buffer(cx);
        let Some(repo_id) = self.active_repo_id() else {
            return;
        };
        self.file_scroll.leaving_editor = leaving;
        self.store.dispatch(Msg::ExitDiffEditMode { repo_id });
        self.restore_diff_panel_focus_after_toolbar_action(window, cx);
        cx.notify();
    }

    /// Save the editable buffer and restore the view that opened it.
    pub(in crate::view) fn save_file_editor_buffer_and_exit(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // The action-bar button is disabled in these states, but the keyboard
        // shortcut can still arrive. A no-op save must not unexpectedly act as
        // an editor-close shortcut.
        if self.file_editor_save_disabled_reason().is_some() {
            return;
        }
        // Nothing was written (the text cannot be encoded): stay with the edits.
        if !self.save_file_editor_buffer(cx) {
            cx.notify();
            return;
        }
        let Some(repo_id) = self.active_repo_id() else {
            return;
        };
        self.store.dispatch(Msg::ExitDiffEditMode { repo_id });
        self.restore_diff_panel_focus_after_toolbar_action(window, cx);
        cx.notify();
    }

    /// The "File changed on disk" strip, when the notice names the surface on
    /// screen. Sits between the toolbar and the body; the body itself is left
    /// exactly as it was, which is the point.
    fn render_file_disk_notice(
        &self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let notice = self.file_disk_notice_for_screen()?;
        let name = notice
            .abs_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "this file".to_string());
        // Read live, not at notice time: the user may have typed since.
        let discards_edits = notice.surface == DiskSurface::Editor && self.file_editor_dirty();
        let actor = if notice.by_git_operation {
            "A git operation"
        } else {
            "Another program"
        };
        let verb = if notice.deleted {
            "deleted"
        } else {
            "modified"
        };

        let reload_button = components::Button::new("file_disk_notice_reload", "Reload")
            .style(if discards_edits {
                components::ButtonStyle::Danger
            } else {
                components::ButtonStyle::Filled
            })
            .on_click(theme, cx, |this, _e, _window, cx| {
                this.reload_file_from_disk_notice(cx);
            })
            .debug_selector(|| "file_disk_notice_reload".to_string());
        let dismiss_button = components::Button::new(
            "file_disk_notice_dismiss",
            if discards_edits {
                "Keep my edits"
            } else {
                "Dismiss"
            },
        )
        .style(components::ButtonStyle::Outlined)
        .on_click(theme, cx, |this, _e, _window, cx| {
            this.dismiss_file_disk_notice(cx);
        })
        .debug_selector(|| "file_disk_notice_dismiss".to_string());

        Some(
            div()
                .id("file_disk_notice")
                .debug_selector(|| "file_disk_notice".to_string())
                .mx_2()
                .mt_1()
                .px_2()
                .py_1()
                // One row: message left, buttons right. The buttons drop below
                // only once the pane is too narrow for both.
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_x_3()
                .gap_y_1()
                .bg(theme.colors.notice.background)
                .border_1()
                .border_color(theme.colors.notice.border)
                .rounded(px(theme.radii.panel))
                .text_size(theme.ui_text(13.0))
                .child(
                    div()
                        .debug_selector(|| "file_disk_notice_text".to_string())
                        .flex_1()
                        .min_w(crate::ui_scale::design_px(200.0, cx))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_x_2()
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(theme.colors.notice.foreground)
                                .child("File changed on disk"),
                        )
                        .child(
                            div()
                                .text_color(theme.colors.notice.secondary)
                                .child(format!("{actor} {verb} {name}.")),
                        )
                        .when(discards_edits, |d| {
                            d.child(
                                div()
                                    .text_color(theme.colors.notice.secondary)
                                    .child("Reloading discards your unsaved edits."),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(reload_button)
                        .child(dismiss_button),
                )
                .into_any_element(),
        )
    }

    /// Whether Cmd/Ctrl-F opens the diff search: a diff is shown and this
    /// window's policy allows searching it.
    fn diff_search_available(&self) -> bool {
        // The stream is searched with or without a selected file.
        self.has_open_diff() && self.store.policy.search
    }

    pub(in crate::view) fn open_search_for_active_view(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !self.diff_search_available() {
            return false;
        }
        self.activate_diff_search(window, cx);
        true
    }

    /// The header's search icon: open the search as Cmd/Ctrl-F does, or close
    /// it as its ✕ does.
    fn toggle_diff_search(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if self.diff_search_active {
            self.close_diff_search(window, cx);
        } else {
            self.open_search_for_active_view(window, cx);
        }
    }

    fn close_diff_search(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.deactivate_diff_search(window, cx);
        cx.notify();
    }

    pub(in crate::view) fn dismiss_diff_search(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !self.diff_search_active {
            return false;
        }
        if !self.diff_search_bar.dismiss_menu() {
            self.deactivate_diff_search(window, cx);
        }
        cx.notify();
        true
    }

    fn render_diff_search_overlay(
        &mut self,
        theme: AppTheme,
        ui_scale_percent: u32,
        header_height: Pixels,
        stream_search: Option<components::QuickSearchStatus>,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        if !self.diff_search_active {
            return None;
        }

        let ui_scale =
            ui_scale::UiScale::from_percent(ui_scale_percent).with_appearance(theme.metrics);
        // Pad the first line onto the centre of the bar's control row.
        let line_height = ui_scale.px(DIFF_SEARCH_LINE_HEIGHT_PX);
        let pad_y =
            ((components::quick_search_row_height(ui_scale) - line_height) / 2.0).max(px(0.0));
        // An explicit height: the multi-line input fills its parent, so an
        // auto height would take the bar's row instead of the text's lines.
        let lines = self.diff_search_input.read(cx).text().matches('\n').count() + 1;
        let search_input_height =
            line_height * (lines as f32).min(DIFF_SEARCH_MAX_LINES) + pad_y * 2.0;

        let panel = components::QuickSearchBar::<Self>::new(
            "diff_search",
            &self.diff_search_bar,
            stream_search.unwrap_or_else(|| self.diff_search_status()),
        )
        .wide_label(stream_search.is_some())
        .floating()
        .input(
            div()
                .id("diff_search_input_scroll")
                .relative()
                .w_full()
                .min_w(px(0.0))
                .h(search_input_height)
                .py(pad_y)
                .pr(components::Scrollbar::visible_gutter(
                    self.diff_search_scroll.clone(),
                    components::ScrollbarAxis::Vertical,
                ))
                .overflow_y_scroll()
                .track_scroll(&self.diff_search_scroll)
                .child(self.diff_search_input.clone()),
        )
        // Only a query past the visible lines scrolls.
        .input(div().when(lines as f32 > DIFF_SEARCH_MAX_LINES, |slot| {
            slot.child(
                components::Scrollbar::new(
                    "diff_search_scrollbar",
                    self.diff_search_scroll.clone(),
                )
                .render(theme),
            )
        }))
        .newline(|this, window, cx| this.insert_diff_search_line_break(window, cx))
        .options(
            components::search_toggles(self.diff_search_options),
            |this, next, window, cx| {
                this.set_diff_search_options(components::search_options(next), window, cx);
            },
        )
        .navigation(
            // The stream's matches are its sections', not this renderer's.
            match self.stream_body() {
                Some(stream) => stream.read(cx).search_can_step(),
                None => !self.diff_search_matches.is_empty(),
            },
            |this, window, cx| {
                this.diff_search_prev_match();
                this.focus_diff_search_input(window, cx);
                cx.notify();
            },
            |this, window, cx| {
                this.diff_search_next_match();
                this.focus_diff_search_input(window, cx);
                cx.notify();
            },
        )
        .on_close(|this, window, cx| this.close_diff_search(window, cx))
        .render(theme, ui_scale, cx)
        .with_animation(
            "diff_search_overlay_mount",
            Animation::new(Duration::from_millis(120)).with_easing(gpui::quadratic),
            |panel, delta| {
                let slide_y = (1.0 - delta) * -8.0;
                panel.opacity(delta).relative().top(px(slide_y))
            },
        );

        let overlay_panel = div()
            .id("diff_search_overlay_panel")
            .debug_selector(|| "diff_search_overlay".to_string())
            .absolute()
            .top(header_height)
            .left(ui_scale::design_px_from_percent(8.0, ui_scale_percent))
            .right(ui_scale::design_px_from_percent(8.0, ui_scale_percent))
            .child(panel)
            .into_any_element();

        let overlay = div()
            .id("diff_search_overlay")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(overlay_panel)
            .into_any_element();

        Some(DiffSearchOverlayLayer { child: overlay }.into_any_element())
    }

    fn prepare_diff_frame(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.diff_text_layout_cache_epoch = self.diff_text_layout_cache_epoch.wrapping_add(1);
        self.prune_diff_text_layout_cache();
        // Last chance to read the geometry the previous frame painted: a search
        // jump can only be measured sideways once its row has been laid out at
        // the position the vertical scroll put it in.
        self.apply_pending_diff_search_horizontal_reveal(window);
        self.diff_text_hitboxes.clear();
        self.diff_text_motion_targets.clear();
        self.conflict_text_hitboxes.clear();
        // The map still holds last frame's buttons, so it is the one place that
        // knows a hovered button has stopped being painted — the row itself
        // clears its hover on the next mouse move, but a row that scrolled away
        // or stopped being a change line paints no handler to do it, and a wheel
        // scroll delivers no mouse move at all.
        self.clear_diff_stage_gutter_hover_if_unpainted(cx);
        self.diff_stage_gutter_cells.clear();
    }

    fn prepare_stream(
        &mut self,
        stream: &Entity<crate::view::panes::diff::stream::DiffStreamView>,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> components::QuickSearchStatus {
        // The pane's search bar drives the stream's search.
        let search = (self.diff_search_active && !self.diff_search_query.is_empty())
            .then(|| (self.diff_search_query.clone(), self.diff_search_options));
        let step = self.stream.search_step.take();
        stream.update(cx, |stream, cx| {
            stream.apply_display_settings(theme, self.diff_engine_override(), cx);
            stream.set_search(search, cx);
            if let Some(forward) = step {
                stream.step_search(forward, cx);
            }
            stream.record_rendered_bar(cx)
        })
    }

    fn diff_file_controls(
        &self,
        controls: gpui::Div,
        editing: bool,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let theme = self.theme;
        let selected_bg = with_alpha(
            theme.colors.accent.foreground,
            if theme.is_dark { 0.26 } else { 0.20 },
        );
        controls
            .when(self.store.policy.allow_edit, |row| {
                row.child(self.file_edit_toggle_button(theme, selected_bg, editing, cx))
            })
            .when(self.store.policy.allow_annotate, |row| {
                row.child(self.diff_annotate_toggle_button(theme, selected_bg, cx))
            })
    }

    fn diff_view_toggle(
        &self,
        scale: ui_scale::UiScale,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let alt = crate::kit::components::alt_shortcut;
        let (inline, split) = if self.main_pane_content_width() < scale.px(380.) {
            ("", "")
        } else {
            ("Inline", "Split")
        };
        components::SegmentedControl::new("diff_view_toggle")
            .segment(
                components::Segment::new("diff_inline", inline)
                    .icon("icons/diff_inline.svg")
                    .selected(self.diff_view == DiffViewMode::Inline)
                    .tooltip("Inline diff view", vec![alt("I").into()]),
            )
            .segment(
                components::Segment::new("diff_split", split)
                    .icon("icons/diff_split.svg")
                    .selected(self.diff_view == DiffViewMode::Split)
                    .tooltip("Split diff view", vec![alt("S").into()]),
            )
            .render(self.theme, scale, cx, |this, index, window, cx| {
                let mode = if index == 0 {
                    DiffViewMode::Inline
                } else {
                    DiffViewMode::Split
                };
                this.choose_diff_layout(mode, cx);
                this.restore_diff_panel_focus_after_toolbar_action(window, cx);
                cx.notify();
            })
            .flex_none()
    }

    fn diff_file_header(
        &self,
        title: AnyElement,
        controls: gpui::Div,
        change_navigation: Option<impl IntoElement>,
        modes: Option<gpui::Div>,
        scale: ui_scale::UiScale,
    ) -> (gpui::Div, Pixels) {
        let fits = |width| self.main_pane_content_width() >= scale.px(width);
        let change_navigation = change_navigation.filter(|_| fits(320.));
        let center_arrows = change_navigation.is_some() && fits(1000.);
        let tight = change_navigation.is_some() || modes.is_some();
        let row_height = components::content_header_height(scale);
        let height = if modes.is_some() {
            row_height * 2.
        } else {
            row_height
        };
        let row = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .h(row_height)
            .child(
                div()
                    .flex_1()
                    .when(center_arrows, |d| d.flex_basis(px(0.0)))
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .child(div().min_w(px(0.0)).overflow_hidden().child(title)),
            )
            .children(change_navigation)
            .child(
                // Equal side slots centre the change arrows in the header.
                // Right-anchor the controls and clip from the leading edge so a
                // narrow pane hides lower-priority buttons instead of pushing
                // the action menu / close button past the pane clip, where they
                // still paint but can no longer be clicked.
                div()
                    .when(center_arrows, |d| d.flex_1().flex_basis(px(0.0)))
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .justify_end()
                    .overflow_hidden()
                    .child(controls.flex_none().when(tight, |d| d.gap_0())),
            );
        let header = div()
            .debug_selector(|| "diff_file_header".to_string())
            .w_full()
            .h(height)
            .flex_none()
            .flex()
            .flex_col()
            .child(row)
            .children(modes.map(|modes| {
                modes
                    .w_full()
                    .h(row_height)
                    .gap_0()
                    .justify_end()
                    .overflow_hidden()
            }));
        (header, height)
    }

    pub(in crate::view) fn diff_view(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let theme = self.theme;
        let ui_scale_percent = crate::ui_scale::UiScale::current(cx).percent();
        let scaled_px = crate::ui_scale::scaler(ui_scale_percent);
        let repo_id = self.active_repo_id();
        let editor_font_family = crate::font_preferences::current_editor_font_family(cx);
        self.sync_display_tab_width(cx);
        let show_window_actions = self.hosted_decor.is_none() || self.commands.dispatch.is_some();
        let tab_width = self.display_tab_width;

        // Intentionally no outer panel header; keep diff controls in the inner header.

        self.begin_image_preview_frame(cx);
        self.ensure_diagram_search_source(cx);
        // What the pane shows, as every other question about it answers it.
        let surface = self.diff_surface();
        self.settle_held_place();
        let stream = (surface.body == DiffBody::Stream)
            .then(|| self.stream_body().cloned())
            .flatten();
        let stream_search = stream
            .as_ref()
            .map(|stream| self.prepare_stream(stream, theme, cx));
        let title = match &stream {
            Some(stream) => stream_panel_title(stream.read(cx).title(), theme),
            None => self.diff_panel_title(theme, cx),
        };
        let inline_submodule_diff_active = surface.inline_submodule_diff;
        let has_submodule_summary = surface.submodule_summary;
        let untracked_directory_notice = surface
            .directory_notice
            .then(|| self.untracked_directory_notice())
            .flatten();
        let is_file_preview = surface.file_preview;
        let supports_diff_content_toggle = surface.supports_diff_content_toggle;

        // Browsing a historical commit: tint the header and the content surface
        // instead of framing the pane, and only while the content on screen is
        // the browsed commit's.
        let historical_browse = is_file_preview && self.historical_browse_content_active();
        let content_bg = if historical_browse {
            crate::theme::historical_surface_bg(theme, theme.colors.surface.canvas)
        } else {
            theme.colors.surface.canvas
        };

        // Deliberately not gated on `is_file_preview`: that predicate also asks
        // whether the path is *previewable*, and a file the preview declines
        // (an unknown extension, say) is still a file the editor can open — it
        // does its own UTF-8 check and reports the failure in place.
        let is_file_editor = surface.file_editor;
        if is_file_editor {
            self.ensure_file_editor_loaded(cx);
        } else if is_file_preview {
            self.ensure_selected_file_preview_loaded(cx);
        } else if (has_submodule_summary
            || inline_submodule_diff_active
            || untracked_directory_notice.is_some())
            && matches!(self.worktree_preview, Loadable::Loading)
        {
            self.worktree_preview_path = None;
            self.worktree_preview = Loadable::NotLoaded;
            self.reset_worktree_preview_source_state();
            self.reset_diff_horizontal_scroll_state();
        }
        let wants_file_diff = surface.wants_file_diff;
        let wants_collapsed_diff = surface.wants_collapsed_diff;

        if self.is_conflict_rendered_markdown_preview_active() {
            self.ensure_conflict_markdown_preview_cache(cx);
        }
        let repo = self.active_repo();
        let conflict_target = self.active_conflict_target();
        let (conflict_target_path, conflict_kind) = conflict_target
            .map(|(path, kind)| (Some(path), kind))
            .unwrap_or((None, None));
        let conflict_file_state = match (repo, conflict_target_path.as_deref()) {
            (Some(repo), Some(path)) => Some(renderable_conflict_file(
                repo,
                &self.conflict_resolver,
                path,
            )),
            _ => None,
        };
        // Detect binary from the renderable conflict file, including the
        // same-target cached snapshot we keep during transient reloads.
        let is_binary_conflict = conflict_file_state
            .and_then(|state| match state {
                RenderableConflictFile::File(file) => Some(conflict_file_is_binary(&file)),
                _ => None,
            })
            .unwrap_or(false);
        let conflict_strategy = Self::conflict_resolver_strategy(conflict_kind, is_binary_conflict);
        let is_conflict_resolver = conflict_strategy.is_some();
        let is_conflict_compare = conflict_target_path.is_some() && conflict_strategy.is_none();
        let conflict_rendered_preview_active = self.is_conflict_rendered_preview_active();
        let rendered_preview_kind =
            super::super::diff_target_rendered_preview_kind(self.rendered_diff_target());
        let rendered_view_toggle_kind = surface.toggle_kind;
        let is_markdown_preview_view = rendered_view_toggle_kind
            == Some(RenderedPreviewKind::Markdown)
            && self
                .rendered_preview_modes
                .get(RenderedPreviewKind::Markdown)
                == RenderedPreviewMode::Rendered;
        let is_diagram_preview_view = rendered_view_toggle_kind
            == Some(RenderedPreviewKind::Diagram)
            && self
                .rendered_preview_modes
                .get(RenderedPreviewKind::Diagram)
                == RenderedPreviewMode::Rendered
            && !is_conflict_resolver
            && !is_conflict_compare;
        let is_image_diff_loaded = (wants_file_diff || wants_collapsed_diff)
            && self
                .rendered_file_image_diff_loadable()
                .is_some_and(|file| !matches!(file, Loadable::NotLoaded));
        let is_image_diff_view = is_image_diff_loaded
            && (!matches!(rendered_preview_kind, Some(RenderedPreviewKind::Svg))
                || self.rendered_preview_modes.get(RenderedPreviewKind::Svg)
                    == RenderedPreviewMode::Rendered);

        let engine_text = self.diff_engine_notice();
        // A stream section is its body alone; the stream draws its header.
        let section = self.is_stream_section();
        let engine_notice = if !section
            && matches!(surface.body, DiffBody::FileDiff | DiffBody::Patch)
            && !inline_submodule_diff_active
            && !surface.markdown_preview
            && !is_image_diff_view
            && !is_diagram_preview_view
            && self.effective_diff_engine() == DiffEngine::Difftastic
            && !self.collapsed_difftastic_has_only_text_changes()
            && (self.store.policy.engine_label || matches!(engine_text, EngineNotice::Explained(_)))
        {
            let mut notice = div()
                .debug_selector(|| "diff_engine_notice".to_string())
                .w_full()
                .flex_none()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .when(self.store.policy.header_divider, |notice| {
                    notice.border_b_1().border_color(theme.colors.stroke.subtle)
                })
                .child(
                    div()
                        .debug_selector(|| "diff_engine_notice_label".to_string())
                        .flex_1()
                        .min_w(px(0.0))
                        .whitespace_normal()
                        .text_xs()
                        .text_color(theme.colors.foreground.secondary)
                        .child(engine_text.text()),
                );
            if matches!(
                self.diff_engine_status,
                DiffEngineStatus::Difftastic {
                    syntactic_changes: false,
                    text_differs: true
                }
            ) {
                if self.effective_diff_content_mode() == DiffContentMode::Collapsed {
                    notice = notice.child(
                        components::Button::new("difftastic_show_full", "Show full text").on_click(
                            theme,
                            cx,
                            |this, _, _, cx| this.set_diff_content_mode(DiffContentMode::Full, cx),
                        ),
                    );
                }
                notice = notice.child(
                    components::Button::new("difftastic_show_line_changes", "Show line changes")
                        .on_click(theme, cx, |this, _, _, cx| this.show_line_changes(cx)),
                );
            }
            Some(notice)
        } else {
            None
        };
        let scale =
            ui_scale::UiScale::from_percent(ui_scale_percent).with_appearance(theme.metrics);
        let narrow = |width| self.main_pane_content_width() < scale.px(width);
        let compact = narrow(620.);
        let mut controls = div().flex().items_center().gap_1();
        let mut change_navigation = None;
        if is_conflict_resolver && self.conflict_resolver_is_simple_strategy() {
            controls = self.conflict_toolbar_simple_controls(controls, theme);
        } else if is_conflict_resolver {
            controls = self.conflict_toolbar_full_controls(
                controls,
                conflict_rendered_preview_active,
                theme,
                cx,
            );
        } else if !is_file_preview && !is_file_editor && !self.one_sided_layout() {
            if supports_diff_content_toggle && show_window_actions {
                controls = controls.child(self.diff_content_mode_menu(scale, cx));
            }

            if !is_image_diff_view && !is_diagram_preview_view {
                let nav_entries = self.diff_nav_entries();
                // The stream steps on into the next file.
                let can_nav_prev =
                    stream.is_some() || self.diff_nav_prev_target_ix(&nav_entries).is_some();
                let can_nav_next =
                    stream.is_some() || self.diff_nav_next_target_ix(&nav_entries).is_some();

                // The same arrows as the bottom bar's, stepping changes.
                let prev_hunk_btn = components::nav_arrow_button(
                    "diff_prev_hunk",
                    "icons/arrow_up.svg",
                    theme,
                    scale,
                    (!can_nav_prev).then_some("There is no previous change in this file."),
                )
                .tooltip_keyed(
                    "Previous change",
                    crate::view::shortcut_labels::previous_change_shortcuts(),
                )
                .on_click(theme, cx, |this, _e, _w, cx| {
                    this.navigate_prev_diff_change(cx);
                    cx.notify();
                });

                let next_hunk_btn = components::nav_arrow_button(
                    "diff_next_hunk",
                    "icons/arrow_down.svg",
                    theme,
                    scale,
                    (!can_nav_next).then_some("There is no next change in this file."),
                )
                .tooltip_keyed(
                    "Next change",
                    crate::view::shortcut_labels::next_change_shortcuts(),
                )
                .on_click(theme, cx, |this, _e, _w, cx| {
                    this.navigate_next_diff_change(cx);
                    cx.notify();
                });

                change_navigation = Some(
                    div()
                        .id("diff_change_navigation")
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_1()
                        .child(prev_hunk_btn)
                        .child(next_hunk_btn),
                );

                if stream.is_none() {
                    let view_toggle = self
                        .diff_view_toggle(scale, cx)
                        .when(compact, |toggle| toggle.ml_auto());

                    controls = controls
                        .when(show_window_actions && !surface.markdown_preview, |row| {
                            self.diff_file_controls(row, is_file_editor, cx)
                        })
                        // Keep the view mode near the action menu so it stays
                        // reachable when the header clips its leading controls.
                        .child(view_toggle);
                }
            }
        } else if !surface.markdown_preview {
            // Reached by the file-content view *and* by the editor, including
            // for a file the preview declines: an editable buffer must never sit
            // under Inline/Split and hunk arrows that navigate a diff which is
            // not on screen.
            //
            // Keep the stream toggle in the mode menu for single-file previews.
            if self.preview_has_diff_controls() {
                controls = controls.child(self.diff_content_mode_menu(scale, cx));
            }
            controls = self.diff_file_controls(controls, is_file_editor, cx);
        }

        if !is_conflict_resolver && let Some(preview_kind) = rendered_view_toggle_kind {
            let preview_mode = self.rendered_preview_modes.get(preview_kind);
            controls = controls.child(crate::view::rendered_preview::mode_toggle(
                preview_kind,
                if is_file_editor {
                    RenderedPreviewMode::Source
                } else {
                    preview_mode
                },
                is_file_editor.then_some(crate::view::rendered_preview::EDITING_REASON),
                theme,
                cx,
                move |this, mode, window, cx| {
                    this.rendered_preview_modes.set(preview_kind, mode);
                    // Rendered rows and source lines occupy different row spaces.
                    this.diff_search_recompute_matches();
                    this.restore_diff_panel_focus_after_toolbar_action(window, cx);
                    cx.notify();
                },
            ));
        }

        if self.has_blocked_remote_markdown_images() {
            controls = controls.child(
                components::Button::new(
                    "markdown_preview_load_all_remote_images",
                    "Load all images",
                )
                .style(components::ButtonStyle::Outlined)
                .on_click(theme, cx, |this, _e, window, cx| {
                    this.approve_all_remote_markdown_images(cx);
                    this.restore_diff_panel_focus_after_toolbar_action(window, cx);
                })
                .debug_selector(|| "markdown_preview_load_all_remote_images".to_string()),
            );
        }

        let (modes, mut controls) = if compact && change_navigation.is_some() {
            (Some(controls), div().flex().items_center())
        } else {
            (None, controls)
        };
        if self.diff_search_available() {
            let open = self.diff_search_active;
            let (tooltip, keys) = components::quick_search_toggle_tooltip("Search diff", open);
            controls = controls.child(
                components::quick_search_toggle("diff_search_toggle", open, scaled_px(14.0), theme)
                    .style(components::ButtonStyle::Transparent)
                    .on_click(theme, cx, |this, _e, window, cx| {
                        this.toggle_diff_search(window, cx)
                    })
                    .debug_selector(|| "diff_search_toggle".to_string())
                    .gitcomet_tooltip_keyed(theme, tooltip, keys),
            );
        }

        if show_window_actions {
            // The full text resolver gets its own settings menu under the cog;
            // everything else keeps the diff actions menu.
            let resolver_settings_active =
                is_conflict_resolver && !self.conflict_resolver_is_simple_strategy();
            let (cog_id, cog_kind, cog_tooltip): (&'static str, PopoverKind, &'static str) =
                if resolver_settings_active {
                    (
                        "mergetool_settings_menu",
                        PopoverKind::MergetoolSettingsMenu,
                        "Merge tool settings",
                    )
                } else {
                    (
                        "diff_action_menu",
                        PopoverKind::DiffMenu(DiffMenu::Actions),
                        "Diff actions",
                    )
                };
            controls = controls.children(self.diff_placement_button(theme, cx));
            let diff_action_invoker: SharedString = cog_id.into();
            let diff_action_active =
                self.active_context_menu_invoker.as_ref() == Some(&diff_action_invoker);
            controls = controls.child(
                components::Button::new(cog_id, "")
                    .start_slot(
                        svg_icon(
                            "icons/cog.svg",
                            theme.colors.foreground.secondary,
                            scaled_px(14.0),
                        )
                        .debug_selector(move || format!("{cog_id}_icon")),
                    )
                    .style(components::ButtonStyle::Transparent)
                    .open(diff_action_active)
                    .selected_bg(theme.colors.interaction.pressed_background)
                    .on_click(theme, cx, move |this, e, window, cx| {
                        this.open_popover_at(
                            cog_kind.clone().invoked_by(diff_action_invoker.clone()),
                            e.position(),
                            window,
                            cx,
                        );
                    })
                    .debug_selector(move || cog_id.to_string())
                    .gitcomet_tooltip(theme, cog_tooltip.into()),
            );
        }
        if let Some(repo_id) = repo_id {
            controls = controls.when(self.show_diff_close_button(window), |controls| {
                controls.child(
                    components::Button::new("diff_close", "")
                        .start_slot(
                            svg_icon(
                                "icons/generic_close.svg",
                                theme.colors.foreground.secondary,
                                scaled_px(12.0),
                            )
                            .debug_selector(|| "diff_close_icon".to_string()),
                        )
                        .style(components::ButtonStyle::Transparent)
                        .on_click(theme, cx, move |this, _e, window, cx| {
                            this.clear_status_multi_selection(repo_id, cx);
                            this.close_diff_or_cancel(repo_id, window, cx);
                            cx.notify();
                        })
                        .debug_selector(|| "diff_close".to_string())
                        .gitcomet_tooltip_keyed(
                            theme,
                            "Close diff".into(),
                            if inline_submodule_diff_active
                                || (self.store.policy.escape_clears_target
                                    && !self.escape_returns_to_files(window, cx))
                            {
                                vec!["Esc".into()]
                            } else {
                                Vec::new()
                            },
                        ),
                )
            });
        }

        let (header, header_height) =
            self.diff_file_header(title, controls, change_navigation, modes, scale);

        let (old_large, new_large) = if !is_file_editor
            && !is_conflict_resolver
            && !is_conflict_compare
            && (!has_submodule_summary || inline_submodule_diff_active)
        {
            self.rendered_large_file_sides(is_image_diff_view)
        } else {
            (None, None)
        };
        let has_large_file = old_large.is_some() || new_large.is_some();
        let show_large_file_content = gitcomet_core::large_files::large_file_sides_show_content(
            old_large.as_ref(),
            new_large.as_ref(),
        );
        let disk_notice = (!section && stream.is_none())
            .then(|| self.render_file_disk_notice(theme, cx))
            .flatten();

        let body: AnyElement = if let Some(stream) = stream {
            stream.into_any_element()
        } else if has_large_file && !show_large_file_content {
            let action = self.large_file_card_actions(
                theme,
                old_large.as_ref(),
                new_large.as_ref(),
                false,
                cx,
            );
            crate::view::large_file_card::large_file_card(
                theme,
                old_large.as_ref(),
                new_large.as_ref(),
                false,
                action,
            )
        } else if has_submodule_summary && !inline_submodule_diff_active {
            self.render_submodule_summary(theme, cx)
        } else if let Some(message) = untracked_directory_notice {
            components::empty_state(theme, "Directory", message).into_any_element()
        } else if is_file_editor {
            self.render_file_editor(theme, window, cx)
        } else if is_file_preview {
            if is_markdown_preview_view || is_diagram_preview_view {
                match &self.worktree_preview {
                    Loadable::NotLoaded | Loadable::Loading => {
                        components::empty_state(theme, "Preview", "Loading").into_any_element()
                    }
                    Loadable::Error(e) => {
                        components::empty_state(theme, "Preview", e.clone()).into_any_element()
                    }
                    Loadable::Ready(_) if is_diagram_preview_view => {
                        self.render_diagram_file(theme, ui_scale_percent)
                    }
                    Loadable::Ready(_) => {
                        self.ensure_single_markdown_preview_cache(cx);
                        match &self.worktree_markdown.document {
                            Loadable::NotLoaded | Loadable::Loading => {
                                components::empty_state(theme, "Preview", "Loading")
                                    .into_any_element()
                            }
                            Loadable::Error(e) => {
                                components::empty_state(theme, "Preview", e.clone())
                                    .into_any_element()
                            }
                            Loadable::Ready(document) => {
                                if document.rows.is_empty() {
                                    let message = if self.worktree_preview_line_count() == Some(0) {
                                        "Empty file."
                                    } else {
                                        "Nothing to render."
                                    };
                                    empty_diff_text_document(
                                        cx.entity(),
                                        DiffTextRegion::Inline,
                                        components::empty_state(theme, "Preview", message)
                                            .into_any_element(),
                                    )
                                } else {
                                    // A single document lays out as one flowing
                                    // element tree: text wraps by itself, images
                                    // sit at their own size, and the gaps around
                                    // headings are margins.
                                    let document = std::sync::Arc::clone(document);
                                    let image_root = self.markdown_preview_image_root();
                                    let drawn_pictures = rows::MarkdownDrawnPictures::default();
                                    let (scroll_handle, scrollbar_gutter) =
                                        self.markdown_scroll(&self.worktree_preview_scroll);
                                    let body = rows::render_markdown_document(
                                        tab_width,
                                        &document,
                                        &rows::MarkdownDocumentContext {
                                            theme,
                                            ui_scale_percent,
                                            editor_font_family: editor_font_family.clone().into(),
                                            image_root,
                                            remote_image_access: self
                                                .markdown_remote_image_access(Some(cx.entity())),
                                            picture_sizes: std::sync::Arc::clone(
                                                &self.worktree_markdown.picture_sizes,
                                            ),
                                            drawn_pictures: Some(drawn_pictures.clone()),
                                            row_boxes: Default::default(),
                                            block_scrolls: self
                                                .worktree_markdown
                                                .block_scrolls
                                                .clone(),
                                            blocks: self.worktree_markdown.blocks.clone(),
                                            layout: self.worktree_markdown.layout.clone(),
                                            view: Some(cx.entity().into()),
                                            text_region: DiffTextRegion::Inline,
                                            change_bar_color:
                                                rows::worktree_markdown_preview_bar_color(
                                                    self, theme,
                                                ),
                                            query: self.markdown_preview_search_query(),
                                            reveal: self.markdown_interaction.reveal.clone(),
                                            hovered_link: self
                                                .markdown_interaction
                                                .hovered_link
                                                .clone(),
                                            change_extents: None,
                                            tasks_editable: self.markdown_preview_tasks_editable(),
                                            disclosures: Some(self.worktree_markdown.disclosures.clone()),
                                            flush_left: false,
                                            scroll: Some(scroll_handle.clone()),
                                            diagram_heights:
                                                crate::view::diagram_preview::block::DiagramHeights::new(
                                                    cx,
                                                ),
                                        },
                                    );
                                    self.watch_pending_markdown_preview_images(
                                        drawn_pictures.take(),
                                        cx,
                                    );

                                    let edge_gap = crate::ui_scale::design_px_from_percent(
                                        super::diff::MARKDOWN_PREVIEW_DOCUMENT_EDGE_GAP_PX,
                                        ui_scale_percent,
                                    );
                                    div()
                                        .id("worktree_markdown_preview_scroll_container")
                                        .debug_selector(|| {
                                            "worktree_markdown_preview_scroll_container".to_string()
                                        })
                                        .relative()
                                        .w_full()
                                        .when(!section, |d| d.h_full())
                                        .min_h(px(0.0))
                                        .bg(content_bg)
                                        .child(
                                            div()
                                                .id("worktree_markdown_preview_document")
                                                .debug_selector(|| {
                                                    "worktree_markdown_preview_document".to_string()
                                                })
                                                .w_full()
                                                .min_h(px(0.0))
                                                .when(!section, |d| {
                                                    d.h_full()
                                                        .overflow_y_scroll()
                                                        .track_scroll(&scroll_handle)
                                                })
                                                .pt(edge_gap)
                                                .pb(edge_gap)
                                                .pr(scrollbar_gutter)
                                                .child(body),
                                        )
                                        .when(!section, |d| {
                                            d.child(
                                                components::Scrollbar::new(
                                                    "worktree_markdown_preview_scrollbar",
                                                    scroll_handle,
                                                )
                                                .render(theme),
                                            )
                                        })
                                        .into_any_element()
                                }
                            }
                        }
                    }
                }
            } else {
                match &self.worktree_preview {
                    Loadable::NotLoaded | Loadable::Loading => {
                        components::empty_state(theme, "File", "Loading").into_any_element()
                    }
                    Loadable::Error(e) => {
                        self.diff_raw_input.update(cx, |input, cx| {
                            input.set_text(e.clone(), cx);
                            input.set_read_only(true, cx);
                        });
                        div()
                            .id("worktree_preview_error_scroll")
                            .bg(content_bg)
                            .font_family(editor_font_family.clone())
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h(px(0.0))
                            .overflow_y_scroll()
                            .track_scroll(&self.diff_raw_scroll)
                            .child(self.diff_raw_input.clone())
                            .into_any_element()
                    }
                    Loadable::Ready(line_count) => {
                        let line_count = *line_count;
                        if line_count == 0 {
                            empty_diff_text_document(
                                cx.entity(),
                                DiffTextRegion::Inline,
                                components::empty_state(theme, "File", "Empty file.")
                                    .into_any_element(),
                            )
                        } else {
                            // Word wrap turns one line into several rows, so the
                            // projection has to be built before the list is
                            // asked how long it is.
                            self.ensure_diff_wrap_visible_rows(window, cx);
                            let row_count = self
                                .worktree_preview_visible_len()
                                .unwrap_or(line_count)
                                .max(1);
                            self.file_scroll.preview_list =
                                self.list_built_now(row_count, window, cx);
                            self.apply_held_list_place(FileList::Preview, row_count);
                            let wrapped = self.worktree_preview_wrap_active();
                            let list = uniform_list(
                                "worktree_preview_list",
                                row_count,
                                cx.processor(Self::render_worktree_preview_rows),
                            )
                            .h_full()
                            .min_h(px(0.0))
                            .track_scroll(&self.worktree_preview_scroll)
                            .with_decoration(DiffTextEmptySpaceDecoration {
                                view: cx.entity(),
                                region: DiffTextRegion::Inline,
                            })
                            .with_horizontal_sizing_behavior(
                                gpui::ListHorizontalSizingBehavior::Unconstrained,
                            );

                            let scroll_handle =
                                self.worktree_preview_scroll.0.borrow().base_handle.clone();
                            let scrollbar_gutter = components::Scrollbar::visible_gutter(
                                scroll_handle.clone(),
                                components::ScrollbarAxis::Vertical,
                            );
                            let annotate_handle = self
                                .annotate_enabled
                                .then(|| self.annotate_resize_handle(ui_scale_percent, theme, cx));
                            div()
                                .id("worktree_preview_scroll_container")
                                .debug_selector(|| "worktree_preview_scroll_container".to_string())
                                .relative()
                                .h_full()
                                .min_h(px(0.0))
                                .bg(content_bg)
                                .font_family(editor_font_family.clone())
                                .child(
                                    div()
                                        .h_full()
                                        .min_h(px(0.0))
                                        .pr(scrollbar_gutter)
                                        .child(list),
                                )
                                .child(
                                    components::Scrollbar::new(
                                        "worktree_preview_scrollbar",
                                        scroll_handle.clone(),
                                    )
                                    .render(theme),
                                )
                                // Wrapped rows end at the pane, so there is
                                // nothing left of the line to scroll to.
                                .when(!wrapped, |container| {
                                    container.child(
                                        components::Scrollbar::horizontal(
                                            "worktree_preview_hscrollbar",
                                            scroll_handle,
                                        )
                                        .always_visible()
                                        .render(theme),
                                    )
                                })
                                .when_some(annotate_handle, |container, handle| {
                                    container.child(handle)
                                })
                                .into_any_element()
                        }
                    }
                }
            }
        } else if is_conflict_resolver {
            self.render_conflict_resolver_pane(
                conflict_target_path,
                repo_id,
                theme,
                editor_font_family.clone(),
                window,
                cx,
            )
        } else if is_conflict_compare {
            match (repo, conflict_target_path) {
                (None, _) => {
                    components::empty_state(theme, "Resolve", "No repository.").into_any_element()
                }
                (_, None) => {
                    components::empty_state(theme, "Resolve", "No conflicted file selected.")
                        .into_any_element()
                }
                (Some(repo), Some(path)) => {
                    let title: SharedString =
                        format!("Resolve conflict: {}", self.cached_path_display(&path)).into();

                    match renderable_conflict_file(repo, &self.conflict_resolver, &path) {
                        RenderableConflictFile::Loading => {
                            components::empty_state(theme, title, "Loading conflict data…")
                                .into_any_element()
                        }
                        RenderableConflictFile::Error(error) => {
                            components::empty_state(theme, title, error).into_any_element()
                        }
                        RenderableConflictFile::Missing => {
                            components::empty_state(theme, title, "No conflict data.")
                                .into_any_element()
                        }
                        RenderableConflictFile::File(file) => {
                            let ours_label: SharedString = if file.ours.is_some() {
                                "Ours".into()
                            } else {
                                "Ours (deleted)".into()
                            };
                            let theirs_label: SharedString = if file.theirs.is_some() {
                                "Theirs".into()
                            } else {
                                "Theirs (deleted)".into()
                            };

                            // The body reserves this gutter for its vertical scrollbar; the
                            // header has to reserve it too or the two halves split a wider
                            // box than the rows do and the labels drift off their columns.
                            let compare_scrollbar_gutter = components::Scrollbar::visible_gutter(
                                self.diff_scroll.clone(),
                                components::ScrollbarAxis::Vertical,
                            );
                            let columns_header = components::split_columns_header(
                                theme,
                                ui_scale_percent,
                                ours_label,
                                theirs_label,
                            )
                            .pr(compare_scrollbar_gutter);

                            let diff_len = self.conflict_resolver.two_way_split_visible_len();

                            let diff_body: AnyElement = if diff_len == 0 {
                                components::empty_state(theme, "Diff", "No conflict diff to show.")
                                    .into_any_element()
                            } else {
                                let scroll_handle = self.diff_scroll.0.borrow().base_handle.clone();
                                self.note_diff_list_built(diff_len, window, cx);
                                let list = uniform_list(
                                    "conflict_compare_diff",
                                    diff_len,
                                    cx.processor(Self::render_conflict_compare_diff_rows),
                                )
                                .h_full()
                                .min_h(px(0.0))
                                .track_scroll(&self.diff_scroll)
                                .with_horizontal_sizing_behavior(
                                    gpui::ListHorizontalSizingBehavior::Unconstrained,
                                );

                                div()
                                    .id("conflict_compare_container")
                                    .relative()
                                    .flex()
                                    .flex_col()
                                    .h_full()
                                    .min_h(px(0.0))
                                    .bg(theme.colors.surface.canvas)
                                    .font_family(editor_font_family.clone())
                                    .child(columns_header)
                                    .child(
                                        div()
                                            .id("conflict_compare_scroll_container")
                                            .relative()
                                            .flex_1()
                                            .min_h(px(0.0))
                                            .child(
                                                div()
                                                    .h_full()
                                                    .min_h(px(0.0))
                                                    .pr(compare_scrollbar_gutter)
                                                    .child(list),
                                            )
                                            .child(
                                                components::Scrollbar::new(
                                                    "conflict_compare_scrollbar",
                                                    self.diff_scroll.clone(),
                                                )
                                                .always_visible()
                                                .render(theme),
                                            )
                                            .child(
                                                components::Scrollbar::horizontal(
                                                    "conflict_compare_hscrollbar",
                                                    scroll_handle,
                                                )
                                                .always_visible()
                                                .render(theme),
                                            ),
                                    )
                                    .into_any_element()
                            };

                            diff_body
                        }
                    }
                }
            }
        } else if wants_file_diff || wants_collapsed_diff {
            self.render_selected_file_diff(theme, window, cx)
        } else if surface.body == DiffBody::Patch
            && self.rendered_diff_target().is_some()
            && (self.hosted_decor.is_some()
                || Self::is_file_diff_target(self.rendered_diff_target()))
        {
            self.render_selected_patch_diff(theme, window, cx)
        } else {
            components::empty_state(
                theme,
                "Changes",
                if repo.is_some() {
                    "Select a file to view its changes."
                } else {
                    "No repository."
                },
            )
            .into_any_element()
        };
        let body = if has_large_file && show_large_file_content {
            let action = self.large_file_card_actions(
                theme,
                old_large.as_ref(),
                new_large.as_ref(),
                true,
                cx,
            );
            div()
                .size_full()
                .min_h(px(0.0))
                .flex()
                .flex_col()
                .child(crate::view::large_file_card::large_file_card(
                    theme,
                    old_large.as_ref(),
                    new_large.as_ref(),
                    true,
                    action,
                ))
                .child(div().flex_1().min_h(px(0.0)).flex().flex_col().child(body))
                .into_any_element()
        } else {
            body
        };
        self.prepare_diff_frame(window, cx);
        let diff_editor_menu_active = self
            .active_context_menu_invoker
            .as_ref()
            .is_some_and(|id| id.as_ref() == "diff_editor_menu");
        let diff_search_overlay = (!section)
            .then(|| {
                self.render_diff_search_overlay(
                    theme,
                    ui_scale_percent,
                    header_height,
                    stream_search,
                    cx,
                )
            })
            .flatten();
        let diff_bar = self.diff_bar(repo_id, window, cx);
        let flowing = section && surface.markdown_preview;
        diff_body_frame(flowing)
            .relative()
            .flex()
            .flex_col()
            .bg(crate::theme::content_header_bg(theme))
            .when(diff_editor_menu_active, |d| {
                d.bg(theme.colors.interaction.pressed_background)
            })
            .track_focus(&self.diff_panel_focus_handle)
            .key_context("ReviewDiff")
            .on_action(
                cx.listener(|this, _: &crate::view::TextInputDiffPrevFile, window, cx| {
                    if let Some(repo_id) = this.active_repo_id()
                        && this
                            .try_select_adjacent_diff_file_preserving_focus(repo_id, -1, window, cx)
                    {
                        cx.notify();
                    }
                    cx.stop_propagation();
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::view::TextInputDiffNextFile, window, cx| {
                    if let Some(repo_id) = this.active_repo_id()
                        && this
                            .try_select_adjacent_diff_file_preserving_focus(repo_id, 1, window, cx)
                    {
                        cx.notify();
                    }
                    cx.stop_propagation();
                }),
            )
            .on_action(cx.listener(
                |this,
                 _: &crate::kit::search_keys::TextInputDiffPrevSearchMatchOrChange,
                 _window,
                 cx| {
                    if this.navigate_prev_search_match_or_diff_change(cx) {
                        cx.notify();
                    }
                    cx.stop_propagation();
                },
            ))
            .on_action(cx.listener(
                |this,
                 _: &crate::kit::search_keys::TextInputDiffNextSearchMatchOrChange,
                 _window,
                 cx| {
                    if this.navigate_next_search_match_or_diff_change(cx) {
                        cx.notify();
                    }
                    cx.stop_propagation();
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::view::TextInputDiffPrevChange, _window, cx| {
                    if this.navigate_prev_diff_change(cx) {
                        cx.notify();
                    }
                    cx.stop_propagation();
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::view::TextInputDiffNextChange, _window, cx| {
                    if this.navigate_next_diff_change(cx) {
                        cx.notify();
                    }
                    cx.stop_propagation();
                },
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e: &MouseDownEvent, window, cx| {
                    // A stream section the press landed in keeps the focus
                    // it just took, for its own keys.
                    let in_section = this.stream_body().is_some()
                        && this.diff_panel_focus_handle.contains_focused(window, cx)
                        && !this.diff_panel_focus_handle.is_focused(window);
                    if !in_section {
                        window.focus(&this.diff_panel_focus_handle, cx);
                    }
                }),
            )
            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                if this.handle_diff_shortcut(&e.keystroke, window, cx) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .when(!section, |d| {
                d.child(
                    header
                        .px_2()
                        .bg(if historical_browse {
                            crate::theme::historical_header_bg(
                                theme,
                                crate::theme::content_header_bg(theme),
                            )
                        } else {
                            crate::theme::content_header_bg(theme)
                        })
                        // Quieter than the panel's edge, which marks where it ends.
                        .when(self.store.policy.header_divider, |header| {
                            header.border_b_1().border_color(theme.colors.stroke.subtle)
                        }),
                )
            })
            .when_some(disk_notice, |d, strip| d.child(strip))
            .when_some(engine_notice, |d, strip| d.child(strip))
            .child(
                diff_body_frame(flowing)
                    .id("diff_body_container")
                    .debug_selector(|| "diff_body_container".to_string())
                    .child(body),
            )
            .when_some(diff_bar, |d, bar| d.child(bar))
            .when_some(diff_search_overlay, |d, overlay| d.child(overlay))
            .child(DiffTextSelectionTracker {
                view: cx.entity().into(),
            })
    }
}
