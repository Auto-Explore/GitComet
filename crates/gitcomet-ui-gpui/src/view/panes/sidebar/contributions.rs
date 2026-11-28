use super::*;
use crate::kit::interaction::{self as controls, ControlInteractionExt as _};
use crate::view::rows::sidebar::branch_rows::SidebarRowContext;
use crate::view::sidebar_presentation::ContributedSections;
use gitcomet_extension_api::{
    BuiltinSection, RepositoryHandle, RepositoryViewContext, SectionOverride, SidebarDecorator,
    SidebarOverrides, SidebarProvider, SidebarSectionRows,
};
use std::rc::Rc;

pub(super) struct SidebarContributions {
    providers: Vec<(gitcomet_extension_api::ContributionId, SidebarProvider)>,
    decorators: Vec<(gitcomet_extension_api::ContributionId, SidebarDecorator)>,
    revisions: Vec<u64>,
    repository: Option<(RepoId, u64)>,
    sections: Vec<SidebarSectionRows>,
    /// Sections drawn in a built-in section's place, by index into `sections`.
    replacing: Vec<(BuiltinSection, usize)>,
    /// Every decorator's changes, later registrations over earlier ones.
    overrides: Rc<SidebarOverrides>,
    /// Bumped on every rebuild of the above; the presentation splices them
    /// into the sidebar again only when it moves.
    revision: u64,
}

impl SidebarContributions {
    pub(super) fn new(cx: &App) -> Option<Self> {
        let registry = crate::view::extension_host::registry(cx)?;
        if registry.sidebar_providers().is_empty() && registry.sidebar_decorators().is_empty() {
            return None;
        }
        Some(Self {
            providers: registry.sidebar_providers().to_vec(),
            decorators: registry.sidebar_decorators().to_vec(),
            revisions: Vec::new(),
            repository: None,
            sections: Vec::new(),
            replacing: Vec::new(),
            overrides: Rc::default(),
            revision: 0,
        })
    }

    pub(super) fn sections(&self) -> ContributedSections<'_> {
        ContributedSections {
            revision: self.revision,
            sections: &self.sections,
            replacing: &self.replacing,
            overrides: &self.overrides,
        }
    }

    fn signal_revisions(&self) -> impl Iterator<Item = u64> + '_ {
        self.providers
            .iter()
            .map(|(_, provider)| provider.signal.revision())
            .chain(
                self.decorators
                    .iter()
                    .map(|(_, decorator)| decorator.signal.revision()),
            )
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
            && providers
                .signal_revisions()
                .eq(providers.revisions.iter().copied())
        {
            return;
        }
        providers.repository = repository;
        providers.revisions = providers.signal_revisions().collect();
        providers.sections.clear();
        providers.replacing.clear();
        providers.overrides = Rc::default();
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
            for section in (provider.sections)(&context, cx) {
                push_section(&mut providers.sections, id, section);
            }
        }
        let mut overrides = SidebarOverrides::default();
        for (id, decorator) in &providers.decorators {
            crate::view::perf::extension_dispatch();
            let changes = (decorator.overrides)(&context, cx);
            for (builtin, change) in &changes.sections {
                // A later decorator's change to the same section wins; an
                // empty section is never drawn.
                if let Some(at) = providers
                    .replacing
                    .iter()
                    .position(|(replaced, _)| replaced == builtin)
                {
                    let (_, superseded) = providers.replacing.remove(at);
                    providers.sections[superseded].rows.clear();
                }
                if let SectionOverride::Replace(section) = change {
                    let ix = push_section(&mut providers.sections, id, section.clone());
                    providers.replacing.push((*builtin, ix));
                }
            }
            overrides.extend(changes);
        }
        providers.overrides = Rc::new(overrides);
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

    pub(in crate::view) fn sidebar_overrides(&self) -> Option<Rc<SidebarOverrides>> {
        self.contributions
            .as_ref()
            .map(|contributions| Rc::clone(&contributions.overrides))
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
        Self::extension_row(
            ctx,
            format!("sidebar_contribution_{section}_{row}"),
            data,
            cx,
        )
    }

    /// An extension's row: a contributed one, or one drawn in a built-in
    /// row's place.
    pub(in crate::view) fn extension_row(
        ctx: &SidebarRowContext,
        id: String,
        data: &gitcomet_extension_api::SidebarRow,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = AppTheme::current(cx);
        let line = &data.line;
        let action = line.action.clone();
        let secondary = line.secondary_action.clone();
        let selector = id.clone();
        let detail_selector = format!("{id}_detail");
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
            .children(ctx.trailing_spans(&line.trailing, format!("{id}_spans")));
        let detail = data
            .detail
            .as_ref()
            .map(|detail| ctx.detail_line(&detail.spans, detail_selector));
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

/// Adds a provider's or decorator's section under its contribution's id and
/// returns its index.
fn push_section(
    sections: &mut Vec<SidebarSectionRows>,
    id: &gitcomet_extension_api::ContributionId,
    mut section: SidebarSectionRows,
) -> usize {
    section.id = format!("section:extension:{id}/{}", section.id).into();
    if let Some(files) = &section.files {
        section.rows.extend(files.rows());
    }
    sections.push(section);
    sections.len() - 1
}
