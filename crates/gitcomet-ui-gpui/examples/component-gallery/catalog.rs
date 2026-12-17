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
];
