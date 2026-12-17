use crate::preview::{caption, column, input, row, section};
use gitcomet_ui_kit::{
    TextInputChanged, assets::icon_paths, components::*, file_icons::file_icon_color,
    icons::svg_icon, theme::AppTheme, tooltip::GitCometTooltipExt, ui_scale::UiScale,
};
use gpui::prelude::*;
use gpui::{ClickEvent, Context, Entity, Window, div};

pub struct Icons {
    query: Entity<TextInput>,
    size: usize,
    selected: &'static str,
}

const SIZES: [f32; 3] = [14., 20., 32.];

impl Icons {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = input(
            TextInputOptions {
                placeholder: "Filter icons by name".into(),
                leading_icon: Some("icons/zoom.svg"),
                ..Default::default()
            },
            "",
            window,
            cx,
        );
        cx.subscribe(&query, |_, _, _: &TextInputChanged, cx| cx.notify())
            .detach();
        Self {
            query,
            size: 1,
            selected: "icons/git_branch.svg",
        }
    }
}

impl Render for Icons {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let scale = UiScale::current(cx);
        let mut sizes = SegmentedControl::new("sizes");
        for (i, size) in SIZES.iter().enumerate() {
            let label = format!("{size} px");
            sizes = sizes.segment(Segment::new(label.clone(), label).selected(i == self.size));
        }
        let sizes = sizes.render(theme, scale, cx, |this, index, _, cx| {
            this.size = index;
            cx.notify();
        });
        let query = self.query.read(cx).text().trim().to_lowercase();
        let paths: Vec<_> = icon_paths().filter(|path| path.contains(&query)).collect();
        let display = |path: &'static str, size| {
            let color =
                file_icon_color(path, theme.is_dark).unwrap_or(theme.colors.foreground.primary);
            svg_icon(path, color, scale.px(size))
        };
        let selected = row()
            .children(SIZES.map(|size| display(self.selected, size)))
            .child(div().child(self.selected));
        let controls = row()
            .child(div().w(scale.px(225.)).child(self.query.clone()))
            .child(sizes)
            .child(caption(theme, format!("{} icons", paths.len())));
        let mut content = column().child(controls).child(selected);
        if paths.is_empty() {
            return content.child(empty_state_message(theme, "No matching icons"));
        }
        for (files, title, note) in [
            (
                false,
                "Interface icons",
                "Select an icon to compare its sizes. Hover for the asset path.",
            ),
            (
                true,
                "File icons",
                "The kit chooses separate language colors for dark and light themes.",
            ),
        ] {
            let mut grid = row().gap_1();
            let mut matches = false;
            for &path in paths
                .iter()
                .filter(|path| path.starts_with("icons/file_icons/") == files)
            {
                matches = true;
                let label = path.rsplit('/').next().unwrap().trim_end_matches(".svg");
                let state = InteractionState::default().selected(
                    self.selected == path,
                    theme.colors.interaction.selected_background,
                );
                let icon = div()
                    .id(path)
                    .w(scale.px(88.))
                    .h(scale.px(70.))
                    .rounded(gpui::px(theme.radii.control))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .px_1()
                    .control_interaction(InteractionStyle::new(theme), state)
                    .child(display(path, SIZES[self.size]))
                    .child(
                        caption(theme, label)
                            .max_w_full()
                            .text_size(theme.ui_text(11.))
                            .truncate(),
                    )
                    .on_activate(
                        false,
                        ControlActivation::Action,
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.selected = path;
                            cx.notify();
                        }),
                    )
                    .gitcomet_tooltip(theme, path.into());
                grid = grid.child(painted_when_in_view(icon));
            }
            if matches {
                content = content.child(section(theme, title, note, grid));
            }
        }
        content
    }
}
