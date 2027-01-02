//! Settings has its own weak host and lifecycle, even without a repository.
use super::*;
use gitcomet_extension_api::host::WindowHostImpl;
use gitcomet_extension_api::*;
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

pub(super) struct SettingsExtensions {
    host: Rc<SettingsHost>,
    instances: Rc<RefCell<Vec<Box<dyn WindowExtension>>>>,
    _notifications: gpui::Task<()>,
    _closed: gpui::Subscription,
}

struct SettingsHost {
    weak: Weak<Self>,
    view: gpui::WeakEntity<SettingsWindowView>,
    window: gpui::AnyWindowHandle,
    open: Cell<bool>,
    theme: Cell<AppTheme>,
    notifier: HostNotifier,
    diff_environment: crate::view::hosted::environment::DiffPaneEnvironment,
    _tooltip: Entity<TooltipHost>,
}

impl SettingsExtensions {
    pub(super) fn new(
        window: &Window,
        theme: AppTheme,
        cx: &mut gpui::Context<SettingsWindowView>,
    ) -> Option<Self> {
        let registry = crate::view::extension_host::registry(cx)?;
        let (tx, rx) = smol::channel::bounded(1);
        let notifier = HostNotifier::new(move || {
            let _ = tx.try_send(());
        });
        let pending = notifier.clone();
        let task = cx.spawn(async move |view, cx| {
            while rx.recv().await.is_ok() {
                let slots = pending.take_pending();
                if view
                    .update(cx, |view, cx| {
                        if slots & Slot::Gate.mask() != 0
                            && let Some(gates) = &mut view.window_gates
                        {
                            gates.invalidate();
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let window = window.window_handle();
        let tooltip = cx.new(|_| TooltipHost::default());
        let diff_environment = crate::view::hosted::environment::DiffPaneEnvironment {
            services: crate::view::panes::diff::services::DiffServices {
                store: crate::view::pane_store::PaneStore::read_only(),
                commands: Default::default(),
                documents: crate::view::documents::buffers::DocumentOwner::new(
                    std::sync::Weak::new(),
                    cx,
                ),
                tooltip: tooltip.downgrade(),
            },
            preferences: crate::view::hosted::environment::DiffPreferences::Fixed(
                Default::default(),
            ),
            window,
        };
        let host = Rc::new_cyclic(|weak| SettingsHost {
            weak: weak.clone(),
            view: cx.weak_entity(),
            window,
            open: Cell::new(true),
            theme: Cell::new(theme),
            notifier,
            diff_environment,
            _tooltip: tooltip,
        });
        let instances: Rc<RefCell<Vec<Box<dyn WindowExtension>>>> = Rc::default();
        let opening_host = Rc::downgrade(&host);
        let opening_instances = Rc::downgrade(&instances);
        cx.defer(move |cx| {
            let (Some(host), Some(instances)) =
                (opening_host.upgrade(), opening_instances.upgrade())
            else {
                return;
            };
            let handle = WindowHost::new(host);
            let _ = window.update(cx, |_, window, cx| {
                *instances.borrow_mut() = registry
                    .instances()
                    .iter()
                    .filter_map(|extension| {
                        crate::view::perf::extension_dispatch();
                        extension.window_opened(handle.clone(), window, cx)
                    })
                    .collect();
            });
        });
        let closing = Rc::downgrade(&host);
        let closing_instances = Rc::downgrade(&instances);
        let closed = cx.on_window_closed(move |cx, id| {
            if id == window.window_id()
                && let Some(host) = closing.upgrade()
            {
                host.open.set(false);
                host.notifier.close();
                if let Some(instances) = closing_instances.upgrade() {
                    let handle = WindowHost::new(host);
                    for instance in instances.borrow_mut().iter_mut() {
                        crate::view::perf::extension_dispatch();
                        instance.on_event(&ShellEvent::WindowClosed, &handle, cx);
                    }
                    instances.borrow_mut().clear();
                }
            }
        });
        Some(Self {
            host,
            instances,
            _notifications: task,
            _closed: closed,
        })
    }
    pub(super) fn host(&self) -> WindowHost {
        WindowHost::new(self.host.clone())
    }
    pub(super) fn set_theme(&self, theme: AppTheme, cx: &mut App) {
        if self.host.theme.replace(theme) == theme {
            return;
        }
        let instances = Rc::downgrade(&self.instances);
        let host = self.host();
        cx.defer(move |cx| {
            if host.is_open(cx)
                && let Some(instances) = instances.upgrade()
            {
                for instance in instances.borrow_mut().iter_mut() {
                    crate::view::perf::extension_dispatch();
                    instance.on_event(&ShellEvent::ThemeChanged, &host, cx);
                }
            }
        });
    }
}
impl Drop for SettingsExtensions {
    fn drop(&mut self) {
        self.host.open.set(false);
        self.host.notifier.close();
        self.instances.borrow_mut().clear();
    }
}

impl SettingsHost {
    fn live(&self) -> Result<(), HostError> {
        if self.open.get() && self.view.upgrade().is_some() {
            Ok(())
        } else {
            Err(HostError::WindowClosed)
        }
    }
    fn unsupported<T>(&self) -> Result<T, HostError> {
        self.live()?;
        Err(HostError::Unsupported)
    }
    /// Opens `launch` after this update; a failure shows as an error notice.
    fn launch(
        &self,
        launch: crate::view::platform_open::Launch,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        let view = self.view.clone();
        crate::view::platform_open::launch_later(
            launch,
            move |err, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.extension_notice = Some((
                        NotificationKind::Error,
                        format!("Could not open: {err}").into(),
                        Vec::new(),
                    ));
                    cx.notify();
                });
            },
            cx,
        )
        .map_err(|err| HostError::InvalidRequest(err.to_string().into()))
    }
    fn handle(&self) -> Result<WindowHost, HostError> {
        self.live()?;
        Ok(WindowHost::new(
            self.weak.upgrade().ok_or(HostError::WindowClosed)?,
        ))
    }
}

impl WindowHostImpl for SettingsHost {
    fn repository_reader(&self) -> RepositoryReader {
        RepositoryReader::new(self.window.window_id(), |_, _| None)
    }
    fn kind(&self) -> gitcomet_core::identity::WindowKind {
        gitcomet_core::identity::WindowKind::Settings
    }
    fn notifier(&self) -> HostNotifier {
        self.notifier.clone()
    }
    fn window_id(&self) -> gpui::WindowId {
        self.window.window_id()
    }
    fn is_open(&self, _: &App) -> bool {
        self.live().is_ok()
    }
    fn active_repository(&self, _: &App) -> Result<Option<RepositoryHandle>, HostError> {
        self.live()?;
        Ok(None)
    }
    fn state(&self, _: &App) -> Result<Arc<AppState>, HostError> {
        self.live()?;
        Ok(Arc::default())
    }
    fn theme(&self, _: &App) -> AppTheme {
        self.theme.get()
    }
    fn observe_state(&self, _: StateObserver) -> Result<u64, HostError> {
        self.live()?;
        Ok(0)
    }
    fn unobserve_state(&self, _: u64) {}
    fn navigate(
        &self,
        _: &RepositoryHandle,
        _: ViewTarget,
        _: Option<Place>,
        _: &mut App,
    ) -> Result<(), HostError> {
        self.unsupported()
    }
    fn open_settings_at(&self, target: SettingsTarget, cx: &mut App) -> Result<(), HostError> {
        self.live()?;
        cx.defer(move |cx| super::open_settings_at(target, cx));
        Ok(())
    }
    fn create_diff_pane(
        &self,
        _: &RepositoryHandle,
        _: DiffTarget,
        _: DiffPaneOptions,
        _: &mut App,
    ) -> Result<DiffPane, HostError> {
        self.unsupported()
    }
    fn create_snapshot_pane(
        &self,
        snapshot: DiffSnapshot,
        options: DiffPaneOptions,
        cx: &mut App,
    ) -> Result<DiffPane, HostError> {
        let host = self.handle()?;
        let entity = cx.new(|cx| {
            crate::view::hosted::diff_pane::DiffPaneView::snapshot(
                host,
                self.diff_environment.clone(),
                snapshot,
                options,
                cx,
            )
        });
        Ok(DiffPane::new(Rc::new(
            crate::view::hosted::diff_pane::HostedDiffPane { entity },
        )))
    }
    fn create_file_list(
        &self,
        _: &RepositoryHandle,
        _: ChangeSource,
        _: FileSelected,
        _: &mut App,
    ) -> Result<FileList, HostError> {
        self.unsupported()
    }
    fn open_bottom_panel(
        &self,
        _: &RepositoryHandle,
        _: &ContributionId,
        _: &mut App,
    ) -> Result<(), HostError> {
        self.unsupported()
    }
    fn close_bottom_panel(
        &self,
        _: &RepositoryHandle,
        _: &ContributionId,
        _: &mut App,
    ) -> Result<(), HostError> {
        self.unsupported()
    }
    fn is_bottom_panel_open(&self, _: &RepositoryHandle, _: &ContributionId, _: &App) -> bool {
        false
    }
    fn watch_repository(
        &self,
        _: &RepositoryHandle,
        _: &App,
    ) -> Result<RepositoryWatch, HostError> {
        self.unsupported()
    }
    fn watch_worktree(
        &self,
        _: &RepositoryHandle,
        _: &std::path::Path,
        _: &App,
    ) -> Result<RepositoryWatch, HostError> {
        self.unsupported()
    }
    fn highlight_line(
        &self,
        path: &std::path::Path,
        text: &str,
        _: &App,
    ) -> Vec<(std::ops::Range<usize>, gpui::HighlightStyle)> {
        crate::view::rows::diff_syntax_language_for_path(path)
            .map(|language| {
                crate::view::rows::syntax_highlights_for_line(
                    self.theme.get(),
                    text,
                    language,
                    crate::view::rows::DiffSyntaxMode::HeuristicOnly,
                )
            })
            .unwrap_or_default()
    }
    fn is_current(&self, _: &RepositoryHandle, _: &App) -> bool {
        false
    }
    fn open_workspace(
        &self,
        paths: Vec<std::path::PathBuf>,
        opened: gitcomet_extension_api::OnWorkspaceOpened,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        crate::app::open_extension_workspace(paths, opened, cx)
    }
    fn main_window(&self, cx: &mut App) -> Result<WindowHost, HostError> {
        self.live()?;
        crate::view::extension_host::main_window_host(cx)
    }
    fn activate(&self, cx: &mut App) -> Result<(), HostError> {
        self.live()?;
        crate::view::extension_host::activate_later(self.window, cx);
        Ok(())
    }
    fn dispatch(&self, _: Msg, _: &mut App) -> Result<(), HostError> {
        self.unsupported()
    }
    fn open_dialog(
        &self,
        title: SharedString,
        content: DialogContent,
        cx: &mut App,
    ) -> Result<DialogHandle, HostError> {
        self.present(title, None, false, content, cx)
    }
    fn open_popover(
        &self,
        title: SharedString,
        anchor: gpui::Point<gpui::Pixels>,
        content: DialogContent,
        cx: &mut App,
    ) -> Result<DialogHandle, HostError> {
        self.present(title, Some(anchor), false, content, cx)
    }
    fn open_menu(
        &self,
        anchor: gpui::Point<gpui::Pixels>,
        items: Vec<HostedMenuItem>,
        cx: &mut App,
    ) -> Result<DialogHandle, HostError> {
        let theme = self.theme.get();
        let parent = self.view.clone();
        self.present(
            "".into(),
            Some(anchor),
            true,
            Box::new(move |_, cx| {
                cx.new(|_| SettingsMenu {
                    items,
                    theme,
                    parent,
                })
                .into()
            }),
            cx,
        )
    }
    fn toast(
        &self,
        kind: NotificationKind,
        message: SharedString,
        actions: Vec<HostedAction>,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        let view = self.view.clone();
        cx.defer(move |cx| {
            let _ = view.update(cx, |view, cx| {
                view.extension_notice = Some((kind, message, actions));
                cx.notify();
            });
        });
        Ok(())
    }
    fn progress(
        &self,
        _spec: gitcomet_extension_api::ProgressCardSpec,
        _cx: &mut App,
    ) -> Result<gitcomet_extension_api::ProgressCard, HostError> {
        Err(HostError::Unsupported)
    }
    fn open_window(
        &self,
        title: SharedString,
        content: WindowContent,
        on_closed: OnWindowClosed,
        cx: &mut App,
    ) -> Result<PopOutWindow, HostError> {
        self.live()?;
        crate::view::pop_out::open(self.window.window_id(), title, content, on_closed, cx)
    }
    fn notify(&self, message: SharedString, cx: &mut App) -> Result<(), HostError> {
        self.toast(NotificationKind::Success, message, Vec::new(), cx)
    }
    fn open_url(&self, url: &str, cx: &mut App) -> Result<(), HostError> {
        self.launch(crate::view::platform_open::Launch::Url(url.to_string()), cx)
    }
    fn open_path(&self, path: &std::path::Path, cx: &mut App) -> Result<(), HostError> {
        self.launch(
            crate::view::platform_open::Launch::Path(path.to_path_buf()),
            cx,
        )
    }
    fn request_restart(
        &self,
        executable: std::path::PathBuf,
        cx: &mut App,
    ) -> Result<(), HostError> {
        self.live()?;
        crate::view::extension_host::request_restart(executable, cx)
    }

    fn workspace_state(
        &self,
        _: &ExtensionId,
        _: &App,
    ) -> Result<Option<serde_json::Value>, HostError> {
        self.unsupported()
    }
    fn set_workspace_state(
        &self,
        _: &ExtensionId,
        _: serde_json::Value,
        _: &mut App,
    ) -> Result<Result<(), storage::StorageError>, HostError> {
        self.unsupported()
    }
}

struct SettingsMenu {
    items: Vec<HostedMenuItem>,
    theme: AppTheme,
    parent: gpui::WeakEntity<SettingsWindowView>,
}
impl Render for SettingsMenu {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let ui_scale = crate::ui_scale::UiScale::current(cx);
        components::context_menu(
            self.theme,
            div()
                .flex()
                .flex_col()
                .children(self.items.iter().enumerate().map(|(index, item)| {
                    match item {
                        HostedMenuItem::Header(label) => components::context_menu_header(
                            self.theme,
                            ui_scale,
                            label.clone(),
                            None,
                            cx,
                        )
                        .into_any_element(),
                        HostedMenuItem::Separator => {
                            components::context_menu_separator(self.theme, ui_scale)
                                .into_any_element()
                        }
                        HostedMenuItem::Action {
                            action,
                            icon,
                            disabled,
                            tooltip,
                            ..
                        } => {
                            let action = action.clone();
                            let parent = self.parent.clone();
                            let icon = match icon {
                                Some(path) => components::ContextMenuIconSlot::Icon(path.clone()),
                                None => components::ContextMenuIconSlot::None,
                            };
                            let tooltip = crate::view::extension_host::menu_action_tooltip(
                                *disabled,
                                tooltip.as_ref(),
                            );
                            components::ContextMenuEntry::new(
                                format!("settings_hosted_action_{index}"),
                                action.label().clone(),
                            )
                            .icon(icon)
                            .tone(components::ContextMenuTone::Neutral)
                            .disabled_reason(tooltip.clone().filter(|_| *disabled))
                            .on_select(self.theme, ui_scale, cx, move |_, _, window, cx| {
                                let _ = parent
                                    .update(cx, |view, cx| view.close_hosted_dialog(window, cx));
                                action.invoke(cx);
                            })
                            .role(gpui::Role::MenuItem)
                            .debug_selector(move || format!("settings_hosted_action_{index}"))
                            .when_some(tooltip.filter(|_| !*disabled), |row, text| {
                                row.gitcomet_tooltip(self.theme, text)
                            })
                            .into_any_element()
                        }
                        _ => gpui::Empty.into_any_element(),
                    }
                })),
        )
    }
}

#[cfg(test)]
mod tests;

pub(super) struct SettingsDialog {
    pub id: u64,
    pub title: SharedString,
    pub content: gpui::AnyView,
    pub anchor: Option<gpui::Point<gpui::Pixels>>,
    /// A context menu: drawn bare at its anchor, closed by a click outside.
    pub menu: bool,
    /// Keeps Tab inside the dialog. Focused on its own while the dialog
    /// opens, so the first Tab enters it.
    pub tab_scope: gitcomet_ui_kit::focus_order::TabScope,
    previous_focus: Option<gpui::FocusHandle>,
    application_close_prompt: bool,
}
impl SettingsHost {
    fn present(
        &self,
        title: SharedString,
        anchor: Option<gpui::Point<gpui::Pixels>>,
        menu: bool,
        content: DialogContent,
        cx: &mut App,
    ) -> Result<DialogHandle, HostError> {
        self.live()?;
        let id = crate::view::extension_host::next_dialog_id();
        let view = self.view.clone();
        let window = self.window;
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let content = content(window, cx);
                // Read before a button callback can hold the prompt entity's mutable lease.
                let application_close_prompt = content
                    .clone()
                    .downcast::<super::close_guards::SettingsClosePrompt>()
                    .is_ok_and(|prompt| prompt.read(cx).scope == CloseScope::Application);
                let _ = view.update(cx, |view, cx| {
                    let tab_scope = gitcomet_ui_kit::focus_order::TabScope::modal(cx);
                    let previous_focus = view
                        .extension_dialog
                        .take()
                        .and_then(|dialog| dialog.previous_focus)
                        .or_else(|| window.focused(cx));
                    window.focus(tab_scope.container(), cx);
                    view.extension_dialog = Some(SettingsDialog {
                        id,
                        title,
                        content,
                        anchor,
                        menu,
                        tab_scope,
                        previous_focus,
                        application_close_prompt,
                    });
                    cx.notify();
                });
            });
        });
        let view = self.view.clone();
        Ok(DialogHandle::new(move |cx| {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    let _ = view.update(cx, |view, cx| {
                        if view
                            .extension_dialog
                            .as_ref()
                            .is_some_and(|dialog| dialog.id == id)
                        {
                            view.close_hosted_dialog(window, cx);
                        }
                    });
                });
            })
        }))
    }
}
impl SettingsWindowView {
    pub(super) fn close_hosted_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self
            .extension_dialog
            .as_ref()
            .is_some_and(|dialog| dialog.application_close_prompt)
        {
            crate::view::close_deletes::cancel_quit(cx);
        }
        self.close_resolved_hosted_dialog(window, cx);
    }

    pub(super) fn close_resolved_hosted_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(dialog) = self.extension_dialog.take() {
            if let Some(focus) = dialog.previous_focus {
                window.focus(&focus, cx);
            }
            cx.notify();
        }
    }
    pub(super) fn hosted_dialog_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.extension_dialog.is_none() || event.keystroke.key != "escape" {
            return;
        }
        self.close_hosted_dialog(window, cx);
        cx.stop_propagation();
    }
}
