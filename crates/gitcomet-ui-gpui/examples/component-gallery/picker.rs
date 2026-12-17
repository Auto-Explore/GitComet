use crate::preview::{caption, column, input, section};
use gitcomet_ui_kit::{TextInputChanged, components::*, theme::AppTheme, ui_scale::UiScale};
use gpui::prelude::*;
use gpui::{Context, Entity, ScrollHandle, SharedString, Window, div, point, px};
use std::collections::BTreeSet;
use std::rc::Rc;

const LIST_HEIGHT: f32 = 310.;

pub struct Picker {
    query: Entity<TextInput>,
    items: Rc<[PickerPromptItem]>,
    collapsed: BTreeSet<SharedString>,
    scroll: ScrollHandle,
    layout: Rc<PickerPromptLayout>,
    cursor: usize,
    marked: Option<usize>,
    attached: bool,
}

fn sample_items() -> Rc<[PickerPromptItem]> {
    use PickerPromptItem as Item;
    use PickerPromptItemPart as Part;
    Rc::from([
        Item::plain("Orbit")
            .repository_initials("Orbit")
            .secondary_parts([Part::path("~/projects/Orbit")])
            .section("Recent repositories")
            .removable(),
        Item::plain("Design system")
            .repository_initials("Design system")
            .secondary_parts([Part::path("~/projects/mobile/clients/design-system")])
            .section("Recent repositories")
            .removable(),
        Item::from_parts([
            Part::new("main"),
            Part::separator(" · "),
            Part::new("9fed041").mono(),
        ])
        .icon("icons/git_branch.svg")
        .section("Branches"),
        Item::single(
            "feature/keyboard-navigation",
            TextTruncationProfile::RefLeaf,
        )
        .icon("icons/git_branch.svg")
        .section("Branches"),
        Item::plain("Release candidate")
            .section("Labels")
            .swatch(PickerSwatch::new(1, |theme| PickerSwatchColors {
                dot: theme.colors.status.warning.foreground,
                row_tint: Some(gitcomet_ui_kit::theme::composite_over(
                    theme.colors.surface.raised,
                    theme.colors.status.warning.background,
                )),
            })),
        Item::plain("Ready to merge")
            .section("Labels")
            .swatch(PickerSwatch::new(2, |theme| PickerSwatchColors {
                dot: theme.colors.status.success.foreground,
                row_tint: None,
            })),
        Item::plain("Open a folder").section("Commands"),
        Item::plain("Open a worktree").section("Commands"),
    ])
}

impl Picker {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = input(
            TextInputOptions {
                placeholder: "Find a repository, branch or label".into(),
                chromeless: true,
                leading_icon: Some(QUICK_SEARCH_ICON),
                ..Default::default()
            },
            "",
            window,
            cx,
        );
        cx.subscribe(&query, |this, _, _: &TextInputChanged, cx| this.filter(cx))
            .detach();
        cx.observe(&query, Self::keys).detach();
        let items = sample_items();
        Self {
            query,
            layout: Rc::new(picker_prompt_layout(&items, "")),
            items,
            collapsed: BTreeSet::new(),
            cursor: 0,
            marked: Some(2),
            scroll: ScrollHandle::new(),
            attached: true,
        }
    }

    fn filter(&mut self, cx: &mut Context<Self>) {
        self.layout = Rc::new(picker_prompt_layout_ordered(
            &self.items,
            self.query.read(cx).text().trim(),
            &self.collapsed,
            PickerPromptOrder::Relevance,
        ));
        self.cursor = 0;
        self.scroll.set_offset(Default::default());
        cx.notify();
    }

    fn keys(&mut self, field: Entity<TextInput>, cx: &mut Context<Self>) {
        let (up, down, enter, escape) = field.update(cx, |input, _| {
            (
                input.take_arrow_up_pressed(),
                input.take_arrow_down_pressed(),
                input.take_enter_pressed(),
                input.take_escape_pressed(),
            )
        });
        if escape {
            field.update(cx, |field, cx| field.set_text("", cx));
            return;
        }
        let count = self.layout.item_indices.len();
        if count == 0 {
            return;
        }
        if enter {
            self.marked = Some(self.layout.item_indices[self.cursor]);
            cx.notify();
        }
        if up || down {
            self.cursor = (self.cursor + if up { count - 1 } else { 1 }) % count;
            let scale = UiScale::current(cx);
            let geometry = PickerPromptGeometry::new(&self.items, &self.layout, scale);
            let offset =
                geometry.reveal_offset(self.cursor, scale.px(LIST_HEIGHT), -self.scroll.offset().y);
            self.scroll.set_offset(point(px(0.), -offset));
            cx.notify();
        }
    }

    fn remove(&mut self, index: usize, cx: &mut Context<Self>) {
        let mut items = self.items.to_vec();
        items.remove(index);
        self.items = items.into();
        self.marked = self
            .marked
            .filter(|&i| i != index)
            .map(|i| if i > index { i - 1 } else { i });
        self.filter(cx);
    }
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let scale = UiScale::current(cx);
        let geometry = Rc::new(PickerPromptGeometry::new(&self.items, &self.layout, scale));
        let layout = SegmentedControl::new("picker-surface")
            .segment(Segment::new("attached", "Attached").selected(self.attached))
            .segment(Segment::new("padded", "Padded").selected(!self.attached))
            .render(theme, scale, cx, |this, index, _, cx| {
                this.attached = index == 0;
                cx.notify();
            });
        let picker = PickerPrompt::new(self.query.clone(), self.scroll.clone())
            .prebuilt_items(self.items.clone(), self.layout.clone())
            .prebuilt_geometry(geometry)
            .leading_icon("icons/folder.svg")
            .selected_index(Some(self.cursor))
            .marked_index(self.marked)
            .selected_hint("Enter")
            .max_height(scale.px(LIST_HEIGHT))
            .empty_text("No matching items")
            .remove_tooltip("Remove from this example")
            .on_toggle_section(cx.listener(|this, label: &SharedString, _, cx| {
                if !this.collapsed.remove(label) {
                    this.collapsed.insert(label.clone());
                }
                this.filter(cx);
            }));
        let picker = if self.attached {
            picker.attached_list_surface()
        } else {
            picker.padded_query_row()
        };
        let picker = picker.render_with_remove(
            theme,
            scale,
            cx,
            |this, index, _, _, cx| {
                this.marked = Some(index);
                this.cursor = this
                    .layout
                    .item_indices
                    .iter()
                    .position(|&i| i == index)
                    .expect("clicked row is visible");
                cx.notify();
            },
            |this, index, _, cx| this.remove(index, cx),
        );
        let marked = self
            .marked
            .map_or("None", |i| self.items[i].debug_display_text());
        column().child(section(theme, "PickerPrompt",
            "Filter by name or path. Use the arrow keys to move and Enter to mark a row. Collapse sections or remove a recent item.",
            div().flex().flex_col().gap_3()
                .child(div().flex().child(layout))
                .child(picker)
                .child(caption(theme, format!("Marked item · {marked}")))))
    }
}
