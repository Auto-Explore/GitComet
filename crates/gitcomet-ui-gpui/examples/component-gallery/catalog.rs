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
];
