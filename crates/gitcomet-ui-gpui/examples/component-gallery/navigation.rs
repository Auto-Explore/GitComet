use crate::preview::{caption, column, popup, row, section};
use gitcomet_ui_kit::{
    click::PointerClickExt, components::*, theme::AppTheme, tooltip::GitCometTooltipExt,
    ui_scale::UiScale,
};
use gpui::prelude::*;
use gpui::{
    Bounds, ClickEvent, Context, Div, MouseButton, MouseDownEvent, Pixels, Window, div, px,
};

const REPOS: [&str; 8] = [
    "desktop-workspace",
    "ui-kit",
    "media",
    "terminal",
    "docs",
    "website",
    "extensions",
    "themes",
];
const PANELS: [(&str, &str); 3] = [
    ("Changes", "icons/file.svg"),
    ("History", "icons/history.svg"),
    ("Branches", "icons/git_branch.svg"),
];

#[derive(Clone, Copy)]
enum LayoutInvoker {
    Header,
    Tab,
}

pub struct Navigation {
    selected: usize,
    repos: Vec<&'static str>,
    scroll: TabBarScroll,
    header: usize,
    layout: ListLayout,
    menu: Option<(LayoutInvoker, Bounds<Pixels>)>,
    terminal: bool,
    closed: bool,
    bar: usize,
}

impl Default for Navigation {
    fn default() -> Self {
        Self {
            selected: 0,
            repos: REPOS[..3].to_vec(),
            scroll: TabBarScroll::new(),
            header: 0,
            layout: ListLayout::Flat,
            menu: None,
            terminal: true,
            closed: false,
            bar: 0,
        }
    }
}

impl Navigation {
    fn tabs(&self, theme: AppTheme, cx: &mut Context<Self>) -> Div {
        let mut tabs = TabBar::new("repositories").scroll(self.scroll.clone());
        for (i, &label) in self.repos.iter().enumerate() {
            let mut tab = Tab::new(label)
                .selected(self.selected == i)
                .responsive_width(px(156.))
                .child(div().overflow_hidden().whitespace_nowrap().child(label));
            if self.selected == i && self.repos.len() > 1 {
                let bg = theme.colors.surface.chrome;
                let close = inline_icon_button(
                    "close-repo",
                    theme,
                    px(20.),
                    "icons/generic_close.svg",
                    px(12.),
                    theme.colors.foreground.primary,
                    true,
                )
                .debug_selector(|| "close-repo".into())
                .bg(bg);
                let close = on_nested_control_click(close, cx, move |this, _, _, cx| {
                    this.repos.remove(i);
                    this.selected = i.min(this.repos.len() - 1);
                    this.scroll.scroll_to_tab(this.selected);
                    cx.notify();
                })
                .gitcomet_tooltip(theme, "Close repository".into());
                tab = tab.end_slot(
                    div()
                        .flex()
                        .h(px(20.))
                        .child(trailing_fade(bg, px(16.)))
                        .child(close),
                );
            }
            let tab = tab
                .render(theme)
                .debug_selector(move || label.into())
                .on_activate(
                    false,
                    ControlActivation::Composite,
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.selected = i;
                        this.scroll.scroll_to_tab(i);
                        cx.notify();
                    }),
                );
            tabs = tabs.tab(tab);
        }
        let next = REPOS.into_iter().find(|repo| !self.repos.contains(repo));
        let add = Button::new("add-repo", "+")
            .unscaled()
            .disabled(next.is_none())
            .on_click(theme, cx, move |this, _, _, cx| {
                let Some(repo) = next else { return };
                this.selected = this.repos.len();
                this.repos.push(repo);
                this.scroll.scroll_to_tab(this.selected);
                cx.notify();
            })
            .gitcomet_tooltip(theme, "Add a repository tab".into());
        div()
            .bg(theme.colors.surface.chrome)
            .text_size(px(13.))
            .child(
                div()
                    .bg(theme.colors.surface.panel)
                    .h(px(38.))
                    .child(tabs.tab_end(add).render()),
            )
            .child(div().p_3().child(format!(
                "Selected repository · {}",
                self.repos[self.selected]
            )))
    }

    fn header(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        let layout = list_layout_button("layout", self.layout, theme, scale)
            .open(matches!(self.menu, Some((LayoutInvoker::Header, _))))
            .on_click(theme, cx, |this, event, _, cx| {
                if !event.standard_click() {
                    return;
                }
                this.layout = this.layout.next();
                cx.notify();
            })
            .on_pointer_click(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    let anchor = Bounds::new(event.position, Default::default());
                    this.menu = Some((LayoutInvoker::Header, anchor));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .gitcomet_tooltip(theme, self.layout.tooltip());
        let mut header = PanelHeader::new("panel", cx)
            .tools(1)
            .fold_inactive_labels();
        for (i, (name, icon)) in PANELS.into_iter().enumerate() {
            header = header.tab(name, name, Some(icon.into()), self.header == i, name);
        }
        let header = header.render(
            theme,
            scale,
            theme.colors.surface.panel,
            vec![layout.into_any_element()],
            cx,
            |this, index, _, cx| {
                this.header = index;
                cx.notify();
            },
        );
        let segmented = SegmentedControl::new("adaptive")
            .adaptive()
            .segment(
                Segment::new("changes", "Changes")
                    .icon(PANELS[0].1)
                    .selected(self.header == 0),
            )
            .segment(
                Segment::new("history", "History")
                    .icon(PANELS[1].1)
                    .selected(self.header == 1),
            )
            .segment(
                Segment::new("branches", "Branches")
                    .icon(PANELS[2].1)
                    .selected(self.header == 2),
            )
            .segment(
                Segment::new("locked", "Tags")
                    .icon("icons/tag.svg")
                    .disabled(true),
            )
            .render(theme, scale, cx, |this, index, _, cx| {
                this.header = index;
                cx.notify();
            });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(header)
            .child(div().max_w(scale.px(440.)).child(segmented))
            .child(caption(
                theme,
                format!("{} · {}", PANELS[self.header].0, self.layout.label()),
            ))
    }

    fn panel_tabs(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        let log = panel_tab(
            "reflog",
            theme,
            scale,
            "icons/history.svg",
            "Reflog",
            !self.terminal,
        )
        .on_activate(
            false,
            ControlActivation::Composite,
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.terminal = false;
                cx.notify();
            }),
        );
        let terminal = if self.closed {
            Button::new("reopen", "Reopen terminal").on_click(theme, cx, |this, _, _, cx| {
                this.closed = false;
                this.terminal = true;
                cx.notify();
            })
        } else {
            let close = panel_tab_close(
                "close-terminal",
                theme,
                scale,
                panel_tab_text_color(theme, self.terminal),
            );
            panel_tab(
                "terminal",
                theme,
                scale,
                "icons/terminal.svg",
                "Terminal",
                self.terminal,
            )
            .child(on_nested_control_click(close, cx, |this, _, _, cx| {
                this.closed = true;
                this.terminal = false;
                cx.notify();
            }))
            .on_activate(
                false,
                ControlActivation::Composite,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.terminal = true;
                    cx.notify();
                }),
            )
        };
        let mut bars = row();
        for (index, (name, icon)) in PANELS.into_iter().enumerate() {
            let mut tab = BarTab::new(format!("bar-{index}"))
                .icon(icon)
                .selected(index == self.bar);
            if index != 2 {
                tab = tab.label(name);
            }
            bars = bars.child(
                tab.render(theme, scale)
                    .on_activate(
                        false,
                        ControlActivation::Action,
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.bar = index;
                            cx.notify();
                        }),
                    )
                    .gitcomet_tooltip(theme, name.into()),
            );
        }
        let open = matches!(self.menu, Some((LayoutInvoker::Tab, _)));
        let layout = BarTab::new("layout-tab")
            .label(self.layout.label())
            .end_icon("icons/chevron_down.svg")
            .open(open)
            .render(theme, scale)
            .on_activate(
                false,
                ControlActivation::Action,
                cx.listener(move |this, event: &ClickEvent, _, cx| {
                    let anchor = Bounds::new(event.position(), Default::default());
                    this.menu = (!open).then_some((LayoutInvoker::Tab, anchor));
                    cx.notify();
                }),
            );
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(row().child(terminal).child(log))
            .child(bars.child(layout))
    }
}

impl Render for Navigation {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let scale = UiScale::current(cx);
        let mut content = column()
            .child(section(theme, "Repository tabs", "Close the active tab or add one with +. The close button fades the label beneath it. The strip scrolls at the minimum tab width.", self.tabs(theme, cx)))
            .child(section(theme, "Panel header and segmented control", "The header folds inactive labels. The segments below adapt to the available width. Click the layout icon to cycle or right-click to choose.", self.header(theme, scale, cx)))
            .child(section(theme, "Panel and bar tabs", "Close and reopen the terminal. The last bar tab opens the same layout choices as the header.", self.panel_tabs(theme, scale, cx)));
        if let Some((_, anchor)) = self.menu {
            let options = ListLayout::ALL.map(|layout| {
                ContextMenuEntry::new(layout.key(), layout.label())
                    .selected(self.layout == layout)
                    .icon(ContextMenuIconSlot::Icon(layout.icon().into()))
                    .on_select(theme, scale, cx, move |this, _, _, cx| {
                        this.layout = layout;
                        this.menu = None;
                        cx.notify();
                    })
                    .debug_selector(move || format!("choose-{}", layout.key()))
            });
            content = content.child(popup(
                anchor,
                window,
                cx,
                |this| this.menu = None,
                div().flex().flex_col().children(options),
            ));
        }
        content
    }
}
