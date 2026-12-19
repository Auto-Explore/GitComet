//! A submodule's name, state, parent folder, branch and checked-out commit.

use super::*;

/// What a submodule row draws, carried from the row list.
pub(super) struct SubmoduleRowData {
    pub(super) path: std::path::PathBuf,
    pub(super) status: SubmoduleStatus,
    pub(super) recorded_head: CommitId,
    pub(super) checked_out_head: Option<CommitId>,
    pub(super) branch: Option<SharedString>,
    pub(super) sync: Option<gitcomet_core::domain::SubmoduleSync>,
}

struct SubmoduleAppearance {
    glyph: &'static str,
    icon_color: gpui::Rgba,
    note: Option<(SharedString, gpui::Rgba)>,
    /// The glyph warns, and the note says of what, so the note stays.
    warns: bool,
}

impl SubmoduleAppearance {
    fn icon(&self, ctx: &SidebarRowContext, ix: usize) -> gpui::Div {
        ctx.icon_slot(
            ctx.svg_icon(self.glyph, self.icon_color, BRANCH_TREE_ICON_PX)
                .debug_selector(|| format!("submodule_glyph_{}_{ix}", self.glyph)),
        )
    }

    fn new(
        theme: AppTheme,
        status: SubmoduleStatus,
        sync: Option<gitcomet_core::domain::SubmoduleSync>,
        primary: gpui::Rgba,
    ) -> Self {
        use crate::view::submodule_state::{SubmoduleStateTone, submodule_state};
        let Some(state) = submodule_state(status, sync) else {
            return Self {
                glyph: crate::view::icons::SUBMODULE_ICON_PATH,
                icon_color: primary,
                note: None,
                warns: false,
            };
        };
        let flagged = |color| Self {
            glyph: "icons/warning.svg",
            icon_color: color,
            note: Some((state.word.clone(), color)),
            warns: true,
        };
        match state.tone {
            SubmoduleStateTone::Plain => Self {
                glyph: crate::view::icons::SUBMODULE_ICON_PATH,
                icon_color: with_alpha(
                    theme.colors.sidebar.secondary,
                    if theme.is_dark { 0.78 } else { 0.92 },
                ),
                note: Some((state.word.clone(), theme.colors.sidebar.foreground)),
                warns: false,
            },
            SubmoduleStateTone::Warning => flagged(theme.colors.sidebar.warning),
            SubmoduleStateTone::Danger => flagged(theme.colors.sidebar.danger),
        }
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

    /// One submodule; double-click opens it.
    pub(super) fn sidebar_submodule_item_row(
        this: &Self,
        ctx: &SidebarRowContext,
        slot: SidebarRowSlot,
        submodule: SubmoduleRowData,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let ix = slot.ix;
        let SubmoduleRowData {
            path,
            status,
            recorded_head,
            checked_out_head,
            branch,
            sync,
        } = submodule;
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let secondary = theme.colors.sidebar.secondary;
        let appearance = SubmoduleAppearance::new(theme, status, sync, ctx.icon_primary);
        let can_open = crate::view::repo_open::submodule_can_open(status);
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
            theme.colors.sidebar.warning
        } else {
            secondary
        };
        let context_menu_invoker: SharedString =
            format!("submodule_menu_{}_{}", repo_id.0, path.display()).into();
        let context_menu_active =
            this.active_context_menu_invoker.as_ref() == Some(&context_menu_invoker);
        let selected = this.item_selected(ctx, ix);
        let (row_style, row_state) = ctx.item_row_look(slot, selected, context_menu_active);
        let menu_key = gitcomet_extension_api::BuiltinRowKey::Submodule(path.clone());
        let row_group: SharedString = format!("submodule_row_{}_{ix}", repo_id.0).into();
        let patch = ctx.patch_for(menu_key.clone()).cloned();
        let menu = this.item_menu(ctx, ix);
        let toggle = ctx.details_toggle(slot);

        let parent = parent.map(|parent| {
            let text = components::TruncatedText::path(parent.clone(), theme.ui_text(12.5))
                .id(("submodule_parent_text", ix))
                .highlights(search_label_highlights(
                    &ctx.filter_query,
                    &parent,
                    theme.colors.sidebar.accent,
                ));
            ctx.text_note(format!("submodule_parent_{ix}"), text, cx)
        });
        // Only a loaded submodule has a HEAD to name.
        let branch_note = checked_out_head.is_some().then(|| {
            ctx.branch_note(
                format!("submodule_branch_{ix}"),
                ("submodule_branch_text", ix),
                branch.clone(),
                cx,
            )
        });
        let extension_note = patch
            .as_ref()
            .and_then(|patch| patch.detail.as_ref())
            .and_then(|detail| {
                ctx.extension_note(
                    &detail.spans,
                    format!("submodule_extension_detail_{ix}"),
                    cx,
                )
            });
        let notes = ctx.notes(extension_note, ctx.notes(parent, branch_note));
        let state = appearance
            .note
            .clone()
            .map(|(word, color)| ctx.state_note(format!("submodule_state_note_{ix}"), word, color));
        let name_color = if selected {
            selected_branch_label_color(theme)
        } else if status == SubmoduleStatus::NotInitialized {
            secondary
        } else {
            theme.colors.sidebar.foreground
        };
        let name_text = submodule_name_text(ctx, ix, &name, name_color, cx);
        // The word under a warning glyph says what it warns of, so it stays.
        let name_and_notes = match state {
            Some(state) if appearance.warns => {
                ctx.name_kept_state_notes(&name, name_text, state, notes)
            }
            state => ctx.name_state_notes(name_text, state, notes),
        };
        let spans = patch.as_ref().and_then(|patch| {
            ctx.trailing_spans(&patch.trailing, format!("submodule_extension_spans_{ix}"))
        });
        let line = ctx.status_line(
            ctx.label_floor(&name),
            name_and_notes,
            spans.map(IntoElement::into_any_element),
        );
        let sha = sha.map(|sha| {
            div()
                .debug_selector(move || format!("submodule_sha_{ix}"))
                .whitespace_nowrap()
                .font_family(crate::view::UI_MONOSPACE_FONT_FAMILY)
                .text_size(theme.ui_text(12.5))
                .text_color(sha_color)
                .child(sha)
        });

        let repo_workdir_for_open = ctx.repo_workdir.clone();
        let path_for_open = path.clone();
        div()
            .id(("submodule_item", ix))
            .debug_selector(move || format!("submodule_row_{ix}"))
            .relative()
            .size_full()
            .flex()
            .items_center()
            .gap(ctx.part_gap())
            .pl(ctx.leading_pad())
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
            .child(ctx.item_icon(
                appearance.icon(ctx, ix),
                toggle.as_ref(),
                row_group.clone(),
                None,
            ))
            .child(line)
            .child(ctx.end_or_actions(
                format!("submodule_end_{ix}_actions"),
                row_group.clone(),
                sha,
                context_menu_active,
                ctx.entry_open(slot),
                menu.clone().invoked_by(context_menu_invoker.clone()),
                Some(menu_key.clone()),
                cx,
            ))
            .on_activate(
                false,
                controls::ControlActivation::Composite,
                cx.listener(move |this, e: &ClickEvent, window, cx| {
                    let click = controls::RowClick::from_event(e);
                    if click == Some(controls::RowClick::Single) {
                        this.select_submodule(&path_for_open, cx);
                        if let Some(toggle) = &toggle {
                            this.click_row_details(toggle, cx);
                        }
                    }
                    if click != Some(controls::RowClick::Double) || !can_open {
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

/// The row's name, with the filter's matches highlighted.
fn submodule_name_text(
    ctx: &SidebarRowContext,
    ix: usize,
    name: &SharedString,
    color: gpui::Rgba,
    cx: &mut gpui::Context<SidebarPaneView>,
) -> gpui::Div {
    let theme = ctx.theme;
    div()
        .debug_selector(move || format!("submodule_label_{ix}"))
        .min_w(px(0.0))
        .overflow_hidden()
        .child(
            components::TruncatedText::new(name.clone(), theme.ui_text(13.5))
                .id(("submodule_name_text", ix))
                .highlights(search_label_highlights(
                    &ctx.filter_query,
                    name,
                    theme.colors.sidebar.accent,
                ))
                // Explicit: TruncatedText's deferred measure misses ancestor colours.
                .text_color(color)
                .render(cx),
        )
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
    let muted = theme.colors.sidebar.secondary;
    let warning = theme.colors.sidebar.warning;
    let danger = theme.colors.sidebar.danger;
    let path = &submodule.path;
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let mut tooltip = RichTooltip::default()
        .icon(
            crate::view::icons::SUBMODULE_ICON_PATH,
            SubmoduleAppearance::new(theme, submodule.status, submodule.sync, icon_primary)
                .icon_color,
        )
        .text(name, TooltipTone::Title)
        .line()
        .text(path.display().to_string(), TooltipTone::Muted);
    let (icon, color, text) = match submodule.status {
        SubmoduleStatus::UpToDate => (
            "icons/circle_check.svg",
            theme.colors.sidebar.success,
            "Checked out at the recorded commit".to_owned(),
        ),
        SubmoduleStatus::NotInitialized => (
            crate::view::icons::SUBMODULE_ICON_PATH,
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
    for (icon, line) in crate::view::submodule_state::submodule_sync_lines(submodule.sync) {
        tooltip = tooltip
            .line()
            .icon(icon, warning)
            .text(line, TooltipTone::Color(warning));
    }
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
            nested: false,
            sync: None,
        }
    }

    #[test]
    fn submodule_glyphs_keep_unloaded_rows_dim_and_problems_visible() {
        let theme = AppTheme::gitcomet_dark();
        let appearance = |status| {
            super::SubmoduleAppearance::new(theme, status, None, theme.colors.sidebar.foreground)
        };
        let ready = appearance(SubmoduleStatus::UpToDate);
        let unloaded = appearance(SubmoduleStatus::NotInitialized);
        assert_eq!(ready.glyph, "icons/submodule.svg");
        assert_eq!(unloaded.glyph, ready.glyph);
        assert!(unloaded.icon_color.alpha < ready.icon_color.alpha);
        assert_eq!(
            appearance(SubmoduleStatus::MergeConflict).glyph,
            "icons/warning.svg"
        );
    }

    #[test]
    fn the_tooltip_explains_the_status_heads_branch_and_url() {
        let theme = AppTheme::gitcomet_dark();
        let primary = theme.colors.sidebar.foreground;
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
