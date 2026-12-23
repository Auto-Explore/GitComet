use crate::buttons::Buttons;
use gpui::context::AppContextEntity as _;
use gpui::{AnyView, App, Window};

pub struct Page {
    pub title: &'static str,
    pub icon: &'static str,
    pub calls: &'static str,
    aliases: &'static str,
    pub source: &'static str,
    pub behavior: &'static str,
    pub shared: &'static str,
    pub build: fn(&mut Window, &mut App) -> AnyView,
}

impl Page {
    pub fn matches(&self, query: &str) -> bool {
        let terms = format!(
            "{} {} {} {}",
            self.title, self.calls, self.aliases, self.source
        )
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
        calls: "Button::new inline_icon_button ButtonSlot::spinner ButtonSlot::keys \
                ButtonSlot::custom",
        aliases: "ButtonStyle ButtonSlot selected selected_bg hover_bg text_color open \
                 busy disabled disabled_when disabled_reason tooltip tooltip_keyed \
                 control_interaction_with_help no_focus no_hover_border unscaled \
                 selection_outline borderless",
        source: "panels/action_bar.rs",
        behavior: "The action bar sets the open state from its active menu. Browse history \
                  supplies its own tint. Busy keeps an action available for cancellation \
                  unless the caller also disables it.",
        shared: "Buttons default to Subtle. They share the open fill and use their ID as \
                 the test selector. A disabled button carries its reason and shows it in \
                 place of its tooltip. A wrapper that measures bounds can have its own \
                 selector.",
        build: |_, cx| cx.new(|_| Buttons::default()).into(),
    },
    Page {
        title: "Actions and bars",
        icon: "icons/lightning.svg",
        calls: "ActionButton::new BarButton::new SplitButton::action_menu \
                SplitButton::from_buttons bottom_bar nav_arrow_button \
                shortcut_keys_compact filled_action_frame SplitButton::new",
        aliases: "ActionButtonStyle SplitButtonStyle Shortcut keycaps",
        source: "panels/main/diff_bar.rs",
        behavior: "Diff actions supply availability and shortcuts. The framed style uses a \
                  primary icon and a subtle button inside a separate border. Pull and Push \
                  use the borderless split style in the action bar.",
        shared: "Each half of a split button handles its own disabled state. A disabled \
                 framed action dims the border and the fill, and every disabled action \
                 names its reason. All shortcut hints use compact keycaps.",
        build: |_, cx| cx.new(|_| crate::actions::Actions::default()).into(),
    },
    Page {
        title: "Text inputs",
        icon: "icons/keyboard.svg",
        calls: "TextInput::new TextInput::single_line TextInputOptions \
                TextInputOptions::selectable TextInputOptions::selectable_multiline",
        aliases: "TextInputTab TextInputChrome placeholder masked password editor multiline",
        source: "panes/details.rs",
        behavior: "The details pane uses selectable text for messages and a separate \
                  wrapped editor for rewording. The host chooses how Tab behaves, when to \
                  submit and what may be edited.",
        shared: "TextInput::new takes options and a context, and single_line needs only a \
                 placeholder. Focus listeners bind on first render. Callers can change \
                 masking, editability and Tab behavior later.",
        build: |_, cx| cx.new(crate::inputs::Inputs::new).into(),
    },
    Page {
        title: "Quick search",
        icon: "icons/zoom.svg",
        calls: "QuickSearchBar::new quick_search_toggle \
                QuickSearchState::new",
        aliases: "QuickSearchStatus QuickSearchState SearchToggles TextSearchOptions navigation",
        source: "panels/main/diff_view.rs",
        behavior: "Diff search adds newline insertion, history supplies its own navigation, \
                  review search is docked and the sidebar has a dedicated focus ring. Each \
                  bar retains its own width and menu state.",
        shared: "The bar and matcher share search options. Buttons, the overflow menu and \
                 the sidebar count use the same callback for previous and next.",
        build: |window, cx| cx.new(|cx| crate::search::Search::new(window, cx)).into(),
    },
    Page {
        title: "Pickers",
        icon: "icons/list_groups.svg",
        calls: "PickerPrompt::new PickerPromptItem::plain PickerPromptItem::single \
                PickerPromptItem::from_parts picker_prompt_layout \
                picker_prompt_layout_ordered picker_row selected_hint_pill \
                remove_row_button PickerPromptGeometry::new PickerSwatch::new \
                PickerPromptItemPart::new PickerPromptItemPart::separator \
                PickerPromptItemPart::path",
        aliases: "PickerPromptItemPart PickerSwatch PickerPromptLayout \
                 PickerPromptGeometry",
        source: "panels/popover/repo_picker.rs",
        behavior: "The repository picker supplies ordering, row geometry, removal and \
                   section headings. It can filter the list without losing the current \
                   repository’s check mark.",
        shared: "PickerPromptLayout maps filtered positions to original items and back. \
                 Selection follows the visible order. Removal and check marks use the \
                 original item.",
        build: |_, cx| cx.new(crate::picker::Picker::new).into(),
    },
    Page {
        title: "Menus and dialogs",
        icon: "icons/menu.svg",
        calls: "ContextMenuEntry::new context_menu context_menu_group \
                context_menu_header context_menu_description context_menu_label \
                context_menu_separator context_menu_scroll_arrow modal_surface \
                modal_scrim popover_surface context_menu_surface anchored_context_menu \
                ContextMenuText::new \
                ContextMenuText::single_line_with_tooltip ContextMenuText::path_single_line",
        aliases: "ContextMenuTone ContextMenuText ContextMenuIconSlot MenuScrollDirection \
                 TruncatedTextTooltipMode submenu disabled_reason",
        source: "panels/popover/context_menu.rs",
        behavior: "The host infers icons and tones for Git commands, dispatches shortcuts \
                   and handles keyboard selection, focus and dismissal.",
        shared: "Dialogs and popovers share a surface and menus add their own shadow. \
                 Entries check for a completed click. A disabled entry explains why on \
                 hover and a submenu entry shows a chevron. A clipped label can reveal \
                 its full text on hover.",
        build: |_, cx| cx.new(crate::menus::Menus::new).into(),
    },
    Page {
        title: "Settings",
        icon: "icons/cog.svg",
        calls: "settings_card settings_card_with_action settings_subsection_heading \
                settings_toggle_row settings_disabled_toggle_row settings_summary_row \
                settings_summary_row_with_value_prefix settings_option_row \
                settings_checkbox_row settings_link_row settings_info_row \
                settings_nav_item settings_detail_container SettingsTable::new \
                SettingsTableColumn::field SettingsTableColumn::separator \
                settings_table_mark settings_table_text settings_table_add_button",
        aliases: "SettingsOptionDetail SettingsOptionLayout SettingsTableLayout",
        source: "settings_window/rows.rs",
        behavior: "The settings window supplies values and callbacks for validation and \
                   saving. The workspace summary includes a theme swatch.",
        shared: "The kit lays out summaries with or without a prefix. Option details can \
                 appear inline, on a second line or as a wrapping description. A table \
                 stacks each row's fields when its columns do not fit.",
        build: |_, cx| cx.new(|_| crate::settings::Settings::default()).into(),
    },
    Page {
        title: "Tabs and navigation",
        icon: "icons/panel_top.svg",
        calls: "TabBar::new BarTab::new panel_tab panel_tab_close Tab::new \
                PanelHeader::new SegmentedControl::new Segment::new ListLayoutButton::new list_layout_button \
                trailing_fade on_nested_control_click TabBarScroll::new",
        aliases: "TabBarScroll ListLayout",
        source: "panels/repo_tabs_bar.rs",
        behavior: "Repository tabs use fixed window-chrome sizes and scroll to reveal the \
                  active tab. Panel tabs scale with density. Their nested close controls \
                  consume clicks before the parent can select.",
        shared: "ListLayoutButton handles cycling, right-click, its disabled reason and \
                 the tooltip. Each host updates its own list and places its own menu. \
                 Prompts use the same SegmentedControl as panel headers.",
        build: |_, cx| cx.new(|_| crate::navigation::Navigation::default()).into(),
    },
    Page {
        title: "Lists and scrolling",
        icon: "icons/list_tree.svg",
        calls: "InteractiveRowStyle::new InteractiveRowStyle::sidebar \
                ScrollContainer::vertical Scrollbar::new Scrollbar::horizontal \
                MinimapColumn::new flow_uniform_list variable_height_list",
        aliases: "InteractiveRowState row_accent ScrollbarAxis ScrollbarMarker \
                 auto_hide visible_gutter",
        source: "panels/main/diff_text.rs",
        behavior: "A flow list leaves vertical scrolling to its outer diff stream. The \
                  sidebar supplies measured heights for its variable list. The conflict \
                  resolver connects a minimap to a shared scroll driver.",
        shared: "Editors share line numbers, wrapping and scrollbar layout. Synced \
                 conflict columns share a vertical track and scroll horizontally on their \
                 own.",
        build: |_, cx| cx.new(|_| crate::lists::Lists::default()).into(),
    },
    Page {
        title: "Text and layout",
        icon: "icons/line_break.svg",
        calls: "TruncatedText::new PathTruncationAlignmentGroup::default FadingText::new \
                resize_grip painted_when painted_when_at_least painted_when_in_view \
                painted_when_bounds TruncatedText::path TruncatedText::aligned_path \
                FoldPlace::default TooltipHost::default",
        aliases: "TruncatedTextFlex TextTruncationProfile TooltipHost ResizeGripAxis \
                 FoldPlace Folded",
        source: "rows/file_list/changed_rows.rs",
        behavior: "Changed files align the ellipses across visible rows. Branch labels may \
                  keep only the leaf. The host handles dragging and sets the width, while \
                  the grip paints feedback.",
        shared: "File lists share path colors and alignment. Hovering a changed-file row \
                 reveals its path. Status labels only show a tooltip when clipped.",
        build: |_, cx| cx.new(crate::text::Text::new).into(),
    },
    Page {
        title: "Badges and links",
        icon: "icons/git_commit.svg",
        calls: "author_avatar author_avatar_sized repository_initials_box \
                repository_initials_box_with_color repository_tracking_box diff_stat \
                diff_stat_optional large_file_chip CommitLinkMenu::new \
                CommitLinkMenu::with_opener interactive_commit_message",
        aliases: "author_initials LFS annex MessageLink",
        source: "panels/layout/commit_metadata.rs",
        behavior: "The details pane overlays search matches on styled links and opens \
                  repository menus. The hover card shares the styling without the actions. \
                  File rows reserve columns for missing counts.",
        shared: "Diff counts share aligned columns. Missing values leave a blank column \
                 and zero stays visible. Commit links share styling and retain their own \
                 targets.",
        build: |_, cx| cx.new(crate::identity::Identity::new).into(),
    },
    Page {
        title: "Feedback and states",
        icon: "icons/circle_check.svg",
        calls: "toast progress_bar skeleton empty_state empty_state_message interstitial \
                interstitial_cta_button content_header_bar split_columns_header",
        aliases: "ToastKind panel pill loading status",
        source: "toast_host.rs",
        behavior: "The toast host owns dismissal, lifetime and history. The kit supplies \
                  the card, tone and badge. Empty sections can omit their heading when the \
                  surrounding view already supplies one.",
        shared: "Notifications use the same status card. Progress cards share the \
                 background and border. The panel and pill helpers are available for \
                 tests.",
        build: |_, cx| cx.new(|_| crate::feedback::Feedback::default()).into(),
    },
    Page {
        title: "Icons",
        icon: "icons/palette.svg",
        calls: "svg_icon svg_spinner file_icon_color",
        aliases: "file_icons assets icon_paths",
        source: "chrome.rs",
        behavior: "Callers set the icon path, color and size. Title-bar icons use a fixed \
                  size. File icons have separate language colors for light and dark \
                  themes.",
        shared: "Monochrome icons use svg_icon with pixel or font-relative sizes. \
                 Branding keeps its colors and the spinner follows the animation setting.",
        build: |_, cx| cx.new(crate::icons::Icons::new).into(),
    },
    Page {
        title: "Terminal",
        icon: "icons/terminal.svg",
        calls: "TerminalViewportView::new TerminalViewportView::with_backend",
        aliases: "ANSI color grid terminal_config alacritty",
        source: "terminal_panel.rs",
        behavior: "The panel manages the shell process, shortcuts and repository actions. \
                   Tests create sessions with the same focus settings as the live panel.",
        shared: "TerminalViewportView accepts a backend and draws the grid, selection and \
                 ANSI colors. Tests and the gallery can use it without starting a shell.",
        build: |_, cx| cx.new(crate::terminal::Terminal::new).into(),
    },
    Page {
        title: "Media previews",
        icon: "icons/diff_split.svg",
        calls: "image_preview::viewport image_preview::toolbar \
                rendered_preview::mode_toggle rendered_preview::render DiagramPreview",
        aliases: "ImageViewport ImageMenu SamplingChoice sampling zoom Mermaid PreviewContent SVG",
        source: "panes/diff/media.rs",
        behavior: "Diff and Documents open image menus in their own panels. The app \
                  saves sampling preferences across windows. The gallery resets them \
                  with the preview.",
        shared: "The toolbar and each pane use the same menu callback. Pixels disables \
                 smooth filters. Unlinked zoom stays with the image that opened the menu.",
        build: |_, cx| cx.new(crate::media::Media::new).into(),
    },
];
