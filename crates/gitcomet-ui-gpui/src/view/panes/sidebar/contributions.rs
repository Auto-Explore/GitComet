use super::*;
use crate::kit::interaction::{self as controls, ControlInteractionExt as _};
use crate::view::rows::sidebar::branch_rows::SidebarRowContext;
use crate::view::sidebar_presentation::ContributedSections;
use gitcomet_extension_api::{
    RepositoryHandle, RepositoryViewContext, SidebarProvider, SidebarSectionRows, SidebarSpan,
    SidebarTone,
};

pub(super) struct SidebarContributions {
    providers: Vec<(gitcomet_extension_api::ContributionId, SidebarProvider)>,
    revisions: Vec<u64>,
    repository: Option<(RepoId, u64)>,
    sections: Vec<SidebarSectionRows>,
    /// Bumped on every rebuild of `sections`; the presentation splices them
    /// into the sidebar again only when it moves.
    revision: u64,
}

impl SidebarContributions {
    pub(super) fn new(cx: &App) -> Option<Self> {
        let registry = crate::view::extension_host::registry(cx)?;
        if registry.sidebar_providers().is_empty() {
            return None;
        }
        Some(Self {
            providers: registry.sidebar_providers().to_vec(),
            revisions: Vec::new(),
            repository: None,
            sections: Vec::new(),
            revision: 0,
        })
    }

    pub(super) fn sections(&self) -> ContributedSections<'_> {
        ContributedSections {
            revision: self.revision,
            sections: &self.sections,
        }
    }
}

impl SidebarPaneView {
    pub(super) fn sync_contributed_rows(&mut self, cx: &App) {
        let Some(providers) = &mut self.contributions else {
            return;
        };
        let repo = self
            .state
            .active_repo
            .and_then(|id| self.state.repos.iter().find(|repo| repo.id == id));
        let repository = repo.map(|repo| (repo.id, repo.lifetime()));
        if providers.repository == repository
            && providers.revisions.len() == providers.providers.len()
            && providers
                .providers
                .iter()
                .zip(&providers.revisions)
                .all(|((_, provider), rev)| provider.signal.revision() == *rev)
        {
            return;
        }
        providers.repository = repository;
        providers.revisions = providers
            .providers
            .iter()
            .map(|(_, provider)| provider.signal.revision())
            .collect();
        providers.sections.clear();
        providers.revision += 1;
        let Some(repo) = repo else {
            return;
        };
        let Ok(Some(host)) = self.root_view.read_with(cx, |root, _| {
            root.extension_window
                .as_ref()
                .map(|extension| extension.host())
        }) else {
            return;
        };
        let context = RepositoryViewContext {
            repository: RepositoryHandle::new(
                host.id(),
                repo.id,
                repo.lifetime(),
                repo.spec.workdir.clone(),
            ),
            window: host,
        };
        for (id, provider) in &providers.providers {
            crate::view::perf::extension_dispatch();
            for mut section in (provider.sections)(&context, cx) {
                section.id = format!("section:extension:{id}/{}", section.id).into();
                if let Some(files) = &section.files {
                    section.rows.extend(files.rows());
                }
                providers.sections.push(section);
            }
        }
    }

    pub(in crate::view) fn contributed_header(
        &self,
        ctx: &SidebarRowContext,
        section: usize,
        title: SharedString,
        collapsed: bool,
        collapse_key: SharedString,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        div()
            .id(("sidebar_contribution_header", section))
            .debug_selector(move || format!("sidebar_contribution_header_{section}"))
            .h(ctx.row_height())
            .pl(ctx.header_indent_px())
            .pr(ctx.trailing_pad())
            .flex()
            .items_center()
            .gap(ctx.gap())
            // Sized like the built-in section headers and rows.
            .text_size(AppTheme::current(cx).ui_text(14.0))
            .font_weight(gpui::FontWeight::MEDIUM)
            .child(ctx.header_chevron_slot(collapsed))
            .child(title)
            .control_interaction(
                controls::InteractionStyle::new(AppTheme::current(cx)),
                controls::InteractionState::default(),
            )
            .on_activate(
                false,
                controls::ControlActivation::Action,
                cx.listener(move |view, _, _, cx| {
                    view.toggle_active_repo_collapse_key(collapse_key.clone(), cx);
                }),
            )
            .into_any_element()
    }

    pub(in crate::view) fn contributed_row(
        &self,
        ctx: &SidebarRowContext,
        section: usize,
        row: usize,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let Some(data) = self
            .contributions
            .as_ref()
            .and_then(|p| p.sections.get(section))
            .and_then(|s| s.rows.get(row))
        else {
            return div().into_any_element();
        };
        let theme = AppTheme::current(cx);
        let line = &data.line;
        let action = line.action.clone();
        let secondary = line.secondary_action.clone();
        let id = format!("sidebar_contribution_{section}_{row}");
        let selector = id.clone();
        let label_line = div()
            .flex()
            .items_center()
            .gap(ctx.gap())
            .min_w(px(0.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(line.label.clone()),
            )
            .when_some(line.mark.clone(), |row, mark| {
                row.child(crate::view::hosted::row_mark(
                    &mark,
                    ui_scale::UiScale::current(cx),
                ))
            })
            .children(sidebar_spans(ctx, &line.trailing));
        let detail = data.detail.as_ref().map(|detail| {
            div()
                .debug_selector(move || format!("sidebar_contribution_detail_{section}_{row}"))
                .h(sidebar_detail_line_height(ctx.ui_scale_percent))
                .line_height(sidebar_detail_line_height(ctx.ui_scale_percent))
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                .flex()
                .items_center()
                .gap(ctx.gap())
                .min_w(px(0.0))
                .overflow_hidden()
                .children(sidebar_spans(ctx, &detail.spans))
        });
        div()
            .id(SharedString::from(id))
            .debug_selector(move || selector.clone())
            .size_full()
            .pl(ctx.leaf_indent_px())
            .pr(ctx.trailing_pad())
            .flex()
            .items_center()
            .gap(ctx.gap())
            .text_size(theme.ui_text(14.0))
            .when_some(line.icon.clone(), |row, icon| {
                row.child(ctx.named_icon_slot(icon))
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .child(label_line)
                    .children(detail),
            )
            .when_some(line.tooltip.clone(), |row, tooltip| {
                row.gitcomet_tooltip(theme, tooltip)
            })
            .control_interaction(
                controls::InteractionStyle::new(theme),
                controls::InteractionState::default(),
            )
            .on_activate(
                false,
                controls::ControlActivation::Composite,
                move |event: &ClickEvent, _, cx| {
                    if !event.standard_click() {
                        return;
                    }
                    match (&secondary, event.click_count()) {
                        (Some(secondary), count) if count >= 2 => secondary.invoke(cx),
                        _ => action.invoke(cx),
                    }
                },
            )
            .into_any_element()
    }
}

/// Spans laid out left to right; text truncates before icons, marks and
/// times do.
fn sidebar_spans(ctx: &SidebarRowContext, spans: &[SidebarSpan]) -> Vec<AnyElement> {
    let theme = ctx.theme;
    spans
        .iter()
        .map(|span| match span {
            SidebarSpan::Text { text, tone } => div()
                .min_w(px(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(tone_color(theme, *tone))
                .child(text.clone())
                .into_any_element(),
            SidebarSpan::Icon { path, tone } => ctx
                .tinted_icon_slot(path.clone(), tone_color(theme, *tone))
                .into_any_element(),
            SidebarSpan::Mark(mark) => div()
                .flex_none()
                .child(crate::view::hosted::row_mark(
                    mark,
                    ui_scale::UiScale::from_percent(ctx.ui_scale_percent)
                        .with_appearance(theme.metrics),
                ))
                .into_any_element(),
            SidebarSpan::Time(at) => {
                let secs = at
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |since| since.as_secs() as i64);
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .child(date_time::format_relative_time(secs, ctx.now))
                    .into_any_element()
            }
            _ => div().into_any_element(),
        })
        .collect()
}

fn tone_color(theme: AppTheme, tone: SidebarTone) -> gpui::Rgba {
    match tone {
        SidebarTone::Secondary => theme.colors.foreground.secondary,
        SidebarTone::Muted => theme.colors.foreground.disabled,
        SidebarTone::Accent => theme.colors.accent.foreground,
        SidebarTone::Success => theme.colors.status.success.foreground,
        SidebarTone::Warning => theme.colors.status.warning.foreground,
        SidebarTone::Danger => theme.colors.status.danger.foreground,
        _ => theme.colors.foreground.primary,
    }
}
