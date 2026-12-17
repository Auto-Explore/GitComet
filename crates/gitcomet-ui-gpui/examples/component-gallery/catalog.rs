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
        title: "Text inputs",
        icon: "icons/keyboard.svg",
        components: "TextInput TextInputOptions selectable_field placeholder masked password editor multiline",
        source: "panes/details.rs",
        behavior: "The details pane uses selectable text for messages and a separate wrapped editor for rewording. The host chooses how Tab behaves, when to submit and what may be edited.",
        review: "TextInput::new and new_inert use the same initializer. One constructor can serve both if callers no longer need to pass a window.",
        build: |window, cx| cx.new(|cx| crate::inputs::Inputs::new(window, cx)).into(),
    },
];
