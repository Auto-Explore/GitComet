//! Submodule rows: the folder name and status, then where it lives, the commit
//! it has checked out and the branch.

use super::*;

/// What a submodule row draws, carried from the row list.
pub(super) struct SubmoduleRowData {
    pub(super) path: std::path::PathBuf,
    pub(super) status: SubmoduleStatus,
    pub(super) recorded_head: CommitId,
    pub(super) checked_out_head: Option<CommitId>,
    pub(super) branch: Option<SharedString>,
}

/// A status's pill text, or `None` when there is nothing to flag.
fn status_badge(status: SubmoduleStatus) -> Option<&'static str> {
    match status {
        SubmoduleStatus::NotInitialized => Some("Not loaded"),
        SubmoduleStatus::HeadMismatch => Some("Head mismatch"),
        SubmoduleStatus::MergeConflict => Some("Conflict"),
        SubmoduleStatus::MissingMapping => Some("Missing mapping"),
        SubmoduleStatus::Unknown(_) => Some("Unknown"),
        SubmoduleStatus::UpToDate => None,
    }
}

/// The box icon's colour for a status, shared by the row and its tooltip.
fn status_icon_color(theme: AppTheme, status: SubmoduleStatus, primary: gpui::Rgba) -> gpui::Rgba {
    match status {
        SubmoduleStatus::NotInitialized => with_alpha(
            theme.colors.foreground.secondary,
            if theme.is_dark { 0.78 } else { 0.92 },
        ),
        SubmoduleStatus::HeadMismatch => theme.colors.status.warning.foreground,
        SubmoduleStatus::MergeConflict | SubmoduleStatus::MissingMapping => {
            theme.colors.status.danger.foreground
        }
        SubmoduleStatus::UpToDate | SubmoduleStatus::Unknown(_) => primary,
    }
}

/// The first `len` characters of a commit id, or `None` for the all-zero id
/// a conflicted or missing gitlink reports.
fn short_sha(id: &CommitId, len: usize) -> Option<&str> {
    let short = id.as_ref().get(..len).unwrap_or(id.as_ref());
    short.bytes().any(|b| b != b'0').then_some(short)
}

/// The row's SHA is as long as the log's.
const ROW_SHA_LEN: usize = 8;

impl SidebarPaneView {
    /// The submodules placeholder, with a Load button when loading is deferred.
    pub(super) fn sidebar_submodule_placeholder_row(
        ctx: &SidebarRowContext,
        ix: usize,
        message: SharedString,
        can_load: bool,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let inner = div()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .line_clamp(1)
                    .whitespace_nowrap()
                    .child(message),
            )
            .when(can_load, |row| {
                row.child(
                    components::Button::new(
                        format!("submodule_placeholder_load_{}", repo_id.0),
                        "Load",
                    )
                    .borderless()
                    .on_click(theme, cx, move |this, _e, _window, _cx| {
                        this.store.dispatch(Msg::LoadSubmodules { repo_id });
                    }),
                )
            });
        ctx.placeholder_card("submodule_placeholder", ix, inner)
            .into_any_element()
    }

    /// One submodule on two lines; double-click opens it.
    pub(super) fn sidebar_submodule_item_row(
        this: &Self,
        ctx: &SidebarRowContext,
        slot: SidebarRowSlot,
        submodule: SubmoduleRowData,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let SidebarRowSlot { ix, row_style, .. } = slot;
        let SubmoduleRowData {
            path,
            status,
            recorded_head,
            checked_out_head,
            branch,
        } = submodule;
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let secondary = theme.colors.foreground.secondary;
        let icon_color = status_icon_color(theme, status, ctx.icon_primary);
        let badge_label = status_badge(status);
        let can_open = !matches!(
            status,
            SubmoduleStatus::NotInitialized
                | SubmoduleStatus::MergeConflict
                | SubmoduleStatus::MissingMapping
        );
        let name: SharedString = path
            .file_name()
            .map_or_else(
                || path.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            )
            .into();
        let parent: Option<SharedString> = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(|parent| this.cached_path_display(parent));
        // The commit it has, or without a checkout the one it should have.
        let shown_head = checked_out_head.as_ref().unwrap_or(&recorded_head);
        let sha: Option<SharedString> =
            short_sha(shown_head, ROW_SHA_LEN).map(|sha| sha.to_owned().into());
        let sha_color = if status == SubmoduleStatus::HeadMismatch {
            theme.colors.status.warning.foreground
        } else {
            secondary
        };
        let context_menu_invoker: SharedString =
            format!("submodule_menu_{}_{}", repo_id.0, path.display()).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let row_state = components::InteractiveRowState::default().open(context_menu_active);
        let menu_key = gitcomet_extension_api::BuiltinRowKey::Submodule(path.clone());
        let row_group: SharedString = format!("submodule_row_{}_{ix}", repo_id.0).into();
        let patch = ctx.patch_for(menu_key.clone()).cloned();
        let menu =
            PopoverKind::submodule(repo_id, SubmodulePopoverKind::Menu { path: path.clone() });

        let name_line = div()
            .min_w(px(0.0))
            .flex()
            .items_center()
            .overflow_hidden()
            .gap(ctx.px(5.0))
            .child(
                div()
                    .debug_selector(move || format!("submodule_label_{ix}"))
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .child(
                        components::TruncatedText::new(name.clone(), theme.ui_text(14.0))
                            .id(("submodule_name_text", ix))
                            .highlights(search_label_highlights(
                                &ctx.filter_query,
                                &name,
                                theme.colors.accent.foreground,
                            ))
                            // Explicit: TruncatedText's deferred measure misses ancestor colours.
                            .text_color(theme.colors.foreground.primary)
                            .render(cx),
                    ),
            )
            .when_some(badge_label, |line, badge_label| {
                let invoker = format!("status_{context_menu_invoker}").into();
                line.child(
                    div()
                        .id(("submodule_status", ix))
                        .debug_selector(move || format!("submodule_status_{ix}"))
                        .flex_none()
                        .flex()
                        .items_center()
                        .px(ctx.px(4.0))
                        .rounded(px(theme.radii.pill))
                        .border_1()
                        .border_color(with_alpha(
                            secondary,
                            if theme.is_dark { 0.32 } else { 0.24 },
                        ))
                        .bg(with_alpha(
                            theme.colors.surface.panel,
                            if theme.is_dark { 0.9 } else { 0.7 },
                        ))
                        .text_size(theme.ui_text(11.0))
                        .text_color(secondary)
                        .when(ctx.active_menu() == Some(&invoker), |badge| {
                            let open = crate::view::lane_colors::ChipColors::menu_open(theme);
                            badge
                                .bg(open.bg)
                                .border_color(open.border)
                                .text_color(theme.colors.foreground.emphasis)
                        })
                        .on_pointer_click(
                            MouseButton::Right,
                            sidebar_menu_click(
                                menu.clone().invoked_by(invoker),
                                Some(menu_key.clone()),
                                cx,
                            ),
                        )
                        .child(badge_label),
                )
            });
        let name_line = match &patch {
            Some(patch) => name_line.children(
                ctx.trailing_spans(&patch.trailing, format!("submodule_extension_spans_{ix}")),
            ),
            None => name_line,
        };
        let detail_line = div()
            .id(("submodule_detail", ix))
            .debug_selector(move || format!("submodule_detail_{ix}"))
            // The detail shares the row's one line and takes what the name leaves.
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .items_center()
            .gap(ctx.gap())
            .overflow_hidden()
            .text_size(theme.ui_text(12.0))
            .text_color(secondary)
            .when_some(parent, |line, parent| {
                line.child(
                    div()
                        .debug_selector(move || format!("submodule_parent_{ix}"))
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .child(
                            components::TruncatedText::path(parent.clone(), theme.ui_text(12.0))
                                .id(("submodule_parent_text", ix))
                                .highlights(search_label_highlights(
                                    &ctx.filter_query,
                                    &parent,
                                    theme.colors.accent.foreground,
                                ))
                                .text_color(secondary)
                                .render(cx),
                        ),
                )
            })
            .when_some(sha, |line, sha| {
                line.child(
                    div()
                        .debug_selector(move || format!("submodule_sha_{ix}"))
                        .flex_none()
                        .whitespace_nowrap()
                        .font_family(crate::view::UI_MONOSPACE_FONT_FAMILY)
                        .text_color(sha_color)
                        .child(sha),
                )
            })
            // Only a loaded submodule has a HEAD to name.
            .when(checked_out_head.is_some(), |line| {
                line.child(
                    div()
                        .debug_selector(move || format!("submodule_branch_{ix}"))
                        .flex()
                        .flex_shrink(1.0)
                        .min_w(px(0.0))
                        .items_center()
                        .gap(ctx.px(3.0))
                        .overflow_hidden()
                        .child(ctx.svg_icon("icons/git_branch.svg", secondary, 10.0))
                        .child(
                            components::TruncatedText::new(
                                branch.clone().unwrap_or_else(|| "detached".into()),
                                theme.ui_text(12.0),
                            )
                            .id(("submodule_branch_text", ix))
                            .text_color(secondary)
                            .render(cx),
                        ),
                )
            })
            .when_some(
                patch.as_ref().and_then(|patch| patch.detail.as_ref()),
                |line, detail| {
                    line.child(
                        ctx.detail_spans(&detail.spans, format!("submodule_extension_detail_{ix}")),
                    )
                },
            );

        let repo_workdir_for_open = ctx.repo_workdir.clone();
        let path_for_open = path.clone();
        div()
            .id(("submodule_item", ix))
            .debug_selector(move || format!("submodule_row_{ix}"))
            .relative()
            .size_full()
            .flex()
            .items_center()
            .gap(ctx.gap())
            .pl(ctx.leaf_indent_px())
            .pr(ctx.trailing_pad())
            .group(row_group.clone())
            .interactive_row(row_style, row_state)
            .gitcomet_rich_tooltip(theme, {
                // Built when the tooltip opens, from the listing at that moment.
                let sidebar = cx.weak_entity();
                let path = path.clone();
                let extension = patch.as_ref().and_then(|patch| patch.tooltip.clone());
                let primary = ctx.icon_primary;
                move |cx: &mut App| {
                    let Some(sidebar) = sidebar.upgrade() else {
                        return gitcomet_ui_kit::tooltip::RichTooltip::default();
                    };
                    let listed = sidebar.read(cx).active_repo().and_then(|repo| {
                        repo.submodules
                            .ready()?
                            .iter()
                            .find(|submodule| submodule.path == path)
                    });
                    let tooltip = match listed {
                        Some(submodule) => submodule_row_tooltip(theme, primary, submodule),
                        None => gitcomet_ui_kit::tooltip::RichTooltip::default(),
                    };
                    with_extension_tooltip_line(tooltip, extension.as_ref())
                }
            })
            .child(ctx.tree_icon_slot("icons/box.svg", icon_color, BRANCH_TREE_ICON_PX))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .gap(ctx.part_gap())
                    .child(name_line)
                    .child(detail_line),
            )
            .child(ctx.time_or_actions(
                format!("submodule_end_{ix}"),
                row_group.clone(),
                None,
                context_menu_active,
                menu.clone().invoked_by(context_menu_invoker.clone()),
                Some(menu_key.clone()),
                cx,
            ))
            .on_activate(
                false,
                controls::ControlActivation::Composite,
                cx.listener(move |_this, e: &ClickEvent, window, cx| {
                    if controls::RowClick::from_event(e) != Some(controls::RowClick::Double)
                        || !can_open
                    {
                        return;
                    }
                    let Some(base) = repo_workdir_for_open.clone() else {
                        return;
                    };
                    crate::app::open_repository_from_view(
                        cx,
                        window.window_handle().window_id(),
                        base.join(&path_for_open),
                    );
                    cx.notify();
                }),
            )
            .on_pointer_click(
                MouseButton::Right,
                sidebar_menu_click(menu.invoked_by(context_menu_invoker), Some(menu_key), cx),
            )
            .into_any_element()
    }
}

/// A submodule row's tooltip: its folder in bold over its whole path, what its
/// status means, the commit recorded for it and the one it has checked out on
/// which branch, and where it comes from.
pub(super) fn submodule_row_tooltip(
    theme: AppTheme,
    icon_primary: gpui::Rgba,
    submodule: &gitcomet_core::domain::Submodule,
) -> gitcomet_ui_kit::tooltip::RichTooltip {
    use crate::view::branch_sidebar::TOOLTIP_SHORT_SHA_LEN;
    use gitcomet_ui_kit::tooltip::{RichTooltip, TooltipTone};
    let muted = theme.colors.foreground.secondary;
    let warning = theme.colors.status.warning.foreground;
    let danger = theme.colors.status.danger.foreground;
    let path = &submodule.path;
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let mut tooltip = RichTooltip::default()
        .icon(
            "icons/box.svg",
            status_icon_color(theme, submodule.status, icon_primary),
        )
        .text(name, TooltipTone::Title)
        .line()
        .text(path.display().to_string(), TooltipTone::Muted);
    let (icon, color, text) = match submodule.status {
        SubmoduleStatus::UpToDate => (
            "icons/circle_check.svg",
            theme.colors.status.success.foreground,
            "Checked out at the recorded commit".to_owned(),
        ),
        SubmoduleStatus::NotInitialized => (
            "icons/box.svg",
            muted,
            "Not loaded; load it from its menu".to_owned(),
        ),
        SubmoduleStatus::HeadMismatch => (
            "icons/warning.svg",
            warning,
            "Checked-out commit differs from the recorded one".to_owned(),
        ),
        SubmoduleStatus::MergeConflict => (
            "icons/circle_alert.svg",
            danger,
            "Merge conflict in the submodule pointer".to_owned(),
        ),
        SubmoduleStatus::MissingMapping => (
            "icons/warning.svg",
            danger,
            "Not listed in .gitmodules".to_owned(),
        ),
        SubmoduleStatus::Unknown(marker) => (
            "icons/question.svg",
            muted,
            format!("Unknown status ‘{marker}’"),
        ),
    };
    tooltip = tooltip
        .line()
        .icon(icon, color)
        .text(text, TooltipTone::Color(color));
    if let Some(recorded) = short_sha(&submodule.recorded_head, TOOLTIP_SHORT_SHA_LEN) {
        tooltip = tooltip
            .line()
            .icon("icons/git_commit.svg", muted)
            .text("Recorded ", TooltipTone::Muted)
            .text(recorded.to_owned(), TooltipTone::Normal);
    }
    if let Some(head) = submodule.checked_out_head.as_ref() {
        tooltip = tooltip
            .line()
            .icon("icons/git_commit.svg", muted)
            .text("Checked out ", TooltipTone::Muted);
        if let Some(short) = short_sha(head, TOOLTIP_SHORT_SHA_LEN) {
            tooltip = if submodule.status == SubmoduleStatus::HeadMismatch {
                tooltip.text(short.to_owned(), TooltipTone::Color(warning))
            } else {
                tooltip.text(short.to_owned(), TooltipTone::Normal)
            };
        }
        tooltip = tooltip.text(" · ", TooltipTone::Muted);
        tooltip = match submodule.branch.as_deref() {
            Some(branch) => tooltip
                .icon("icons/git_branch.svg", muted)
                .text(branch.to_owned(), TooltipTone::Normal),
            None => tooltip.text("detached", TooltipTone::Muted),
        };
    }
    if let Some(url) = submodule.url.as_deref() {
        tooltip = tooltip
            .line()
            .icon("icons/link.svg", muted)
            .text(url.to_owned(), TooltipTone::Normal);
    }
    tooltip
}

#[cfg(test)]
mod tests {
    use super::submodule_row_tooltip;
    use crate::theme::AppTheme;
    use gitcomet_core::domain::{CommitId, Submodule, SubmoduleStatus};

    fn submodule(status: SubmoduleStatus, checked_out: Option<&str>) -> Submodule {
        Submodule {
            path: "vendor/lib".into(),
            recorded_head: CommitId("1111111aaaa".into()),
            checked_out_head: checked_out.map(|id| CommitId(id.into())),
            status,
            branch: Some("main".into()),
            url: Some("https://example.com/lib.git".into()),
        }
    }

    #[test]
    fn the_tooltip_explains_the_status_heads_branch_and_url() {
        let theme = AppTheme::gitcomet_dark();
        let primary = theme.colors.foreground.primary;
        let mismatch = submodule(SubmoduleStatus::HeadMismatch, Some("2222222bbbb"));
        assert_eq!(
            submodule_row_tooltip(theme, primary, &mismatch)
                .plain_text()
                .as_ref(),
            "lib\nvendor/lib\nChecked-out commit differs from the recorded one\n\
             Recorded 1111111\nChecked out 2222222 · main\nhttps://example.com/lib.git"
        );
        let unloaded = Submodule {
            branch: None,
            url: None,
            ..submodule(SubmoduleStatus::NotInitialized, None)
        };
        assert_eq!(
            submodule_row_tooltip(theme, primary, &unloaded)
                .plain_text()
                .as_ref(),
            "lib\nvendor/lib\nNot loaded; load it from its menu\nRecorded 1111111"
        );
    }
}
