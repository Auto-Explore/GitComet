use crate::buttons::Buttons;
use gpui::{AnyView, App, AppContext, Window};

pub struct Page {
    pub title: &'static str,
    pub icon: &'static str,
    pub calls: &'static str,
    aliases: &'static str,
    pub source: &'static str,
    pub behavior: &'static str,
    pub review: &'static str,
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
                 busy disabled no_focus no_hover_border unscaled selection_outline \
                 borderless",
        source: "panels/action_bar.rs",
        behavior: "The action bar sets the open state from its active menu. Browse history \
                  supplies its own tint. Busy keeps an action available for cancellation \
                  unless the caller also disables it.",
        review: "Let open menus inherit the standard fill. Keep the history tint and the \
                separate busy and disabled flags.",
        build: |_, cx| cx.new(|_| Buttons::default()).into(),
    },
    Page {
        title: "Actions and bars",
        icon: "icons/lightning.svg",
        calls: "ActionButton::new BarButton::new SplitButton::action_menu \
                SplitButton::from_buttons bottom_bar nav_arrow_button shortcut_keys \
                shortcut_keys_compact filled_action_frame SplitButton::new",
        aliases: "ActionButtonStyle SplitButtonStyle Shortcut keycaps",
        source: "panels/main/diff_bar.rs",
        behavior: "Diff actions supply availability and shortcuts. The framed style uses a \
                  primary icon and a subtle button inside a separate border. Pull and Push \
                  use the borderless split style in the action bar.",
        review: "Delegate the disabled check to Button. Keep the frame’s disabled colors \
                and test each half of a split button separately.",
        build: |_, cx| cx.new(|_| crate::actions::Actions::default()).into(),
    },
    Page {
        title: "Text inputs",
        icon: "icons/keyboard.svg",
        calls: "TextInput::new TextInput::new_inert TextInputOptions selectable_field \
                TextInputOptions::selectable TextInputOptions::selectable_multiline",
        aliases: "TextInputTab placeholder masked password editor multiline",
        source: "panes/details.rs",
        behavior: "The details pane uses selectable text for messages and a separate \
                  wrapped editor for rewording. The host chooses how Tab behaves, when to \
                  submit and what may be edited.",
        review: "TextInput::new and new_inert use the same initializer. One constructor \
                can serve both if callers no longer need to pass a window.",
        build: |window, cx| cx.new(|cx| crate::inputs::Inputs::new(window, cx)).into(),
    },
    Page {
        title: "Quick search",
        icon: "icons/zoom.svg",
        calls: "QuickSearchBar::new quick_search_toggle search_toggles search_options \
                QuickSearchState::new",
        aliases: "QuickSearchStatus QuickSearchState SearchToggles",
        source: "panels/main/diff_view.rs",
        behavior: "Diff search adds newline insertion, history supplies its own navigation, \
                  review search is docked and the sidebar has a dedicated focus ring. Each \
                  bar retains its own width and menu state.",
        review: "Share the repeated search option and navigation wiring. Keep the search \
                engines, progress and keyboard policies with their hosts.",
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
                  sections. The highlighted row is a position in the filtered list. The \
                  check mark belongs to the original item.",
        review: "Share the mapping between visible rows and original items. Test removal \
                and filtering together before combining the different pickers.",
        build: |window, cx| cx.new(|cx| crate::picker::Picker::new(window, cx)).into(),
    },
    Page {
        title: "Menus and dialogs",
        icon: "icons/menu.svg",
        calls: "ContextMenuEntry::new context_menu context_menu_group \
                context_menu_header context_menu_description context_menu_label \
                context_menu_separator context_menu_scroll_arrow modal_surface \
                modal_scrim popover_surface ContextMenuText::new \
                ContextMenuText::path_single_line",
        aliases: "ContextMenuTone ContextMenuText ContextMenuIconSlot MenuScrollDirection",
        source: "panels/popover/context_menu.rs",
        behavior: "The host infers icons and tones for Git commands, dispatches shortcuts \
                  and handles keyboard selection. The kit draws each entry and supplies a \
                  completed-click handler.",
        review: "Modal and popover surfaces use the same fill, border and clipping. Share \
                those styles and keep placement and focus policy separate.",
        build: |_, cx| cx.new(|_| crate::menus::Menus::default()).into(),
    },
    Page {
        title: "Settings",
        icon: "icons/cog.svg",
        calls: "settings_card settings_card_with_action settings_subsection_heading \
                settings_toggle_row settings_disabled_toggle_row settings_summary_row \
                settings_summary_row_with_value_prefix settings_option_row \
                settings_checkbox_row settings_link_row settings_info_row \
                settings_nav_item settings_detail_container",
        aliases: "SettingsOptionDetail SettingsOptionLayout",
        source: "settings_window/rows.rs",
        behavior: "The settings window connects rows to preferences and persistence. A \
                  summary can lead with a theme swatch, and the same option row supports \
                  three detail layouts.",
        review: "Keep visual defaults in the kit. Put settings-specific validation and \
                saving behind the existing row callbacks.",
        build: |_, cx| cx.new(|_| crate::settings::Settings::default()).into(),
    },
    Page {
        title: "Tabs and navigation",
        icon: "icons/panel_top.svg",
        calls: "TabBar::new BarTab::new panel_tab panel_tab_close Tab::new \
                PanelHeader::new SegmentedControl::new Segment::new list_layout_button \
                trailing_fade on_nested_control_click TabBarScroll::new",
        aliases: "TabBarScroll ListLayout",
        source: "panels/repo_tabs_bar.rs",
        behavior: "Repository tabs use fixed window-chrome sizes and scroll to reveal the \
                  active tab. Panel tabs scale with density. Their nested close controls \
                  consume clicks before the parent can select.",
        review: "The workspace, hosted file lists and partial stash picker all cycle \
                layouts on click and open a menu on right-click. Share the click \
                handling and keep each host’s menu and state updates.",
        build: |_, cx| cx.new(|_| crate::navigation::Navigation::default()).into(),
    },
    Page {
        title: "Lists and scrolling",
        icon: "icons/list_tree.svg",
        calls: "InteractiveRowStyle::new InteractiveRowStyle::sidebar \
                ScrollContainer::vertical Scrollbar::new Scrollbar::horizontal \
                MinimapColumn::new flow_uniform_list variable_height_list",
        aliases: "InteractiveRowState row_accent ScrollbarAxis ScrollbarMarker",
        source: "panels/main/diff_text.rs",
        behavior: "A flow list leaves vertical scrolling to its outer diff stream. The \
                  sidebar supplies measured heights for its variable list. The conflict \
                  resolver connects a minimap to a shared scroll driver.",
        review: "Share the scrollbar and gutter setup where the axes match. Preserve \
                separate scrolling models and marker coordinates.",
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
        review: "Keep distinct truncation policies. Centralize repeated path colors, \
                alignment and tooltip setup in the changed-file renderer.",
        build: |_, cx| cx.new(crate::text::Text::new).into(),
    },
    Page {
        title: "Badges and links",
        icon: "icons/git_commit.svg",
        calls: "author_avatar author_avatar_sized repository_initials_box \
                repository_initials_box_with_color repository_behind_box diff_stat \
                diff_stat_optional large_file_chip CommitLinkMenu::new \
                CommitLinkMenu::with_opener interactive_commit_message",
        aliases: "author_initials LFS annex MessageLink",
        source: "panels/layout/commit_metadata.rs",
        behavior: "The details pane overlays search matches on styled links and opens \
                  repository menus. The hover card shares the styling without the actions. \
                  File rows reserve columns for missing counts.",
        review: "Share link styling and diff-count layout. Preserve the distinction \
                between an unknown count and zero, and keep the link target with each \
                clickable span.",
        build: |window, cx| {
            cx.new(|cx| crate::identity::Identity::new(window, cx))
                .into()
        },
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
        review: "Reuse the status card for notifications. Keep timing and retry actions \
                with the host. The panel and pill helpers are test-only.",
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
        review: "Prefer svg_icon for plain monochrome icons. Keep the image renderer for \
                multicolor branding and the animated spinner for pending work.",
        build: |window, cx| cx.new(|cx| crate::icons::Icons::new(window, cx)).into(),
    },
    Page {
        title: "Terminal",
        icon: "icons/terminal.svg",
        calls: "TerminalViewportView::new TerminalViewportView::with_backend",
        aliases: "ANSI color grid terminal_config alacritty",
        source: "terminal_panel.rs",
        behavior: "The panel supplies a terminal backend, handles shortcuts and owns the \
                  process. The viewport draws the grid, tracks selection and adapts to the \
                  theme.",
        review: "Reuse the backend injection point for tests. Keep shell lifecycle and \
                repository actions outside the viewport.",
        build: |_, cx| cx.new(crate::terminal::Terminal::new).into(),
    },
    Page {
        title: "Media previews",
        icon: "icons/diff_split.svg",
        calls: "image_preview::viewport image_preview::toolbar \
                rendered_preview::mode_toggle rendered_preview::render DiagramPreview",
        aliases: "ImageViewport sampling zoom Mermaid PreviewContent SVG",
        source: "panes/diff/media.rs",
        behavior: "The diff pane and Documents use the same viewport and toolbar. The hosts \
                  open menus and choose panes. Linked zoom and per-image state belong to \
                  the image group.",
        review: "Share the two menu adapters where their target and preferences match. \
                Preserve per-side zoom when comparisons are unlinked.",
        build: |_, cx| cx.new(crate::media::Media::new).into(),
    },
];
