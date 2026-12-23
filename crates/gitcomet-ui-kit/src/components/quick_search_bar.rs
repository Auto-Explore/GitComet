//! The quick search bar every searchable pane shares: a search icon, the
//! input, the match case / whole word / regex toggles, the match label,
//! previous/next buttons and a close button, all on one row.
//!
//! The bar holds no query state; the owning view keeps its input and
//! matching. What it does keep, in a [`QuickSearchState`] the owner stores,
//! is its own layout: the width it was last given and the overflow menu. As
//! the width shrinks the bar sheds controls in a fixed order (see
//! [`QuickSearchTier`]); the toggles and stepping move into a "⋮" menu
//! rather than disappearing.

use super::shortcut_keys::secondary_shortcut;
use super::{
    Button, ButtonStyle, ContextMenuEntry, ContextMenuIconSlot, SIDEBAR_COMPACT_WIDTH_PX,
    SIDEBAR_INPUT_INSET_PX, control_height,
};
use crate::icons::svg_icon;
use crate::interaction::{ControlActivation, ControlInteractionExt as _};
use crate::theme::{AppTheme, with_alpha};
use crate::tooltip::GitCometTooltipExt as _;
use crate::ui_scale::UiScale;
use gpui::prelude::*;
use gpui::{
    AnyElement, Bounds, Context, Div, Pixels, SharedString, Window, canvas, deferred, div, point,
    px,
};
use std::cell::Cell;
use std::rc::Rc;

pub use gitcomet_base::TextSearchOptions as SearchToggles;

pub const QUICK_SEARCH_PREV_MATCH_TOOLTIP: &str = "Previous match";
pub const QUICK_SEARCH_NEXT_MATCH_TOOLTIP: &str = "Next match";
pub const QUICK_SEARCH_CLOSE_TOOLTIP: &str = "Close search";
/// The magnifier the bar leads with and each pane's search toggle shows.
pub const QUICK_SEARCH_ICON: &str = "icons/zoom.svg";

/// The fill of a pressed search control: an option toggle, or a pane's
/// search toggle while its bar is open.
pub fn quick_search_selected_bg(theme: AppTheme) -> gpui::Rgba {
    with_alpha(
        theme.colors.accent.foreground,
        if theme.is_dark { 0.34 } else { 0.24 },
    )
}

/// The icon a pane shows beside its other header icons to open its bar, as
/// Cmd/Ctrl-F does, and close it again, as the ✕ does. The host sets the
/// style and size its neighbours use, the click and the tooltip.
pub fn quick_search_toggle(
    id: impl Into<SharedString>,
    open: bool,
    icon_size: Pixels,
    theme: AppTheme,
) -> Button {
    Button::new(id, "")
        .open(open)
        .selected_bg(quick_search_selected_bg(theme))
        .start_slot(svg_icon(
            QUICK_SEARCH_ICON,
            if open {
                theme.colors.accent.foreground
            } else {
                theme.colors.foreground.secondary
            },
            icon_size,
        ))
}

/// A search toggle's tooltip: `label` and Cmd/Ctrl-F, or, while the bar is
/// open, the ✕'s "Close search" and Esc.
pub fn quick_search_toggle_tooltip(
    label: &'static str,
    open: bool,
) -> (SharedString, Vec<SharedString>) {
    if open {
        return close_tooltip();
    }
    (label.into(), vec![secondary_shortcut("F").into()])
}

fn close_tooltip() -> (SharedString, Vec<SharedString>) {
    (QUICK_SEARCH_CLOSE_TOOLTIP.into(), vec!["Esc".into()])
}

type BarCallback<V> = Rc<dyn Fn(&mut V, &mut Window, &mut Context<V>)>;
type StepCallback<V> = Rc<dyn Fn(&mut V, bool, &mut Window, &mut Context<V>)>;
type OptionsCallback<V> = Rc<dyn Fn(&mut V, SearchToggles, &mut Window, &mut Context<V>)>;

/// What the bar's match label reports.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuickSearchStatus {
    /// The query is empty; the in-row label still reads "No matches" so its
    /// slot is never blank.
    Empty,
    /// The query is not a valid regular expression.
    InvalidRegex,
    /// Results for the current query have not arrived yet.
    Searching,
    NoMatches,
    /// `current` is the zero-based index of the focused match, if any;
    /// `complete` is false while more matches may still be found.
    Position {
        current: Option<usize>,
        total: usize,
        complete: bool,
    },
    /// A search over several files: `total` matches in `files` of them,
    /// `current` the focused one's zero-based index over all of them.
    /// `complete` is false while files are still being searched.
    Stream {
        current: Option<usize>,
        total: usize,
        files: usize,
        complete: bool,
    },
    /// A search that takes long enough to say how far it is. `percent` of the
    /// content was searched.
    Scanning {
        current: Option<usize>,
        total: usize,
        percent: u8,
    },
    /// The search could not run.
    Failed,
}

impl QuickSearchStatus {
    fn navigation_blocker(self) -> &'static str {
        match self {
            Self::Empty => "Enter a search term first.",
            Self::InvalidRegex => "Fix the regular expression first.",
            Self::Searching => "Wait for search results.",
            Self::Failed => "The search failed. Try another query.",
            Self::NoMatches => "No matches were found.",
            Self::Position {
                complete: false, ..
            }
            | Self::Stream {
                complete: false, ..
            }
            | Self::Scanning { .. } => "Wait for search results.",
            Self::Position { .. } | Self::Stream { .. } => "There are no matches to navigate to.",
        }
    }

    pub fn label(self) -> SharedString {
        match self {
            Self::Empty | Self::NoMatches => "No matches".into(),
            Self::InvalidRegex => "Invalid regex".into(),
            Self::Searching => "Searching…".into(),
            Self::Failed => "Search failed".into(),
            Self::Position {
                current,
                total,
                complete,
            } => {
                let more = if complete { "" } else { "+" };
                match current {
                    Some(ix) => format!("{}/{total}{more}", ix + 1).into(),
                    None if total == 1 && complete => "1 match".into(),
                    None => format!("{total}{more} matches").into(),
                }
            }
            Self::Stream {
                current,
                total,
                files,
                complete,
            } => {
                let more = if complete { "" } else { "+" };
                let files = match files {
                    1 => "1 file".to_string(),
                    files => format!("{files} files"),
                };
                match current {
                    Some(ix) => format!("{} of {total}{more} in {files}", ix + 1).into(),
                    None => format!("{total}{more} in {files}").into(),
                }
            }
            Self::Scanning {
                current,
                total,
                percent,
            } => match (current, total) {
                (Some(ix), _) => format!("{}/{total}+, {percent}% searched", ix + 1).into(),
                (None, 0) => format!("{percent}% searched").into(),
                (None, _) => format!("{total}+ matches, {percent}% searched").into(),
            },
        }
    }

    fn brief_label(self) -> SharedString {
        match self {
            Self::Position {
                current: None,
                total,
                complete,
            } => format!("{total}{}", if complete { "" } else { "+" }).into(),
            Self::Scanning {
                current: None,
                total,
                percent,
            } if total > 0 => format!("{total}+, {percent}%").into(),
            Self::Scanning { percent, .. } => format!("{percent}%").into(),
            Self::InvalidRegex => "Invalid".into(),
            Self::Searching => "…".into(),
            Self::NoMatches => "None".into(),
            _ => self.label(),
        }
    }

    /// [`Self::label`] for [`QuickSearchTier::ShortProgress`].
    fn progress_label(self) -> SharedString {
        match self {
            Self::Scanning {
                current: Some(ix),
                total,
                percent,
            } => format!("{}/{total}+, {percent}%", ix + 1).into(),
            Self::Scanning { total, .. } if total > 0 => self.brief_label(),
            _ => self.label(),
        }
    }

    /// Whether the label reads as an error.
    pub fn is_error(self) -> bool {
        matches!(self, Self::InvalidRegex | Self::Failed)
    }
}

/// How much of the bar fits, widest first. Each step down hides one more
/// group: first the room for a [`MatchLabelSlot::Progress`] in full, then
/// previous/next and the in-row match label (which moves under the bar), then
/// the toggles (into the "⋮" menu, with stepping), then the search icon.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub enum QuickSearchTier {
    #[default]
    Full,
    ShortProgress,
    NoNavigation,
    Overflow,
    Minimal,
}

impl QuickSearchTier {
    fn shows_navigation(self) -> bool {
        self <= Self::ShortProgress
    }

    fn shows_toggles(self) -> bool {
        self <= Self::NoNavigation
    }

    fn shows_icon(self) -> bool {
        self <= Self::Overflow
    }
}

/// The room a bar keeps for its match label. The host sets it for every
/// status, so the bar keeps one width while results arrive.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MatchLabelSlot {
    /// "3/10".
    #[default]
    Count,
    /// [`QuickSearchStatus::Stream`]: "7 of 23 in 4 files".
    Files,
    /// [`QuickSearchStatus::Scanning`]: "3/12+, 40% searched", and "3/12+,
    /// 40%" in a bar that would otherwise lose previous/next.
    Progress,
}

/// Which optional controls a bar carries; its tier widths depend on them.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct QuickSearchFeatures {
    pub toggles: bool,
    /// One more toggle of the host's own, after the shared three.
    pub host_toggle: bool,
    pub newline: bool,
    pub navigation: bool,
    pub label: MatchLabelSlot,
}

/// Fixed widths, in design pixels at 100%, before the ui scale.
const PAD_X_PX: f32 = 4.0;
const GAP_PX: f32 = 2.0;
const ICON_SLOT_PX: f32 = 22.0;
const LABEL_PX: f32 = 72.0;
/// "999 of 9999+ in 99 files" and "999/9999+, 99% searched".
const WIDE_LABEL_PX: f32 = 168.0;
/// "999/9999+, 99%".
const SHORT_PROGRESS_LABEL_PX: f32 = 104.0;

fn label_px(slot: MatchLabelSlot, tier: QuickSearchTier) -> f32 {
    match slot {
        MatchLabelSlot::Count => LABEL_PX,
        MatchLabelSlot::Progress if tier == QuickSearchTier::ShortProgress => {
            SHORT_PROGRESS_LABEL_PX
        }
        MatchLabelSlot::Files | MatchLabelSlot::Progress => WIDE_LABEL_PX,
    }
}
/// The narrowest input any tier but [`QuickSearchTier::Minimal`] accepts.
const MIN_INPUT_PX: f32 = 120.0;
/// The input's width when a floating bar has room to spare.
const FLOATING_INPUT_PX: f32 = 220.0;
/// Width a tier must clear by before the bar grows back into it, so a width
/// right on a boundary does not flip tiers each frame.
const HYSTERESIS_PX: f32 = 8.0;
const SIDEBAR_FULL_WIDTH_PX: f32 = 320.0;
const SIDEBAR_ICON_SLOT_PX: f32 = 26.0;
const SIDEBAR_RADIUS_PX: f32 = 5.0;

enum Placement {
    Docked,
    Floating,
    Sidebar(gpui::FocusHandle),
}

fn sidebar_tier(width: Pixels, scale: UiScale) -> QuickSearchTier {
    let panel = width + scale.px(SIDEBAR_INPUT_INSET_PX) * 2.0;
    // The match label grows with the UI font while the toggle buttons
    // have fixed slots. Keep room for the query before showing them inline.
    let extra_label = (scale.ui_text(LABEL_PX) - scale.px(LABEL_PX)).max(px(0.0));
    if panel >= scale.px(SIDEBAR_FULL_WIDTH_PX) + extra_label {
        QuickSearchTier::NoNavigation
    } else if panel > scale.px(SIDEBAR_COMPACT_WIDTH_PX) {
        QuickSearchTier::Overflow
    } else {
        QuickSearchTier::Minimal
    }
}

struct Widths {
    icon_button: Pixels,
    option_button: Pixels,
    row: Pixels,
}

fn widths(ui_scale: UiScale) -> Widths {
    Widths {
        icon_button: control_height(ui_scale),
        option_button: ui_scale.row_height(24.0, 32.0),
        row: ui_scale.row_height(26.0, 32.0),
    }
}

/// The height of the bar's control row. A multi-line input pads itself by
/// `(row - line height) / 2` so its first line sits on that row's centre.
pub fn quick_search_row_height(ui_scale: UiScale) -> Pixels {
    widths(ui_scale).row
}

/// The width a bar in `tier` needs with an input `input_px` wide: padding,
/// border, gaps and every control the tier shows. `None` for a tier the
/// features make identical to a wider one.
fn tier_width(
    tier: QuickSearchTier,
    features: QuickSearchFeatures,
    input_px: f32,
    ui_scale: UiScale,
) -> Option<Pixels> {
    let w = widths(ui_scale);
    let mut controls: Vec<Pixels> = Vec::new();
    match tier {
        QuickSearchTier::Full | QuickSearchTier::ShortProgress | QuickSearchTier::NoNavigation => {
            if tier.shows_navigation() && !features.navigation
                || tier == QuickSearchTier::ShortProgress
                    && features.label != MatchLabelSlot::Progress
            {
                return None;
            }
            if features.newline {
                controls.push(w.icon_button);
            }
            if features.toggles {
                controls.extend([w.option_button; 3]);
            }
            if features.host_toggle {
                controls.push(w.option_button);
            }
            if tier.shows_navigation() {
                controls.push(ui_scale.px(label_px(features.label, tier)));
                controls.extend([w.icon_button; 2]);
            }
        }
        QuickSearchTier::Overflow | QuickSearchTier::Minimal => {
            if features.toggles || features.host_toggle || features.newline || features.navigation {
                controls.push(w.icon_button);
            }
        }
    }
    // The close button.
    controls.push(w.icon_button);
    let mut width = ui_scale.px(PAD_X_PX * 2.0) + px(2.0) + ui_scale.px(input_px);
    if tier.shows_icon() {
        width += ui_scale.px(ICON_SLOT_PX);
    }
    for control in &controls {
        width += *control + ui_scale.px(GAP_PX);
    }
    Some(width)
}

/// The widest tier that fits `width`. `current` is the tier now shown: growing
/// into a wider tier needs `HYSTERESIS_PX` of slack.
pub fn quick_search_tier_for_width(
    width: Pixels,
    features: QuickSearchFeatures,
    current: QuickSearchTier,
    ui_scale: UiScale,
) -> QuickSearchTier {
    for tier in [
        QuickSearchTier::Full,
        QuickSearchTier::ShortProgress,
        QuickSearchTier::NoNavigation,
        QuickSearchTier::Overflow,
    ] {
        let Some(needed) = tier_width(tier, features, MIN_INPUT_PX, ui_scale) else {
            continue;
        };
        let slack = if tier < current {
            ui_scale.px(HYSTERESIS_PX)
        } else {
            px(0.0)
        };
        if width >= needed + slack {
            return tier;
        }
    }
    QuickSearchTier::Minimal
}

/// The bar's own layout state. The owner keeps one per bar (an
/// `Rc<QuickSearchState>`) for as long as the bar can be shown.
#[derive(Debug, Default)]
pub struct QuickSearchState {
    tier: Cell<QuickSearchTier>,
    /// The width the tier was chosen for, and the controls it had to fit.
    measured: Cell<Option<(Pixels, QuickSearchFeatures)>>,
    menu: Cell<Option<Bounds<Pixels>>>,
}

impl QuickSearchState {
    pub fn new() -> Rc<Self> {
        Rc::new(Self::default())
    }

    pub fn tier(&self) -> QuickSearchTier {
        self.tier.get()
    }

    pub fn menu_open(&self) -> bool {
        self.menu.get().is_some()
    }

    /// Closes the "⋮" menu. Returns whether it was open, so an Escape handler
    /// can close the menu before the bar.
    pub fn dismiss_menu(&self) -> bool {
        self.menu.take().is_some()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_tier_for_test(&self, tier: QuickSearchTier) {
        self.tier.set(tier);
    }
}

struct Navigation<V> {
    disabled_reason: Option<&'static str>,
    on_step: StepCallback<V>,
}

struct MatchStep {
    suffix: &'static str,
    icon: &'static str,
    label: &'static str,
    key: &'static str,
    forward: bool,
}

const MATCH_STEPS: [MatchStep; 2] = [
    MatchStep {
        suffix: "prev",
        icon: "icons/arrow_up.svg",
        label: QUICK_SEARCH_PREV_MATCH_TOOLTIP,
        key: "F2",
        forward: false,
    },
    MatchStep {
        suffix: "next",
        icon: "icons/arrow_down.svg",
        label: QUICK_SEARCH_NEXT_MATCH_TOOLTIP,
        key: "F3",
        forward: true,
    },
];

/// One of the bar's toggles, drawn in the bar or in its "⋮" menu.
#[derive(Clone, Copy)]
pub struct QuickSearchToggle {
    /// Names the element, as the shared toggles' suffixes do.
    pub suffix: &'static str,
    /// The button's text, as short as "Aa".
    pub label: &'static str,
    pub menu_label: &'static str,
    pub tooltip: &'static str,
}

/// Builder for the quick search bar. Element ids and debug selectors are
/// derived from `id_prefix`: `{prefix}_input_slot`, `{prefix}_icon`,
/// `{prefix}_newline`, `{prefix}_match_case`, `{prefix}_whole_word`,
/// `{prefix}_regex`, `{prefix}_{host toggle}`, `{prefix}_match_label`, `{prefix}_prev`,
/// `{prefix}_next`, `{prefix}_more`, `{prefix}_menu` and `{prefix}_close`.
pub struct QuickSearchBar<V: 'static> {
    id_prefix: SharedString,
    state: Rc<QuickSearchState>,
    input: Vec<AnyElement>,
    status: QuickSearchStatus,
    options: Option<(SearchToggles, OptionsCallback<V>)>,
    host_toggle: Option<ToggleItem<V>>,
    on_newline: Option<BarCallback<V>>,
    navigation: Option<Navigation<V>>,
    on_close: Option<BarCallback<V>>,
    placement: Placement,
    label: MatchLabelSlot,
    status_tooltip: Option<SharedString>,
}

impl<V: 'static> QuickSearchBar<V> {
    pub fn new(
        id_prefix: impl Into<SharedString>,
        state: &Rc<QuickSearchState>,
        status: QuickSearchStatus,
    ) -> Self {
        Self {
            id_prefix: id_prefix.into(),
            state: Rc::clone(state),
            input: Vec::new(),
            status,
            options: None,
            host_toggle: None,
            on_newline: None,
            navigation: None,
            on_close: None,
            placement: Placement::Docked,
            label: MatchLabelSlot::default(),
            status_tooltip: None,
        }
    }

    /// Adds `element` to the input slot as is, so a caller can wrap its input
    /// in a scroll container. The slot is `relative`, so a later element can
    /// overlay the input (a scrollbar). The input should carry no leading
    /// icon: the bar draws the search icon itself while it has room.
    pub fn input(mut self, element: impl IntoElement) -> Self {
        self.input.push(element.into_any_element());
        self
    }

    /// A bar that floats over content: it keeps a natural width and sits at
    /// the right of the space it is given. Without this the bar fills it.
    pub fn floating(mut self) -> Self {
        self.placement = Placement::Floating;
        self
    }

    pub fn sidebar(mut self, input: gpui::FocusHandle) -> Self {
        self.placement = Placement::Sidebar(input);
        self
    }

    /// Shows the match case, whole word and regex toggles. A click hands the
    /// options with that toggle flipped to `on_toggle`.
    pub fn options(
        mut self,
        options: SearchToggles,
        on_toggle: impl Fn(&mut V, SearchToggles, &mut Window, &mut Context<V>) + 'static,
    ) -> Self {
        self.options = Some((options, Rc::new(on_toggle)));
        self
    }

    /// Shows the host's own toggle after the shared ones. A click hands the
    /// flipped state to `on_toggle`.
    pub fn host_toggle(
        mut self,
        toggle: QuickSearchToggle,
        on: bool,
        on_toggle: impl Fn(&mut V, bool, &mut Window, &mut Context<V>) + 'static,
    ) -> Self {
        self.host_toggle = Some(ToggleItem {
            toggle,
            on,
            flip: Rc::new(move |this, window, cx| on_toggle(this, !on, window, cx)),
        });
        self
    }

    /// Shows the "Insert newline" button.
    pub fn newline(
        mut self,
        on_newline: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    ) -> Self {
        self.on_newline = Some(Rc::new(on_newline));
        self
    }

    /// Shows previous/next match buttons, disabled unless `can_step`.
    pub fn navigation(
        mut self,
        can_step: bool,
        on_step: impl Fn(&mut V, bool, &mut Window, &mut Context<V>) + 'static,
    ) -> Self {
        self.navigation = Some(Navigation {
            disabled_reason: (!can_step).then_some(self.status.navigation_blocker()),
            on_step: Rc::new(on_step),
        });
        self
    }

    pub fn label_slot(mut self, slot: MatchLabelSlot) -> Self {
        self.label = slot;
        self
    }

    /// Explains the match label, for a status whose reason the label is too
    /// short for.
    pub fn status_tooltip(mut self, tooltip: Option<SharedString>) -> Self {
        self.status_tooltip = tooltip;
        self
    }

    /// Shows the close button.
    pub fn on_close(
        mut self,
        on_close: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    ) -> Self {
        self.on_close = Some(Rc::new(on_close));
        self
    }

    fn features(&self) -> QuickSearchFeatures {
        QuickSearchFeatures {
            toggles: self.options.is_some(),
            host_toggle: self.host_toggle.is_some(),
            newline: self.on_newline.is_some(),
            navigation: self.navigation.is_some(),
            label: self.label,
        }
    }

    /// The bar inside a full-width slot that measures the width it is given.
    /// Place the returned element where the bar's space is: for a floating
    /// bar that is the whole width it may grow to.
    pub fn render(self, theme: AppTheme, ui_scale: UiScale, cx: &mut Context<V>) -> Div {
        let features = self.features();
        let state = Rc::clone(&self.state);
        let owner = cx.entity_id();
        let floating = matches!(self.placement, Placement::Floating);
        let sidebar_focus = match &self.placement {
            Placement::Sidebar(focus) => Some(focus.clone()),
            _ => None,
        };
        let sidebar = sidebar_focus.is_some();
        let tier = if sidebar {
            state
                .measured
                .get()
                .map_or(QuickSearchTier::Minimal, |(width, _)| {
                    sidebar_tier(width, ui_scale)
                })
        } else {
            state.tier()
        };
        let natural_width = floating
            .then(|| {
                [QuickSearchTier::Full, QuickSearchTier::NoNavigation]
                    .into_iter()
                    .find_map(|tier| tier_width(tier, features, FLOATING_INPUT_PX, ui_scale))
            })
            .flatten();
        let prefix = self.id_prefix.clone();
        let status = self.status;
        let status_tooltip = self.status_tooltip.clone();
        let bar = self.render_bar(tier, theme, ui_scale, cx).w_full();
        // A tier without the in-row label shows the status under the bar;
        // not for an empty query, which would only add a line.
        let status_line = (!sidebar
            && !(features.navigation && tier.shows_navigation())
            && status != QuickSearchStatus::Empty)
            .then(|| {
                div()
                    .id(SharedString::from(format!("{prefix}_match_label")))
                    .px(ui_scale.px(PAD_X_PX))
                    .pt(ui_scale.px(2.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(theme.ui_text(12.0))
                    .text_color(status_color(status, theme))
                    .debug_selector({
                        let prefix = prefix.clone();
                        move || format!("{prefix}_match_label")
                    })
                    .child(status.label())
                    // What a floating bar lies over would show through.
                    .when(floating, |line| {
                        line.occlude()
                            .self_start()
                            .max_w_full()
                            .mt(ui_scale.px(2.0))
                            .pb(ui_scale.px(2.0))
                            .rounded(px(theme.radii.control))
                            .border_1()
                            .border_color(theme.colors.stroke.default)
                            .bg(theme.colors.surface.raised)
                    })
                    .when_some(status_tooltip, |label, tooltip| {
                        label.gitcomet_tooltip(theme, tooltip)
                    })
            });
        let column = div()
            .flex()
            .flex_col()
            .min_w(px(0.0))
            .child(bar)
            .children(status_line);
        let column = match natural_width {
            Some(width) => column.w(width).max_w_full(),
            None => column.w_full(),
        };

        div()
            .relative()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .when(floating, |slot| slot.justify_end())
            .debug_selector(move || format!("{prefix}_slot"))
            // Measure the slot, not the bar: a floating bar is only as wide
            // as its tier lets it be.
            .child(
                canvas(
                    move |bounds, _window, cx| {
                        let width = bounds.size.width;
                        let measured = Some((width, features));
                        if state.measured.replace(measured) == measured {
                            return;
                        }
                        let next = if sidebar {
                            sidebar_tier(width, ui_scale)
                        } else {
                            quick_search_tier_for_width(width, features, state.tier(), ui_scale)
                        };
                        if next != state.tier() {
                            state.tier.set(next);
                            if next.shows_toggles() {
                                state.menu.set(None);
                            }
                            // Notifying while drawing is deferred to the next
                            // frame, which only a later frame would draw.
                            cx.defer(move |cx| cx.notify(owner));
                        }
                    },
                    move |bounds, _, window, _| {
                        if let Some(focus) = &sidebar_focus
                            && focus.is_focused(window)
                        {
                            let stroke = if status.is_error() {
                                theme.colors.sidebar.danger
                            } else {
                                theme.colors.interaction.selected_indicator
                            };
                            window.paint_quad(
                                gpui::PaintQuad::new(bounds.dilate(px(1.0)))
                                    .corner_radii(ui_scale.px(SIDEBAR_RADIUS_PX) + px(1.0))
                                    .border_widths(1.0)
                                    .border_color(stroke),
                            );
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(column)
    }

    fn sidebar_match_label(
        &self,
        tier: QuickSearchTier,
        theme: AppTheme,
        ui_scale: UiScale,
        cx: &mut Context<V>,
    ) -> AnyElement {
        let status = self.status;
        let prefix = self.id_prefix.clone();
        let label = div()
            .debug_selector(move || format!("{prefix}_match_label"))
            .min_w(px(0.0))
            .overflow_hidden()
            .text_ellipsis()
            .h(quick_search_row_height(ui_scale))
            .mx(ui_scale.px(4.0))
            .flex()
            .items_center()
            .whitespace_nowrap()
            .text_size(theme.ui_text(12.0))
            .text_color(
                if status.is_error() || status == QuickSearchStatus::NoMatches {
                    theme.colors.sidebar.warning
                } else {
                    theme.colors.sidebar.secondary
                },
            )
            .child(if tier.shows_toggles() {
                status.label()
            } else {
                status.brief_label()
            });
        let Some(nav) = self
            .navigation
            .as_ref()
            .filter(|nav| nav.disabled_reason.is_none())
        else {
            return label.into_any_element();
        };
        let on_step = Rc::clone(&nav.on_step);
        label
            .id(SharedString::from(format!("{}_step", self.id_prefix)))
            .cursor_pointer()
            .gitcomet_tooltip(theme, "Next match (Shift-click for previous)".into())
            .on_activate(
                false,
                ControlActivation::PreserveFocus,
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    on_step(this, !event.modifiers().shift, window, cx);
                }),
            )
            .into_any_element()
    }

    fn render_bar(
        self,
        tier: QuickSearchTier,
        theme: AppTheme,
        ui_scale: UiScale,
        cx: &mut Context<V>,
    ) -> Div {
        let sidebar = matches!(self.placement, Placement::Sidebar(_));
        let match_label = (sidebar && self.status != QuickSearchStatus::Empty)
            .then(|| self.sidebar_match_label(tier, theme, ui_scale, cx));
        let Self {
            id_prefix: prefix,
            state,
            input,
            status,
            options,
            host_toggle,
            on_newline,
            navigation,
            on_close,
            label,
            status_tooltip,
            ..
        } = self;
        let toggles = toggle_items(options, host_toggle);
        let has_options = toggles.iter().any(|item| item.on);
        let layout = BarLayout::new(prefix, theme, ui_scale, sidebar);
        let w = &layout.widths;
        let mut bar = layout.input_row(tier, input, status).children(match_label);
        if tier.shows_toggles() {
            bar = layout.append_options(bar, on_newline.clone(), &toggles, cx);
        }
        if tier.shows_navigation()
            && let Some(nav) = navigation.as_ref()
        {
            let slot = ui_scale.px(label_px(label, tier));
            let label = if tier == QuickSearchTier::ShortProgress {
                status.progress_label()
            } else {
                status.label()
            };
            bar = layout.append_navigation(bar, nav, status, (label, slot), status_tooltip, cx);
        }

        let has_menu = !tier.shows_toggles()
            && (!toggles.is_empty() || on_newline.is_some() || navigation.is_some());
        // A narrow sidebar bar keeps its close in the "⋮" menu too.
        let close_in_menu = sidebar && has_menu;
        let mut menu = None;
        if has_menu {
            let open = state.menu_open();
            let toggle_state = Rc::clone(&state);
            let more = layout
                .icon_button(
                    "more",
                    "icons/more_vertical.svg",
                    if sidebar && has_options {
                        theme.colors.sidebar.option_foreground
                    } else if sidebar {
                        theme.colors.sidebar.secondary
                    } else {
                        theme.colors.foreground.secondary
                    },
                )
                .open(open);
            let more = if sidebar {
                more.square(w.option_button)
                    .selected(has_options)
                    .selected_bg(layout.option_selected_bg())
                    .selection_outline(false)
            } else {
                more
            };
            bar = bar.child(
                more.on_click_with_bounds(theme, cx, move |_this, _e, bounds, _window, cx| {
                    if toggle_state.menu.take().is_none() {
                        toggle_state.menu.set(Some(bounds));
                    }
                    cx.notify();
                })
                .flex_none()
                .w(w.icon_button)
                .h(w.row)
                .when(sidebar, |button| {
                    button
                        .size(w.option_button)
                        .mt(((w.row - w.option_button) / 2.0).max(px(0.0)))
                })
                .when(!open, |button| {
                    button.gitcomet_tooltip(theme, "More search options".into())
                })
                .debug_selector(layout.selector("more_slot")),
            );
            if let Some(anchor) = state.menu.get() {
                menu = Some(render_menu(
                    MenuParts {
                        prefix: layout.prefix.clone(),
                        state: Rc::clone(&state),
                        toggles,
                        on_newline,
                        navigation,
                        on_close: on_close.clone().filter(|_| close_in_menu),
                    },
                    anchor,
                    theme,
                    ui_scale,
                    cx,
                ));
            }
        }

        if !close_in_menu && let Some(on_close) = on_close {
            let (close_tip, close_keys) = close_tooltip();
            bar = bar.child(
                layout
                    .icon_button(
                        "close",
                        "icons/generic_close.svg",
                        if sidebar {
                            theme.colors.sidebar.secondary
                        } else {
                            theme.colors.foreground.secondary
                        },
                    )
                    .style(ButtonStyle::Transparent)
                    .on_click(theme, cx, move |this, _e, window, cx| {
                        on_close(this, window, cx);
                    })
                    .flex_none()
                    .w(w.icon_button)
                    .h(w.row)
                    .when(sidebar, |button| {
                        button
                            .min_w(px(0.0))
                            .p_0()
                            .h(w.icon_button)
                            .mt(((w.row - w.icon_button) / 2.0).max(px(0.0)))
                    })
                    .gitcomet_tooltip_keyed(theme, close_tip, close_keys),
            );
        }

        bar.children(menu)
    }
}

/// The input and controls share sizing and selectors across the floating,
/// embedded and sidebar placements.
struct BarLayout {
    prefix: SharedString,
    theme: AppTheme,
    ui_scale: UiScale,
    sidebar: bool,
    widths: Widths,
}

impl BarLayout {
    fn new(prefix: SharedString, theme: AppTheme, ui_scale: UiScale, sidebar: bool) -> Self {
        let mut w = widths(ui_scale);
        if sidebar {
            w.icon_button = ui_scale.px(SIDEBAR_ICON_SLOT_PX);
            w.option_button = ui_scale.px(24.0);
        }
        Self {
            prefix,
            theme,
            ui_scale,
            sidebar,
            widths: w,
        }
    }

    fn id(&self, suffix: &str) -> SharedString {
        format!("{}_{suffix}", self.prefix).into()
    }

    fn selector<'a>(&'a self, suffix: &'a str) -> impl FnOnce() -> String + 'a {
        move || format!("{}_{suffix}", self.prefix)
    }

    fn icon_button(&self, suffix: &str, icon: &'static str, color: gpui::Rgba) -> Button {
        Button::new(self.id(suffix), "")
            .start_slot(svg_icon(icon, color, self.ui_scale.px(14.0)))
            .borderless()
    }

    fn option_selected_bg(&self) -> gpui::Rgba {
        if self.sidebar {
            self.theme.colors.sidebar.option_background
        } else {
            quick_search_selected_bg(self.theme)
        }
    }

    fn input_row(
        &self,
        tier: QuickSearchTier,
        input: Vec<AnyElement>,
        status: QuickSearchStatus,
    ) -> Div {
        let theme = self.theme;
        let sidebar = self.sidebar;
        let ui_scale = self.ui_scale;
        let w = &self.widths;
        // Multi-line input grows downwards; the controls stay on the first row.
        // The bar occludes so a floating one does not click through.
        let mut bar = div()
            .occlude()
            .flex()
            .items_start()
            .min_w(px(0.0))
            .gap(ui_scale.px(GAP_PX))
            .map(|bar| {
                if sidebar {
                    bar.pl(ui_scale.px(2.0))
                        .pr(ui_scale.px(3.0))
                        .rounded(ui_scale.px(SIDEBAR_RADIUS_PX))
                        .bg(theme.colors.surface.input)
                } else {
                    bar.px(ui_scale.px(PAD_X_PX))
                        .rounded(px(theme.radii.control))
                        .border_1()
                        .border_color(if status.is_error() {
                            theme.colors.status.danger.foreground
                        } else {
                            theme.colors.stroke.default
                        })
                        .bg(theme.colors.surface.raised)
                }
            });

        if tier.shows_icon() || sidebar {
            bar = bar.child(
                div()
                    .id(self.id("icon"))
                    .debug_selector(self.selector("icon"))
                    .flex_none()
                    .w(ui_scale.px(if sidebar {
                        SIDEBAR_ICON_SLOT_PX
                    } else {
                        ICON_SLOT_PX
                    }))
                    .h(w.row)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(svg_icon(
                        QUICK_SEARCH_ICON,
                        if sidebar {
                            theme.colors.sidebar.muted
                        } else {
                            theme.colors.foreground.secondary
                        },
                        ui_scale.px(if sidebar { 14.0 } else { 13.0 }),
                    ))
                    .gitcomet_tooltip(theme, "Search: type to find or filter".into()),
            );
        }

        bar = bar.child(
            div()
                .relative()
                .flex_1()
                // A long match count gives way before the query disappears.
                .min_w(if sidebar {
                    ui_scale.ui_text(36.0)
                } else {
                    px(0.0)
                })
                // One control row tall at least, the input centred on it.
                .min_h(w.row)
                .flex()
                .flex_col()
                .justify_center()
                .debug_selector(self.selector("input_slot"))
                .children(input),
        );

        if sidebar && status == QuickSearchStatus::Empty && tier != QuickSearchTier::Minimal {
            bar = bar.child(
                div()
                    .debug_selector(self.selector("key_hint"))
                    .flex_none()
                    .my_auto()
                    .px(ui_scale.px(6.0))
                    .mr(ui_scale.px(4.0))
                    .rounded(ui_scale.px(3.0))
                    .bg(theme.colors.sidebar.background)
                    .text_color(theme.colors.sidebar.secondary)
                    .text_size(theme.ui_text(12.0))
                    .line_height(ui_scale.row_height(16.0, 18.0))
                    .child("/"),
            );
        }
        bar
    }

    fn append_options<V: 'static>(
        &self,
        mut bar: Div,
        on_newline: Option<BarCallback<V>>,
        toggles: &[ToggleItem<V>],
        cx: &mut Context<V>,
    ) -> Div {
        let theme = self.theme;
        let sidebar = self.sidebar;
        let w = &self.widths;
        if let Some(on_newline) = on_newline {
            bar = bar.child(
                self.icon_button(
                    "newline",
                    "icons/line_break.svg",
                    theme.colors.foreground.primary,
                )
                .on_click(theme, cx, move |this, _e, window, cx| {
                    on_newline(this, window, cx);
                })
                .flex_none()
                .w(w.icon_button)
                .h(w.row)
                .gitcomet_tooltip_keyed(
                    theme,
                    "Insert a newline: search across several lines".into(),
                    vec!["Shift+Enter".into()],
                ),
            );
        }
        for item in toggles {
            let flip = Rc::clone(&item.flip);
            bar = bar.child(
                Button::new(self.id(item.toggle.suffix), item.toggle.label)
                    .borderless()
                    .selected(item.on)
                    .selected_bg(self.option_selected_bg())
                    .selection_outline(!sidebar)
                    .on_click(theme, cx, move |this, _e, window, cx| {
                        flip(this, window, cx);
                    })
                    .flex_none()
                    .w(w.option_button)
                    .h(w.row)
                    .when(sidebar, |button| {
                        button
                            .min_w(px(0.0))
                            .p_0()
                            .h(w.option_button)
                            .mt(((w.row - w.option_button) / 2.0).max(px(0.0)))
                            .text_size(theme.ui_text(11.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(if item.on {
                                theme.colors.sidebar.option_foreground
                            } else {
                                theme.colors.sidebar.secondary
                            })
                    })
                    .role(gpui::Role::Button)
                    .aria_label(item.toggle.menu_label)
                    .aria_toggled(item.on.into())
                    .gitcomet_tooltip(theme, item.toggle.tooltip.into()),
            );
        }
        bar
    }

    fn append_navigation<V: 'static>(
        &self,
        mut bar: Div,
        nav: &Navigation<V>,
        status: QuickSearchStatus,
        (label, slot): (SharedString, Pixels),
        status_tooltip: Option<SharedString>,
        cx: &mut Context<V>,
    ) -> Div {
        let theme = self.theme;
        let w = &self.widths;
        bar = bar.child(
            div()
                .id(self.id("match_label"))
                .flex_none()
                .w(slot)
                .h(w.row)
                .flex()
                .items_center()
                .justify_end()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(theme.ui_text(12.0))
                .text_color(status_color(status, theme))
                .debug_selector(self.selector("match_label"))
                .child(label)
                .when_some(status_tooltip, |label, tooltip| {
                    label.gitcomet_tooltip(theme, tooltip)
                }),
        );
        for step in MATCH_STEPS {
            let on_step = Rc::clone(&nav.on_step);
            bar = bar.child(
                self.icon_button(step.suffix, step.icon, theme.colors.foreground.primary)
                    .disabled_reason(nav.disabled_reason)
                    .tooltip_keyed(step.label, vec![step.key.into()])
                    .on_click(theme, cx, move |this, _e, window, cx| {
                        on_step(this, step.forward, window, cx);
                    })
                    .flex_none()
                    .w(w.icon_button)
                    .h(w.row),
            );
        }
        bar
    }
}

fn status_color(status: QuickSearchStatus, theme: AppTheme) -> gpui::Rgba {
    if status.is_error() {
        theme.colors.status.danger.foreground
    } else {
        theme.colors.foreground.secondary
    }
}

/// A toggle as it is drawn, in the bar and in its menu.
struct ToggleItem<V> {
    toggle: QuickSearchToggle,
    on: bool,
    flip: BarCallback<V>,
}

/// The shared option toggles: how each looks, reads and flips.
type OptionToggle = (
    QuickSearchToggle,
    fn(SearchToggles) -> bool,
    fn(&mut SearchToggles),
);

const OPTION_TOGGLES: [OptionToggle; 3] = [
    (
        QuickSearchToggle {
            suffix: "match_case",
            label: "Aa",
            menu_label: "Match case",
            tooltip: "Match case: only find text with the same upper and lower case",
        },
        |o| o.match_case,
        |o| o.match_case = !o.match_case,
    ),
    (
        QuickSearchToggle {
            suffix: "whole_word",
            label: "W",
            menu_label: "Whole word",
            tooltip: "Whole word: only find complete words, not parts of words",
        },
        |o| o.whole_word,
        |o| o.whole_word = !o.whole_word,
    ),
    (
        QuickSearchToggle {
            suffix: "regex",
            label: ".*",
            menu_label: "Regular expression",
            tooltip: "Regular expression: read the query as a regex pattern",
        },
        |o| o.regex,
        |o| o.regex = !o.regex,
    ),
];

fn toggle_items<V: 'static>(
    options: Option<(SearchToggles, OptionsCallback<V>)>,
    host_toggle: Option<ToggleItem<V>>,
) -> Vec<ToggleItem<V>> {
    let shared = options.into_iter().flat_map(|(options, on_toggle)| {
        OPTION_TOGGLES.map(|(toggle, get, flip)| {
            let mut next = options;
            flip(&mut next);
            let on_toggle = Rc::clone(&on_toggle);
            ToggleItem {
                toggle,
                on: get(options),
                flip: Rc::new(move |this, window, cx| on_toggle(this, next, window, cx)),
            }
        })
    });
    shared.chain(host_toggle).collect()
}

struct MenuParts<V: 'static> {
    prefix: SharedString,
    state: Rc<QuickSearchState>,
    toggles: Vec<ToggleItem<V>>,
    on_newline: Option<BarCallback<V>>,
    navigation: Option<Navigation<V>>,
    on_close: Option<BarCallback<V>>,
}

/// The "⋮" menu: what the narrow bar hid, under the button that opened it.
fn render_menu<V: 'static>(
    parts: MenuParts<V>,
    anchor: Bounds<Pixels>,
    theme: AppTheme,
    ui_scale: UiScale,
    cx: &mut Context<V>,
) -> AnyElement {
    let MenuParts {
        prefix,
        state,
        toggles,
        on_newline,
        navigation,
        on_close,
    } = parts;
    let id = |suffix: &str| -> SharedString { format!("{prefix}_menu_{suffix}").into() };
    let mut items: Vec<AnyElement> = Vec::new();

    for ToggleItem { toggle, on, flip } in toggles {
        items.push(
            ContextMenuEntry::new(id(toggle.suffix), toggle.menu_label)
                .icon(if on {
                    ContextMenuIconSlot::Icon("icons/check.svg".into())
                } else {
                    ContextMenuIconSlot::Reserved
                })
                .on_select(theme, ui_scale, cx, move |this, _, window, cx| {
                    flip(this, window, cx);
                })
                .role(gpui::Role::MenuItemCheckBox)
                .aria_toggled(on.into())
                .gitcomet_tooltip(theme, toggle.tooltip.into())
                .into_any_element(),
        );
    }
    if let Some(on_newline) = on_newline {
        let close = Rc::clone(&state);
        items.push(
            ContextMenuEntry::new(id("newline"), "Insert newline")
                .icon(ContextMenuIconSlot::Icon("icons/line_break.svg".into()))
                .shortcut(Some("Shift+Enter".into()))
                .on_select(theme, ui_scale, cx, move |this, _, window, cx| {
                    close.menu.set(None);
                    on_newline(this, window, cx);
                })
                .role(gpui::Role::MenuItem)
                .gitcomet_tooltip(
                    theme,
                    "Insert a newline: search across several lines".into(),
                )
                .into_any_element(),
        );
    }
    if let Some(nav) = navigation {
        for step in MATCH_STEPS {
            let on_step = Rc::clone(&nav.on_step);
            items.push(
                ContextMenuEntry::new(id(step.suffix), step.label)
                    .icon(ContextMenuIconSlot::Icon(step.icon.into()))
                    .shortcut(Some(step.key.into()))
                    .disabled_reason(nav.disabled_reason)
                    .on_select(theme, ui_scale, cx, move |this, _, window, cx| {
                        on_step(this, step.forward, window, cx);
                    })
                    .role(gpui::Role::MenuItem)
                    .into_any_element(),
            );
        }
    }
    if let Some(on_close) = on_close {
        let close = Rc::clone(&state);
        let (label, keys) = close_tooltip();
        items.push(super::context_menu_separator(theme, ui_scale).into_any_element());
        items.push(
            ContextMenuEntry::new(id("close"), label)
                .icon(ContextMenuIconSlot::Icon("icons/generic_close.svg".into()))
                .shortcut(keys.into_iter().next())
                .on_select(theme, ui_scale, cx, move |this, _, window, cx| {
                    close.menu.set(None);
                    on_close(this, window, cx);
                })
                .into_any_element(),
        );
    }

    let dismiss = Rc::clone(&state);
    let menu = super::context_menu_surface(theme, ui_scale)
        .id(SharedString::from(format!("{prefix}_menu")))
        .role(gpui::Role::Menu)
        .debug_selector({
            let prefix = prefix.clone();
            move || format!("{prefix}_menu")
        })
        .p(ui_scale.px(4.0))
        .flex()
        .flex_col()
        .occlude()
        .on_mouse_down_out(cx.listener(move |_this, _e, _window, cx| {
            if dismiss.dismiss_menu() {
                cx.notify();
            }
        }))
        .children(items);
    deferred(
        super::anchored_context_menu(menu, ui_scale, None)
            .position(point(anchor.right(), anchor.bottom() + ui_scale.px(4.0)))
            .anchor(gpui::Anchor::TopRight),
    )
    .priority(1)
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct OverflowMenu;

    impl gpui::Render for OverflowMenu {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            render_menu(
                MenuParts {
                    prefix: "search".into(),
                    state: QuickSearchState::new(),
                    toggles: toggle_items(
                        Some((SearchToggles::default(), Rc::new(|_, _, _, _| {}))),
                        None,
                    ),
                    on_newline: None,
                    navigation: None,
                    on_close: None,
                },
                Bounds::new(point(px(300.), px(20.)), gpui::size(px(28.), px(28.))),
                AppTheme::gitcomet_dark(),
                UiScale::from_percent(150),
                cx,
            )
        }
    }

    #[gpui::test]
    fn quick_search_menu_fits_the_window_when_zoomed_and_resized(cx: &mut gpui::TestAppContext) {
        let (_, cx) = cx.add_window_view(|_, _| OverflowMenu);
        for width in [800., 360.] {
            cx.simulate_resize(gpui::size(px(width), px(650.)));
            crate::test_support::refresh_and_draw(cx);
            let menu = cx.debug_bounds("search_menu").unwrap();
            assert!(menu.size.width >= px(420_f32.min(width - 24.)), "{menu:?}");
            assert!(
                menu.left() >= px(12.) && menu.right() <= px(width - 12.),
                "{menu:?}"
            );
        }
    }

    struct Search {
        wide: Rc<QuickSearchState>,
        side: Rc<QuickSearchState>,
        narrow: Rc<QuickSearchState>,
        focus: gpui::FocusHandle,
        steps: Vec<bool>,
    }

    impl Render for Search {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = AppTheme::gitcomet_dark();
            let scale = UiScale::from_percent(100);
            let bar = |prefix: &'static str, state: &Rc<QuickSearchState>| {
                QuickSearchBar::<Self>::new(
                    prefix,
                    state,
                    QuickSearchStatus::Position {
                        current: Some(0),
                        total: 3,
                        complete: true,
                    },
                )
                .navigation(true, |this, forward, _, _| this.steps.push(forward))
            };
            div()
                .flex()
                .flex_col()
                .items_start()
                .child(bar("wide", &self.wide).render(theme, scale, cx))
                .child(
                    bar("side", &self.side)
                        .sidebar(self.focus.clone())
                        .render(theme, scale, cx),
                )
                .child(
                    div()
                        .w(px(130.0))
                        .child(bar("narrow", &self.narrow).render(theme, scale, cx)),
                )
        }
    }

    #[gpui::test]
    fn inline_buttons_sidebar_and_overflow_step_in_the_same_directions(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, cx) = cx.add_window_view(|_, cx| Search {
            wide: QuickSearchState::new(),
            side: QuickSearchState::new(),
            narrow: QuickSearchState::new(),
            focus: cx.focus_handle(),
            steps: vec![],
        });
        cx.simulate_resize(gpui::size(px(740.0), px(480.0)));
        crate::test_support::refresh_and_draw(cx);
        crate::test_support::refresh_and_draw(cx);
        for (selector, shift) in [
            ("wide_prev", false),
            ("wide_next", false),
            ("side_match_label", true),
            ("side_match_label", false),
            ("narrow_more", false),
            ("context_menu_entry_icon_Previous match", false),
            ("context_menu_entry_icon_Next match", false),
        ] {
            let target = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("missing {selector}"));
            cx.simulate_click(
                target.center(),
                gpui::Modifiers {
                    shift,
                    ..Default::default()
                },
            );
            crate::test_support::refresh_and_draw(cx);
        }
        assert_eq!(
            view.read_with(cx, |view, _| view.steps.clone()),
            [false, true, false, true, false, true]
        );
    }

    struct Toggled {
        bar: Rc<QuickSearchState>,
        on: bool,
    }

    impl Render for Toggled {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let toggle = QuickSearchToggle {
                suffix: "extra",
                label: "+",
                menu_label: "Extra",
                tooltip: "Extra",
            };
            QuickSearchBar::<Self>::new("bar", &self.bar, QuickSearchStatus::Empty)
                .host_toggle(toggle, self.on, |this, on, _, cx| {
                    this.on = on;
                    cx.notify();
                })
                .navigation(true, |_, _, _, _| {})
                .label_slot(if self.on {
                    MatchLabelSlot::Files
                } else {
                    MatchLabelSlot::Count
                })
                .render(AppTheme::gitcomet_dark(), UiScale::from_percent(100), cx)
        }
    }

    #[gpui::test]
    fn a_host_toggle_flips_and_the_bar_refits_at_the_same_width(cx: &mut gpui::TestAppContext) {
        let (view, cx) = cx.add_window_view(|_, _| Toggled {
            bar: QuickSearchState::new(),
            on: false,
        });
        let features = |label| QuickSearchFeatures {
            host_toggle: true,
            navigation: true,
            label,
            ..QuickSearchFeatures::default()
        };
        let scale = UiScale::from_percent(100);
        let width = needed(
            QuickSearchTier::Full,
            features(MatchLabelSlot::Count),
            scale,
        ) + px(20.0);
        assert!(
            width
                < needed(
                    QuickSearchTier::Full,
                    features(MatchLabelSlot::Files),
                    scale
                )
        );
        let click = |cx: &mut gpui::VisualTestContext, selector: &'static str| {
            let target = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("missing {selector}"));
            cx.simulate_click(target.center(), gpui::Modifiers::default());
            crate::test_support::refresh_and_draw(cx);
            crate::test_support::refresh_and_draw(cx);
        };
        let shown = |cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |view, _| (view.on, view.bar.tier()))
        };
        let toggled = |cx: &mut gpui::VisualTestContext, role: gpui::Role| {
            cx.update(|window, _| {
                let tree = window.a11y_tree().expect("an accessibility tree");
                let mut nodes = tree.nodes.iter().map(|(_, node)| node);
                nodes
                    .find(|node| node.role() == role && node.label() == Some("Extra"))
                    .expect("the toggle")
                    .toggled()
            })
        };
        cx.update(|window, _| window.set_a11y_forced(true));
        cx.simulate_resize(gpui::size(width, px(480.0)));
        crate::test_support::refresh_and_draw(cx);
        crate::test_support::refresh_and_draw(cx);
        assert_eq!(shown(cx), (false, QuickSearchTier::Full));
        assert_eq!(toggled(cx, gpui::Role::Button), Some(gpui::Toggled::False));
        click(cx, "bar_extra");
        assert_eq!(toggled(cx, gpui::Role::Button), Some(gpui::Toggled::True));
        assert_eq!(shown(cx), (true, QuickSearchTier::NoNavigation));

        cx.simulate_resize(gpui::size(px(150.0), px(480.0)));
        crate::test_support::refresh_and_draw(cx);
        crate::test_support::refresh_and_draw(cx);
        click(cx, "bar_more");
        assert_eq!(
            toggled(cx, gpui::Role::MenuItemCheckBox),
            Some(gpui::Toggled::True)
        );
        click(cx, "context_menu_entry_icon_Extra");
        assert!(!shown(cx).0, "the menu has the toggle too");
    }

    struct Floating(Rc<QuickSearchState>);

    impl Render for Floating {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            QuickSearchBar::<Self>::new("over", &self.0, QuickSearchStatus::NoMatches)
                .navigation(true, |_, _, _, _| {})
                .label_slot(MatchLabelSlot::Files)
                .floating()
                .render(AppTheme::gitcomet_dark(), UiScale::from_percent(100), cx)
        }
    }

    #[gpui::test]
    fn the_status_under_a_floating_bar_has_a_surface(cx: &mut gpui::TestAppContext) {
        let (_, cx) = cx.add_window_view(|_, _| Floating(QuickSearchState::new()));
        cx.simulate_resize(gpui::size(px(180.0), px(480.0)));
        crate::test_support::refresh_and_draw(cx);
        crate::test_support::refresh_and_draw(cx);
        assert!(cx.debug_bounds("over_next").is_none(), "the bar is narrow");
        let raised = AppTheme::gitcomet_dark().colors.surface.raised;
        let quads = crate::test_support::painted_control_quads(cx, "over_match_label");
        assert!(
            quads.iter().any(|(fill, _)| *fill == raised.into()),
            "{quads:?}"
        );
    }

    #[test]
    fn quick_search_status_labels() {
        let label = |status: QuickSearchStatus| status.label().to_string();
        assert_eq!(label(QuickSearchStatus::Empty), "No matches");
        assert_eq!(label(QuickSearchStatus::InvalidRegex), "Invalid regex");
        assert_eq!(label(QuickSearchStatus::Searching), "Searching…");
        assert_eq!(label(QuickSearchStatus::NoMatches), "No matches");
        assert_eq!(label(QuickSearchStatus::Failed), "Search failed");
        let position = |current, total, complete| {
            label(QuickSearchStatus::Position {
                current,
                total,
                complete,
            })
        };
        assert_eq!(position(Some(2), 10, true), "3/10");
        assert_eq!(position(Some(0), 10, false), "1/10+");
        assert_eq!(position(None, 10, true), "10 matches");
        assert_eq!(position(None, 10, false), "10+ matches");
        assert_eq!(position(None, 1, true), "1 match");

        let stream = |current, total, files, complete| {
            label(QuickSearchStatus::Stream {
                current,
                total,
                files,
                complete,
            })
        };
        assert_eq!(stream(Some(6), 23, 4, true), "7 of 23 in 4 files");
        assert_eq!(stream(Some(6), 23, 4, false), "7 of 23+ in 4 files");
        assert_eq!(stream(None, 3, 1, true), "3 in 1 file");

        let scanning = |current, total| QuickSearchStatus::Scanning {
            current,
            total,
            percent: 40,
        };
        assert_eq!(label(scanning(None, 12)), "12+ matches, 40% searched");
        assert_eq!(label(scanning(Some(2), 12)), "3/12+, 40% searched");
        assert_eq!(label(scanning(None, 0)), "40% searched");
        assert_eq!(scanning(None, 12).brief_label(), "12+, 40%");
        assert_eq!(scanning(None, 12).progress_label(), "12+, 40%");
        assert_eq!(scanning(Some(2), 12).progress_label(), "3/12+, 40%");
        assert_eq!(scanning(None, 0).progress_label(), "40% searched");
        assert_eq!(QuickSearchStatus::NoMatches.progress_label(), "No matches");
    }

    #[test]
    fn a_label_that_names_files_needs_a_wider_bar() {
        let scale = UiScale::from_percent(100);
        let wide = QuickSearchFeatures {
            label: MatchLabelSlot::Files,
            ..ALL
        };
        assert!(
            tier_width(QuickSearchTier::Full, wide, MIN_INPUT_PX, scale)
                > tier_width(QuickSearchTier::Full, ALL, MIN_INPUT_PX, scale)
        );
    }

    #[test]
    fn a_progress_label_is_cut_short_before_the_arrows_go() {
        let scale = UiScale::from_percent(100);
        let history = QuickSearchFeatures {
            host_toggle: true,
            label: MatchLabelSlot::Progress,
            ..ALL
        };
        let files = QuickSearchFeatures {
            label: MatchLabelSlot::Files,
            ..history
        };
        let full = needed(QuickSearchTier::Full, history, scale);
        let short = needed(QuickSearchTier::ShortProgress, history, scale);
        let tier = |width: Pixels, features| {
            quick_search_tier_for_width(width, features, QuickSearchTier::Full, scale)
        };
        assert_eq!(tier(full, history), QuickSearchTier::Full);
        assert_eq!(
            tier(full - px(1.0), history),
            QuickSearchTier::ShortProgress
        );
        assert_eq!(tier(short, history), QuickSearchTier::ShortProgress);
        assert_eq!(
            tier(short - px(1.0), history),
            QuickSearchTier::NoNavigation
        );
        assert!(QuickSearchTier::ShortProgress.shows_navigation());
        assert_eq!(tier(full - px(1.0), files), QuickSearchTier::NoNavigation);
    }

    #[test]
    fn quick_search_status_errors() {
        assert!(QuickSearchStatus::InvalidRegex.is_error());
        assert!(QuickSearchStatus::Failed.is_error());
        assert!(!QuickSearchStatus::NoMatches.is_error());
        assert!(!QuickSearchStatus::Searching.is_error());
    }

    const ALL: QuickSearchFeatures = QuickSearchFeatures {
        toggles: true,
        host_toggle: false,
        newline: false,
        navigation: true,
        label: MatchLabelSlot::Count,
    };

    fn needed(tier: QuickSearchTier, features: QuickSearchFeatures, scale: UiScale) -> Pixels {
        tier_width(tier, features, MIN_INPUT_PX, scale).expect("tier exists")
    }

    #[test]
    fn tiers_collapse_navigation_then_toggles_then_icon() {
        for percent in [100, 150] {
            let scale = UiScale::from_percent(percent);
            let full = needed(QuickSearchTier::Full, ALL, scale);
            let no_nav = needed(QuickSearchTier::NoNavigation, ALL, scale);
            let overflow = needed(QuickSearchTier::Overflow, ALL, scale);
            assert!(full > no_nav && no_nav > overflow, "{percent}%");
            let tier =
                |width| quick_search_tier_for_width(width, ALL, QuickSearchTier::Minimal, scale);
            // Growing needs the hysteresis slack on top of the tier width.
            let slack = scale.px(HYSTERESIS_PX);
            assert_eq!(tier(full + slack), QuickSearchTier::Full);
            assert_eq!(tier(full), QuickSearchTier::NoNavigation);
            assert_eq!(tier(no_nav + slack), QuickSearchTier::NoNavigation);
            assert_eq!(tier(overflow + slack), QuickSearchTier::Overflow);
            assert_eq!(tier(overflow), QuickSearchTier::Minimal);
            assert!(!QuickSearchTier::Minimal.shows_icon());
            assert!(QuickSearchTier::Overflow.shows_icon());
            assert!(!QuickSearchTier::Overflow.shows_toggles());
            assert!(!QuickSearchTier::NoNavigation.shows_navigation());
        }
    }

    #[test]
    fn shrinking_needs_no_slack_but_growing_does() {
        let scale = UiScale::from_percent(100);
        let full = needed(QuickSearchTier::Full, ALL, scale);
        // Already Full: staying needs only the tier width.
        assert_eq!(
            quick_search_tier_for_width(full, ALL, QuickSearchTier::Full, scale),
            QuickSearchTier::Full
        );
        assert_eq!(
            quick_search_tier_for_width(full - px(1.0), ALL, QuickSearchTier::Full, scale),
            QuickSearchTier::NoNavigation
        );
        // Coming from NoNavigation: the exact width is not enough.
        assert_eq!(
            quick_search_tier_for_width(full, ALL, QuickSearchTier::NoNavigation, scale),
            QuickSearchTier::NoNavigation
        );
    }

    #[test]
    fn a_host_toggle_takes_the_room_of_one_more() {
        let scale = UiScale::from_percent(100);
        let more = QuickSearchFeatures {
            host_toggle: true,
            ..ALL
        };
        let one = widths(scale).option_button + scale.px(GAP_PX);
        for tier in [QuickSearchTier::Full, QuickSearchTier::NoNavigation] {
            assert_eq!(needed(tier, more, scale), needed(tier, ALL, scale) + one);
        }
        let overflow = QuickSearchTier::Overflow;
        assert_eq!(needed(overflow, more, scale), needed(overflow, ALL, scale));
    }

    #[test]
    fn a_bar_without_navigation_skips_the_full_tier() {
        let scale = UiScale::from_percent(100);
        let filter = QuickSearchFeatures {
            navigation: false,
            ..ALL
        };
        assert_eq!(
            quick_search_tier_for_width(px(10_000.0), filter, QuickSearchTier::Full, scale),
            QuickSearchTier::NoNavigation
        );
    }
}
