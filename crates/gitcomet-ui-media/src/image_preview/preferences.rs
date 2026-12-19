use super::*;
use gpui::App;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Preferences {
    pub mode: ImageSamplingMode,
    pub filter: ImageSmoothFilter,
}
gitcomet_ui_kit::observed_global_state!(Preferences);

/// Stored once preferences were set on purpose: a preview that subscribes
/// first stores the default ones, which must not pass for the saved ones.
struct Installed;
gitcomet_ui_kit::global_state!(Installed);

impl Preferences {
    /// Installs the saved preferences unless another window already did.
    pub fn initialize(self, cx: &mut App) {
        if cx.try_read_global::<Installed>().is_none() {
            self.set(cx);
        }
    }
    /// Makes these the live preferences and tells every open image preview.
    pub fn set(self, cx: &mut App) {
        gitcomet_ui_kit::globals::set(cx, Installed);
        gitcomet_ui_kit::globals::set(cx, self);
    }
    /// Calls `f` after each change to the live preferences.
    pub fn subscribe<V: 'static>(
        cx: &mut gpui::Context<V>,
        f: impl FnMut(&mut V, &mut gpui::Context<V>) + 'static,
    ) -> gpui::Subscription {
        gitcomet_ui_kit::globals::subscribe::<Self, V>(cx, f)
    }
    pub fn current(cx: &App) -> Self {
        cx.try_read_global::<Self>().copied().unwrap_or_default()
    }
    pub fn label(self) -> String {
        if self.mode == ImageSamplingMode::Pixels {
            self.mode.label().to_string()
        } else {
            format!("{} · {}", self.mode.label(), self.filter.label())
        }
    }
}
