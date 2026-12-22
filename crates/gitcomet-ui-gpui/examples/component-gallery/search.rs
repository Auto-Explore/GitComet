use crate::preview::{column, input, row, section};
use gitcomet_core::text_search::TextSearchMatcher;
use gitcomet_ui_kit::{
    TextInputChanged, components::*, theme::AppTheme, tooltip::GitCometTooltipExt,
    ui_scale::UiScale,
};
use gpui::prelude::*;
use gpui::{Context, Div, Entity, HighlightStyle, StyledText, Window, div};
use palette::IntoColor;
use std::ops::Range;
use std::rc::Rc;

const EXCERPT: &str = "Branch selector\nSearch local branches and remote branches.\nSelect a branch to compare it with the current branch.";

#[derive(Clone, Copy, PartialEq)]
enum Placement {
    Docked,
    Floating,
    Sidebar,
}

pub struct Search {
    query: Entity<TextInput>,
    bar: Rc<QuickSearchState>,
    examples: [Rc<QuickSearchState>; 4],
    options: SearchToggles,
    changed_lines: bool,
    placement: Placement,
    open: bool,
    matches: Vec<Range<usize>>,
    status: QuickSearchStatus,
}

impl Search {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = input(
            TextInputOptions {
                placeholder: "Find in text".into(),
                chrome: TextInputChrome::None,
                multiline: true,
                ..Default::default()
            },
            "branch",
            cx,
        );
        query.update(cx, |input, _| input.set_submit_on_enter(true));
        cx.subscribe(&query, |this, _, _: &TextInputChanged, cx| this.search(cx))
            .detach();
        cx.observe_in(&query, window, |this, field, window, cx| {
            let (enter, escape) = field.update(cx, |input, _| {
                (input.take_enter_pressed(), input.take_escape_pressed())
            });
            if enter {
                this.step(true, window, cx);
            }
            if escape {
                this.close(window, cx);
            }
        })
        .detach();
        let mut this = Self {
            query,
            bar: QuickSearchState::new(),
            examples: Default::default(),
            options: SearchToggles::default(),
            changed_lines: false,
            placement: Placement::Docked,
            open: true,
            matches: Vec::new(),
            status: QuickSearchStatus::Empty,
        };
        this.search(cx);
        this
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let matcher = TextSearchMatcher::new(self.query.read(cx).text(), self.options);
        matcher.find_ranges_into(EXCERPT, &mut self.matches, EXCERPT.len());
        self.status = if matcher.regex_error().is_some() {
            QuickSearchStatus::InvalidRegex
        } else if matcher.is_empty() {
            QuickSearchStatus::Empty
        } else if self.matches.is_empty() {
            QuickSearchStatus::NoMatches
        } else {
            QuickSearchStatus::Position {
                current: Some(0),
                total: self.matches.len(),
                complete: true,
            }
        };
        cx.notify();
    }

    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let QuickSearchStatus::Position {
            current: Some(index),
            total,
            ..
        } = &mut self.status
        {
            *index = (*index + if forward { 1 } else { *total - 1 }) % *total;
            window.focus(&self.query.read(cx).focus_handle(), cx);
            cx.notify();
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.bar.dismiss_menu() {
            self.open = false;
            window.blur(cx);
        }
        cx.notify();
    }

    fn controls(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        use Placement::*;
        let modes = [Docked, Floating, Sidebar];
        let mut places = SegmentedControl::new("search-placement");
        for mode in modes {
            let label = match mode {
                Docked => "Docked",
                Floating => "Floating",
                Sidebar => "Sidebar",
            };
            places = places.segment(Segment::new(label, label).selected(mode == self.placement));
        }
        let selector = places.render(theme, scale, cx, move |this, i, _, cx| {
            this.placement = modes[i];
            this.bar = QuickSearchState::new();
            this.open = true;
            cx.notify();
        });
        let toggle = quick_search_toggle("find", self.open, scale.px(14.), theme)
            .on_click(theme, cx, |this, _, window, cx| {
                if this.open {
                    this.close(window, cx);
                } else {
                    this.open = true;
                    window.focus(&this.query.read(cx).focus_handle(), cx);
                    cx.notify();
                }
            })
            .gitcomet_tooltip(
                theme,
                if self.open {
                    "Close search"
                } else {
                    "Find in text"
                }
                .into(),
            );
        row().child(selector).child(toggle)
    }

    fn search_bar(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        let bar = QuickSearchBar::<Self>::new("demo", &self.bar, self.status)
            .input(self.query.clone())
            .options(self.options, |this, options, window, cx| {
                this.options = options;
                this.search(cx);
                window.focus(&this.query.read(cx).focus_handle(), cx);
            })
            .host_toggle(
                QuickSearchToggle {
                    suffix: "changed_lines",
                    label: "±",
                    menu_label: "Search changed lines",
                    tooltip: "A toggle of the host's own, after the shared ones",
                },
                self.changed_lines,
                |this, on, _, cx| {
                    this.changed_lines = on;
                    cx.notify();
                },
            )
            .navigation(!self.matches.is_empty(), Self::step)
            .on_close(Self::close);
        let bar = match self.placement {
            Placement::Docked => bar,
            Placement::Floating => bar.floating().newline(|this, window, cx| {
                this.query.update(cx, |input, cx| {
                    input.replace_selection_utf8("\n", cx);
                    window.focus(&input.focus_handle(), cx);
                });
            }),
            Placement::Sidebar => bar.sidebar(self.query.read(cx).focus_handle()),
        };
        div()
            .w_full()
            .when(self.placement == Placement::Sidebar, |d| {
                d.max_w(scale.px(SIDEBAR_COMPACT_WIDTH_PX))
                    .bg(theme.colors.sidebar.background)
            })
            .child(bar.render(theme, scale, cx))
    }

    fn text(&self, theme: AppTheme) -> Div {
        let editor = theme.colors.editor;
        let highlights = self.matches.iter().enumerate().filter(|_| self.open).map(|(i, range)| {
            let active = matches!(self.status, QuickSearchStatus::Position {current: Some(n), ..} if n == i);
            let (text, bg) = if active {
                (theme.colors.accent.on_solid, theme.colors.accent.solid)
            } else {
                (editor.search_match_foreground, editor.search_match_background)
            };
            (range.clone(), HighlightStyle {
                color: Some(text.into_color()), background_color: Some(bg.into_color()), ..Default::default()
            })
        });
        div()
            .bg(editor.background)
            .text_color(editor.foreground)
            .p_3()
            .child(StyledText::new(EXCERPT).with_highlights(highlights))
    }
}

impl Render for Search {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let scale = UiScale::current(cx);
        let demo = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.controls(theme, scale, cx))
            .when(self.open, |d| d.child(self.search_bar(theme, scale, cx)))
            .child(self.text(theme));
        let statuses = [
            ("loading", QuickSearchStatus::Searching),
            (
                "partial",
                QuickSearchStatus::Stream {
                    current: Some(0),
                    total: 8,
                    files: 3,
                    complete: false,
                },
            ),
            (
                "scanning",
                QuickSearchStatus::Scanning {
                    current: Some(2),
                    total: 12,
                    percent: 40,
                },
            ),
            ("failed", QuickSearchStatus::Failed),
        ];
        let examples =
            div()
                .flex()
                .flex_col()
                .gap_2()
                .children(
                    statuses
                        .into_iter()
                        .zip(&self.examples)
                        .map(|((id, status), state)| {
                            QuickSearchBar::new(id, state, status)
                                .input("branch")
                                .render(theme, scale, cx)
                        }),
                );
        column()
            .child(section(theme, "QuickSearchBar", "Search the excerpt, try whole words or an invalid regex, then change placement to inspect overflow controls.", demo))
            .child(section(theme, "Search status", "Static examples show a pending search, partial results across files, a search that says how far it is and a failed search.", examples))
    }
}
