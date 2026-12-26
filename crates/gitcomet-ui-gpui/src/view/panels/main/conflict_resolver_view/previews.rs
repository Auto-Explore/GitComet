//! The three sides of a conflicted file as people read them: rendered Markdown
//! or pictures, for comparing only.

use super::super::*;
use super::scaled_panel_header_height;

impl DiffRenderer {
    /// Show the texts of the conflict, or how people read them.
    pub(super) fn show_conflict_as(
        &mut self,
        mode: ConflictResolverPreviewMode,
        cx: &mut gpui::Context<Self>,
    ) {
        self.conflict_resolver.resolver_preview_mode = mode;
        if mode == ConflictResolverPreviewMode::Preview {
            // It needs the sides, not only what is on disk.
            let _ = self
                .request_conflict_file_load_mode(gitcomet_state::model::ConflictFileLoadMode::Full);
        }
        // The rendered rows are other rows than those of the texts.
        self.diff_search_recompute_matches();
        cx.notify();
    }

    /// Go to a change of the merge, also from the preview of its file.
    pub(in crate::view) fn show_merge_change(
        &mut self,
        change: usize,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(merge) = self.merge_view().cloned() else {
            return;
        };
        if self.is_conflict_rendered_preview_active() {
            self.show_conflict_as(ConflictResolverPreviewMode::Text, cx);
        }
        merge.update(cx, |merge, cx| merge.show_change(change, cx));
    }

    pub(super) fn render_conflict_resolver_svg_preview(
        &mut self,
        theme: AppTheme,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let ui_scale_percent = crate::ui_scale::current(cx).percent;
        self.ensure_conflict_image_preview_cache(cx);
        let clamp_preview_size = self
            .conflict_resolver
            .path
            .as_deref()
            .is_some_and(preview_path_uses_scale_down);

        let file = self.conflict_resolver.loaded_file.as_ref();
        let texts = file.map_or([None; 3], |file| {
            [&file.base, &file.ours, &file.theirs].map(Option::as_ref)
        });
        let has_source = texts.map(|text| text.is_some_and(|text| !text.is_empty()));

        let group = self.prepare_conflict_image_preview(window, cx);
        let preview = &self.conflict_resolver.image_preview;
        let columns = [
            (ThreeWayColumn::Base, "conflict_preview_base", "Base"),
            (ThreeWayColumn::Ours, "conflict_preview_ours", "Local"),
            (ThreeWayColumn::Theirs, "conflict_preview_theirs", "Remote"),
        ]
        .map(|(column, id, label)| (preview.image(column).clone(), id, label));
        let is_inspected = preview.sources.each_ref().map(Option::is_some);
        let message = |text: SharedString| {
            div()
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                .child(text)
                .into_any_element()
        };
        let cells = columns
            .into_iter()
            .enumerate()
            .map(|(side, (image, id, label))| {
                let body = match image {
                    _ if is_inspected[side] => self.image_preview_viewport(group.clone(), side, cx),
                    Loadable::Ready(Some(ConflictPreviewImage::Encoded(image))) => gpui::img(image)
                        .w_full()
                        .h_full()
                        .object_fit(gpui::ObjectFit::Contain)
                        .into_any_element(),
                    Loadable::Ready(Some(ConflictPreviewImage::Rendered(image))) => {
                        preview_render_image_element(image, 0, clamp_preview_size)
                            .w_full()
                            .h_full()
                            .into_any_element()
                    }
                    Loadable::Error(error) => message(error.into()),
                    Loadable::NotLoaded | Loadable::Loading if has_source[side] => {
                        message("Processing preview...".into())
                    }
                    Loadable::Ready(None) if has_source[side] => {
                        message("Preview unavailable.".into())
                    }
                    _ => message("(empty)".into()),
                };
                div()
                    .id(id)
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .border_1()
                    .border_color(theme.colors.stroke.default)
                    .rounded(px(theme.radii.row))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(scaled_panel_header_height(ui_scale_percent))
                            .px_2()
                            .flex()
                            .items_center()
                            .bg(theme.colors.surface.raised)
                            .text_size(theme.ui_text(12.0))
                            .text_color(theme.colors.foreground.secondary)
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(0.0))
                            .bg(theme.colors.surface.canvas)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(body),
                    )
            })
            .collect::<Vec<_>>();

        div()
            .id("conflict_resolver_preview")
            .size_full()
            .min_h(px(0.0))
            .flex()
            .gap_2()
            .p_2()
            .bg(theme.colors.surface.canvas)
            .children(cells)
            .into_any_element()
    }

    pub(super) fn render_conflict_resolver_markdown_preview(
        &mut self,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        self.ensure_conflict_markdown_preview_cache(cx);
        self.sync_conflict_preview_scroll();
        // One matcher for the three columns: each compiles a regex.
        let query = self.markdown_preview_search_query();

        let scroll_for = |side: ThreeWayColumn| -> ScrollHandle {
            match side {
                ThreeWayColumn::Base => &self.conflict_resolver_diff_scroll,
                ThreeWayColumn::Ours => &self.conflict_preview_ours_scroll,
                ThreeWayColumn::Theirs => &self.conflict_preview_theirs_scroll,
            }
            .0
            .borrow()
            .base_handle
            .clone()
        };

        // The shared scrollbar follows the column with the most to scroll;
        // before the first layout, the longest document.
        let extent = |side: ThreeWayColumn| -> (f32, usize) {
            let rows = match self.conflict_resolver.markdown_preview.document(side) {
                Loadable::Ready(doc) => doc.rows.len(),
                _ => 0,
            };
            (f32::from(scroll_for(side).max_offset().y), rows)
        };
        let tallest = [
            ThreeWayColumn::Base,
            ThreeWayColumn::Ours,
            ThreeWayColumn::Theirs,
        ]
        .into_iter()
        .max_by(|a, b| {
            let (a, b) = (extent(*a), extent(*b));
            a.0.total_cmp(&b.0).then(a.1.cmp(&b.1))
        })
        .unwrap_or(ThreeWayColumn::Base);
        let vertical_handle = scroll_for(tallest);
        let vertical_sync_enabled = self.diff_scroll_sync.includes_vertical();
        let scrollbar_gutter = if vertical_sync_enabled {
            components::Scrollbar::visible_gutter(
                &vertical_handle,
                components::ScrollbarAxis::Vertical,
            )
        } else {
            px(0.0)
        };

        div()
            .id("conflict_resolver_preview")
            .relative()
            .size_full()
            .min_h(px(0.0))
            // A column, so the row of documents gets a height to scroll in.
            .flex()
            .flex_col()
            .p_2()
            .bg(theme.colors.surface.canvas)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .gap_2()
                    .pr(scrollbar_gutter)
                    .child(self.render_conflict_markdown_preview_column(
                        theme,
                        ThreeWayColumn::Base,
                        query.clone(),
                        cx,
                    ))
                    .child(self.render_conflict_markdown_preview_column(
                        theme,
                        ThreeWayColumn::Ours,
                        query.clone(),
                        cx,
                    ))
                    .child(self.render_conflict_markdown_preview_column(
                        theme,
                        ThreeWayColumn::Theirs,
                        query.clone(),
                        cx,
                    )),
            )
            .when(vertical_sync_enabled, |d| {
                d.child(
                    components::Scrollbar::new(
                        "conflict_markdown_preview_scrollbar",
                        vertical_handle,
                    )
                    .render(theme),
                )
            })
            .into_any_element()
    }

    fn render_conflict_markdown_preview_column(
        &mut self,
        theme: AppTheme,
        side: ThreeWayColumn,
        query: Option<rows::MarkdownPreviewQuery>,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let tab_width = self.display_tab_width;

        let ui_scale_percent = crate::ui_scale::current(cx).percent;
        let (id, list_id, vscrollbar_id, label, scroll) = match side {
            ThreeWayColumn::Base => (
                "conflict_preview_base",
                "conflict_preview_base_list",
                "conflict_preview_base_scrollbar",
                "Base",
                self.conflict_resolver_diff_scroll.clone(),
            ),
            ThreeWayColumn::Ours => (
                "conflict_preview_ours",
                "conflict_preview_ours_list",
                "conflict_preview_ours_scrollbar",
                "Local",
                self.conflict_preview_ours_scroll.clone(),
            ),
            ThreeWayColumn::Theirs => (
                "conflict_preview_theirs",
                "conflict_preview_theirs_list",
                "conflict_preview_theirs_scrollbar",
                "Remote",
                self.conflict_preview_theirs_scroll.clone(),
            ),
        };
        let vertical_sync_enabled = self.diff_scroll_sync.includes_vertical();
        let status = |message: SharedString| {
            div()
                .flex_1()
                .min_h(px(0.0))
                .flex()
                .items_center()
                .justify_center()
                .p_2()
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                .child(message)
                .into_any_element()
        };

        let body = match self.conflict_resolver.markdown_preview.document(side) {
            Loadable::NotLoaded | Loadable::Loading => status("Processing preview…".into()),
            Loadable::Error(error) => status(error.clone().into()),
            Loadable::Ready(document) if document.rows.is_empty() => status("Empty file.".into()),
            Loadable::Ready(document) => {
                // The file preview's renderer, read-only: the columns are for
                // comparing, and scroll in step through their shared handles.
                let document = Arc::clone(document);
                let column = self.conflict_resolver.markdown_preview.columns[side].clone();
                let handle = scroll.0.borrow().base_handle.clone();
                let context = rows::MarkdownDocumentContext {
                    theme,
                    ui_scale_percent,
                    editor_font_family: crate::font_preferences::current_editor_font_family(cx)
                        .into(),
                    image_root: self.conflict_markdown_image_root(),
                    remote_image_access: self.markdown_remote_image_access(Some(cx.entity())),
                    picture_sizes: Default::default(),
                    drawn_pictures: None,
                    row_boxes: Default::default(),
                    block_scrolls: column.block_scrolls,
                    blocks: column.blocks,
                    layout: column.layout,
                    view: None,
                    text_region: DiffTextRegion::Inline,
                    change_bar_color: None,
                    query,
                    reveal: column.reveal,
                    scroll: Some(handle.clone()),
                    diagram_heights: crate::view::diagram_preview::block::DiagramHeights::new(cx),
                    hovered_link: None,
                    tasks_editable: false,
                    disclosures: None,
                    flush_left: false,
                };
                let vertical_scrollbar_gutter = if vertical_sync_enabled {
                    px(0.0)
                } else {
                    components::Scrollbar::visible_gutter(
                        &handle,
                        components::ScrollbarAxis::Vertical,
                    )
                };
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(
                        div()
                            .id(list_id)
                            .size_full()
                            .min_h(px(0.0))
                            .overflow_y_scroll()
                            .track_scroll(&handle)
                            .pr(vertical_scrollbar_gutter)
                            .child(rows::render_markdown_document(
                                tab_width, &document, &context,
                            )),
                    )
                    .when(!vertical_sync_enabled, |d| {
                        d.child(components::Scrollbar::new(vscrollbar_id, handle).render(theme))
                    })
                    .into_any_element()
            }
        };

        div()
            .id(id)
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .border_1()
            .border_color(theme.colors.stroke.default)
            .rounded(px(theme.radii.row))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(scaled_panel_header_height(ui_scale_percent))
                    .px_2()
                    .flex()
                    .items_center()
                    .bg(theme.colors.surface.raised)
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .flex_col()
                    .bg(theme.colors.surface.canvas)
                    .child(body),
            )
            .into_any_element()
    }
}
