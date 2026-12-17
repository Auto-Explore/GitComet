use crate::buttons::Buttons;
use gpui::{AnyView, App, AppContext, Window};

pub struct Page {
    pub title: &'static str,
    pub icon: &'static str,
    components: &'static str,
    pub source: &'static str,
    pub behavior: &'static str,
    pub review: &'static str,
    pub build: fn(&mut Window, &mut App) -> AnyView,
}

impl Page {
    pub fn matches(&self, query: &str) -> bool {
        let terms = format!("{} {} {}", self.title, self.components, self.source)
            .to_lowercase()
            .replace('_', "");
        query
            .split_whitespace()
            .all(|word| terms.contains(&word.replace('_', "")))
    }
}

pub const PAGES: &[Page] = &[
    Page {
        title: "Buttons",
        icon: "icons/box.svg",
        components: "ButtonStyle ButtonSlot inline_icon_button selected open busy disabled",
        source: "panels/action_bar.rs",
        behavior: "The action bar sets the open state from its active menu. Browse history supplies its own tint. Busy keeps an action available for cancellation unless the caller also disables it.",
        review: "Let open menus inherit the standard fill. Keep the history tint and the separate busy and disabled flags.",
        build: |_, cx| cx.new(|_| Buttons::default()).into(),
    },
    Page {
        title: "Actions and bars",
        icon: "icons/lightning.svg",
        components: "ActionButton ActionButtonStyle SplitButton SplitButtonStyle bottom_bar BarButton nav_arrow_button shortcut_keys compact",
        source: "panels/main/diff_bar.rs",
        behavior: "Diff actions supply availability and shortcuts. The framed style uses a primary icon and a subtle button inside a separate border. Pull and Push use the borderless split style in the action bar.",
        review: "Delegate the disabled check to Button. Keep the frame’s disabled colors and test each half of a split button separately.",
        build: |_, cx| cx.new(|_| crate::actions::Actions::default()).into(),
    },
    Page {
        title: "Text inputs",
        icon: "icons/keyboard.svg",
        components: "TextInput TextInputOptions selectable_field placeholder masked password editor multiline",
        source: "panes/details.rs",
        behavior: "The details pane uses selectable text for messages and a separate wrapped editor for rewording. The host chooses how Tab behaves, when to submit and what may be edited.",
        review: "TextInput::new and new_inert use the same initializer. One constructor can serve both if callers no longer need to pass a window.",
        build: |window, cx| cx.new(|cx| crate::inputs::Inputs::new(window, cx)).into(),
    },
    Page {
        title: "Quick search",
        icon: "icons/zoom.svg",
        components: "QuickSearchBar QuickSearchStatus QuickSearchState SearchToggles quick_search_toggle",
        source: "panels/main/diff_view.rs",
        behavior: "Diff search adds newline insertion, history supplies its own navigation, review search is docked and the sidebar has a dedicated focus ring. Each bar retains its own width and menu state.",
        review: "Share the repeated search option and navigation wiring. Keep the search engines, progress and keyboard policies with their hosts.",
        build: |window, cx| cx.new(|cx| crate::search::Search::new(window, cx)).into(),
    },
    Page {
        title: "Pickers",
        icon: "icons/list_groups.svg",
        components: "PickerPrompt PickerPromptItem PickerPromptItemPart picker_row selected_hint_pill remove_row_button PickerSwatch",
        source: "panels/popover/repo_picker.rs",
        behavior: "The repository picker supplies ordering, row geometry, removal and sections. The highlighted row is a position in the filtered list. The check mark belongs to the original item.",
        review: "Share the mapping between visible rows and original items. Test removal and filtering together before combining the different pickers.",
        build: |window, cx| cx.new(|cx| crate::picker::Picker::new(window, cx)).into(),
    },
    Page {
        title: "Menus and dialogs",
        icon: "icons/menu.svg",
        components: "ContextMenuEntry ContextMenuTone ContextMenuText context_menu_group context_menu_header context_menu_description context_menu_label context_menu_separator context_menu_scroll_arrow modal_surface modal_scrim popover_surface",
        source: "panels/popover/context_menu.rs",
        behavior: "The host infers icons and tones for Git commands, dispatches shortcuts and handles keyboard selection. The kit draws each entry and supplies a completed-click handler.",
        review: "Modal and popover surfaces use the same fill, border and clipping. Share those styles and keep placement and focus policy separate.",
        build: |_, cx| cx.new(|_| crate::menus::Menus::default()).into(),
    },
    Page {
        title: "Settings",
        icon: "icons/cog.svg",
        components: "settings_card_with_action settings_subsection_heading settings_toggle_row settings_disabled_toggle_row settings_summary_row_with_value_prefix settings_option_row settings_checkbox_row settings_link_row settings_info_row settings_nav_item settings_detail_container SettingsOptionDetail",
        source: "settings_window/rows.rs",
        behavior: "The settings window connects rows to preferences and persistence. A summary can lead with a theme swatch, and the same option row supports three detail layouts.",
        review: "Keep visual defaults in the kit. Put settings-specific validation and saving behind the existing row callbacks.",
        build: |_, cx| cx.new(|_| crate::settings::Settings::default()).into(),
    },
    Page {
        title: "Tabs and navigation",
        icon: "icons/panel_top.svg",
        components: "TabBar TabBarScroll BarTab panel_tab_close Tab PanelHeader SegmentedControl Segment list_layout_button ListLayout trailing_fade on_nested_control_click",
        source: "panels/repo_tabs_bar.rs",
        behavior: "Repository tabs use fixed window-chrome sizes and scroll to reveal the active tab. Panel tabs scale with density. Their nested close controls consume clicks before the parent can select.",
        review: "The workspace, hosted file lists and partial stash picker all cycle layouts on click and open a menu on right-click. Share the click handling and keep each host’s menu and state updates.",
        build: |_, cx| cx.new(|_| crate::navigation::Navigation::default()).into(),
    },
    Page {
        title: "Lists and scrolling",
        icon: "icons/list_tree.svg",
        components: "InteractiveRowStyle InteractiveRowState row_accent ScrollContainer ScrollbarAxis ScrollbarMarker MinimapColumn flow_uniform_list variable_height_list",
        source: "panels/main/diff_text.rs",
        behavior: "A flow list leaves vertical scrolling to its outer diff stream. The sidebar supplies measured heights for its variable list. The conflict resolver connects a minimap to a shared scroll driver.",
        review: "Share the scrollbar and gutter setup where the axes match. Preserve separate scrolling models and marker coordinates.",
        build: |_, cx| cx.new(|_| crate::lists::Lists::default()).into(),
    },
    Page {
        title: "Text and layout",
        icon: "icons/line_break.svg",
        components: "TruncatedText TruncatedTextFlex PathTruncationAlignmentGroup TextTruncationProfile TooltipHost FadingText resize_grip ResizeGripAxis FoldPlace Folded painted_when_at_least painted_when_in_view painted_when_bounds",
        source: "rows/file_list/changed_rows.rs",
        behavior: "Changed files align the ellipses across visible rows. Branch labels may keep only the leaf. The host handles dragging and sets the width, while the grip paints feedback.",
        review: "Keep distinct truncation policies. Centralize repeated path colors, alignment and tooltip setup in the changed-file renderer.",
        build: |_, cx| cx.new(crate::text::Text::new).into(),
    },
    Page {
        title: "Badges and links",
        icon: "icons/git_commit.svg",
        components: "author_avatar_sized author_initials repository_initials_box_with_color repository_behind_box diff_stat_optional large_file_chip LFS annex CommitLinkMenu MessageLink",
        source: "panels/layout/commit_metadata.rs",
        behavior: "The details pane overlays search matches on styled links and opens repository menus. The hover card shares the styling without the actions. File rows reserve columns for missing counts.",
        review: "Share link styling and diff-count layout. Preserve the distinction between an unknown count and zero, and keep the link target with each clickable span.",
        build: |window, cx| {
            cx.new(|cx| crate::identity::Identity::new(window, cx))
                .into()
        },
    },
    Page {
        title: "Feedback and states",
        icon: "icons/circle_check.svg",
        components: "toast ToastKind progress_bar skeleton empty_state_message interstitial_cta_button panel pill content_header_bar split_columns_header loading status",
        source: "toast_host.rs",
        behavior: "The toast host owns dismissal, lifetime and history. The kit supplies the card, tone and badge. Empty sections can omit their heading when the surrounding view already supplies one.",
        review: "Reuse the status card for notifications. Keep timing and retry actions with the host. The panel and pill helpers are test-only.",
        build: |_, cx| cx.new(|_| crate::feedback::Feedback::default()).into(),
    },
    Page {
        title: "Icons",
        icon: "icons/palette.svg",
        components: "svg_icon file_icons svg_spinner assets icon_paths file_icon_color",
        source: "chrome.rs",
        behavior: "Callers set the icon path, color and size. Title-bar icons use a fixed size. File icons have separate language colors for light and dark themes.",
        review: "Prefer svg_icon for plain monochrome icons. Keep the image renderer for multicolor branding and the animated spinner for pending work.",
        build: |window, cx| cx.new(|cx| crate::icons::Icons::new(window, cx)).into(),
    },
    Page {
        title: "Terminal",
        icon: "icons/terminal.svg",
        components: "TerminalViewportView ANSI color grid terminal_config alacritty",
        source: "terminal_panel.rs",
        behavior: "The panel supplies a terminal backend, handles shortcuts and owns the process. The viewport draws the grid, tracks selection and adapts to the theme.",
        review: "Reuse the backend injection point for tests. Keep shell lifecycle and repository actions outside the viewport.",
        build: |_, cx| cx.new(crate::terminal::Terminal::new).into(),
    },
    Page {
        title: "Media previews",
        icon: "icons/diff_split.svg",
        components: "image_preview viewport toolbar ImageViewport image sampling zoom DiagramPreview Mermaid rendered_preview mode_toggle PreviewContent SVG",
        source: "panes/diff/media.rs",
        behavior: "The diff pane and Documents use the same viewport and toolbar. The hosts open menus and choose panes. Linked zoom and per-image state belong to the image group.",
        review: "Share the two menu adapters where their target and preferences match. Preserve per-side zoom when comparisons are unlinked.",
        build: |_, cx| cx.new(crate::media::Media::new).into(),
    },
];
