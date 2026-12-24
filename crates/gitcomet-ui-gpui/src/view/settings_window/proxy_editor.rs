//! The proxy editor of Global Settings, Remotes, and of Repository Settings:
//! how Git reaches HTTP and HTTPS remotes. Both windows embed one and route
//! its events back to it through [`ProxyHost`].

use crate::theme::AppTheme;
use crate::ui_scale::UiScale;
use crate::view::components;
use gitcomet_core::git_network::{
    self, CONNECTION_TEST_BUDGET, ProxyPolicy, ProxyProbeError, validate_proxy_url,
};
use gitcomet_core::services::CancellationToken;
use gitcomet_state::store::repository_settings::{RepositorySettings, RepositorySettingsTarget};
use gpui::prelude::*;
use gpui::{App, Entity, SharedString, div, px};
use std::time::Instant;

#[cfg(test)]
mod tests;

const SSH_NOTE: &str =
    "Applies to HTTP and HTTPS remotes, and to Git LFS. SSH remotes use your SSH configuration.";
const UNCHANGED: &str = "The proxy settings have not changed.";
const SAVING: &str = "Wait for the current save to finish.";
const TESTING: &str = "Wait for the current test to finish.";
const GLOBAL_TEST: &str =
    "Choose Custom to test a proxy. Repository Settings tests the connection to a remote.";

/// A window that embeds a [`ProxyEditor`].
pub(crate) trait ProxyHost: 'static + Sized {
    fn proxy_editor(&mut self) -> &mut ProxyEditor;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ProxyMode {
    /// A repository follows the global setting.
    Inherit,
    System,
    Direct,
    Custom,
}

impl ProxyMode {
    fn of(policy: Option<&ProxyPolicy>) -> Self {
        match policy {
            None => Self::Inherit,
            Some(ProxyPolicy::System) => Self::System,
            Some(ProxyPolicy::Direct) => Self::Direct,
            Some(ProxyPolicy::Custom { .. }) => Self::Custom,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Inherit => "Inherit",
            Self::System => "Follow system",
            Self::Direct => "Direct",
            Self::Custom => "Custom",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Inherit => "proxy_mode_inherit",
            Self::System => "proxy_mode_system",
            Self::Direct => "proxy_mode_direct",
            Self::Custom => "proxy_mode_custom",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Inherit => "Uses the global proxy setting.",
            Self::System => {
                "Git uses the proxy from your environment variables and Git configuration, if any."
            }
            Self::Direct => {
                "Git connects without a proxy, even when your environment or Git configuration names one."
            }
            Self::Custom => {
                "Git uses this proxy. A proxy that needs a password gets it from your credential helper."
            }
        }
    }
}

pub(crate) enum ProxyScope {
    Global,
    Repository {
        settings: RepositorySettings,
        target: RepositorySettingsTarget,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Status {
    Idle,
    Saving,
    Testing,
    Done { ok: bool, text: String },
}

pub(crate) struct ProxyEditor {
    scope: ProxyScope,
    mode: ProxyMode,
    /// The saved value: for a repository its own rule, `None` inheriting.
    saved: Option<ProxyPolicy>,
    url: Entity<components::TextInput>,
    bypass: Entity<components::TextInput>,
    error: Option<String>,
    status: Status,
    /// The URL and bypass texts last seen, to tell edits from other notices.
    texts_seen: (String, String),
    /// Identifies the latest test; an older one's result is dropped.
    generation: u64,
    test_cancellation: CancellationToken,
}

impl ProxyEditor {
    pub(crate) fn global<V: ProxyHost>(cx: &mut gpui::Context<V>) -> Self {
        Self::new(ProxyScope::Global, Some(git_network::global_proxy()), cx)
    }

    pub(crate) fn repository<V: ProxyHost>(
        settings: RepositorySettings,
        target: RepositorySettingsTarget,
        cx: &mut gpui::Context<V>,
    ) -> Self {
        let saved = settings.proxy_rule(&target.key);
        Self::new(ProxyScope::Repository { settings, target }, saved, cx)
    }

    fn new<V: ProxyHost>(
        scope: ProxyScope,
        saved: Option<ProxyPolicy>,
        cx: &mut gpui::Context<V>,
    ) -> Self {
        let input = |placeholder: &str, text: String, cx: &mut gpui::Context<V>| {
            let input = cx.new(|cx| {
                let mut input = components::TextInput::new(
                    components::TextInputOptions {
                        placeholder: placeholder.to_owned().into(),
                        ..Default::default()
                    },
                    cx,
                );
                input.set_text(text, cx);
                input
            });
            cx.observe(&input, |host: &mut V, input, cx| {
                let enter = input.update(cx, |input, _| input.take_enter_pressed());
                let editor = host.proxy_editor();
                // Focus and caret moves notify too; only new text is an edit.
                let texts = editor.texts(cx);
                if texts != editor.texts_seen {
                    editor.texts_seen = texts;
                    editor.edited(cx);
                }
                if enter {
                    editor.save(cx);
                }
                cx.notify();
            })
            .detach();
            input
        };
        let url_text = saved
            .as_ref()
            .and_then(ProxyPolicy::url)
            .unwrap_or_default();
        let bypass_text = saved
            .as_ref()
            .map(ProxyPolicy::bypass_text)
            .unwrap_or_default();
        Self {
            texts_seen: (url_text.to_owned(), bypass_text.clone()),
            mode: ProxyMode::of(saved.as_ref()),
            url: input("http://127.0.0.1:8080", url_text.to_owned(), cx),
            bypass: input("localhost, .example.com", bypass_text, cx),
            scope,
            saved,
            error: None,
            status: Status::Idle,
            generation: 0,
            test_cancellation: CancellationToken::new(),
        }
    }

    fn modes(&self) -> [ProxyMode; 3] {
        match self.scope {
            ProxyScope::Global => [ProxyMode::System, ProxyMode::Direct, ProxyMode::Custom],
            ProxyScope::Repository { .. } => {
                [ProxyMode::Inherit, ProxyMode::Direct, ProxyMode::Custom]
            }
        }
    }

    fn texts(&self, cx: &App) -> (String, String) {
        (
            self.url.read(cx).text().to_owned(),
            self.bypass.read(cx).text().to_owned(),
        )
    }

    /// What the form says now, or why it is not valid.
    fn draft(&self, cx: &App) -> Result<Option<ProxyPolicy>, git_network::ProxyUrlError> {
        Ok(match self.mode {
            ProxyMode::Inherit => None,
            ProxyMode::System => Some(ProxyPolicy::System),
            ProxyMode::Direct => Some(ProxyPolicy::Direct),
            ProxyMode::Custom => Some(ProxyPolicy::custom(
                self.url.read(cx).text(),
                self.bypass.read(cx).text(),
            )?),
        })
    }

    pub(crate) fn dirty(&self, cx: &App) -> bool {
        self.draft(cx).map_or(true, |draft| draft != self.saved)
    }

    fn busy(&self) -> bool {
        matches!(self.status, Status::Saving | Status::Testing)
    }

    /// Any edit makes a running test's answer stale and clears old messages.
    fn edited(&mut self, cx: &App) {
        self.drop_test();
        if self.error.is_some() && self.draft(cx).is_ok() {
            self.error = None;
        }
        if matches!(self.status, Status::Done { .. }) {
            self.status = Status::Idle;
        }
    }

    fn drop_test(&mut self) {
        self.generation += 1;
        self.test_cancellation.cancel();
        if self.status == Status::Testing {
            self.status = Status::Idle;
        }
    }

    pub(crate) fn select_mode(&mut self, mode: ProxyMode, cx: &App) {
        if self.mode != mode && !matches!(self.status, Status::Saving) {
            self.mode = mode;
            self.edited(cx);
        }
    }

    pub(crate) fn save<V: ProxyHost>(&mut self, cx: &mut gpui::Context<V>) {
        if self.busy() || !self.dirty(cx) {
            return;
        }
        let draft = match self.draft(cx) {
            Ok(draft) => draft,
            Err(error) => {
                self.error = Some(error.to_string());
                return;
            }
        };
        self.error = None;
        match &self.scope {
            ProxyScope::Global => {
                let policy = git_network::install_global_proxy(draft.unwrap_or_default());
                crate::view::preferences::patch::enqueue(
                    gitcomet_state::session::UiSettings {
                        git_proxy: Some(policy.clone()),
                        ..Default::default()
                    },
                    cx,
                );
                self.saved = Some(policy);
                self.status = Status::Done {
                    ok: true,
                    text: "Saved. Git commands started from now on use it.".into(),
                };
            }
            ProxyScope::Repository { settings, target } => {
                self.status = Status::Saving;
                let saved = settings.save_proxy(target.clone(), draft.clone());
                cx.spawn(async move |host, cx| {
                    let result = if crate::ui_runtime::current().uses_background_compute() {
                        saved.recv().await
                    } else {
                        saved.recv_blocking()
                    }
                    .map_err(|error| error.to_string())
                    .and_then(|result| result.map_err(|error| error.to_string()));
                    let _ = host.update(cx, |host, cx| {
                        host.proxy_editor().saved_repository(draft, result);
                        cx.notify();
                    });
                })
                .detach();
            }
        }
    }

    fn saved_repository(&mut self, draft: Option<ProxyPolicy>, result: Result<(), String>) {
        self.status = match result {
            Ok(()) => {
                self.saved = draft;
                Status::Done {
                    ok: true,
                    text: "Saved for this repository and its worktrees.".into(),
                }
            }
            Err(error) => Status::Done {
                ok: false,
                text: format!("Could not save the proxy settings. {error}"),
            },
        };
    }

    fn test_disabled_reason(&self, cx: &App) -> Option<&'static str> {
        if matches!(self.status, Status::Saving) {
            return Some(SAVING);
        }
        if self.status == Status::Testing {
            return Some(TESTING);
        }
        match (&self.scope, self.mode) {
            (ProxyScope::Global, ProxyMode::System | ProxyMode::Direct) => Some(GLOBAL_TEST),
            _ => self
                .draft(cx)
                .is_err()
                .then_some("Fix the proxy URL to test it."),
        }
    }

    pub(crate) fn test<V: ProxyHost>(&mut self, cx: &mut gpui::Context<V>) {
        if self.test_disabled_reason(cx).is_some() {
            return;
        }
        let Ok(draft) = self.draft(cx) else {
            return;
        };
        self.drop_test();
        self.test_cancellation = CancellationToken::new();
        self.status = Status::Testing;
        let generation = self.generation;
        let cancellation = self.test_cancellation.clone();
        let policy = draft.unwrap_or_else(git_network::global_proxy);
        let work: Box<dyn FnOnce() -> (bool, String) + Send> = match &self.scope {
            ProxyScope::Global => Box::new(move || probe_global(&policy, &cancellation)),
            ProxyScope::Repository { settings, target } => {
                let answer = settings.test_connection(target.clone(), policy, cancellation);
                Box::new(move || match answer.recv_blocking() {
                    Ok(Ok(test)) => (test.succeeded(), test.message()),
                    Ok(Err(error)) => (false, git_network::mask_proxy_url(&error.to_string())),
                    Err(_) => (false, "The connection test stopped.".to_owned()),
                })
            }
        };
        cx.spawn(async move |host, cx| {
            let (ok, text) = crate::ui_runtime::background_compute(work).await;
            let _ = host.update(cx, |host, cx| {
                host.proxy_editor().finish_test(generation, ok, text);
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows a test's answer unless the user has edited or tested since.
    fn finish_test(&mut self, generation: u64, ok: bool, text: String) {
        if generation == self.generation && self.status == Status::Testing {
            self.status = Status::Done { ok, text };
        }
    }

    pub(crate) fn render<V: ProxyHost>(
        &self,
        theme: AppTheme,
        scale: UiScale,
        cx: &mut gpui::Context<V>,
    ) -> gpui::Div {
        let secondary = |text: SharedString| {
            div()
                .px_2()
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                .child(text)
        };
        let modes = self.modes();
        let picker = modes
            .iter()
            .fold(
                components::SegmentedControl::new("proxy_mode"),
                |control, &mode| {
                    control.segment(
                        components::Segment::new(mode.id(), mode.label())
                            .selected(mode == self.mode)
                            .disabled_reason(
                                matches!(self.status, Status::Saving).then_some(SAVING),
                            ),
                    )
                },
            )
            .render(theme, scale, cx, move |host: &mut V, index, _, cx| {
                host.proxy_editor().select_mode(modes[index], cx);
                cx.notify();
            });
        let field =
            |label: &'static str, id: &'static str, input: &Entity<components::TextInput>| {
                div()
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(96.0))
                            .text_size(theme.ui_text(13.0))
                            .child(label),
                    )
                    .child(
                        div()
                            .debug_selector(move || id.to_owned())
                            .flex_1()
                            .min_w(px(0.0))
                            .child(input.clone()),
                    )
            };
        let save_reason = if matches!(self.status, Status::Saving) {
            Some(SAVING)
        } else {
            (!self.dirty(cx)).then_some(UNCHANGED)
        };
        let buttons = div()
            .px_2()
            .flex()
            .gap_2()
            .child(
                components::Button::new("proxy_save", "Save")
                    .style(components::ButtonStyle::Filled)
                    .disabled_reason(save_reason)
                    .on_click(theme, cx, |host: &mut V, _, _, cx| {
                        host.proxy_editor().save(cx);
                        cx.notify();
                    }),
            )
            .child(
                components::Button::new("proxy_test", "Test connection")
                    .style(components::ButtonStyle::Outlined)
                    .disabled_reason(self.test_disabled_reason(cx))
                    .on_click(theme, cx, |host: &mut V, _, _, cx| {
                        host.proxy_editor().test(cx);
                        cx.notify();
                    }),
            );
        let inherited = matches!(self.scope, ProxyScope::Repository { .. })
            .then(|| format!("Inherited: {}", git_network::global_proxy().label()));
        div()
            .debug_selector(|| "proxy_editor".into())
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .px_2()
                    .pt_2()
                    .text_size(theme.ui_text(14.0))
                    .child("Proxy"),
            )
            .child(div().px_2().child(picker))
            .when(self.mode == ProxyMode::Custom, |editor| {
                editor
                    .child(field("Proxy URL", "proxy_url_input", &self.url))
                    .child(field("Bypass", "proxy_bypass_input", &self.bypass))
            })
            .child(secondary(self.mode.description().into()))
            .when_some(inherited, |editor, inherited| {
                editor
                    .child(secondary(inherited.into()).debug_selector(|| "proxy_inherited".into()))
            })
            .child(secondary(SSH_NOTE.into()))
            .child(buttons)
            .when_some(self.error.clone(), |editor, error| {
                editor.child(
                    secondary(error.into())
                        .debug_selector(|| "proxy_error".into())
                        .text_color(theme.colors.status.danger.foreground),
                )
            })
            .when_some(self.status_line(theme), |editor, line| editor.child(line))
    }

    fn status_line(&self, theme: AppTheme) -> Option<gpui::Div> {
        let (text, color): (SharedString, _) = match &self.status {
            Status::Idle | Status::Saving => return None,
            Status::Testing => ("Testing…".into(), theme.colors.foreground.secondary),
            Status::Done { ok: true, text } => {
                (text.clone().into(), theme.colors.status.success.foreground)
            }
            Status::Done { ok: false, text } => {
                (text.clone().into(), theme.colors.status.danger.foreground)
            }
        };
        Some(
            div()
                .debug_selector(|| "proxy_status".into())
                .px_2()
                .text_size(theme.ui_text(12.0))
                .text_color(color)
                .child(text),
        )
    }
}

/// Global Settings can only reach the proxy itself: there is no remote.
fn probe_global(policy: &ProxyPolicy, cancellation: &CancellationToken) -> (bool, String) {
    let Some(endpoint) = policy.url().and_then(|url| validate_proxy_url(url).ok()) else {
        return (false, GLOBAL_TEST.to_owned());
    };
    let deadline = Instant::now() + CONNECTION_TEST_BUDGET;
    match git_network::probe_proxy(&endpoint, deadline, &|| cancellation.is_cancelled()) {
        Ok(elapsed) => (
            true,
            format!(
                "Reached the proxy at {}:{} ({} ms)",
                endpoint.host,
                endpoint.port,
                elapsed.as_millis()
            ),
        ),
        Err(ProxyProbeError::Cancelled) => (false, ProxyProbeError::Cancelled.to_string()),
        Err(error) => (false, error.to_string()),
    }
}
