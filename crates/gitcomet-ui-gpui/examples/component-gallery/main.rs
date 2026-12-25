mod actions;
mod buttons;
mod catalog;
mod feedback;
mod icons;
mod identity;
mod inputs;
mod lists;
mod media;
mod menus;
mod navigation;
mod picker;
mod preview;
mod search;
mod settings;
mod terminal;
#[cfg(test)]
mod tests;
mod text;
mod usage;

use catalog::PAGES;
use gitcomet_ui_gpui::{GitCometAssets, gallery};
use gitcomet_ui_kit::{
    appearance::{self, UiDensity},
    bundled_fonts,
    components::*,
    current_window,
    focus_order::TabScope,
    font_preferences,
    icons::svg_icon,
    linux_gui_env::LinuxGuiEnvironment,
    theme::{self, AppTheme},
    tooltip::{self, GitCometTooltipExt},
    ui_runtime,
    ui_scale::{self, UiScale},
    window_chrome::{self, TitleBarState, TitledWindow},
};
use gpui::prelude::*;
use gpui::{
    AnyView, App, ClickEvent, Context, Div, Entity, FontWeight, KeyDownEvent, MouseDownEvent,
    ScrollHandle, Window, div, px,
};

fn title() -> String {
    format!(
        "{} Component Gallery",
        gitcomet_core::identity::current().display_name()
    )
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("--usage") {
        return usage::report(args.collect());
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    gitcomet_ui_kit::linux_gui_env::LinuxDisplay::install();
    ui_runtime::install(ui_runtime::UiRuntime::live());
    gpui_platform::application()
        .with_assets(GitCometAssets::default())
        .run(|cx| {
            bundled_fonts::register(cx).expect("register bundled fonts");
            gallery::bind_keys(cx);
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let opened = cx.open_window(gallery::window_options(&title(), cx), |window, cx| {
                cx.new(|cx| Gallery::new(window, cx))
            });
            cx.spawn(async move |cx| {
                opened.await.expect("open the component gallery");
                cx.update(|cx| cx.activate(true));
            })
            .detach();
        });
    Ok(())
}

struct Gallery {
    chrome: TitleBarState,
    filter: Entity<TextInput>,
    navigation: ScrollHandle,
    content: ScrollHandle,
    active: usize,
    preview: AnyView,
    themes: Vec<theme::ThemeOption>,
    selected_theme: usize,
    show_usage: bool,
    dialog: Option<Dialog>,
}

#[derive(Clone, Copy, PartialEq)]
enum DialogKind {
    Themes,
    Navigation,
}

struct Dialog {
    kind: DialogKind,
    scope: TabScope,
    previous_focus: Option<gpui::FocusHandle>,
    scroll: ScrollHandle,
}

impl Gallery {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        appearance::initialize(Default::default(), cx);
        font_preferences::current_or_initialize(window, Default::default(), cx);
        ui_scale::apply_to_window(window, ui_scale::DEFAULT_UI_SCALE_PERCENT);
        let themes: Vec<_> = theme::available_themes()
            .into_iter()
            .filter(|option| !option.custom)
            .collect();
        let selected_theme = themes
            .iter()
            .position(|option| option.key == theme::DEFAULT_DARK_THEME_KEY)
            .expect("bundled default dark theme");
        let theme = AppTheme::gitcomet_dark().with_appearance(appearance::current(cx));
        theme::set_window_theme(cx, window.window_handle().window_id(), theme);
        let filter = cx.new(|cx| {
            TextInput::new(
                TextInputOptions {
                    placeholder: "Find a component".into(),
                    leading_icon: Some("icons/zoom.svg"),
                    ..Default::default()
                },
                cx,
            )
        });
        cx.observe_in(&filter, window, |this, input, window, cx| {
            let (enter, escape) = input.update(cx, |input, _| {
                (input.take_enter_pressed(), input.take_escape_pressed())
            });
            if escape {
                input.update(cx, |input, cx| input.set_text("", cx));
            } else if enter && let Some(index) = this.matches(cx).next() {
                this.select(index, window, cx);
            }
            cx.notify();
        })
        .detach();
        cx.subscribe(
            &filter,
            |this, _, _: &gitcomet_ui_kit::TextInputChanged, _| {
                this.navigation.set_offset(Default::default());
            },
        )
        .detach();
        Self {
            chrome: TitleBarState::default(),
            filter,
            navigation: ScrollHandle::new(),
            content: ScrollHandle::new(),
            active: 0,
            preview: (PAGES[0].build)(window, cx),
            themes,
            selected_theme,
            show_usage: false,
            dialog: None,
        }
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.active = index;
        self.preview = (PAGES[index].build)(window, cx);
        self.content.set_offset(Default::default());
        self.dismiss(window, cx);
        cx.notify();
    }

    fn matches(&self, cx: &App) -> impl Iterator<Item = usize> + use<> {
        let query = self.filter.read(cx).text().trim().to_lowercase();
        PAGES
            .iter()
            .enumerate()
            .filter_map(move |(i, page)| page.matches(&query).then_some(i))
    }

    fn open(&mut self, kind: DialogKind, window: &mut Window, cx: &mut Context<Self>) {
        let scope = TabScope::modal(cx);
        let previous_focus = window.focused(cx);
        window.focus(scope.container(), cx);
        self.dialog = Some(Dialog {
            kind,
            scope,
            previous_focus,
            scroll: ScrollHandle::new(),
        });
        cx.notify();
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dialog) = self.dialog.take() {
            if let Some(focus) = dialog.previous_focus {
                window.focus(&focus, cx);
            }
            cx.notify();
        }
    }

    fn apply_theme(&self, window: &mut Window, cx: &mut Context<Self>) {
        let theme = AppTheme::from_key(&self.themes[self.selected_theme].key)
            .expect("theme from the bundled catalog")
            .with_appearance(appearance::current(cx));
        theme::set_window_theme(cx, window.window_handle().window_id(), theme);
        cx.notify();
    }

    fn density(
        &self,
        theme: AppTheme,
        scale: UiScale,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let mut control = SegmentedControl::new("density");
        for density in UiDensity::ALL {
            control = control.segment(
                Segment::new(density.key(), density.label())
                    .selected(density == theme.metrics.density),
            );
        }
        control.render(theme, scale, cx, |this, index, window, cx| {
            let mut metrics = appearance::current(cx);
            metrics.density = UiDensity::ALL[index];
            gitcomet_ui_kit::globals::set(cx, metrics);
            this.apply_theme(window, cx);
        })
    }

    fn zoom(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        let percent = scale.percent();
        let mut button = |id, label: String, target, tooltip: &'static str| {
            Button::new(id, label)
                .disabled_when(target == percent, "The window is already at this zoom.")
                .tooltip(tooltip)
                .on_click(theme, cx, move |_, _, window, cx| {
                    ui_scale::set_window_percent(
                        cx,
                        window.window_handle().window_id(),
                        Some(target),
                    );
                    ui_scale::apply_to_window(window, target);
                    window.refresh();
                    cx.notify();
                })
        };
        div()
            .flex()
            .items_center()
            .justify_between()
            .px_2()
            .child(button(
                "zoom-out",
                "−".into(),
                ui_scale::step_down(percent),
                "Zoom out",
            ))
            .child(button(
                "zoom-reset",
                ui_scale::label(percent),
                ui_scale::DEFAULT_UI_SCALE_PERCENT,
                "Reset zoom",
            ))
            .child(button(
                "zoom-in",
                "+".into(),
                ui_scale::step_up(percent),
                "Zoom in",
            ))
    }

    fn sidebar(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        let mut items = div().flex().flex_col().p_2().gap_1();
        let mut found = false;
        for index in self.matches(cx) {
            found = true;
            let page = &PAGES[index];
            items = items.child(
                settings_nav_item(
                    page.title,
                    page.icon,
                    page.title,
                    index == self.active,
                    theme,
                    scale,
                )
                .on_activate(
                    false,
                    ControlActivation::Action,
                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.select(index, window, cx);
                    }),
                ),
            );
        }
        if !found {
            items = items.child(empty_state_message(theme, "No components found"));
        }
        div()
            .flex()
            .flex_col()
            .h_full()
            .min_h_0()
            .bg(theme.colors.surface.chrome)
            .border_r_1()
            .border_color(theme.colors.stroke.default)
            .child(
                div()
                    .p_3()
                    .pb_1()
                    .flex()
                    .gap_1()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .debug_selector(|| "component-filter".into())
                            .child(self.filter.clone()),
                    )
                    .when(!self.filter.read(cx).text().is_empty(), |d| {
                        d.child(
                            Button::new("clear-filter", "")
                                .start_slot(svg_icon(
                                    "icons/generic_close.svg",
                                    theme.colors.foreground.secondary,
                                    scale.px(12.),
                                ))
                                .on_click(theme, cx, |this, _, window, cx| {
                                    this.filter.update(cx, |input, cx| input.set_text("", cx));
                                    window.focus(&this.filter.read(cx).focus_handle(), cx);
                                })
                                .gitcomet_tooltip(theme, "Clear filter".into()),
                        )
                    }),
            )
            .child(preview::scroll(
                "navigation",
                &self.navigation,
                theme,
                items,
            ))
            .child(
                div()
                    .border_t_1()
                    .border_color(theme.colors.stroke.subtle)
                    .py_2()
                    .child(self.zoom(theme, scale, cx)),
            )
    }

    fn usage(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        let page = &PAGES[self.active];
        let file = page.source.rsplit('/').next().unwrap();
        let toggle = settings_summary_row(
            "usage",
            "Usage and overrides",
            file,
            self.show_usage,
            theme,
            scale,
        )
        .on_activate(
            false,
            ControlActivation::Action,
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.show_usage = !this.show_usage;
                cx.notify();
            }),
        );
        div().pb_4().child(toggle).when(self.show_usage, |d| {
            d.child(
                settings_detail_container("usage-notes", theme)
                    .p_3()
                    .gap_2()
                    .child(preview::caption(theme, format!("src/view/{}", page.source)))
                    .child(page.behavior)
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Shared behavior"),
                    )
                    .child(page.shared),
            )
        })
    }

    fn header(&self, theme: AppTheme, scale: UiScale, narrow: bool, cx: &mut Context<Self>) -> Div {
        let page = &PAGES[self.active];
        let theme_label = &self.themes[self.selected_theme].label;
        let theme_button = Button::new(
            "choose-theme",
            if narrow {
                "".into()
            } else {
                theme_label.clone()
            },
        )
        .style(ButtonStyle::Solid)
        .start_slot(svg_icon(
            "icons/palette.svg",
            theme.colors.accent.foreground,
            scale.px(16.0),
        ))
        .end_slot(svg_icon(
            "icons/chevron_down.svg",
            theme.colors.foreground.secondary,
            scale.px(12.0),
        ))
        .open(
            self.dialog
                .as_ref()
                .is_some_and(|d| d.kind == DialogKind::Themes),
        )
        .on_click(theme, cx, |this, _, window, cx| {
            this.open(DialogKind::Themes, window, cx)
        })
        .gitcomet_tooltip(theme, format!("Theme and density · {theme_label}").into());
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .px_5()
            .py_3()
            .border_b_1()
            .border_color(theme.colors.stroke.subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(narrow, |d| {
                        d.child(
                            Button::new("browse", "")
                                .start_slot(svg_icon(
                                    "icons/menu.svg",
                                    theme.colors.foreground.primary,
                                    scale.px(16.0),
                                ))
                                .on_click(theme, cx, |this, _, window, cx| {
                                    this.open(DialogKind::Navigation, window, cx)
                                })
                                .gitcomet_tooltip(theme, "Browse components".into()),
                        )
                    })
                    .child(
                        div()
                            .text_size(theme.ui_text(20.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(page.title),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(theme_button)
                    .when(!narrow, |d| d.child(self.density(theme, scale, cx)))
                    .child(
                        Button::new("reset", "")
                            .start_slot(svg_icon(
                                "icons/refresh.svg",
                                theme.colors.foreground.secondary,
                                scale.px(15.0),
                            ))
                            .on_click(theme, cx, |this, _, window, cx| {
                                this.select(this.active, window, cx)
                            })
                            .gitcomet_tooltip(theme, "Reset this example".into()),
                    ),
            )
    }
}

impl Gallery {
    fn render_dialog(
        &self,
        dialog: &Dialog,
        theme: AppTheme,
        scale: UiScale,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let height = (window.viewport_size().height - scale.px(84.)).min(scale.px(480.));
        let (title, body) = match dialog.kind {
            DialogKind::Navigation => ("Components", self.sidebar(theme, scale, cx)),
            DialogKind::Themes => {
                let mut options = div().flex().flex_col().p_2();
                for (i, option) in self.themes.iter().enumerate() {
                    let swatch = option.preview;
                    let item = settings_nav_item(
                        option.key.clone(),
                        "icons/palette.svg",
                        option.label.clone(),
                        i == self.selected_theme,
                        theme,
                        scale,
                    )
                    .children([swatch.base, swatch.glow, swatch.secondary].map(|color| {
                        div()
                            .size(scale.px(14.))
                            .rounded_full()
                            .bg(color)
                            .border_1()
                            .border_color(theme.colors.stroke.default)
                    }))
                    .on_activate(
                        false,
                        ControlActivation::Action,
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.selected_theme = i;
                            this.apply_theme(window, cx);
                            this.dismiss(window, cx);
                        }),
                    );
                    options = options.child(item);
                }
                (
                    "Theme and density",
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .child(
                            div()
                                .flex()
                                .px_3()
                                .py_1()
                                .child(self.density(theme, scale, cx)),
                        )
                        .child(preview::scroll("themes", &dialog.scroll, theme, options)),
                )
            }
        };
        let close = Button::new("dismiss", "")
            .start_slot(svg_icon(
                "icons/repo_tab_close.svg",
                theme.colors.foreground.primary,
                scale.px(14.),
            ))
            .on_click(theme, cx, |this, _, window, cx| this.dismiss(window, cx))
            .gitcomet_tooltip(theme, "Close".into());
        let surface = modal_surface(theme)
            .id("gallery-dialog")
            .w(scale.px(360.))
            .max_w_full()
            .flex()
            .flex_col()
            .on_mouse_down_out(
                cx.listener(|this, _: &MouseDownEvent, window, cx| this.dismiss(window, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(close),
            )
            .child(div().h(height).flex().flex_col().child(body));
        dialog
            .scope
            .wrap(
                modal_scrim(theme)
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_3()
                    .child(surface),
            )
            .absolute()
            .inset_0()
    }
}

impl TitledWindow for Gallery {
    fn title_bar_state(&mut self) -> &mut TitleBarState {
        &mut self.chrome
    }

    fn close_window(&mut self, window: &mut Window, _: &mut Context<Self>) {
        window.remove_window();
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        current_window::enter(window, cx);
        let theme = AppTheme::current(cx);
        let scale = UiScale::current(cx);
        let narrow = window.viewport_size().width < scale.px(800.)
            || self
                .dialog
                .as_ref()
                .is_some_and(|d| d.kind == DialogKind::Navigation);
        let body = div()
            .flex()
            .flex_1()
            .min_h_0()
            .when(!narrow, |body| {
                body.child(
                    self.sidebar(theme, scale, cx)
                        .w(scale.px(SIDEBAR_COMPACT_WIDTH_PX))
                        .flex_none(),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(self.header(theme, scale, narrow, cx))
                    .child(preview::scroll(
                        "content",
                        &self.content,
                        theme,
                        div()
                            .p_5()
                            .pt_3()
                            .pr_2()
                            .child(self.usage(theme, scale, cx))
                            .child(self.preview.clone()),
                    )),
            );
        let content = div()
            .size_full()
            .flex()
            .flex_col()
            .relative()
            .overflow_hidden()
            .font(font_preferences::current_ui_font(cx))
            .text_size(theme.ui_text(14.0))
            .text_color(theme.colors.foreground.primary)
            .when(!LinuxGuiEnvironment::has_native_title_bar(window), |d| {
                d.child(window_chrome::title_bar(title(), theme, window, cx).flex_none())
            })
            .child(body)
            .children(
                self.dialog
                    .as_ref()
                    .map(|dialog| self.render_dialog(dialog, theme, scale, window, cx)),
            );
        let root = div()
            .size_full()
            .relative()
            .capture_any_mouse_down(|_: &MouseDownEvent, _, cx| {
                tooltip::dismiss_tooltips_on_mouse_down(cx)
            })
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && this.dialog.is_some() {
                    this.dismiss(window, cx);
                    cx.stop_propagation();
                }
            }));
        let inset = if cfg!(target_os = "windows") {
            px(0.)
        } else {
            window_chrome::client_side_decoration_inset(scale.percent())
        };
        window_chrome::resizable_frame(self, root, inset, window, cx).child(
            window_chrome::window_frame(
                theme,
                window.window_decorations(),
                content.into_any_element(),
                None,
                scale.percent(),
            ),
        )
    }
}
