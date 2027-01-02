//! The conflicts of the merge on screen, in a list that opens below the count
//! of them. Choosing one goes there.

use super::picker_nav::{PickerNavKeys, handle_picker_nav};
use super::rows_cache::{self, CachedRows, RowsCacheKey, RowsCacheOwner};
use super::{MERGE_CONFLICTS_WIDTH, PopoverHost, popover_rule, popover_ui_scale};
use crate::theme::AppTheme;
use crate::view::PopoverKind;
use crate::view::components::{self, ControlInteractionExt as _};
use crate::view::conflict_resolver::document::{MergeSide, SimpleRule};
use crate::view::panes::diff::merge::{
    ListedConflict, MERGE_SIMPLE, MergeLayout, MergeView, merge_simple_label, take_all_tooltip,
};
use gpui::prelude::*;
use gpui::{App, Entity, SharedString, Window, div, point, px};
use std::hash::Hash as _;
use std::rc::Rc;

/// What the list shows, and where the keyboard is in it.
#[derive(Default)]
pub(super) struct ConflictList {
    search: Option<Entity<components::TextInput>>,
    _search_keys: Option<gpui::Subscription>,
    /// What the selected row was found with.
    query: String,
    selected: Option<usize>,
    with_decided: bool,
    pub(super) rows: rows_cache::RowsCache<usize>,
}

fn merge_view(host: &PopoverHost, cx: &App) -> Option<Entity<MergeView>> {
    host.diff_renderer.read(cx).merge_view().cloned()
}

/// "  96  return retry(delay);", behind a dot that is red until the conflict
/// is resolved. Every number is as wide as the longest.
fn row(conflict: &ListedConflict, digits: usize) -> components::PickerPromptItem {
    use components::PickerPromptItemPart as Part;
    let aside = |text: &'static str| Part::separator(text);
    let line = format!("{:>digits$}", conflict.line);
    let mut parts = vec![
        Part::new(line).mono().dim().flexible(false).tooltip(false),
        aside("  "),
        match &conflict.text {
            Some(text) => Part::new(text.clone()).mono(),
            None => Part::new("Blank lines").searchable(false).dim(),
        },
    ];
    let is_open = conflict.is_open;
    if !is_open {
        parts.push(aside("  resolved"));
    }
    let dot = components::PickerSwatch::new(u64::from(is_open), move |theme| {
        let status = &theme.colors.status;
        let color = if is_open {
            status.danger
        } else {
            status.success
        };
        components::PickerSwatchColors {
            dot: color.foreground,
            row_tint: None,
        }
    });
    components::PickerPromptItem::from_parts(parts).swatch(dot)
}

/// The rows for `query` in the order of the file, and the change that each of
/// them goes to.
fn cached(host: &PopoverHost, query: &str, cx: &App) -> Rc<CachedRows<usize>> {
    let Some(merge) = merge_view(host, cx) else {
        return CachedRows::empty();
    };
    let list = &host.merge_conflicts;
    let signature = rows_cache::signature(|hasher| {
        merge.entity_id().hash(hasher);
        merge.read(cx).revision().hash(hasher);
        list.with_decided.hash(hasher);
    });
    let key = RowsCacheKey::new(RowsCacheOwner::MergeConflicts, signature, query)
        .with_order(components::PickerPromptOrder::Source);
    rows_cache::get_or_build(&list.rows, key, |_| {
        let conflicts = merge.read(cx).list_conflicts(list.with_decided, cx);
        let last = conflicts.last().map_or(0, |conflict| conflict.line);
        let digits = last.to_string().len();
        let items = conflicts.iter().map(|conflict| row(conflict, digits));
        let changes = conflicts.iter().map(|conflict| conflict.change);
        (items.collect(), changes.collect(), None)
    })
}

/// What the arrow keys walk. Typing starts them again at the first match.
fn nav_rows(host: &mut PopoverHost, query: &str, cx: &App) -> Rc<CachedRows<usize>> {
    let rows = cached(host, query, cx);
    if host.merge_conflicts.query != query {
        host.merge_conflicts.query = query.to_string();
        host.merge_conflicts.selected = (rows.filtered_len() > 0).then_some(0);
        host.picker_prompt_scroll
            .set_offset(point(px(0.0), px(0.0)));
    }
    rows
}

/// Open the list at the conflict that is selected in the merge, or the next one
/// after it. The resolved ones are only listed at first when no other is left.
pub(super) fn begin(
    host: &mut PopoverHost,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    let search = search_input(host, window, cx);
    host.reset_picker_search_input(&search, window, cx);
    let merge = merge_view(host, cx);
    let merge = merge.as_ref().map(|merge| merge.read(cx));
    let document = merge.and_then(|merge| merge.document());
    let has_open = document.is_some_and(|document| document.open_conflict_count() > 0);
    let current = merge.and_then(|merge| merge.selected()).unwrap_or(0);
    host.merge_conflicts.with_decided = !has_open;
    host.merge_conflicts.query.clear();
    host.merge_conflicts.selected = row_of(&cached(host, "", cx), current);
    reveal_selected(host, cx);
}

fn search_input(
    host: &mut PopoverHost,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) -> Entity<components::TextInput> {
    let search = PopoverHost::ensure_search_input_entity(
        &mut host.picker_search_inputs,
        &mut host.merge_conflicts.search,
        "Find a conflict",
        cx,
    );
    if host.merge_conflicts._search_keys.is_none() {
        search.update(cx, |input, cx| {
            input.set_chrome(components::TextInputChrome::None, cx);
            input.set_leading_icon(Some("icons/zoom.svg"), cx);
        });
        host.merge_conflicts._search_keys = Some(PopoverHost::picker_search_subscription(
            &search,
            window,
            cx,
            |host| matches!(host.popover, Some(PopoverKind::MergeConflicts)),
            |host| &mut host.merge_conflicts.selected,
            |host, query, cx| Some(nav_rows(host, query, cx)),
            |host, window, cx| host.close_popover_and_restore_focus(window, cx),
            |host, _, cx| reveal_selected(host, cx),
            |host, change, _, window, cx| {
                if let Some(change) = change {
                    go_to(host, change, window, cx);
                }
            },
        ));
    }
    search
}

/// The keys that go through the conflicts without the list do so in it too.
fn step(host: &mut PopoverHost, keystroke: &gpui::Keystroke, cx: &mut gpui::Context<PopoverHost>) {
    let keys = PickerNavKeys {
        arrow_up: keystroke.key == "f2",
        arrow_down: keystroke.key == "f3",
        ..Default::default()
    };
    if keys == PickerNavKeys::default() || keystroke.modifiers != gpui::Modifiers::shift() {
        return;
    }
    let rows = cached(host, &host.merge_conflicts.query, cx).filtered_len();
    handle_picker_nav(&keys, &mut host.merge_conflicts.selected, rows, 1);
    reveal_selected(host, cx);
    cx.stop_propagation();
    cx.notify();
}

fn reveal_selected(host: &PopoverHost, cx: &mut gpui::Context<PopoverHost>) {
    let Some(selected) = host.merge_conflicts.selected else {
        return;
    };
    let rows = cached(host, &host.merge_conflicts.query, cx);
    let geometry = rows.geometry(popover_ui_scale(cx));
    host.scroll_picker_prompt_to_row(
        &geometry,
        selected,
        components::PICKER_LIST_MAX_HEIGHT_PX,
        cx,
    );
}

/// The row of a change, or of the next one that is listed after it.
fn row_of(rows: &CachedRows<usize>, change: usize) -> Option<usize> {
    let last = rows.filtered_len().checked_sub(1)?;
    let next = (0..last).find(|row| rows.filtered_payload(*row) >= Some(&change));
    Some(next.unwrap_or(last))
}

fn go_to(
    host: &mut PopoverHost,
    change: usize,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    let renderer = host.diff_renderer.clone();
    host.close_popover_and_restore_focus(window, cx);
    renderer.update(cx, |pane, cx| pane.show_merge_change(change, cx));
}

/// List the resolved conflicts too, or stop to. The keyboard stays at the
/// conflict it is at.
fn toggle_decided(host: &mut PopoverHost, cx: &mut gpui::Context<PopoverHost>) {
    let query = host.merge_conflicts.query.clone();
    let rows = cached(host, &query, cx);
    let selected = host.merge_conflicts.selected;
    let at = selected.and_then(|row| rows.filtered_payload(row).copied());
    host.merge_conflicts.with_decided = !host.merge_conflicts.with_decided;
    let rows = cached(host, &query, cx);
    host.merge_conflicts.selected = row_of(&rows, at.unwrap_or(0));
    reveal_selected(host, cx);
    cx.notify();
}

/// What can be done with every conflict that is left, unless there is a button
/// for it in the header or beside the title of a side.
fn for_all(host: &PopoverHost, cx: &mut gpui::Context<PopoverHost>) -> Option<gpui::Div> {
    let scale = popover_ui_scale(cx);
    let pane = host.diff_renderer.read(cx);
    let header = pane.merge_header_room(scale);
    let merge = pane.merge_view()?.read(cx);
    let has_open = merge.document()?.open_conflict_count() > 0;
    let has_titles = merge.layout() != MergeLayout::Cards;
    let simple = if header.details {
        0
    } else {
        merge.simple_counts()[SimpleRule::Words as usize]
    };
    if !has_open || (has_titles && simple == 0) {
        return None;
    }
    let button = |id: &'static str, label: String, tooltip: SharedString| {
        components::Button::new(id, label)
            .style(components::ButtonStyle::Outlined)
            .no_focus()
            .tooltip(tooltip)
    };
    let simple = (simple > 0).then(|| {
        let id = "merge_conflicts_merge_simple";
        let button = button(id, merge_simple_label(simple), MERGE_SIMPLE.into());
        acting(button, cx, |merge, cx| {
            merge.merge_simple(SimpleRule::Words, cx)
        })
    });
    let sides = MergeSide::ALL.into_iter().filter(|_| !has_titles);
    let sides = sides.map(|side| {
        let (id, label) = match side {
            MergeSide::Local => ("merge_conflicts_take_local", "Take all from Local"),
            MergeSide::Remote => ("merge_conflicts_take_remote", "Take all from Remote"),
        };
        let button = button(id, label.to_string(), take_all_tooltip(side));
        acting(button, cx, move |merge, cx| merge.pick_all(side, cx))
    });
    let sides: Vec<_> = sides.collect();
    let row = div().flex().flex_wrap().p(scale.px(8.0)).gap(scale.px(6.0));
    Some(row.children(simple).children(sides))
}

/// A button that closes the list and does something with the merge.
fn acting(
    button: components::Button,
    cx: &mut gpui::Context<PopoverHost>,
    act: impl Fn(&mut MergeView, &mut gpui::Context<MergeView>) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let theme = AppTheme::current(cx);
    button.on_click(theme, cx, move |host: &mut PopoverHost, _, window, cx| {
        let merge = merge_view(host, cx);
        host.close_popover_and_restore_focus(window, cx);
        if let Some(merge) = merge {
            merge.update(cx, |merge, cx| act(merge, cx));
        }
    })
}

pub(super) fn panel(host: &mut PopoverHost, cx: &mut gpui::Context<PopoverHost>) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let scale = popover_ui_scale(cx);
    let Some(search) = host.merge_conflicts.search.clone() else {
        return div();
    };
    let query = search.read(cx).text().trim().to_string();
    let rows = cached(host, &query, cx);
    let empty_text = if query.is_empty() {
        "No conflicts left"
    } else {
        "No conflict matches"
    };
    let hint = theme.colors.foreground.secondary;
    let keys = div().flex().gap(scale.px(6.0)).children(
        ["Shift+F2", "Shift+F3"].map(|key| components::shortcut_keys_compact(key, hint, scale)),
    );
    let changes = Rc::clone(&rows.payloads);
    let prompt = components::PickerPrompt::new(search, host.picker_prompt_scroll.clone())
        .prebuilt_items(Rc::clone(&rows.items), Rc::clone(&rows.layout))
        .prebuilt_geometry(rows.geometry(scale))
        .tooltip_host(host.tooltip_host.clone())
        .empty_text(empty_text)
        .max_height(scale.px(components::PICKER_LIST_MAX_HEIGHT_PX))
        .selected_index(host.merge_conflicts.selected)
        .padded_query_row()
        .query_row_trailing(keys)
        .render(theme, scale, cx, move |host, item, _, window, cx| {
            if let Some(change) = changes.get(item) {
                go_to(host, *change, window, cx);
            }
        });
    let state = components::CheckState::from(host.merge_conflicts.with_decided);
    let decided = components::checkbox(
        "merge_conflicts_with_resolved",
        Some("Show resolved conflicts too".into()),
        state,
        false,
        theme,
        scale,
    )
    .on_activate(
        false,
        crate::kit::interaction::ControlActivation::PreserveFocus,
        cx.listener(|host, _, _, cx| toggle_decided(host, cx)),
    );
    let for_all = for_all(host, cx);
    let width = MERGE_CONFLICTS_WIDTH.preferred_px(scale);
    components::context_menu(
        theme,
        div()
            .child(prompt)
            .child(popover_rule(theme))
            .child(div().flex().p(scale.px(4.0)).child(decided))
            .children(for_all),
    )
    .w(width)
    .on_key_down(cx.listener(|host, event: &gpui::KeyDownEvent, _, cx| {
        step(host, &event.keystroke, cx);
    }))
}

#[cfg(test)]
impl PopoverHost {
    /// What the rows of the open list say, and which one the keyboard is at.
    pub(in crate::view) fn listed_conflicts(&self, cx: &App) -> (Vec<String>, Option<usize>) {
        assert!(matches!(self.popover, Some(PopoverKind::MergeConflicts)));
        let rows = cached(self, &self.merge_conflicts.query, cx);
        let shown = rows.layout.item_indices.iter();
        let texts = shown.map(|item| rows.items[*item].debug_display_text().to_string());
        (texts.collect(), self.merge_conflicts.selected)
    }
}
