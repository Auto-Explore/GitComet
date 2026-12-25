use super::*;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct DecisionRestoreAvailability {
    has_base: bool,
    has_ours: bool,
    has_theirs: bool,
}

fn decision_restore_availability(
    file: &gitcomet_state::model::ConflictFile,
) -> DecisionRestoreAvailability {
    DecisionRestoreAvailability {
        has_base: file.base.is_some() || file.base_bytes.is_some(),
        has_ours: file.ours.is_some() || file.ours_bytes.is_some(),
        has_theirs: file.theirs.is_some() || file.theirs_bytes.is_some(),
    }
}

fn decision_restore_sources_summary(availability: DecisionRestoreAvailability) -> Option<String> {
    let mut sources = Vec::new();
    if availability.has_base {
        sources.push("base");
    }
    if availability.has_ours {
        sources.push("ours");
    }
    if availability.has_theirs {
        sources.push("theirs");
    }
    if sources.is_empty() {
        None
    } else {
        Some(format!(
            "Restore sources available: {}.",
            sources.join(", ")
        ))
    }
}

impl DiffRenderer {
    /// Render the decision-only conflict resolver for `BothDeleted` conflicts.
    ///
    /// Both sides deleted the file. The user can accept the deletion (stage
    /// the removal) or restore from any available staged source.
    pub(super) fn render_decision_conflict_resolver(
        &mut self,
        frame: ConflictFrame,
        repo_id: RepoId,
        path: std::path::PathBuf,
        file: &gitcomet_state::model::ConflictFile,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = frame.theme;
        let ui_scale_percent = crate::ui_scale::current(cx).percent;
        let scaled_px = crate::ui_scale::scaler(ui_scale_percent);
        let restore = decision_restore_availability(file);
        let restore_summary = decision_restore_sources_summary(restore);

        let accept_path = path.clone();
        let restore_path = path.clone();
        let restore_ours_path = path.clone();
        let restore_theirs_path = path.clone();
        let mergetool_path = path.clone();
        let focused_mergetool = self.view_mode == GitCometViewMode::FocusedMergetool;
        let then = self.next_or_close(cx);

        let action_section = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                components::Button::new(
                    "decision_accept_delete",
                    if focused_mergetool {
                        format!("Accept Deletion & {then}")
                    } else {
                        "Accept Deletion".to_string()
                    },
                )
                .style(components::ButtonStyle::Filled)
                .on_click(theme, cx, move |this, _e, _w, cx| {
                    this.accept_deletion(repo_id, accept_path.clone(), cx);
                }),
            )
            .when(restore.has_ours, |d| {
                let p = restore_ours_path.clone();
                d.child(
                    components::Button::new(
                        "decision_restore_ours",
                        if focused_mergetool {
                            format!("Restore Ours & {then}")
                        } else {
                            "Restore Ours".to_string()
                        },
                    )
                    .style(components::ButtonStyle::Outlined)
                    .on_click(theme, cx, move |this, _e, _w, cx| {
                        this.take_whole_version(repo_id, p.clone(), ThreeWayColumn::Ours, cx);
                    }),
                )
            })
            .when(restore.has_theirs, |d| {
                let p = restore_theirs_path.clone();
                d.child(
                    components::Button::new(
                        "decision_restore_theirs",
                        if focused_mergetool {
                            format!("Restore Theirs & {then}")
                        } else {
                            "Restore Theirs".to_string()
                        },
                    )
                    .style(components::ButtonStyle::Outlined)
                    .on_click(theme, cx, move |this, _e, _w, cx| {
                        this.take_whole_version(repo_id, p.clone(), ThreeWayColumn::Theirs, cx);
                    }),
                )
            })
            .when(restore.has_base, |d| {
                let p = restore_path.clone();
                d.child(
                    components::Button::new(
                        "decision_restore_base",
                        if focused_mergetool {
                            format!("Restore Base & {then}")
                        } else {
                            "Restore from Base".to_string()
                        },
                    )
                    .style(components::ButtonStyle::Outlined)
                    .on_click(theme, cx, move |this, _e, _w, cx| {
                        this.take_whole_version(repo_id, p.clone(), ThreeWayColumn::Base, cx);
                    }),
                )
            })
            .when(show_external_mergetool_actions(self.view_mode), |d| {
                d.child(
                    div()
                        .w(px(1.0))
                        .h(scaled_px(16.0))
                        .bg(theme.colors.stroke.default),
                )
                .child(
                    components::Button::new("decision_mergetool", EXTERNAL_MERGE_LABEL)
                        .style(components::ButtonStyle::Outlined)
                        .on_click(theme, cx, move |this, _e, _w, cx| {
                            this.launch_external_merge(repo_id, mergetool_path.clone(), cx);
                        }),
                )
            });

        frame.render(
            "decision_conflict_resolver_panel",
            action_section,
            |panel| {
                panel
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .child(
                        div()
                            .text_size(theme.ui_text(18.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme.colors.status.warning.foreground)
                            .child("Both sides deleted this file"),
                    )
                    .child(
                        div()
                            .text_size(theme.ui_text(14.0))
                            .text_color(theme.colors.foreground.secondary)
                            .text_center()
                            .child(
                                "This file was deleted on both the local and remote branches. \
                                 Accept the deletion to resolve the conflict.",
                            ),
                    )
                    .when_some(restore_summary, |d, summary| {
                        d.child(
                            div()
                                .text_size(theme.ui_text(12.0))
                                .text_color(theme.colors.foreground.secondary)
                                .child(summary),
                        )
                    })
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DecisionRestoreAvailability, decision_restore_availability,
        decision_restore_sources_summary,
    };
    use gitcomet_state::model::ConflictFile;
    use std::path::PathBuf;

    fn empty_conflict_file() -> ConflictFile {
        ConflictFile::empty(PathBuf::from("a.txt"))
    }

    #[test]
    fn decision_restore_availability_detects_text_and_bytes_sources() {
        let mut file = empty_conflict_file();
        file.base = Some("base".into());
        file.ours_bytes = Some(vec![0xff, 0x00].into());

        assert_eq!(
            decision_restore_availability(&file),
            DecisionRestoreAvailability {
                has_base: true,
                has_ours: true,
                has_theirs: false
            }
        );
    }

    #[test]
    fn decision_restore_sources_summary_lists_sources_in_stable_order() {
        assert_eq!(
            decision_restore_sources_summary(DecisionRestoreAvailability {
                has_base: true,
                has_ours: true,
                has_theirs: true
            })
            .as_deref(),
            Some("Restore sources available: base, ours, theirs.")
        );
        assert_eq!(
            decision_restore_sources_summary(DecisionRestoreAvailability {
                has_base: false,
                has_ours: true,
                has_theirs: false
            })
            .as_deref(),
            Some("Restore sources available: ours.")
        );
        assert_eq!(
            decision_restore_sources_summary(DecisionRestoreAvailability::default()),
            None
        );
    }
}
