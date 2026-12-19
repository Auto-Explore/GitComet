use crate::preview::{caption, column, section};
use gitcomet_ui_kit::{components::*, icons::svg_icon, theme::AppTheme, ui_scale::UiScale};
use gpui::prelude::*;
use gpui::{ClickEvent, Context, Div, Window, div};

pub struct Settings {
    layout: ListLayout,
    expanded: bool,
    wrap: bool,
    markers: bool,
    link: bool,
    prefixes: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            layout: ListLayout::Flat,
            expanded: true,
            wrap: true,
            markers: false,
            link: false,
            prefixes: 2,
        }
    }
}

impl Settings {
    fn layout(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        use SettingsOptionDetail::*;
        let icon = svg_icon(
            self.layout.icon(),
            theme.colors.accent.foreground,
            scale.px(14.),
        )
        .into_any_element();
        let summary = settings_summary_row_with_value_prefix(
            "layout",
            "File list",
            Some(icon),
            self.layout.label(),
            self.expanded,
            theme,
            scale,
        )
        .on_activate(
            false,
            ControlActivation::Action,
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.expanded = !this.expanded;
                cx.notify();
            }),
        );
        let mut group = div().flex().flex_col().gap_1().child(summary);
        if self.expanded {
            let options = ListLayout::ALL.map(|layout| {
                let detail = match layout {
                    ListLayout::Flat => Inline("Default".into()),
                    ListLayout::Tree => SecondLine("Nest files under their folders.".into()),
                    ListLayout::Groups => Description("Group files by change type. This longer explanation can wrap in a narrow settings window.".into()),
                };
                settings_option_row(layout.key(), layout.label(), detail, layout == self.layout, Option::None, theme, scale)
                    .on_activate(false, ControlActivation::Action, cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.layout = layout;
                        this.expanded = false;
                        cx.notify();
                    }))
            });
            group =
                group.child(settings_detail_container("layout-options", theme).children(options));
        }
        group
    }
}

const PREFIXES: [(&str, &str); 4] = [
    ("feature/", "Features"),
    ("release/", "Releases"),
    ("hotfix/", "Hotfixes"),
    ("support/", "Support"),
];

impl Settings {
    fn table(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        let cell = |text: &'static str| div().truncate().child(text).into_any_element();
        let columns = vec![
            SettingsTableColumn::field("Branch prefix", 120.)
                .help("Branches that start with this text join the group."),
            SettingsTableColumn::separator(16.),
            SettingsTableColumn::field("Group", 120.),
        ];
        let width = scale.px(480.);
        let mut table = SettingsTable::new("branch-groups", columns, width, scale);
        for (prefix, group) in PREFIXES.into_iter().take(self.prefixes) {
            let mark = settings_table_mark("icons/arrow_right.svg", theme, scale);
            table = table.row(
                prefix,
                vec![cell(prefix), mark.into_any_element(), cell(group)],
            );
        }
        let add = settings_table_add_button("add-prefix", "Add prefix", theme, scale)
            .disabled_when(
                self.prefixes == PREFIXES.len(),
                "Every sample prefix is already listed.",
            )
            .on_click(theme, cx, |this, _, _, cx| {
                this.prefixes += 1;
                cx.notify();
            });
        div().max_w(width).child(
            table
                .footer(add)
                .note("Rows stack their fields when the table is too narrow.")
                .render(theme),
        )
    }
}

impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let scale = UiScale::current(cx);
        let restore = Button::new("restore", "Restore defaults")
            .style(ButtonStyle::Outlined)
            .on_click(theme, cx, |this, _, _, cx| {
                *this = Self::default();
                cx.notify();
            });
        let toggle = settings_toggle_row("wrap", "Wrap long lines", self.wrap, theme, scale)
            .on_activate(
                false,
                ControlActivation::Action,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.wrap = !this.wrap;
                    cx.notify();
                }),
            );
        let check = settings_checkbox_row(
            "markers",
            "Show markers",
            "Highlight changed lines on the scrollbar.",
            self.markers,
            theme,
            scale,
        )
        .on_activate(
            false,
            ControlActivation::Action,
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.markers = !this.markers;
                cx.notify();
            }),
        );
        let controls = settings_card_with_action("display-options", "Display", restore, theme)
            .child(toggle)
            .child(settings_disabled_toggle_row(
                "sync",
                "Sync across devices",
                false,
                "Sign in to sync settings across devices.",
                theme,
                scale,
            ))
            .child(settings_detail_container("checks", theme).child(check))
            .child(settings_subsection_heading(
                "files-title",
                "Changed files",
                None,
                theme,
                scale,
            ))
            .child(self.layout(theme, scale, cx));
        let link = settings_link_row("help", "Reference", "Component usage", theme, scale)
            .on_activate(
                false,
                ControlActivation::Action,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.link = !this.link;
                    cx.notify();
                }),
            );
        let info = settings_card("details", "Details", theme)
            .child(settings_info_row(
                "density-info",
                "Density",
                theme.metrics.density.label(),
                theme,
            ))
            .child(link)
            .when(self.link, |d| {
                d.child(caption(
                    theme,
                    "See docs/component-gallery.md in this worktree.",
                ))
            });
        column()
            .child(section(theme, "Settings rows", "Click anywhere on an enabled row. Select a layout to collapse the list. These values live only in this example.", controls))
            .child(section(theme, "Settings table", "Column labels sit in one header row. The add action lives in the footer and explains itself once every sample row is shown.", self.table(theme, scale, cx)))
            .child(section(theme, "Information and links", "The density follows the gallery. The link shows a local file reference.", info))
    }
}
