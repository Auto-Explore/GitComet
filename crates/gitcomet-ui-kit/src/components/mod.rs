//! Generic components built on the kit's interaction primitives.

mod action_button;
mod avatar;
mod bottom_bar;
mod button;
mod checkbox;
mod containers;
mod context_menu;
mod diff_stat;
mod folding;
mod interactive_row;
mod interstitial;
mod list_layout;
mod modal;
mod navigation;
mod painted_when;
mod panel_header;
mod panel_tab;
mod picker_prompt;
mod quick_search_bar;
mod remove_row_button;
mod repository_badge;
mod resize_grip;
mod segmented_control;
mod settings_choice;
mod settings_rows;
mod settings_table;
mod shortcut_keys;
mod skeleton;
mod split_button;
mod tab;
mod tab_bar;
mod text_fade;
mod toast;
mod tokens;
mod truncated_text;

pub use crate::interaction::{
    ControlActivation, ControlInteractionExt, InteractionState, InteractionStyle,
    control_open_background,
};
pub use action_button::{ActionAvailability, ActionButton, ActionButtonStyle, ActionRun};
pub use avatar::{
    AVATAR_DIAMETER_PX, AVATAR_FONT_PX, author_avatar, author_avatar_sized, author_color,
    author_initials, blame_word_initials, fit_author_initials, initials_paint_origin_y,
    paint_author_initials,
};
pub use bottom_bar::{BarButton, bottom_bar, nav_arrow_button};
pub use button::{Button, ButtonSlot, ButtonStyle, inline_icon_button};
pub use checkbox::{CheckState, checkbox, checkbox_mark};
pub use containers::{
    ScrollContainer, content_header_bar, empty_state, empty_state_message, progress_bar,
    progress_bar_border_color, progress_bar_track_color, split_columns_header,
};
#[cfg(any(test, feature = "test-support"))]
pub use containers::{panel, pill};
pub use context_menu::{
    ContextMenuEntry, ContextMenuIconSlot, ContextMenuText, ContextMenuTone,
    MENU_SCROLL_ARROW_HEIGHT_PX, MenuScrollDirection, anchored_context_menu, context_menu,
    context_menu_description, context_menu_group, context_menu_header, context_menu_label,
    context_menu_min_width, context_menu_scroll_arrow, context_menu_separator,
    context_menu_surface,
};
pub use diff_stat::{diff_stat, diff_stat_optional};
pub use folding::{FoldPlace, Folded};
pub use interactive_row::{InteractiveRowExt, InteractiveRowState, InteractiveRowStyle};
pub use interstitial::{INTERSTITIAL_CARD_MAX_WIDTH_PX, interstitial, interstitial_cta_button};
pub use list_layout::{ListLayout, ListLayoutButton, list_layout_button};
pub use modal::{modal_scrim, popover_surface, popover_surface as modal_surface};
pub use navigation::BarTab;
pub use painted_when::{
    PaintedWhen, painted_when, painted_when_at_least, painted_when_bounds, painted_when_in_view,
};
pub use panel_header::{PanelHeader, PanelHeaderMeasure};
pub use panel_tab::{on_nested_control_click, panel_tab, panel_tab_close, panel_tab_text_color};
/// Public field type of [`PickerPromptLayout::headers`], carried out of the
/// private module with it so a caller can name what that field hands them
/// instead of only ever binding it through an inferred closure argument.
#[allow(unused_imports)]
pub use picker_prompt::PickerPromptHeader;
pub use picker_prompt::picker_prompt_layout;
pub use picker_prompt::{
    PICKER_LIST_MAX_HEIGHT_PX, PickerPrompt, PickerPromptContextMenuEvent, PickerPromptGeometry,
    PickerPromptItem, PickerPromptItemPart, PickerPromptLayout, PickerPromptOrder, PickerRowKey,
    PickerRowSpec, PickerSwatch, PickerSwatchColors, picker_prompt_layout_ordered, picker_row,
    row_height as picker_row_height, selected_hint_pill,
};
pub use quick_search_bar::{
    MatchLabelSlot, QUICK_SEARCH_CLOSE_TOOLTIP, QUICK_SEARCH_ICON, QUICK_SEARCH_NEXT_MATCH_TOOLTIP,
    QUICK_SEARCH_PREV_MATCH_TOOLTIP, QuickSearchBar, QuickSearchFeatures, QuickSearchState,
    QuickSearchStatus, QuickSearchTier, QuickSearchToggle, SearchToggles, quick_search_row_height,
    quick_search_selected_bg, quick_search_tier_for_width, quick_search_toggle,
    quick_search_toggle_tooltip,
};
pub use remove_row_button::{OnRemoveFn, remove_row_button};
pub use repository_badge::{
    REPOSITORY_BADGE_SIZE_PX, RepositoryBadge, RepositoryTracking, repository_initials,
    repository_initials_box, repository_initials_box_with_color, repository_tracking_box,
    repository_tracking_box_width,
};
pub use resize_grip::{ResizeGripAxis, resize_grip, resize_grip_hover_tint};
pub use segmented_control::{Segment, SegmentedControl};
pub use settings_choice::SettingsChoice;
pub use settings_rows::{
    SETTINGS_NAV_COLUMN_WIDTH_PX, SettingsNoteTone, SettingsOptionDetail, SettingsOptionLayout,
    settings_card, settings_card_with_action, settings_checkbox_row, settings_detail_container,
    settings_disabled_toggle_row, settings_dropdown_background, settings_dropdown_border_color,
    settings_info_row, settings_link_row, settings_nav_item, settings_note, settings_option_row,
    settings_row_separator_color, settings_subsection_heading, settings_summary_row,
    settings_summary_row_with_value_prefix, settings_toggle_row,
};
pub use settings_table::{
    SettingsTable, SettingsTableColumn, SettingsTableLayout, settings_table_add_button,
    settings_table_mark,
};
pub(crate) use shortcut_keys::shortcut_alternatives;
pub use shortcut_keys::{
    Shortcut, alt_shortcut, keystrokes_display, keystrokes_label_for, ordered_shortcut_label,
    secondary_shortcut, shortcut_keys_compact,
};
pub use skeleton::skeleton;
pub use split_button::{SplitButton, SplitButtonStyle, filled_action_frame};
pub use tab::Tab;
pub use tab_bar::{TabBar, TabBarScroll};
pub use text_fade::{FadingText, trailing_fade};
pub use toast::{TOAST_BADGE_PX, TOAST_WIDTH_PX, ToastKind, toast};
pub use tokens::*;
#[cfg(any(test, feature = "test-support"))]
pub use truncated_text::shaped_families;
pub use truncated_text::{
    PathTruncationAlignmentGroup, TruncatedText, TruncatedTextFlex, TruncatedTextTooltipMode,
};

pub use crate::text_truncation::TextTruncationProfile;
pub use crate::{
    MINIMAP_COLUMN_WIDTH_PX, MinimapColumn, Scrollbar, ScrollbarAxis, ScrollbarMarker,
    ScrollbarMarkerKind, TextInput, TextInputChrome, TextInputFont, TextInputOptions, TextInputTab,
};
