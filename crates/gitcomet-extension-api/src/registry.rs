//! Collecting, validating, and freezing extension declarations.

use crate::contributions::{
    AbortHook, BottomPanelDescriptor, CanvasOverlayDescriptor, ChromeDescriptor, CloseGuard,
    CommandDescriptor, CommitBoxItemDescriptor, CrashReportAction, CrashReportDismiss,
    DetailsTabDescriptor, MenuLocation, RefMenuItemDescriptor, RepositoryEntryGate,
    RepositoryViewDescriptor, SettingsPageDescriptor, SidebarTabDescriptor, StatusItemDescriptor,
    UpdateCheckAction, WindowGateDescriptor,
};
use crate::id::{ContributionId, ExtensionId};
use crate::navigation::HistoryVisitHandler;
use crate::{BarItemLocation, BuiltinBarItem, Extension, HistoryAnnotator};
use gitcomet_core::auth::provided::GitCredentialProvider;
use gitcomet_ui_kit::gpui::{KeyBindingContextPredicate, SharedString};
use gitcomet_ui_kit::modifiers::parse_keystroke;
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt;
use std::rc::Rc;

#[derive(Clone)]
struct CrashReportActions {
    review: CrashReportAction,
    dismiss: Option<CrashReportDismiss>,
}

/// A declaration the host refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistrationError {
    pub extension: String,
    pub message: String,
}

impl fmt::Display for RegistrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.extension, self.message)
    }
}

impl std::error::Error for RegistrationError {}

#[derive(Clone)]
pub struct KeyBindingDeclaration {
    pub keystrokes: SharedString,
    pub command: ContributionId,
    /// The GPUI key context the binding applies in; `None` for the window.
    pub context: Option<SharedString>,
}

#[derive(Clone)]
pub struct MenuItemDeclaration {
    pub location: MenuLocation,
    pub command: ContributionId,
}

#[cfg(test)]
mod key_context_contract {
    use gitcomet_ui_kit::gpui::{KeyBindingContextPredicate, KeyContext};

    #[test]
    fn not_excludes_text_input_at_every_depth() {
        let predicate = KeyBindingContextPredicate::parse("RepositoryView && !TextInput").unwrap();
        let view = KeyContext::parse("RepositoryView").unwrap();
        let input = KeyContext::parse("TextInput").unwrap();
        assert!(predicate.eval(std::slice::from_ref(&view)));
        assert!(!predicate.eval(&[view.clone(), input.clone()]));
        assert!(!predicate.eval(&[input, view]));
    }
}

/// Collects one extension's declarations. Invalid names are recorded and
/// reported when the host builds the [`Registry`].
pub struct Registrar {
    extension: ExtensionId,
    bar_item_locations: Vec<(BuiltinBarItem, BarItemLocation)>,
    repository_views: Vec<(ContributionId, RepositoryViewDescriptor)>,
    bottom_panels: Vec<(ContributionId, BottomPanelDescriptor)>,
    canvas_overlays: Vec<(ContributionId, CanvasOverlayDescriptor)>,
    details_tabs: Vec<(ContributionId, DetailsTabDescriptor)>,
    sidebar_tabs: Vec<(ContributionId, SidebarTabDescriptor)>,
    history_annotators: Vec<(ContributionId, HistoryAnnotator)>,
    history_visit_handlers: Vec<(ContributionId, HistoryVisitHandler)>,
    sidebar_providers: Vec<(ContributionId, crate::SidebarProvider)>,
    sidebar_decorators: Vec<(ContributionId, crate::SidebarDecorator)>,
    repository_tab_decorators: Vec<(ContributionId, crate::RepositoryTabDecorator)>,
    edition_strip: Vec<(ContributionId, ChromeDescriptor)>,
    title_bar_brand: Vec<(ContributionId, ChromeDescriptor)>,
    status_items: Vec<(ContributionId, StatusItemDescriptor)>,
    commit_box_items: Vec<(ContributionId, CommitBoxItemDescriptor)>,
    settings_pages: Vec<(ContributionId, SettingsPageDescriptor)>,
    commands: Vec<(ContributionId, CommandDescriptor)>,
    key_bindings: Vec<KeyBindingDeclaration>,
    menu_items: Vec<MenuItemDeclaration>,
    ref_menu_items: Vec<(ContributionId, RefMenuItemDescriptor)>,
    assets: Vec<(String, &'static [u8])>,
    entry_gates: Vec<(ContributionId, RepositoryEntryGate)>,
    window_gates: Vec<(ContributionId, WindowGateDescriptor)>,
    close_guards: Vec<(ContributionId, CloseGuard)>,
    abort_hooks: Vec<(ContributionId, AbortHook)>,
    startup_workflows: Vec<(ContributionId, crate::StartupWorkflow)>,
    crash_report_actions: Vec<(ContributionId, CrashReportActions)>,
    update_check_actions: Vec<(ContributionId, UpdateCheckAction)>,
    git_credential_providers: Vec<(ContributionId, GitCredentialProvider)>,
    repository_sources: Vec<(ContributionId, crate::RepositorySource)>,
    names_history_places: bool,
    errors: Vec<String>,
}

impl Registrar {
    fn new(extension: ExtensionId) -> Self {
        Self {
            extension,
            bar_item_locations: Vec::new(),
            repository_views: Vec::new(),
            bottom_panels: Vec::new(),
            canvas_overlays: Vec::new(),
            details_tabs: Vec::new(),
            sidebar_tabs: Vec::new(),
            history_annotators: Vec::new(),
            history_visit_handlers: Vec::new(),
            sidebar_providers: Vec::new(),
            sidebar_decorators: Vec::new(),
            repository_tab_decorators: Vec::new(),
            edition_strip: Vec::new(),
            title_bar_brand: Vec::new(),
            status_items: Vec::new(),
            commit_box_items: Vec::new(),
            settings_pages: Vec::new(),
            commands: Vec::new(),
            key_bindings: Vec::new(),
            menu_items: Vec::new(),
            ref_menu_items: Vec::new(),
            assets: Vec::new(),
            entry_gates: Vec::new(),
            window_gates: Vec::new(),
            close_guards: Vec::new(),
            abort_hooks: Vec::new(),
            startup_workflows: Vec::new(),
            crash_report_actions: Vec::new(),
            update_check_actions: Vec::new(),
            git_credential_providers: Vec::new(),
            repository_sources: Vec::new(),
            names_history_places: false,
            errors: Vec::new(),
        }
    }

    pub fn extension(&self) -> &ExtensionId {
        &self.extension
    }

    /// Moves a host-owned control to another chrome row. The owner still
    /// supplies its state, visibility and handlers. Each item can be placed
    /// once across all extensions; conflicting declarations fail registration.
    ///
    /// ```
    /// # fn register(registrar: &mut gitcomet_extension_api::Registrar) {
    /// use gitcomet_extension_api::{BarItemLocation, BuiltinBarItem};
    /// registrar.place_bar_item(BuiltinBarItem::Terminal, BarItemLocation::StatusBarEnd);
    /// # }
    /// ```
    pub fn place_bar_item(&mut self, item: BuiltinBarItem, location: BarItemLocation) -> &mut Self {
        self.bar_item_locations.push((item, location));
        self
    }

    /// Makes Back and Forward name History beside the repository of each of
    /// its places, as they name every other repository view. Without it a
    /// History place lists under its repository alone, which is enough
    /// while History is the only view.
    pub fn name_history_places(&mut self) -> &mut Self {
        self.names_history_places = true;
        self
    }

    fn id(&mut self, local: impl Into<Cow<'static, str>>) -> Option<ContributionId> {
        match self.extension.contribution(local) {
            Ok(id) => Some(id),
            Err(error) => {
                self.errors.push(error.to_string());
                None
            }
        }
    }

    pub fn window_gate(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        descriptor: WindowGateDescriptor,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.window_gates.push((id, descriptor));
        }
        self
    }

    pub fn repository_view(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        descriptor: RepositoryViewDescriptor,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.repository_views.push((id, descriptor));
        }
        self
    }

    pub fn bottom_panel(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        descriptor: BottomPanelDescriptor,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.bottom_panels.push((id, descriptor));
        }
        self
    }

    /// Registers a view an extension can show over a repository's main
    /// canvas with [`WindowHost::show_canvas_overlay`](crate::WindowHost::show_canvas_overlay).
    pub fn canvas_overlay(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        descriptor: CanvasOverlayDescriptor,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.canvas_overlays.push((id, descriptor));
        }
        self
    }

    /// Registers a tab in a repository panel. Both areas use the same
    /// descriptor, view scoping, lifetime and validation.
    pub fn panel_tab(
        &mut self,
        area: crate::PanelArea,
        local: impl Into<Cow<'static, str>>,
        descriptor: crate::PanelTabDescriptor,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            match area {
                crate::PanelArea::Details => self.details_tabs.push((id, descriptor)),
                crate::PanelArea::Sidebar => self.sidebar_tabs.push((id, descriptor)),
            }
        }
        self
    }

    pub fn details_tab(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        descriptor: DetailsTabDescriptor,
    ) -> &mut Self {
        self.panel_tab(crate::PanelArea::Details, local, descriptor)
    }

    pub fn sidebar_tab(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        descriptor: SidebarTabDescriptor,
    ) -> &mut Self {
        self.panel_tab(crate::PanelArea::Sidebar, local, descriptor)
    }

    pub fn sidebar_provider(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        provider: crate::SidebarProvider,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.sidebar_providers.push((id, provider));
        }
        self
    }

    pub fn sidebar_decorator(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        decorator: crate::SidebarDecorator,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.sidebar_decorators.push((id, decorator));
        }
        self
    }

    pub fn repository_tab_decorator(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        decorator: crate::RepositoryTabDecorator,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.repository_tab_decorators.push((id, decorator));
        }
        self
    }

    pub fn history_annotator(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        provider: HistoryAnnotator,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.history_annotators.push((id, provider));
        }
        self
    }

    pub fn history_visit_handler(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        handler: HistoryVisitHandler,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.history_visit_handlers.push((id, handler));
        }
        self
    }

    pub fn edition_strip(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        descriptor: ChromeDescriptor,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.edition_strip.push((id, descriptor));
        }
        self
    }

    pub fn title_bar_brand(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        descriptor: ChromeDescriptor,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.title_bar_brand.push((id, descriptor));
        }
        self
    }

    pub fn status_item(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        descriptor: StatusItemDescriptor,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.status_items.push((id, descriptor));
        }
        self
    }

    pub fn commit_box_item(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        descriptor: CommitBoxItemDescriptor,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.commit_box_items.push((id, descriptor));
        }
        self
    }

    pub fn settings_page(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        descriptor: SettingsPageDescriptor,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.settings_pages.push((id, descriptor));
        }
        self
    }

    pub fn command(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        descriptor: CommandDescriptor,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.commands.push((id, descriptor));
        }
        self
    }

    /// Binds `keystrokes` (GPUI syntax, e.g. `secondary-shift-r`) to one of
    /// this extension's commands.
    pub fn key_binding(
        &mut self,
        keystrokes: impl Into<SharedString>,
        command: impl Into<Cow<'static, str>>,
        context: Option<SharedString>,
    ) -> &mut Self {
        if let Some(command) = self.id(command) {
            self.key_bindings.push(KeyBindingDeclaration {
                keystrokes: keystrokes.into(),
                command,
                context,
            });
        }
        self
    }

    /// Lists one of this extension's commands in `location`.
    pub fn menu_item(
        &mut self,
        location: MenuLocation,
        command: impl Into<Cow<'static, str>>,
    ) -> &mut Self {
        if let Some(command) = self.id(command) {
            self.menu_items
                .push(MenuItemDeclaration { location, command });
        }
        self
    }

    /// Adds an entry to every branch menu and, unless it is
    /// [`RefMenuItemDescriptor::branches_only`], every commit menu; it
    /// receives the branch or commit the menu was opened on.
    pub fn ref_menu_item(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        descriptor: RefMenuItemDescriptor,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.ref_menu_items.push((id, descriptor));
        }
        self
    }

    /// Serves `bytes` at `extensions/<extension id>/<path>` through the
    /// window's asset source (for `svg()`/`img()` paths).
    pub fn asset(&mut self, path: &str, bytes: &'static [u8]) -> &mut Self {
        let clean = !path.is_empty()
            && !path.starts_with('/')
            && path.split('/').all(|part| !part.is_empty() && part != "..");
        if clean {
            self.assets
                .push((format!("extensions/{}/{path}", self.extension), bytes));
        } else {
            self.errors
                .push(format!("asset path {path:?} must be relative without `..`"));
        }
        self
    }

    pub fn repository_entry_gate(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        gate: RepositoryEntryGate,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.entry_gates.push((id, gate));
        }
        self
    }

    /// Runs once in a normal cold launch, before saved workspaces are read.
    /// Focused tool windows and forwarded requests do not run this workflow.
    pub fn startup_workflow(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        workflow: crate::StartupWorkflow,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.startup_workflows.push((id, workflow));
        }
        self
    }

    /// Replaces the crash banner's browser action with a native review flow.
    /// At most one extension may provide it. The action remains available
    /// without a repository or a satisfied window gate, and receives no raw log.
    pub fn crash_report_action(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        action: CrashReportAction,
    ) -> &mut Self {
        self.register_crash_report_actions(
            local,
            CrashReportActions {
                review: action,
                dismiss: None,
            },
        )
    }

    /// Also clears private evidence for an explicitly dismissed, identified session.
    pub fn crash_report_action_with_dismiss(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        review: CrashReportAction,
        dismiss: CrashReportDismiss,
    ) -> &mut Self {
        self.register_crash_report_actions(
            local,
            CrashReportActions {
                review,
                dismiss: Some(dismiss),
            },
        )
    }

    fn register_crash_report_actions(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        actions: CrashReportActions,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.crash_report_actions.push((id, actions));
        }
        self
    }

    /// Runs "Check for updates" (the application menu, the in-window app menu
    /// and the command palette) instead of the host's own check, and enables it
    /// for a product whose identity names no update source. At most one
    /// extension may provide it. The host's startup check, its setting and
    /// `GITCOMET_NO_UPDATE_CHECK` stay the host's: they follow the identity's
    /// update source alone and do not reach this check.
    pub fn update_check(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        action: UpdateCheckAction,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.update_check_actions.push((id, action));
        }
        self
    }

    pub fn git_credential_provider(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        provider: GitCredentialProvider,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.git_credential_providers.push((id, provider));
        }
        self
    }

    /// Repositories listed on Home. At most one extension may register a
    /// source.
    pub fn repository_source(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        source: crate::RepositorySource,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.repository_sources.push((id, source));
        }
        self
    }

    pub fn close_guard(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        guard: CloseGuard,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.close_guards.push((id, guard));
        }
        self
    }

    pub fn abort_hook(
        &mut self,
        local: impl Into<Cow<'static, str>>,
        hook: AbortHook,
    ) -> &mut Self {
        if let Some(id) = self.id(local) {
            self.abort_hooks.push((id, hook));
        }
        self
    }
}

/// The validated, frozen set of every extension's contributions, in
/// registration order.
#[derive(Clone, Default)]
pub struct Registry {
    instances: Vec<Rc<dyn Extension>>,
    extensions: Vec<ExtensionId>,
    bar_item_locations: Vec<(BuiltinBarItem, BarItemLocation)>,
    repository_views: Vec<(ContributionId, RepositoryViewDescriptor)>,
    bottom_panels: Vec<(ContributionId, BottomPanelDescriptor)>,
    canvas_overlays: Vec<(ContributionId, CanvasOverlayDescriptor)>,
    details_tabs: Vec<(ContributionId, DetailsTabDescriptor)>,
    sidebar_tabs: Vec<(ContributionId, SidebarTabDescriptor)>,
    history_annotators: Vec<(ContributionId, HistoryAnnotator)>,
    history_visit_handlers: Vec<(ContributionId, HistoryVisitHandler)>,
    sidebar_providers: Vec<(ContributionId, crate::SidebarProvider)>,
    sidebar_decorators: Vec<(ContributionId, crate::SidebarDecorator)>,
    repository_tab_decorators: Vec<(ContributionId, crate::RepositoryTabDecorator)>,
    edition_strip: Vec<(ContributionId, ChromeDescriptor)>,
    title_bar_brand: Vec<(ContributionId, ChromeDescriptor)>,
    status_items: Vec<(ContributionId, StatusItemDescriptor)>,
    commit_box_items: Vec<(ContributionId, CommitBoxItemDescriptor)>,
    settings_pages: Vec<(ContributionId, SettingsPageDescriptor)>,
    commands: Vec<(ContributionId, CommandDescriptor)>,
    key_bindings: Vec<KeyBindingDeclaration>,
    menu_items: Vec<MenuItemDeclaration>,
    ref_menu_items: Vec<(ContributionId, RefMenuItemDescriptor)>,
    assets: Vec<(String, &'static [u8])>,
    entry_gates: Vec<(ContributionId, RepositoryEntryGate)>,
    window_gates: Vec<(ContributionId, WindowGateDescriptor)>,
    close_guards: Vec<(ContributionId, CloseGuard)>,
    abort_hooks: Vec<(ContributionId, AbortHook)>,
    startup_workflows: Vec<(ContributionId, crate::StartupWorkflow)>,
    crash_report_actions: Vec<(ContributionId, CrashReportActions)>,
    update_check_actions: Vec<(ContributionId, UpdateCheckAction)>,
    git_credential_providers: Vec<(ContributionId, GitCredentialProvider)>,
    repository_sources: Vec<(ContributionId, crate::RepositorySource)>,
    names_history_places: bool,
}

impl Registry {
    /// Registers `extensions` in order and validates the result: extension
    /// ids, contribution ids per kind, and asset paths must be unique, and key
    /// bindings and menu items must name a declared command.
    pub fn build(extensions: Vec<Box<dyn Extension>>) -> Result<Self, Vec<RegistrationError>> {
        let mut registry = Self::default();
        let mut errors = Vec::new();
        let mut error = |extension: &ExtensionId, message: String| {
            errors.push(RegistrationError {
                extension: extension.to_string(),
                message,
            })
        };
        let mut seen_extensions = BTreeSet::new();
        let mut placed_bar_items = BTreeSet::new();
        for extension in extensions {
            let extension: Rc<dyn Extension> = Rc::from(extension);
            let id = extension.id();
            if !seen_extensions.insert(id.clone()) {
                error(&id, "registered twice".to_string());
                continue;
            }
            let mut registrar = Registrar::new(id.clone());
            extension.register(&mut registrar);
            for message in std::mem::take(&mut registrar.errors) {
                error(&id, message);
            }
            for (item, location) in std::mem::take(&mut registrar.bar_item_locations) {
                if placed_bar_items.insert(item) {
                    registry.bar_item_locations.push((item, location));
                } else {
                    error(&id, format!("bar item {item:?} is placed twice"));
                }
            }
            registry.extensions.push(id.clone());
            registry.instances.push(extension);
            registry.absorb(registrar);
        }

        for (kind, id) in registry.duplicate_contributions() {
            error(id.extension(), format!("{kind} {id} is declared twice"));
        }
        let mut asset_paths = BTreeSet::new();
        for (path, _) in &registry.assets {
            if !asset_paths.insert(path) {
                let extension = registry
                    .extensions
                    .iter()
                    .find(|id| path.starts_with(&format!("extensions/{id}/")))
                    .cloned();
                if let Some(extension) = extension {
                    error(&extension, format!("asset {path} is declared twice"));
                }
            }
        }
        for (slot, ids) in [
            (
                "crash_report_action",
                provider_ids(&registry.crash_report_actions),
            ),
            ("update_check", provider_ids(&registry.update_check_actions)),
            (
                "git_credential_provider",
                provider_ids(&registry.git_credential_providers),
            ),
            (
                "repository_source",
                provider_ids(&registry.repository_sources),
            ),
            ("edition_strip", provider_ids(&registry.edition_strip)),
            ("title_bar_brand", provider_ids(&registry.title_bar_brand)),
        ] {
            for id in ids.into_iter().skip(1) {
                error(id.extension(), format!("{slot} has more than one provider"));
            }
        }
        let commands: BTreeSet<&ContributionId> =
            registry.commands.iter().map(|(id, _)| id).collect();
        for binding in &registry.key_bindings {
            if !commands.contains(&binding.command) {
                error(
                    binding.command.extension(),
                    format!("key binding names unknown command {}", binding.command),
                );
            }
            for keystroke in binding.keystrokes.split_whitespace() {
                if parse_keystroke(keystroke).is_err() {
                    error(
                        binding.command.extension(),
                        format!("key binding {:?} does not parse", binding.keystrokes),
                    );
                }
            }
            if let Some(context) = &binding.context
                && KeyBindingContextPredicate::parse(context).is_err()
            {
                error(
                    binding.command.extension(),
                    format!("key binding context {context:?} does not parse"),
                );
            }
        }
        for item in &registry.menu_items {
            if !commands.contains(&item.command) {
                error(
                    item.command.extension(),
                    format!("menu item names unknown command {}", item.command),
                );
            }
        }

        if errors.is_empty() {
            Ok(registry)
        } else {
            Err(errors)
        }
    }

    /// Each contribution id declared more than once, with its kind.
    fn duplicate_contributions(&self) -> Vec<(&'static str, &ContributionId)> {
        fn duplicates<'a>(
            ids: impl Iterator<Item = &'a ContributionId>,
        ) -> Vec<&'a ContributionId> {
            let mut seen = BTreeSet::new();
            ids.filter(|id| !seen.insert(*id)).collect()
        }
        [
            (
                "window gate",
                duplicates(self.window_gates.iter().map(|(id, _)| id)),
            ),
            (
                "repository view",
                duplicates(self.repository_views.iter().map(|(id, _)| id)),
            ),
            (
                "bottom panel",
                duplicates(self.bottom_panels.iter().map(|(id, _)| id)),
            ),
            (
                "canvas overlay",
                duplicates(self.canvas_overlays.iter().map(|(id, _)| id)),
            ),
            (
                "details tab",
                duplicates(self.details_tabs.iter().map(|(id, _)| id)),
            ),
            (
                "sidebar tab",
                duplicates(self.sidebar_tabs.iter().map(|(id, _)| id)),
            ),
            (
                "history annotator",
                duplicates(self.history_annotators.iter().map(|(id, _)| id)),
            ),
            (
                "history visit handler",
                duplicates(self.history_visit_handlers.iter().map(|(id, _)| id)),
            ),
            (
                "sidebar provider",
                duplicates(self.sidebar_providers.iter().map(|(id, _)| id)),
            ),
            (
                "sidebar decorator",
                duplicates(self.sidebar_decorators.iter().map(|(id, _)| id)),
            ),
            (
                "repository tab decorator",
                duplicates(self.repository_tab_decorators.iter().map(|(id, _)| id)),
            ),
            (
                "status item",
                duplicates(self.status_items.iter().map(|(id, _)| id)),
            ),
            (
                "commit box item",
                duplicates(self.commit_box_items.iter().map(|(id, _)| id)),
            ),
            (
                "settings page",
                duplicates(self.settings_pages.iter().map(|(id, _)| id)),
            ),
            (
                "command",
                duplicates(self.commands.iter().map(|(id, _)| id)),
            ),
            (
                "ref menu item",
                duplicates(self.ref_menu_items.iter().map(|(id, _)| id)),
            ),
            (
                "entry gate",
                duplicates(self.entry_gates.iter().map(|(id, _)| id)),
            ),
            (
                "startup workflow",
                duplicates(self.startup_workflows.iter().map(|(id, _)| id)),
            ),
            (
                "close guard",
                duplicates(self.close_guards.iter().map(|(id, _)| id)),
            ),
            (
                "abort hook",
                duplicates(self.abort_hooks.iter().map(|(id, _)| id)),
            ),
        ]
        .into_iter()
        .flat_map(|(kind, dupes)| dupes.into_iter().map(move |id| (kind, id)))
        .collect()
    }

    /// Appends one extension's contributions after those registered before it.
    fn absorb(&mut self, registrar: Registrar) {
        self.repository_views.extend(registrar.repository_views);
        self.bottom_panels.extend(registrar.bottom_panels);
        self.canvas_overlays.extend(registrar.canvas_overlays);
        self.details_tabs.extend(registrar.details_tabs);
        self.sidebar_tabs.extend(registrar.sidebar_tabs);
        self.history_annotators.extend(registrar.history_annotators);
        self.history_visit_handlers
            .extend(registrar.history_visit_handlers);
        self.sidebar_providers.extend(registrar.sidebar_providers);
        self.sidebar_decorators.extend(registrar.sidebar_decorators);
        self.repository_tab_decorators
            .extend(registrar.repository_tab_decorators);
        self.edition_strip.extend(registrar.edition_strip);
        self.crash_report_actions
            .extend(registrar.crash_report_actions);
        self.update_check_actions
            .extend(registrar.update_check_actions);
        self.git_credential_providers
            .extend(registrar.git_credential_providers);
        self.repository_sources.extend(registrar.repository_sources);
        self.title_bar_brand.extend(registrar.title_bar_brand);
        self.status_items.extend(registrar.status_items);
        self.commit_box_items.extend(registrar.commit_box_items);
        self.settings_pages.extend(registrar.settings_pages);
        self.commands.extend(registrar.commands);
        self.key_bindings.extend(registrar.key_bindings);
        self.menu_items.extend(registrar.menu_items);
        self.ref_menu_items.extend(registrar.ref_menu_items);
        self.assets.extend(registrar.assets);
        self.entry_gates.extend(registrar.entry_gates);
        self.window_gates.extend(registrar.window_gates);
        self.close_guards.extend(registrar.close_guards);
        self.abort_hooks.extend(registrar.abort_hooks);
        self.startup_workflows.extend(registrar.startup_workflows);
        self.names_history_places |= registrar.names_history_places;
    }

    /// Nothing registered: the host allocates no extension state or tasks.
    pub fn is_empty(&self) -> bool {
        self.extensions.is_empty()
    }

    pub fn extensions(&self) -> &[ExtensionId] {
        &self.extensions
    }

    /// The chosen placement, falling back to the upstream layout.
    pub fn bar_item_location(&self, item: BuiltinBarItem) -> BarItemLocation {
        self.bar_item_locations
            .iter()
            .find_map(|(placed, location)| (*placed == item).then_some(*location))
            .unwrap_or_else(|| item.default_location())
    }

    /// Whether an extension asked Back and Forward to name History.
    pub fn names_history_places(&self) -> bool {
        self.names_history_places
    }

    pub fn bar_item_locations(&self) -> &[(BuiltinBarItem, BarItemLocation)] {
        &self.bar_item_locations
    }

    #[doc(hidden)]
    pub fn instances(&self) -> &[Rc<dyn Extension>] {
        &self.instances
    }

    pub fn window_gates(&self) -> &[(ContributionId, WindowGateDescriptor)] {
        &self.window_gates
    }

    pub fn repository_views(&self) -> &[(ContributionId, RepositoryViewDescriptor)] {
        &self.repository_views
    }

    pub fn bottom_panels(&self) -> &[(ContributionId, BottomPanelDescriptor)] {
        &self.bottom_panels
    }

    pub fn canvas_overlays(&self) -> &[(ContributionId, CanvasOverlayDescriptor)] {
        &self.canvas_overlays
    }

    pub fn details_tabs(&self) -> &[(ContributionId, DetailsTabDescriptor)] {
        &self.details_tabs
    }

    pub fn sidebar_tabs(&self) -> &[(ContributionId, SidebarTabDescriptor)] {
        &self.sidebar_tabs
    }

    pub fn sidebar_providers(&self) -> &[(ContributionId, crate::SidebarProvider)] {
        &self.sidebar_providers
    }

    pub fn sidebar_decorators(&self) -> &[(ContributionId, crate::SidebarDecorator)] {
        &self.sidebar_decorators
    }

    /// In registration order; the last that answers for a repository wins.
    pub fn repository_tab_decorators(&self) -> &[(ContributionId, crate::RepositoryTabDecorator)] {
        &self.repository_tab_decorators
    }

    pub fn history_annotators(&self) -> &[(ContributionId, HistoryAnnotator)] {
        &self.history_annotators
    }

    pub fn history_visit_handlers(&self) -> &[(ContributionId, HistoryVisitHandler)] {
        &self.history_visit_handlers
    }

    /// The crash banner's native report-review action, when provided.
    pub fn crash_report_action(&self) -> Option<&CrashReportAction> {
        self.crash_report_actions
            .first()
            .map(|(_, actions)| &actions.review)
    }

    /// Private evidence cleanup paired with the registered review provider.
    pub fn crash_report_dismiss(&self) -> Option<&CrashReportDismiss> {
        self.crash_report_actions
            .first()
            .and_then(|(_, actions)| actions.dismiss.as_ref())
    }

    /// The product's own update check, when provided.
    pub fn update_check_action(&self) -> Option<&UpdateCheckAction> {
        self.update_check_actions.first().map(|(_, action)| action)
    }

    pub fn git_credential_provider(&self) -> Option<&GitCredentialProvider> {
        self.git_credential_providers
            .first()
            .map(|(_, provider)| provider)
    }

    pub fn repository_source(&self) -> Option<&crate::RepositorySource> {
        self.repository_sources.first().map(|(_, source)| source)
    }

    pub fn edition_strip(&self) -> Option<&ChromeDescriptor> {
        self.edition_strip.first().map(|(_, descriptor)| descriptor)
    }

    pub fn title_bar_brand(&self) -> Option<&ChromeDescriptor> {
        self.title_bar_brand
            .first()
            .map(|(_, descriptor)| descriptor)
    }

    pub fn status_items(&self) -> &[(ContributionId, StatusItemDescriptor)] {
        &self.status_items
    }

    pub fn commit_box_items(&self) -> &[(ContributionId, CommitBoxItemDescriptor)] {
        &self.commit_box_items
    }

    pub fn settings_pages(&self) -> &[(ContributionId, SettingsPageDescriptor)] {
        &self.settings_pages
    }

    pub fn commands(&self) -> &[(ContributionId, CommandDescriptor)] {
        &self.commands
    }

    pub fn command(&self, id: &ContributionId) -> Option<&CommandDescriptor> {
        self.commands
            .iter()
            .find_map(|(command, descriptor)| (command == id).then_some(descriptor))
    }

    pub fn key_bindings(&self) -> &[KeyBindingDeclaration] {
        &self.key_bindings
    }

    pub fn menu_items(&self, location: MenuLocation) -> impl Iterator<Item = &MenuItemDeclaration> {
        self.menu_items
            .iter()
            .filter(move |item| item.location == location)
    }

    /// Branch and commit menu entries, in registration order.
    pub fn ref_menu_items(&self) -> &[(ContributionId, RefMenuItemDescriptor)] {
        &self.ref_menu_items
    }

    pub fn asset(&self, path: &str) -> Option<&'static [u8]> {
        self.assets
            .iter()
            .find_map(|(asset, bytes)| (asset == path).then_some(*bytes))
    }

    pub fn asset_paths(&self) -> impl Iterator<Item = &str> {
        self.assets.iter().map(|(path, _)| path.as_str())
    }

    /// Every asset as `(path, bytes)`, in registration order.
    pub fn assets(&self) -> &[(String, &'static [u8])] {
        &self.assets
    }

    pub fn entry_gates(&self) -> &[(ContributionId, RepositoryEntryGate)] {
        &self.entry_gates
    }

    pub fn startup_workflows(&self) -> &[(ContributionId, crate::StartupWorkflow)] {
        &self.startup_workflows
    }

    pub fn close_guards(&self) -> &[(ContributionId, CloseGuard)] {
        &self.close_guards
    }

    pub fn abort_hooks(&self) -> &[(ContributionId, AbortHook)] {
        &self.abort_hooks
    }
}

/// The contributors to a slot that takes one provider, in registration order.
fn provider_ids<T>(slot: &[(ContributionId, T)]) -> Vec<&ContributionId> {
    slot.iter().map(|(id, _)| id).collect()
}

#[cfg(test)]
mod tests;
