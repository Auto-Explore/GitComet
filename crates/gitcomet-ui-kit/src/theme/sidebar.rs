use super::{
    Mutex, OnceLock, Rgba, ThemeColor, ThemeFileColors, composite_over, intern, mix_colors,
    with_alpha,
};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SidebarColors {
    pub background: Rgba,
    pub tab_track: Rgba,
    pub foreground: Rgba,
    pub secondary: Rgba,
    pub muted: Rgba,
    pub heading: Rgba,
    pub icon: Rgba,
    pub count_background: Rgba,
    pub count_foreground: Rgba,
    pub selected_background: Rgba,
    pub selected_foreground: Rgba,
    pub option_background: Rgba,
    pub option_foreground: Rgba,
    pub accent: Rgba,
    pub warning: Rgba,
    pub success: Rgba,
    pub danger: Rgba,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ThemeFileSidebarColors {
    background: Option<ThemeColor>,
    tab_track: Option<ThemeColor>,
    foreground: Option<ThemeColor>,
    secondary: Option<ThemeColor>,
    muted: Option<ThemeColor>,
    heading: Option<ThemeColor>,
    icon: Option<ThemeColor>,
    count_background: Option<ThemeColor>,
    count_foreground: Option<ThemeColor>,
    selected_background: Option<ThemeColor>,
    selected_foreground: Option<ThemeColor>,
    option_background: Option<ThemeColor>,
    option_foreground: Option<ThemeColor>,
    accent: Option<ThemeColor>,
    warning: Option<ThemeColor>,
    success: Option<ThemeColor>,
    danger: Option<ThemeColor>,
}

impl ThemeFileSidebarColors {
    pub(super) fn resolve(&self, colors: &ThemeFileColors, dark: bool) -> &'static SidebarColors {
        static INTERNED: OnceLock<Mutex<Vec<&'static SidebarColors>>> = OnceLock::new();
        let background = self.background.unwrap_or(colors.surface.chrome).into_rgba();
        let foreground = self
            .foreground
            .unwrap_or(colors.foreground.primary)
            .into_rgba();
        let secondary = self
            .secondary
            .unwrap_or(colors.foreground.secondary)
            .into_rgba();
        let sidebar = SidebarColors {
            background,
            foreground,
            secondary,
            tab_track: self.tab_track.map_or_else(
                || {
                    if dark {
                        mix_colors(background, gpui::rgb(0), 0.2)
                    } else {
                        composite_over(background, colors.interaction.hover_overlay.into_rgba())
                    }
                },
                ThemeColor::into_rgba,
            ),
            muted: self.muted.map_or(secondary, ThemeColor::into_rgba),
            heading: self.heading.map_or(
                mix_colors(secondary, foreground, 0.22),
                ThemeColor::into_rgba,
            ),
            icon: self.icon.map_or(secondary, ThemeColor::into_rgba),
            count_background: self
                .count_background
                .map_or(with_alpha(secondary, 0.12), ThemeColor::into_rgba),
            count_foreground: self
                .count_foreground
                .map_or(secondary, ThemeColor::into_rgba),
            selected_background: self.selected_background.map_or_else(
                || {
                    composite_over(
                        colors.surface.canvas.into_rgba(),
                        colors.accent.subtle_background.into_rgba(),
                    )
                },
                ThemeColor::into_rgba,
            ),
            selected_foreground: self
                .selected_foreground
                .unwrap_or(colors.interaction.selected_foreground)
                .into_rgba(),
            option_background: self
                .option_background
                .unwrap_or(colors.accent.subtle_background)
                .into_rgba(),
            option_foreground: self
                .option_foreground
                .unwrap_or(colors.accent.foreground)
                .into_rgba(),
            accent: self.accent.unwrap_or(colors.accent.foreground).into_rgba(),
            warning: self
                .warning
                .unwrap_or(colors.status.warning.foreground)
                .into_rgba(),
            success: self
                .success
                .unwrap_or(colors.status.success.foreground)
                .into_rgba(),
            danger: self
                .danger
                .unwrap_or(colors.status.danger.foreground)
                .into_rgba(),
        };
        intern(&INTERNED, sidebar, PartialEq::eq)
    }
}
