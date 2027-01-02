use super::bar_items::{self, BarItemOwner, BarItems, ExtensionBarItem, RelocatedBarItems};
use super::*;
use crate::kit::interaction as controls;
use crate::view::components::{ControlInteractionExt, InteractionState, InteractionStyle};
use crate::view::gitcomet_view_requests::{RootRequest, RootRequests as _};
use gitcomet_extension_api::{BarItemLocation, BuiltinBarItem};
use gitcomet_state::model::RepoWatchCoverage;
use gitcomet_ui_kit::tooltip::TooltipCard;

mod pro;

/// Slimmer than the tab-bar slot the bottom bar used to borrow; it hosts the
/// pane collapse toggles, the window's zoom control and the branding strip on
/// one shared centerline, so every saved pixel goes to the content area.
const BOTTOM_STATUS_BAR_HEIGHT_PX: f32 = 26.0;
/// The bar and its chips are chrome like the title bar, so they take the
/// density ramp.
const BOTTOM_STATUS_BAR_COMFORTABLE_HEIGHT_PX: f32 = 34.0;
const BOTTOM_STATUS_BAR_ITEM_HEIGHT_PX: f32 = 18.0;
const BOTTOM_STATUS_BAR_ITEM_COMFORTABLE_HEIGHT_PX: f32 = 26.0;
const PANE_TOGGLE_ICON_SIZE_PX: f32 = 16.0;
const BRAND_MARK_SIZE_PX: f32 = 16.0;

/// The bar's height. It is mounted behind a stable cache boundary, which needs
/// the height before the bar renders; the bar draws itself at the same height.
pub(in super::super) fn bottom_status_bar_height(cx: &gpui::App) -> Pixels {
    crate::ui_scale::UiScale::current(cx).row_height(
        BOTTOM_STATUS_BAR_HEIGHT_PX,
        BOTTOM_STATUS_BAR_COMFORTABLE_HEIGHT_PX,
    )
}

fn sidebar_toggle_icon_path(collapsed: bool) -> &'static str {
    if collapsed {
        "icons/side_panel_left_expand.svg"
    } else {
        "icons/side_panel_left.svg"
    }
}

fn details_toggle_icon_path(collapsed: bool) -> &'static str {
    if collapsed {
        "icons/side_panel_right_expand.svg"
    } else {
        "icons/side_panel_right.svg"
    }
}

fn status_bar_link(
    id: &'static str,
    url: &'static str,
    ui_scale_percent: u32,
    theme: AppTheme,
) -> gpui::Stateful<gpui::Div> {
    let scaled_px = crate::ui_scale::scaler(ui_scale_percent);

    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .h(status_bar_item_height(ui_scale_percent, theme))
        .px(scaled_px(4.0))
        .flex()
        .items_center()
        .justify_center()
        .role(gpui::Role::Link)
        .on_activate(
            false,
            controls::ControlActivation::Action,
            move |_, _, cx| {
                cx.stop_propagation();
                crate::view::platform_open::open_url_later(url, cx);
            },
        )
}

fn edition_link(
    window: &Window,
    ui_scale_percent: u32,
    theme: AppTheme,
) -> Option<gpui::Stateful<gpui::Div>> {
    let url = crate::view::editions_url()?;
    let name = crate::view::product_name();
    let scaled_px = crate::ui_scale::scaler(ui_scale_percent);
    // Each label fills the item's height and centres its own line, as the
    // brand and version do; a line-tall box would snap a pixel off theirs.
    let label = || {
        div()
            .h(status_bar_item_height(ui_scale_percent, theme))
            .flex()
            .items_center()
    };
    let link = status_bar_link("bottom_status_bar_pro_link", url, ui_scale_percent, theme)
        .gap(scaled_px(6.0))
        .flex_none()
        .whitespace_nowrap()
        .rounded(px(theme.radii.control))
        .text_size(theme.ui_text(11.0))
        .line_height(scaled_px(theme.metrics.ui_text(12.0)))
        .text_color(theme.colors.accent.foreground)
        .control_interaction(
            InteractionStyle::link(theme)
                .hover(StyleRefinement::default().bg(theme.colors.surface.raised)),
            InteractionState::default(),
        )
        .aria_label(format!("{name} Free, Explore Pro"))
        .child(
            label()
                .debug_selector(|| "bottom_status_bar_free_badge".into())
                .text_color(theme.colors.foreground.secondary)
                .child("Free"),
        )
        .child(
            div()
                .w(px(1.0))
                .h(scaled_px(12.0))
                .bg(theme.colors.stroke.default),
        )
        .child(
            label()
                .font_weight(FontWeight::SEMIBOLD)
                .child("Explore Pro"),
        )
        .child(svg_icon(
            "icons/open_external.svg",
            theme.colors.accent.foreground,
            scaled_px(12.0),
        ));
    Some(
        if pro::ProTooltip::describes(gitcomet_core::identity::current()) {
            link.when(window.is_a11y_active(), |link| {
                link.aria_description(pro::ProTooltip::current().plain_text())
            })
            .gitcomet_tooltip_card(theme, pro::ProTooltip::current)
        } else {
            link.gitcomet_tooltip(theme, format!("See {name} editions").into())
        },
    )
}

/// The row of branding chips after the edition link. In a crowded bar the
/// chips give way, last first, so the link stays whole: a chip that no longer
/// fits wraps out of the row's one visible line. The first item of a row never
/// wraps, so an empty one of full height leads; its gap also spaces the chips
/// from the link.
fn branding_chips(ui_scale_percent: u32, theme: AppTheme) -> gpui::Div {
    let height = status_bar_item_height(ui_scale_percent, theme);
    div()
        .min_w_0()
        .h(height)
        .flex()
        .flex_wrap()
        .content_start()
        .justify_end()
        .overflow_hidden()
        .gap(crate::ui_scale::scaler(ui_scale_percent)(6.0))
        .child(div().h(height))
}

fn dev_badge(ui_scale_percent: u32, theme: AppTheme) -> gpui::Stateful<gpui::Div> {
    div()
        .id("build_dev_badge")
        .h(status_bar_item_height(ui_scale_percent, theme))
        .flex()
        .items_center()
        .text_size(theme.ui_text(10.0))
        .line_height(crate::ui_scale::scaler(ui_scale_percent)(
            theme.metrics.ui_text(12.0),
        ))
        .child("DEV")
}

/// One box height for every chip and text item, so their glyphs snap to the
/// same pixel row.
fn status_bar_item_height(ui_scale_percent: u32, theme: AppTheme) -> Pixels {
    crate::ui_scale::scaler(ui_scale_percent)(theme.metrics.row_height(
        BOTTOM_STATUS_BAR_ITEM_HEIGHT_PX,
        BOTTOM_STATUS_BAR_ITEM_COMFORTABLE_HEIGHT_PX,
    ))
}

fn wsl_badge(
    state: &AppState,
    theme: AppTheme,
    scale: crate::ui_scale::UiScale,
) -> Option<impl IntoElement + use<>> {
    let active = state.active_repo?;
    let repo = state.repos.iter().find(|repo| repo.id == active)?;
    let location = gitcomet_core::wsl::wsl_location(&repo.spec.workdir)?;
    let (color, detail) = match repo.watch_coverage {
        RepoWatchCoverage::Full => (
            theme.colors.status.success.foreground,
            "Agent connected. Live updates, blame and line counts run in Linux.",
        ),
        RepoWatchCoverage::Partial(_) => (
            theme.colors.status.warning.foreground,
            "Agent connected with partial file watching. Refresh to check for other changes.",
        ),
        RepoWatchCoverage::Unknown => (
            theme.colors.accent.foreground,
            "Agent starting. Waiting for live updates.",
        ),
        RepoWatchCoverage::Disabled(_) => (
            theme.colors.foreground.secondary,
            "Agent unavailable. Git runs in Linux. Refresh to see changes.",
        ),
    };
    let tooltip = format!("WSL · {}\n{detail}", location.distro);
    Some(
        div()
            .id("bottom_status_bar_wsl")
            .debug_selector(|| "bottom_status_bar_wsl".into())
            .flex_none()
            .flex()
            .items_center()
            .gap(scale.px(5.0))
            .px(scale.px(6.0))
            .h(status_bar_item_height(scale.percent(), theme))
            .rounded(scale.px(4.0))
            .bg(with_alpha(color, 0.12))
            .text_size(theme.ui_text(11.0))
            .text_color(theme.colors.foreground.primary)
            .child(div().size(scale.px(6.0)).rounded_full().bg(color))
            .child("WSL")
            .gitcomet_tooltip(theme, tooltip.into()),
    )
}

pub(in super::super) struct BottomStatusBarView {
    pub(super) relocated_items: RelocatedBarItems,
    state: Arc<AppState>,
    _ui_model_subscription: gpui::Subscription,
    root_view: WeakEntity<GitCometView>,
    active_context_menu_invoker: Option<SharedString>,
    minimized_hook_activity_repos: rustc_hash::FxHashSet<RepoId>,
    /// Extension status items in registration order, built once the window
    /// has opened. Empty without extensions.
    extension_items: Vec<ExtensionBarItem>,
    active_view: gitcomet_extension_api::ViewTarget,
    edition_strip: Option<gpui::AnyView>,
    #[cfg(any(test, feature = "benchmarks"))]
    pub(in crate::view) render_count: usize,
}

impl BottomStatusBarView {
    pub(in super::super) fn new(
        ui_model: Entity<AppUiModel>,
        root_view: WeakEntity<GitCometView>,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let state = Arc::clone(&ui_model.read(cx).state);
        let subscription = cx.observe(&ui_model, |this, model, cx| {
            let previous_summary = Self::repo_summary(&this.state);
            let next = Arc::clone(&model.read(cx).state);
            let next_summary = Self::repo_summary(&next);
            let filesystem_changed = next.filesystem.pending.len()
                != this.state.filesystem.pending.len()
                || next.filesystem.progress != this.state.filesystem.progress;
            this.state = next;
            if next_summary != previous_summary || filesystem_changed {
                cx.notify();
            }
        });
        Self {
            relocated_items: Vec::new(),
            state,
            _ui_model_subscription: subscription,
            root_view,
            active_context_menu_invoker: None,
            minimized_hook_activity_repos: Default::default(),
            extension_items: Vec::new(),
            active_view: gitcomet_extension_api::ViewTarget::History,
            edition_strip: None,
            #[cfg(any(test, feature = "benchmarks"))]
            render_count: 0,
        }
    }

    #[cfg(test)]
    pub(in super::super) fn extension_item_count(&self) -> usize {
        self.extension_items.len()
    }

    pub(in super::super) fn set_extension_items(
        &mut self,
        items: Vec<ExtensionBarItem>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.extension_items = items;
        cx.notify();
    }

    pub(in crate::view) fn set_active_view(
        &mut self,
        view: gitcomet_extension_api::ViewTarget,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.active_view != view {
            self.active_view = view;
            cx.notify();
        }
    }

    pub(in crate::view) fn set_edition_strip(
        &mut self,
        view: Option<gpui::AnyView>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.edition_strip = view;
        cx.notify();
    }

    fn repo_summary(state: &AppState) -> (Option<RepoId>, usize, bool, RepoWatchCoverage) {
        let repo_id = state.active_repo;
        let (active, warning, coverage) = repo_id
            .and_then(|repo_id| state.repos.iter().find(|repo| repo.id == repo_id))
            .map(|repo| {
                (
                    repo.feedback
                        .hook_activity
                        .iter()
                        .filter(|operation| {
                            operation.has_activity_details() && operation.status.is_active()
                        })
                        .count(),
                    repo.feedback.hook_activity.iter().rev().any(|operation| {
                        matches!(
                            operation.status,
                            GitHookOperationStatus::SucceededWithHookFailure
                                | GitHookOperationStatus::Failed
                                | GitHookOperationStatus::TimedOut
                        )
                    }),
                    repo.watch_coverage,
                )
            })
            .unwrap_or_default();
        (repo_id, active, warning, coverage)
    }

    pub(in super::super) fn set_minimized_hook_activity_repos(
        &mut self,
        repos: &rustc_hash::FxHashSet<RepoId>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.minimized_hook_activity_repos != *repos {
            self.minimized_hook_activity_repos.clone_from(repos);
            cx.notify();
        }
    }

    pub(in super::super) fn set_active_context_menu_invoker(
        &mut self,
        next: Option<SharedString>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.active_context_menu_invoker == next {
            return;
        }

        self.active_context_menu_invoker = next;
        cx.notify();
    }

    fn open_popover_for_bounds(
        &mut self,
        kind: impl Into<PopoverRequest>,
        anchor_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let kind: PopoverRequest = kind.into();
        let _ = self.root_view.request(
            RootRequest::OpenPopoverForBounds(kind, anchor_bounds),
            Some(window),
            cx,
        );
    }

    fn open_popover_centered(
        &mut self,
        kind: impl Into<PopoverRequest>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let _ = self.root_view.request(
            RootRequest::OpenPopoverCentered(kind.into()),
            Some(window),
            cx,
        );
    }
}

impl BarItemOwner for BottomStatusBarView {
    fn bar_items(
        &mut self,
        _action_bar: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> BarItems {
        let theme = AppTheme::current(cx);
        let filesystem_pending = self
            .root_view
            .upgrade()
            .is_some_and(|root| root.read(cx).file_operations.has_pending());
        let ui_scale_percent = crate::ui_scale::current(cx).percent;
        let scaled_px = crate::ui_scale::scaler(ui_scale_percent);

        // Zoom is per window, so it lives in the window's own footer. It shows
        // the percent only once this window is zoomed away from the default.
        let zoom_picker_invoker: SharedString = "ui_scale_picker".into();
        let zoom_picker_active = self
            .active_context_menu_invoker
            .as_ref()
            .is_some_and(|id| id.as_ref() == zoom_picker_invoker.as_ref());
        let zoomed = crate::ui_scale::window_override(cx, window.window_handle().window_id());
        let zoom_label = zoomed.map(crate::ui_scale::label).unwrap_or_default();
        let zoom_icon_color = if zoom_picker_active {
            theme.colors.accent.foreground
        } else {
            theme.colors.foreground.secondary
        };
        let zoom_button = components::Button::new("bottom_status_bar_zoom", zoom_label)
            .start_slot(components::ButtonSlot::custom(move |_| {
                div()
                    .debug_selector(|| "bottom_status_bar_zoom_icon".to_string())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(svg_icon(
                        "icons/zoom_in.svg",
                        zoom_icon_color,
                        scaled_px(14.0),
                    ))
            }))
            .borderless()
            .open(zoom_picker_active)
            .on_click_with_bounds(theme, cx, move |this, _e, bounds, window, cx| {
                this.open_popover_for_bounds(
                    PopoverKind::UiScalePicker.invoked_by(zoom_picker_invoker.clone()),
                    bounds,
                    window,
                    cx,
                );
            })
            .gitcomet_tooltip(theme, "Zoom this window".into())
            .debug_selector(|| "bottom_status_bar_zoom".to_string());

        // Pane collapse toggles live here (not floating inside the panes) so
        // they share one centerline with the zoom control.
        let (sidebar_collapsed, details_collapsed) = self
            .root_view
            .upgrade()
            .map(|view| {
                let root = view.read(cx);
                (root.sidebar_collapsed, root.details_collapsed)
            })
            .unwrap_or((false, false));

        // These footer toggles convey panel visibility through their icons and
        // tooltips, with ordinary button feedback and no persistent highlight.
        let sidebar_toggle = components::Button::new("sidebar_toggle", "")
            .start_slot(svg_icon(
                sidebar_toggle_icon_path(sidebar_collapsed),
                theme.colors.foreground.secondary,
                scaled_px(PANE_TOGGLE_ICON_SIZE_PX),
            ))
            .style(components::ButtonStyle::Transparent)
            .on_click(theme, cx, |this, _e, _w, cx| {
                let _ = this.root_view.request(RootRequest::ToggleSidebar, None, cx);
            })
            .gitcomet_tooltip(
                theme,
                if sidebar_collapsed {
                    "Show sidebar".into()
                } else {
                    "Hide sidebar".into()
                },
            );

        let details_toggle = components::Button::new("details_toggle", "")
            .start_slot(svg_icon(
                details_toggle_icon_path(details_collapsed),
                theme.colors.foreground.secondary,
                scaled_px(PANE_TOGGLE_ICON_SIZE_PX),
            ))
            .style(components::ButtonStyle::Transparent)
            .on_click(theme, cx, |this, _e, _w, cx| {
                let _ = this.root_view.request(RootRequest::ToggleDetails, None, cx);
            })
            .gitcomet_tooltip(
                theme,
                if details_collapsed {
                    "Show details panel".into()
                } else {
                    "Hide details panel".into()
                },
            );

        let (active_repo_id, active_hook_count, has_hook_warning, _) =
            Self::repo_summary(&self.state);
        let keep_minimized =
            active_repo_id.is_some_and(|id| self.minimized_hook_activity_repos.contains(&id));
        let activity_icon_color = if active_hook_count > 0 {
            theme.colors.accent.foreground
        } else if has_hook_warning {
            theme.colors.status.warning.foreground
        } else {
            theme.colors.foreground.secondary
        };
        let activity_icon = components::ButtonSlot::custom(move |disabled| {
            let color = |color| theme.disabled_color_if(disabled, color);
            div()
                .flex()
                .items_center()
                .gap(scaled_px(3.0))
                .child(
                    div()
                        .debug_selector(|| "bottom_hook_activity_lightning".to_string())
                        .child(svg_icon(
                            "icons/lightning.svg",
                            color(activity_icon_color),
                            scaled_px(14.0),
                        )),
                )
                .when(active_hook_count > 0, |icon| {
                    icon.child(
                        div()
                            .debug_selector(|| "bottom_hook_activity_running".to_string())
                            .min_w(scaled_px(14.0))
                            .h(scaled_px(14.0))
                            .px(scaled_px(3.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(scaled_px(999.0))
                            .bg(color(with_alpha(
                                theme.colors.accent.foreground,
                                if theme.is_dark { 0.24 } else { 0.16 },
                            )))
                            .text_size(theme.ui_text(9.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(color(theme.colors.accent.foreground))
                            .child(active_hook_count.to_string()),
                    )
                })
                .when(has_hook_warning && active_hook_count == 0, |icon| {
                    icon.debug_selector(|| "bottom_hook_activity_warning".to_string())
                })
        });
        let hook_activity_button = components::Button::new("bottom_hook_activity", "")
            .selected(keep_minimized)
            .start_slot(activity_icon)
            .borderless()
            .disabled_when(active_repo_id.is_none(), OPEN_REPO_REASON)
            .tooltip(if keep_minimized {
                "Git activity — keep minimized enabled"
            } else {
                "Git activity"
            })
            .on_click(theme, cx, move |this, _e, window, cx| {
                let Some(repo_id) = active_repo_id else {
                    return;
                };
                this.open_popover_centered(
                    PopoverKind::HookActivity {
                        repo_id,
                        operation_id: None,
                    },
                    window,
                    cx,
                );
            });

        let name = crate::view::product_name();
        let discord_badge = crate::view::community_url().map(|url| {
            let label: SharedString = format!("Join the {name} Discord").into();
            status_bar_link("bottom_status_bar_discord", url, ui_scale_percent, theme)
                .group("bottom_status_bar_discord")
                .aria_label(label.clone())
                .control_interaction(InteractionStyle::link(theme), InteractionState::default())
                .child(
                    svg_icon(
                        "icons/discord.svg",
                        theme.colors.foreground.secondary,
                        scaled_px(12.0),
                    )
                    .group_hover_style("bottom_status_bar_discord", move |s| {
                        s.text_color(theme.colors.accent.foreground)
                    }),
                )
                .gitcomet_tooltip(theme, label)
        });

        let mark_size = window.pixel_snap(scaled_px(BRAND_MARK_SIZE_PX));
        let brand = div()
            .id("bottom_status_bar_brand_link")
            .debug_selector(|| "bottom_status_bar_brand_link".to_string())
            .h(status_bar_item_height(ui_scale_percent, theme))
            .flex()
            .items_center()
            .gap(scaled_px(4.0))
            .text_color(theme.colors.foreground.secondary)
            .tab_index(0)
            .control_interaction(InteractionStyle::link(theme), InteractionState::default())
            .child(brand_mark(mark_size, "bottom_status_bar_brand_mark"))
            .child(
                div()
                    .debug_selector(|| "bottom_status_bar_brand".to_string())
                    .h(status_bar_item_height(ui_scale_percent, theme))
                    .flex()
                    .items_center()
                    .text_size(theme.ui_text(11.0))
                    .line_height(scaled_px(theme.metrics.ui_text(12.0)))
                    .child(name),
            )
            .when_some(crate::view::website_url(), |brand, url| {
                brand
                    .on_activate(
                        false,
                        controls::ControlActivation::Action,
                        cx.listener(move |_this, _e: &ClickEvent, _window, cx| {
                            cx.stop_propagation();
                            crate::view::platform_open::open_url_later(url, cx);
                        }),
                    )
                    .gitcomet_tooltip(
                        theme,
                        format!("Open {}", url.trim_start_matches("https://")).into(),
                    )
            });

        let version_label: SharedString =
            format!("v{}", gitcomet_core::identity::current().version()).into();
        let version_link = div()
            .id("bottom_status_bar_version")
            .debug_selector(|| "bottom_status_bar_version".to_string())
            .h(status_bar_item_height(ui_scale_percent, theme))
            .flex()
            .items_center()
            .text_size(theme.ui_text(11.0))
            .line_height(scaled_px(theme.metrics.ui_text(12.0)))
            .text_color(theme.colors.foreground.secondary)
            .tab_index(0)
            .control_interaction(InteractionStyle::link(theme), InteractionState::default())
            .when_some(crate::view::releases_url(), |link, url| {
                link.on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |_this, _e: &ClickEvent, _window, cx| {
                        cx.stop_propagation();
                        crate::view::platform_open::open_url_later(url, cx);
                    }),
                )
                .gitcomet_tooltip(theme, format!("View {name} releases").into())
            })
            .child(version_label);

        let mut items = BarItems::new(cx);
        items.push(BuiltinBarItem::SidebarToggle, sidebar_toggle);
        if filesystem_pending {
            items.push(
                BuiltinBarItem::FilesystemProgress,
                components::Button::new(
                    "filesystem_progress",
                    self.state
                        .filesystem
                        .progress
                        .as_ref()
                        .map(|progress| {
                            format!(
                                "Files: {}/{} · Cancel",
                                progress.completed_items, progress.total_items
                            )
                        })
                        .unwrap_or_else(|| "Files: waiting · Cancel".into()),
                )
                .borderless()
                .on_click(theme, cx, |this, _, _, cx| {
                    let _ =
                        this.root_view
                            .request(RootRequest::CancelFilesystemOperations, None, cx);
                }),
            );
        }
        items.extensions(&self.extension_items, &self.active_view);
        items.push(BuiltinBarItem::DetailsToggle, details_toggle);
        items.push(BuiltinBarItem::HookActivity, hook_activity_button);
        let documents = {
            let (documents_shown, picker_open) = self
                .root_view
                .upgrade()
                .map(|root| {
                    let root = root.read(cx);
                    (root.documents_active, root.document_picker_open(cx))
                })
                .unwrap_or_default();
            components::Button::new("bottom_documents", "")
                .start_slot(svg_icon(
                    "icons/file.svg",
                    theme.colors.foreground.secondary,
                    scaled_px(16.),
                ))
                .selected(documents_shown)
                .open(picker_open)
                .borderless()
                .on_click_with_bounds(theme, cx, |this, _, bounds, window, cx| {
                    let _ = this.root_view.request(
                        RootRequest::ToggleDocumentPicker(bounds),
                        Some(window),
                        cx,
                    );
                })
                .gitcomet_tooltip(theme, "Open a file".into())
                .debug_selector(|| "bottom_documents".into())
        };
        items.push(BuiltinBarItem::Documents, documents);
        items.push(
            BuiltinBarItem::KeyboardShortcuts,
            components::Button::new("bottom_keyboard_shortcuts", "")
                .start_slot(svg_icon(
                    "icons/keyboard.svg",
                    theme.colors.foreground.secondary,
                    scaled_px(16.0),
                ))
                .borderless()
                .on_click(theme, cx, |this, _, window, cx| {
                    let _ =
                        this.root_view
                            .request(RootRequest::ToggleShortcutHelp, Some(window), cx);
                })
                .gitcomet_tooltip(theme, "Keyboard shortcuts".into()),
        );
        items.push(BuiltinBarItem::Zoom, zoom_button);
        let chips = branding_chips(ui_scale_percent, theme)
            .child(brand)
            .child(version_link)
            .children(cfg!(debug_assertions).then(|| dev_badge(ui_scale_percent, theme)));
        let branding = div()
            .min_w_0()
            .flex()
            .items_center()
            .children(self.edition_strip.clone())
            .when(self.edition_strip.is_none(), |row| {
                row.child(
                    // Branding chips want more air between them than the
                    // toggles, which read as one control group.
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .pl(scaled_px(6.0))
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(scaled_px(6.0))
                                .children(discord_badge)
                                .children(edition_link(window, ui_scale_percent, theme)),
                        )
                        .child(chips),
                )
            });
        items.push(BuiltinBarItem::Branding, branding);
        items
    }
}

impl Render for BottomStatusBarView {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        #[cfg(any(test, feature = "benchmarks"))]
        {
            self.render_count += 1;
        }
        let mut items = self.bar_items(false, window, cx);
        let theme = AppTheme::current(cx);
        let scale = crate::ui_scale::UiScale::current(cx);
        div()
            .id("bottom_status_bar")
            .debug_selector(|| "bottom_status_bar".into())
            .w_full()
            .h(bottom_status_bar_height(cx))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .px_2()
            .bg(theme.colors.surface.chrome)
            .when_some(
                crate::kit::window_chrome::client_frame_corner_rounding(theme, window),
                |d, rounding| {
                    d.when(rounding.bottom_left, |d| d.rounded_bl(rounding.radius))
                        .when(rounding.bottom_right, |d| d.rounded_br(rounding.radius))
                },
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(scale.px(2.0))
                    .h_full()
                    .children(bar_items::placed_views(
                        &self.relocated_items,
                        BarItemLocation::StatusBarStart,
                    ))
                    .children(items.take(BarItemLocation::StatusBarStart))
                    .children(wsl_badge(&self.state, theme, scale)),
            )
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(scale.px(2.0))
                    .h_full()
                    .children(bar_items::placed_views(
                        &self.relocated_items,
                        BarItemLocation::StatusBarEnd,
                    ))
                    .children(items.take(BarItemLocation::StatusBarEnd)),
            )
    }
}

/// The product's mark beside its name: a branded mark keeps its own colours;
/// GitComet's is the blue mask on the app icon's dark plate, so it looks the
/// same on light and dark themes.
fn brand_mark(size: Pixels, selector: &'static str) -> AnyElement {
    if gitcomet_core::identity::current()
        .branding()
        .mark_svg
        .is_some()
    {
        gpui::img("brand/mark.svg")
            .debug_selector(move || selector.into())
            .size(size)
            .flex_none()
            .into_any_element()
    } else {
        div()
            .debug_selector(move || selector.into())
            .size(size)
            .flex_none()
            .rounded(size * 0.22)
            .bg(gpui::rgb(0x00131d))
            .child(svg_icon("brand/mark.svg", gpui::rgb(0x5ac1fe), size))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{details_toggle_icon_path, sidebar_toggle_icon_path};

    #[test]
    fn pane_toggle_arrows_only_appear_when_the_panel_is_collapsed() {
        assert_eq!(sidebar_toggle_icon_path(false), "icons/side_panel_left.svg");
        assert_eq!(
            sidebar_toggle_icon_path(true),
            "icons/side_panel_left_expand.svg"
        );
        assert_eq!(
            details_toggle_icon_path(false),
            "icons/side_panel_right.svg"
        );
        assert_eq!(
            details_toggle_icon_path(true),
            "icons/side_panel_right_expand.svg"
        );
    }
}
