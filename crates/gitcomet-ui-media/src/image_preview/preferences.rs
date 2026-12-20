use super::*;
use gpui::App;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Preferences {
    pub mode: ImageSamplingMode,
    pub filter: ImageSmoothFilter,
    /// How a two-image diff is shown.
    pub compare: CompareMode,
    /// A checkerboard behind the image, so transparent pixels show.
    pub transparency_grid: bool,
}

/// How a diff of two images is laid out.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CompareMode {
    #[default]
    SideBySide,
    /// Both images in one place, the old one left of a draggable divider.
    Swipe,
    /// The new image drawn over the old one at an opacity the user picks.
    Onion,
}

impl CompareMode {
    pub const ALL: [Self; 3] = [Self::SideBySide, Self::Swipe, Self::Onion];

    /// The value saved in the session file.
    pub fn key(self) -> &'static str {
        match self {
            Self::SideBySide => "side_by_side",
            Self::Swipe => "swipe",
            Self::Onion => "onion",
        }
    }

    /// Reads a saved value; anything unknown is side by side.
    pub fn parse(key: Option<&str>) -> Self {
        Self::ALL
            .into_iter()
            .find(|mode| Some(mode.key()) == key)
            .unwrap_or_default()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::SideBySide => "Side by side",
            Self::Swipe => "Swipe",
            Self::Onion => "Transparency",
        }
    }

    pub fn tooltip(self) -> &'static str {
        match self {
            Self::SideBySide => "Show the two images next to each other",
            Self::Swipe => "Show both images in one place, with a divider you drag between them",
            Self::Onion => "Draw the new image over the old one, with a slider for its opacity",
        }
    }
}
gitcomet_ui_kit::observed_global_state!(Preferences);

/// Stored once preferences were set on purpose: a preview that subscribes
/// first stores the default ones, which must not pass for the saved ones.
struct Installed;
gitcomet_ui_kit::global_state!(Installed);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SamplingChoice {
    Mode(ImageSamplingMode),
    Filter(ImageSmoothFilter),
    Compare(CompareMode),
    TransparencyGrid(bool),
}

impl SamplingChoice {
    pub fn modes() -> impl Iterator<Item = Self> {
        ImageSamplingMode::ALL.iter().copied().map(Self::Mode)
    }

    pub fn filters() -> impl Iterator<Item = Self> {
        ImageSmoothFilter::ALL.iter().copied().map(Self::Filter)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mode(mode) => mode.label(),
            Self::Filter(filter) => filter.label(),
            Self::Compare(compare) => compare.label(),
            Self::TransparencyGrid(_) => "Transparency grid",
        }
    }

    pub fn disabled_reason(self, prefs: Preferences) -> Option<&'static str> {
        (matches!(self, Self::Filter(_)) && prefs.mode == ImageSamplingMode::Pixels)
            .then_some("Switch from pixel mode to smooth scaling to choose a filter.")
    }

    pub fn selected(self, prefs: Preferences) -> bool {
        match self {
            Self::Mode(mode) => prefs.mode == mode,
            Self::Filter(filter) => prefs.filter == filter,
            Self::Compare(compare) => prefs.compare == compare,
            Self::TransparencyGrid(on) => prefs.transparency_grid == on,
        }
    }

    pub fn apply(self, prefs: Preferences) -> Preferences {
        if self.disabled_reason(prefs).is_some() {
            return prefs;
        }
        match self {
            Self::Mode(mode) => Preferences { mode, ..prefs },
            Self::Filter(filter) => Preferences { filter, ..prefs },
            Self::Compare(compare) => Preferences { compare, ..prefs },
            Self::TransparencyGrid(transparency_grid) => Preferences {
                transparency_grid,
                ..prefs
            },
        }
    }
}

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
    /// Whether `other` samples images differently, so drawn tiles are stale.
    pub fn resamples(self, other: Self) -> bool {
        (self.mode, self.filter) != (other.mode, other.filter)
    }
    pub fn label(self) -> String {
        if self.mode == ImageSamplingMode::Pixels {
            self.mode.label().to_string()
        } else {
            format!("{} · {}", self.mode.label(), self.filter.label())
        }
    }
}
