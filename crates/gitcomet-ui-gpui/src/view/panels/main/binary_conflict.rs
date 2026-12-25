use super::*;
use gitcomet_core::services::ConflictSide;

/// Same units as the binary diff placeholder and the large-file card.
fn side_size_label(size: Option<usize>) -> SharedString {
    match size {
        None => "absent".into(),
        Some(n) => gitcomet_core::text_utils::human_readable_bytes(n as u64).into(),
    }
}

/// The heading of the panel, and what keeps the file from being merged.
fn why_a_side_is_picked(
    file: &gitcomet_state::model::ConflictFile,
) -> (&'static str, &'static str) {
    if file.current_is_unreadable() {
        (
            "Choose a file version",
            "This working tree entry cannot be edited as text. Choose a version from Git.",
        )
    } else if conflict_file_is_binary(file) {
        (
            "Binary file conflict",
            "This file contains binary or non-UTF8 data and cannot be merged as text.",
        )
    } else {
        (
            "Choose a file version",
            "Git did not merge this file, and it is too long to merge it here. Choose a version from Git.",
        )
    }
}

fn side_information(
    theme: AppTheme,
    ui_scale_percent: u32,
    [base_size, ours_size, theirs_size]: [Option<usize>; 3],
    file: &gitcomet_state::model::ConflictFile,
) -> gpui::Div {
    let scaled_px = crate::ui_scale::scaler(ui_scale_percent);
    let side_row = |label: &'static str, size: Option<usize>, has_text: bool| -> gpui::Div {
        let size_label = side_size_label(size);
        let kind_label: SharedString = if has_text {
            "text (valid UTF-8)".into()
        } else if size.is_some() {
            "binary (non-UTF8)".into()
        } else {
            "not present".into()
        };

        div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_1()
            .child(
                div()
                    .text_size(theme.ui_text(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.colors.foreground.primary)
                    .w(scaled_px(80.0))
                    .child(label),
            )
            .child(
                div()
                    .text_size(theme.ui_text(14.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(size_label),
            )
            .child(
                div()
                    .text_size(theme.ui_text(12.0))
                    .text_color(if has_text {
                        theme.colors.foreground.secondary
                    } else if size.is_some() {
                        theme.colors.status.warning.foreground
                    } else {
                        theme.colors.foreground.secondary
                    })
                    .child(kind_label),
            )
    };

    div()
        .flex()
        .flex_col()
        .gap_1()
        .p_3()
        .child(side_row("Base", base_size, file.base.is_some()))
        .child(side_row("Ours", ours_size, file.ours.is_some()))
        .child(side_row("Theirs", theirs_size, file.theirs.is_some()))
}

impl DiffRenderer {
    /// Render the binary/non-UTF8 conflict resolver panel.
    ///
    /// Shows file size info for each conflict side and provides "Use Base" /
    /// "Use Ours" / "Use Theirs" actions for binary-safe side checkout.
    pub(super) fn render_binary_conflict_resolver(
        &mut self,
        frame: ConflictFrame,
        repo_id: RepoId,
        path: std::path::PathBuf,
        file: &gitcomet_state::model::ConflictFile,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = frame.theme;
        let ui_scale_percent = crate::ui_scale::current(cx).percent;
        let scaled_px = crate::ui_scale::scaler(ui_scale_percent);
        let [base_size, ours_size, theirs_size] = [
            (&file.base_bytes, &file.base),
            (&file.ours_bytes, &file.ours),
            (&file.theirs_bytes, &file.theirs),
        ]
        .map(|(bytes, text)| {
            bytes
                .as_ref()
                .map(|b| b.len())
                .or_else(|| text.as_ref().map(|t| t.len()))
        });
        let (heading, description) = why_a_side_is_picked(file);

        let info_section = side_information(
            theme,
            ui_scale_percent,
            [base_size, ours_size, theirs_size],
            file,
        );

        let base_path = path.clone();
        let ours_path = path.clone();
        let theirs_path = path.clone();
        let mergetool_path = path.clone();

        let focused_mergetool = self.view_mode == GitCometViewMode::FocusedMergetool;

        let has_base = base_size.is_some();
        let has_ours = ours_size.is_some();
        let has_theirs = theirs_size.is_some();
        let has_image_preview = crate::view::diff_utils::image_format_for_path(&path).is_some();
        let clamp_preview_size = preview_path_uses_scale_down(&path);

        let action_section = div()
            .flex()
            .items_center()
            .gap_2()
            .p_3()
            .child(
                components::Button::new(
                    "binary_use_base",
                    if focused_mergetool {
                        "Use Base & close"
                    } else {
                        "Use Base (ancestor)"
                    },
                )
                .style(components::ButtonStyle::Outlined)
                .disabled_when(!has_base, "No base version is available.")
                .on_click(theme, cx, move |this, _e, _w, cx| {
                    if focused_mergetool {
                        this.focused_mergetool_write_side_and_exit(
                            repo_id,
                            &base_path,
                            ThreeWayColumn::Base,
                            cx,
                        );
                        return;
                    }
                    this.store.dispatch(Msg::CheckoutConflictBase {
                        repo_id,
                        path: base_path.clone(),
                    });
                }),
            )
            .child(
                components::Button::new(
                    "binary_use_ours",
                    if focused_mergetool {
                        "Use Ours & close"
                    } else {
                        "Use Ours (local)"
                    },
                )
                .style(components::ButtonStyle::Outlined)
                .disabled_when(!has_ours, "No local version is available.")
                .on_click(theme, cx, move |this, _e, _w, cx| {
                    if focused_mergetool {
                        this.focused_mergetool_write_side_and_exit(
                            repo_id,
                            &ours_path,
                            ThreeWayColumn::Ours,
                            cx,
                        );
                        return;
                    }
                    this.store.dispatch(Msg::CheckoutConflictSide {
                        repo_id,
                        path: ours_path.clone(),
                        side: ConflictSide::Ours,
                    });
                }),
            )
            .child(
                components::Button::new(
                    "binary_use_theirs",
                    if focused_mergetool {
                        "Use Theirs & close"
                    } else {
                        "Use Theirs (remote)"
                    },
                )
                .style(components::ButtonStyle::Outlined)
                .disabled_when(!has_theirs, "No incoming version is available.")
                .on_click(theme, cx, move |this, _e, _w, cx| {
                    if focused_mergetool {
                        this.focused_mergetool_write_side_and_exit(
                            repo_id,
                            &theirs_path,
                            ThreeWayColumn::Theirs,
                            cx,
                        );
                        return;
                    }
                    this.store.dispatch(Msg::CheckoutConflictSide {
                        repo_id,
                        path: theirs_path.clone(),
                        side: ConflictSide::Theirs,
                    });
                }),
            )
            .when(show_external_mergetool_actions(self.view_mode), |d| {
                d.child(
                    div()
                        .w(px(1.0))
                        .h(scaled_px(16.0))
                        .bg(theme.colors.stroke.default),
                )
                .child(
                    components::Button::new("binary_launch_mergetool", EXTERNAL_MERGE_LABEL)
                        .style(components::ButtonStyle::Outlined)
                        .on_click(theme, cx, move |this, _e, _w, cx| {
                            this.launch_external_merge(repo_id, mergetool_path.clone(), cx);
                        }),
                )
            });

        let image_preview = has_image_preview.then(|| {
            self.ensure_conflict_image_preview_cache(cx);
            let base_image = self
                .conflict_resolver
                .image_preview
                .image(ThreeWayColumn::Base)
                .clone();
            let ours_image = self
                .conflict_resolver
                .image_preview
                .image(ThreeWayColumn::Ours)
                .clone();
            let theirs_image = self
                .conflict_resolver
                .image_preview
                .image(ThreeWayColumn::Theirs)
                .clone();

            let group = self.prepare_conflict_image_preview(window, cx);
            let sources = self
                .conflict_resolver
                .image_preview
                .sources
                .each_ref()
                .map(Option::is_some);
            let mut image_cell = |side: usize,
                                  id: &'static str,
                                  label: &'static str,
                                  image: Loadable<Option<ConflictPreviewImage>>,
                                  has_source: bool| {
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
                            .h(scaled_px(24.0))
                            .px_2()
                            .flex()
                            .items_center()
                            .justify_between()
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
                            .child(if sources[side] {
                                self.image_preview_viewport(group.clone(), side, cx)
                            } else {
                                match image {
                                    Loadable::Ready(Some(ConflictPreviewImage::Encoded(image))) => {
                                        gpui::img(image)
                                            .w_full()
                                            .h_full()
                                            .object_fit(gpui::ObjectFit::Contain)
                                            .into_any_element()
                                    }
                                    Loadable::Ready(Some(ConflictPreviewImage::Rendered(
                                        image,
                                    ))) => {
                                        preview_render_image_element(image, 0, clamp_preview_size)
                                            .w_full()
                                            .h_full()
                                            .into_any_element()
                                    }
                                    Loadable::NotLoaded | Loadable::Loading if has_source => div()
                                        .text_size(theme.ui_text(12.0))
                                        .text_color(theme.colors.foreground.secondary)
                                        .child("Processing image...")
                                        .into_any_element(),
                                    Loadable::Error(error) => div()
                                        .text_size(theme.ui_text(12.0))
                                        .text_color(theme.colors.foreground.secondary)
                                        .child(error)
                                        .into_any_element(),
                                    Loadable::Ready(None) if has_source => div()
                                        .text_size(theme.ui_text(12.0))
                                        .text_color(theme.colors.foreground.secondary)
                                        .child("Preview unavailable.")
                                        .into_any_element(),
                                    _ => div()
                                        .text_size(theme.ui_text(12.0))
                                        .text_color(theme.colors.foreground.secondary)
                                        .child("No image")
                                        .into_any_element(),
                                }
                            }),
                    )
            };

            div()
                .w_full()
                .px_3()
                .child(
                    div()
                        .text_size(theme.ui_text(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.colors.foreground.primary)
                        .child("Image preview"),
                )
                .child(
                    div()
                        .h(scaled_px(180.0))
                        .w_full()
                        .mt_2()
                        .flex()
                        .gap_2()
                        .child(image_cell(
                            0,
                            "binary_conflict_preview_base",
                            "Base (A)",
                            base_image,
                            has_base,
                        ))
                        .child(image_cell(
                            1,
                            "binary_conflict_preview_ours",
                            "Ours (B)",
                            ours_image,
                            has_ours,
                        ))
                        .child(image_cell(
                            2,
                            "binary_conflict_preview_theirs",
                            "Theirs (C)",
                            theirs_image,
                            has_theirs,
                        )),
                )
        });

        frame.render("binary_conflict_resolver_panel", action_section, |panel| {
            panel
                .items_center()
                .justify_center()
                .gap_4()
                // Icon/label
                .child(
                    div()
                        .text_size(theme.ui_text(18.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme.colors.status.warning.foreground)
                        .child(heading),
                )
                .child(
                    div()
                        .text_size(theme.ui_text(14.0))
                        .text_color(theme.colors.foreground.secondary)
                        .child(description),
                )
                .when_some(image_preview, |d, preview| d.child(preview))
                // Side info
                .child(
                    div()
                        .border_1()
                        .border_color(theme.colors.stroke.default)
                        .rounded(px(theme.radii.row))
                        .bg(theme.colors.surface.raised)
                        .child(info_section),
                )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::side_size_label;

    #[test]
    fn side_sizes_use_the_shared_decimal_units() {
        assert_eq!(side_size_label(None).as_ref(), "absent");
        assert_eq!(side_size_label(Some(512)).as_ref(), "512 B");
        assert_eq!(side_size_label(Some(1_536)).as_ref(), "1.5 KB");
        assert_eq!(side_size_label(Some(12_345_678)).as_ref(), "12.3 MB");
    }
}
