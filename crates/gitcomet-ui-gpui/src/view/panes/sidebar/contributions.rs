use super::*;
use crate::kit::click::PointerClickExt as _;
use crate::kit::interaction::{self as controls, ControlInteractionExt as _};
use crate::view::branch_sidebar::EXTENSION_SECTION_KEY_PREFIX;
use crate::view::rows::sidebar::branch_rows::SidebarRowContext;
use crate::view::sidebar_presentation::ContributedSections;
use gitcomet_extension_api::{
    BuiltinSection, HostedAction, RepositoryHandle, RepositoryViewContext, SectionOverride,
    SidebarDecorator, SidebarOverrides, SidebarProvider, SidebarSectionRows,
};
use std::rc::Rc;

/// What a contributed section without an icon of its own shows.
const CONTRIBUTED_SECTION_ICON_PATH: &str = "icons/box.svg";

pub(super) struct SidebarContributions {
    providers: Vec<(gitcomet_extension_api::ContributionId, SidebarProvider)>,
    decorators: Vec<(gitcomet_extension_api::ContributionId, SidebarDecorator)>,
    revisions: Vec<u64>,
    repository: Option<(RepoId, u64)>,
    sections: Vec<SidebarSectionRows>,
    /// Sections drawn in a built-in section's place, by index into `sections`.
    replacing: Vec<(BuiltinSection, usize)>,
    /// Every decorator's changes, combined as `SidebarOverrides::extend` says.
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
    /// Asks the extensions for their sections and overrides again when a
    /// signal or the repository moved, and says whether it did.
    ///
    /// Reads the window's root view for its host, so never call it from
    /// inside the root's own update or render.
    pub(in crate::view) fn sync_contributed_rows(&mut self, cx: &mut gpui::Context<Self>) -> bool {
        if !self.update_contributed_rows(cx) {
            return false;
        }
        self.dispatch_sidebar_data_request_if_needed(cx);
        true
    }

    /// Asks the extensions again: which of their sections this pane lists
    /// follows the panel it draws.
    pub(super) fn forget_contributed_rows(&mut self) {
        if let Some(contributions) = &mut self.contributions {
            contributions.repository = None;
        }
    }

    pub(super) fn awaiting_section_overrides(&self, repo: &RepoState) -> bool {
        self.contributions.as_ref().is_some_and(|c| {
            !c.decorators.is_empty() && c.repository != Some((repo.id, repo.lifetime()))
        })
    }

    pub(super) fn section_overridden(&self, section: BuiltinSection) -> bool {
        self.contributions
            .as_ref()
            .is_some_and(|c| c.overrides.sections.contains_key(&section))
    }

    fn update_contributed_rows(&mut self, cx: &App) -> bool {
        let lists_sections = self.dock.draws_branches_panel();
        let Some(providers) = &mut self.contributions else {
            return false;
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
            return false;
        }
        providers.repository = repository;
        providers.revisions = providers.signal_revisions().collect();
        providers.sections.clear();
        providers.replacing.clear();
        providers.overrides = Rc::default();
        providers.revision += 1;
        // An override can hide or replace the current item without a store update.
        self.section_locator_cache.get_mut().take();
        if repo.is_none() {
            return true;
        }
        let Some(context) = self.repository_view_context(cx) else {
            return true;
        };
        let Some(providers) = &mut self.contributions else {
            return true;
        };
        for (id, provider) in providers.providers.iter().filter(|_| lists_sections) {
            crate::view::perf::extension_dispatch();
            for section in (provider.sections)(&context, cx) {
                push_section(&mut providers.sections, id, section);
            }
        }
        let mut overrides = SidebarOverrides::default();
        let mut owners = FxHashMap::default();
        for (id, decorator) in &providers.decorators {
            crate::view::perf::extension_dispatch();
            let changes = (decorator.overrides)(&context, cx);
            owners.extend(changes.sections.keys().map(|builtin| (*builtin, id)));
            overrides.extend(changes);
        }
        // Materialize only the winning replacements. Even an empty section
        // can contribute groups, a caption and a visibility setting.
        for (builtin, change) in &overrides.sections {
            if let SectionOverride::Replace(section) = change {
                let ix = push_section(
                    &mut providers.sections,
                    owners[builtin],
                    (**section).clone(),
                );
                providers.replacing.push((*builtin, ix));
            }
        }
        providers.overrides = Rc::new(overrides);
        true
    }

    /// The collapsed rail's icons, top to bottom: the sections of the branch
    /// list in the user's order, contributed ones among the built-in ones, then
    /// Files. A section an extension hid has no icon, and one it replaced
    /// shows the replacement's.
    pub(in crate::view) fn collapsed_sidebar_items(&self) -> Vec<CollapsedSidebarItem> {
        use crate::view::sidebar_presentation::RailSection;
        let repo = self.active_repo();
        let builtins: Vec<SidebarSection> = self
            .sidebar_preferences
            .section_order
            .sections()
            .into_iter()
            .filter(|section| section.is_available(repo))
            .filter(|section| !self.section_is_hidden(&CollapsedSidebarSection::Builtin(*section)))
            .collect();
        let mut items: Vec<CollapsedSidebarItem> = match &self.contributions {
            Some(contributions) => {
                let listed: Vec<BuiltinSection> =
                    builtins.iter().map(|section| section.builtin()).collect();
                crate::view::sidebar_presentation::rail_sections(
                    &listed,
                    contributions.sections(),
                    &self.sidebar_preferences.section_order,
                )
                .into_iter()
                .filter_map(|listed| match listed {
                    RailSection::Builtin(wanted) => builtins
                        .iter()
                        .find(|section| section.builtin() == wanted)
                        .map(|section| section.rail_item()),
                    RailSection::Contributed(section) => {
                        let data = contributions.sections.get(section)?;
                        if self
                            .sidebar_preferences
                            .hidden_sections
                            .contains(data.id.as_ref())
                        {
                            return None;
                        }
                        Some(CollapsedSidebarItem {
                            section: CollapsedSidebarSection::Contributed(data.id.clone()),
                            icon: self.contributed_section_icon(section),
                            title: data.title.clone(),
                            element_id: format!("collapsed_sidebar_icon_contribution_{section}")
                                .into(),
                        })
                    }
                })
                .collect()
            }
            None => builtins.iter().map(|section| section.rail_item()).collect(),
        };
        if self.dock.tabs.files {
            items.extend(CollapsedSidebarSection::Files.builtin_item());
        }
        items
    }

    /// Whether the user hid this section in Settings or from its header menu.
    pub(super) fn section_is_hidden(&self, section: &CollapsedSidebarSection) -> bool {
        section
            .storage_key()
            .is_some_and(|key| self.sidebar_preferences.hidden_sections.contains(key))
    }

    /// The title over a section's rows in the rail's popover.
    pub(in crate::view) fn collapsed_section_title(
        &self,
        section: &CollapsedSidebarSection,
    ) -> SharedString {
        self.collapsed_sidebar_items()
            .into_iter()
            .find(|item| item.section == *section)
            .map(|item| item.title)
            .unwrap_or_default()
    }

    /// The icon a contributed section's header and rail entry draw: its own,
    /// or the one contributed tabs without an icon use.
    pub(in crate::view) fn contributed_section_icon(&self, section: usize) -> SharedString {
        self.contributions
            .as_ref()
            .and_then(|contributions| contributions.sections.get(section))
            .and_then(|data| data.icon.clone())
            .unwrap_or_else(|| CONTRIBUTED_SECTION_ICON_PATH.into())
    }

    /// What a click on a contributed section's header runs, if its extension
    /// gave it something other than scrolling to do.
    pub(in crate::view) fn contributed_section_header_action(
        &self,
        section: usize,
    ) -> Option<HostedAction> {
        self.contributions
            .as_ref()
            .and_then(|contributions| contributions.sections.get(section))
            .and_then(|data| data.header_action.clone())
    }

    /// What every extension's sidebar callback is told: this window and its
    /// active repository.
    fn repository_view_context(&self, cx: &App) -> Option<RepositoryViewContext> {
        let repo = self
            .state
            .active_repo
            .and_then(|id| self.state.repos.iter().find(|repo| repo.id == id))?;
        let host = self
            .root_view
            .read_with(cx, |root, _| {
                root.extension_window
                    .as_ref()
                    .map(|extension| extension.host())
            })
            .ok()
            .flatten()?;
        Some(RepositoryViewContext {
            repository: RepositoryHandle::new(
                host.id(),
                repo.id,
                repo.lifetime(),
                repo.spec.workdir.clone(),
            ),
            window: host,
        })
    }

    /// The decorators' entries for a built-in row's menu, asked on the
    /// right-click; each decorator's apart from the next.
    pub(in crate::view) fn extension_row_menu(
        &self,
        key: gitcomet_extension_api::BuiltinRowKey,
        cx: &App,
    ) -> Vec<gitcomet_extension_api::HostedMenuItem> {
        let Some(contributions) = &self.contributions else {
            return Vec::new();
        };
        let menus: Vec<_> = contributions
            .decorators
            .iter()
            .filter_map(|(_, decorator)| decorator.row_menu.clone())
            .collect();
        if menus.is_empty() {
            return Vec::new();
        }
        let Some(context) = self.repository_view_context(cx) else {
            return Vec::new();
        };
        let mut items = Vec::new();
        for menu in menus {
            crate::view::perf::extension_dispatch();
            let more = menu(&context, &key, cx);
            if more.is_empty() {
                continue;
            }
            if !items.is_empty() {
                items.push(gitcomet_extension_api::HostedMenuItem::Separator);
            }
            items.extend(more);
        }
        items
    }

    pub(in crate::view) fn sidebar_overrides(&self) -> Option<Rc<SidebarOverrides>> {
        self.contributions
            .as_ref()
            .map(|contributions| Rc::clone(&contributions.overrides))
    }

    pub(super) fn contributed_row_data(
        &self,
        section: usize,
        group: Option<usize>,
        row: usize,
    ) -> Option<&gitcomet_extension_api::SidebarRow> {
        let section = self.contributions.as_ref()?.sections.get(section)?;
        match group {
            Some(group) => section.groups.get(group)?.rows.get(row),
            None => section.rows.get(row),
        }
    }

    pub(in crate::view) fn contributed_row(
        &self,
        ctx: &SidebarRowContext,
        section: usize,
        group: Option<usize>,
        row: usize,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let Some(data) = self.contributed_row_data(section, group, row) else {
            return div().into_any_element();
        };
        let id = match group {
            Some(group) => format!("sidebar_contribution_{section}_g{group}_{row}"),
            None => format!("sidebar_contribution_{section}_{row}"),
        };
        Self::extension_row(ctx, id, data, usize::from(group.is_some()), cx)
    }

    /// A contributed group's line: its chevron and label, quieter than a
    /// header, toggling the rows under it.
    pub(in crate::view) fn contributed_group(
        &self,
        ctx: &SidebarRowContext,
        ix: usize,
        label: SharedString,
        collapsed: bool,
        collapse_key: SharedString,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = ctx.theme;
        div()
            .id(("sidebar_contribution_group", ix))
            .debug_selector(move || format!("sidebar_contribution_group_{ix}"))
            .h(ctx.row_height())
            .w_full()
            .pl(ctx.leading_pad())
            .pr(ctx.trailing_pad())
            .flex()
            .items_center()
            .gap(ctx.part_gap())
            .text_size(theme.ui_text(13.5))
            .text_color(theme.colors.sidebar.secondary)
            .child(ctx.header_chevron_slot(collapsed))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(label),
            )
            .control_interaction(
                controls::InteractionStyle::new(theme),
                controls::InteractionState::default(),
            )
            .on_activate(
                false,
                if self.collapsed_popover_section.is_some() {
                    controls::ControlActivation::Action
                } else {
                    controls::ControlActivation::Composite
                },
                cx.listener(move |view, _, _, cx| {
                    view.toggle_active_repo_collapse_key(collapse_key.clone(), cx);
                }),
            )
            .into_any_element()
    }

    /// What an empty contributed section says, quietly, in place of rows.
    pub(in crate::view) fn contributed_caption(
        ctx: &SidebarRowContext,
        ix: usize,
        text: SharedString,
    ) -> AnyElement {
        let theme = ctx.theme;
        div()
            .id(("sidebar_contribution_caption", ix))
            .debug_selector(move || format!("sidebar_contribution_caption_{ix}"))
            .h(ctx.row_height())
            .w_full()
            .pl(ctx.label_indent_px())
            .pr(ctx.trailing_pad())
            .flex()
            .items_center()
            .text_size(theme.ui_text(12.5))
            .text_color(theme.colors.sidebar.muted)
            .child(
                div()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(text.clone()),
            )
            // A caption longer than the sidebar is wide reads in full here.
            .gitcomet_tooltip(theme, text)
            .into_any_element()
    }

    /// An extension's row: a contributed one, or one drawn in a built-in
    /// row's place. One line: its icon, label and detail as a note, its
    /// trailing spans as status, then its time, which a "⋮" for its menu
    /// takes the place of on hover.
    pub(in crate::view) fn extension_row(
        ctx: &SidebarRowContext,
        id: String,
        data: &gitcomet_extension_api::SidebarRow,
        depth: usize,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = ctx.theme;
        let line = &data.line;
        let action = line.action.clone();
        let secondary = line.secondary_action.clone();
        let menu = line.menu.clone();
        let menu_invoker: SharedString = format!("{id}_menu").into();
        let menu_open = ctx.active_menu() == Some(&menu_invoker);
        let selector = id.clone();
        let open_selector = format!("{id}_open");
        let row_group: SharedString = format!("{id}_group").into();
        let (content, time) = ctx.contributed_line(&id, data, cx);
        let time_selector = format!("{id}_time");
        // The selector is on the drawn text, which hover hides.
        let time = time.map(|at| {
            div().flex_none().child(
                div()
                    .debug_selector(move || time_selector.clone())
                    .whitespace_nowrap()
                    .text_size(theme.ui_text(12.5))
                    .text_color(theme.colors.sidebar.muted)
                    .child(ctx.short_time(at)),
            )
        });
        // A row with a menu ends in the "⋮" that opens it, in its time's
        // place while the pointer is on the row, as built-in rows do.
        let end = match menu.clone() {
            Some(menu) => {
                let invoker = menu_invoker.clone();
                Some(ctx.end_or_menu_button(
                    format!("{id}_time_actions"),
                    row_group.clone(),
                    time,
                    menu_open,
                    false,
                    move |this, e, window, cx| {
                        let items = menu(cx);
                        if items.is_empty() {
                            return;
                        }
                        crate::view::gitcomet_view_requests::open_hosted_menu_deferred(
                            this.root_view.clone(),
                            items,
                            invoker.clone(),
                            e.position(),
                            window,
                            cx,
                        );
                    },
                    cx,
                ))
            }
            None => time,
        };
        div()
            .id(SharedString::from(id))
            .debug_selector(move || selector.clone())
            .group(row_group)
            .relative()
            .size_full()
            .pl(ctx.indent_px(depth))
            .pr(ctx.trailing_pad())
            .flex()
            .items_center()
            .gap(ctx.part_gap())
            .when_some(line.icon.clone(), |row, icon| {
                row.child(ctx.tinted_icon_slot(icon, ctx.icon_tone_color(line.icon_tone)))
            })
            .child(content.when(menu_open, |content| {
                content.debug_selector(move || open_selector.clone())
            }))
            .children(end)
            .when_some(line.tooltip.clone(), |row, tooltip| {
                row.gitcomet_tooltip(theme, tooltip)
            })
            .control_interaction(
                controls::InteractionStyle::new(theme),
                controls::InteractionState::default().open(menu_open),
            )
            .on_activate(
                false,
                controls::ControlActivation::Composite,
                move |event: &ClickEvent, _, cx| {
                    if !event.standard_click() {
                        return;
                    }
                    if let Some(clicked) =
                        clicked_action(event.click_count(), &action, secondary.as_ref())
                    {
                        clicked.invoke(cx);
                    }
                },
            )
            .when_some(menu, |row, menu| {
                row.on_pointer_click(
                    MouseButton::Right,
                    cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        let items = menu(cx);
                        if items.is_empty() {
                            return;
                        }
                        crate::view::gitcomet_view_requests::open_hosted_menu_deferred(
                            this.root_view.clone(),
                            items,
                            menu_invoker.clone(),
                            e.position,
                            window,
                            cx,
                        );
                    }),
                )
            })
            .into_any_element()
    }
}

/// What a click of `count` runs on a contributed row: its action on the
/// first click, its secondary action on the second click of a double click,
/// and nothing on any further click.
fn clicked_action<'a>(
    count: usize,
    action: &'a HostedAction,
    secondary: Option<&'a HostedAction>,
) -> Option<&'a HostedAction> {
    match (count, secondary) {
        (0 | 1, _) => Some(action),
        (2, Some(secondary)) => Some(secondary),
        _ => None,
    }
}

/// Adds a provider's or decorator's section under its contribution's id and
/// returns its index.
fn push_section(
    sections: &mut Vec<SidebarSectionRows>,
    id: &gitcomet_extension_api::ContributionId,
    mut section: SidebarSectionRows,
) -> usize {
    section.id = format!("{EXTENSION_SECTION_KEY_PREFIX}{id}/{}", section.id).into();
    if let Some(files) = &section.files {
        section.rows.extend(files.rows());
    }
    sections.push(section);
    sections.len() - 1
}
