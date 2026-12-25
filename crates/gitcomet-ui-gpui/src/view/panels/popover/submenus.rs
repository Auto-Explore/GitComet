use super::{
    AppTheme, ContextMenuAction, ContextMenuItem, ContextMenuModel, PopoverHost, components,
    context_menu, menu_layer, picker_row_menu, popover_ui_scale,
};
use crate::kit::menu_placement::{
    MenuAnchor, MenuPlacementState, MenuRequest, menu_placement, reveal_scroll,
};
use crate::ui_scale;
use context_menu::RowExtents;
use gpui::prelude::*;
use gpui::{
    AnyElement, Bounds, MouseMoveEvent, Pixels, ScrollEvent, ScrollHandle, SharedString, Window,
    div, point, px,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

#[derive(Default)]
pub(super) struct Submenus {
    pub(super) root: Option<Rc<ContextMenuModel>>,
    panels: Vec<Panel>,
    pending: Option<PendingHover>,
    /// The row under the pointer, and its tooltip if it has one.
    hovered: Option<(usize, usize)>,
    tooltip: Option<RowTooltip>,
    selection_lost: bool,
}

struct RowTooltip {
    depth: usize,
    ix: usize,
    text: SharedString,
}

struct Panel {
    parent: usize,
    label: SharedString,
    model: Rc<ContextMenuModel>,
    selected: Option<usize>,
    scroll: ScrollHandle,
    placement: Rc<RefCell<MenuPlacementState>>,
    arrows: menu_layer::MenuArrows,
    rows: RowExtents,
    parent_offset: Pixels,
    awaiting_layout: bool,
}

struct PendingHover {
    depth: usize,
    ix: usize,
    _timer: gpui::Task<()>,
}

fn submenu_width(model: &ContextMenuModel, window: &Window, scale: ui_scale::UiScale) -> Pixels {
    let style = window.text_style();
    let measure_line = |text: SharedString| {
        let run = style.to_run(text.len());
        window
            .text_system()
            .shape_line(text, scale.ui_text(14.), &[run], None)
            .width
            .ceil()
    };
    let measure = |text: SharedString| {
        if text.contains('\n') {
            text.lines()
                .map(|line| measure_line(SharedString::new(line)))
                .max()
                .unwrap_or_default()
        } else {
            measure_line(text)
        }
    };
    let padding = scale.px(if model.has_icons() { 48. } else { 24. });
    model
        .items
        .iter()
        .filter_map(|item| match item {
            ContextMenuItem::Entry {
                label, shortcut, ..
            } => {
                let hint = shortcut
                    .as_ref()
                    .map_or(px(0.), |key| scale.px(18.) + measure(key.clone()));
                Some(padding + measure(label.clone()) + hint)
            }
            ContextMenuItem::Submenu { label, .. } => {
                Some(padding + measure(label.clone()) + scale.px(28.))
            }
            _ => None,
        })
        .max()
        .unwrap_or_default()
        .min(scale.ui_text(420.))
}

impl Submenus {
    pub(super) fn clear(&mut self) {
        self.root = None;
        self.panels.clear();
        self.pending = None;
        self.hovered = None;
        self.tooltip = None;
        self.selection_lost = false;
    }

    pub(super) fn sync(&mut self, root: &Rc<ContextMenuModel>) {
        let Some(mut previous) = self.root.replace(root.clone()) else {
            return;
        };
        if (self.pending.is_none() && self.panels.is_empty()) || previous == *root {
            return;
        }
        self.pending = None;
        let mut current = root.clone();
        let mut valid = 0;
        for panel in &mut self.panels {
            let Some(parent) = current.matching_selection(&previous, panel.parent) else {
                break;
            };
            panel.awaiting_layout |= panel.parent != parent;
            panel.parent = parent;
            previous = panel.model.clone();
            let Some(ContextMenuItem::Submenu { menu, .. }) = current.items.get(panel.parent)
            else {
                break;
            };
            if menu != &panel.model {
                if let Some(ix) = panel.selected {
                    panel.selected = menu.matching_selection(&panel.model, ix);
                    self.selection_lost |= panel.selected.is_none();
                }
                panel.model = menu.clone();
            }
            current = menu.clone();
            valid += 1;
        }
        self.selection_lost |= valid < self.panels.len();
        self.panels.truncate(valid);
    }

    pub(super) fn expanded(&self, depth: usize, ix: usize) -> bool {
        self.panels
            .get(depth)
            .is_some_and(|panel| panel.parent == ix)
    }

    fn leave(&mut self, depth: usize, ix: usize) {
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| (pending.depth, pending.ix) == (depth, ix))
        {
            self.pending = None;
        }
    }

    pub(super) fn active_depth(&self) -> usize {
        self.panels.len()
    }
}

impl ContextMenuModel {
    pub(super) fn matching_selection(&self, previous: &Self, index: usize) -> Option<usize> {
        if let ContextMenuItem::Entry { action, .. } = previous.items.get(index)? {
            return self.items.iter().position(|item| {
                matches!(item, ContextMenuItem::Entry { action: next, .. } if next == action)
            });
        }
        let key = context_menu::selection_key(previous, index)?;
        self.selectable_indices()
            .find(|&ix| context_menu::selection_key(self, ix).as_ref() == Some(&key))
    }

    pub(super) fn selectable_indices(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.items.len()).filter(|&ix| self.is_selectable(ix))
    }
}

impl PopoverHost {
    fn menu_geometry(&self, depth: usize) -> (&ScrollHandle, &RowExtents) {
        if depth > 0 {
            let panel = &self.submenus.panels[depth - 1];
            (&panel.scroll, &panel.rows)
        } else if self.picker_row_menu.is_some() {
            (&self.picker_row_menu_scroll, &self.picker_row_menu_rows)
        } else {
            (&self.context_menu_scroll, &self.context_menu_row_extents)
        }
    }

    pub(super) fn menu_selection(&self, depth: usize, model: &ContextMenuModel) -> Option<usize> {
        if self.submenus.selection_lost && depth == self.submenus.active_depth() {
            return None;
        }
        if depth > 0 {
            self.submenus.panels.get(depth - 1)?.selected
        } else if self.picker_row_menu.is_some() {
            model
                .selectable_indices()
                .nth(self.open_picker_selected_index_value()?)
        } else {
            self.context_menu_selected_ix
        }
    }

    pub(super) fn menu_rows_state(
        &self,
        depth: usize,
        model: &ContextMenuModel,
    ) -> (ScrollHandle, RowExtents, Option<usize>) {
        let (scroll, rows) = self.menu_geometry(depth);
        rows.borrow_mut().resize(model.items.len(), None);
        (
            scroll.clone(),
            rows.clone(),
            self.menu_selection(depth, model),
        )
    }

    pub(super) fn set_menu_selection(
        &mut self,
        depth: usize,
        model: &ContextMenuModel,
        selected: Option<usize>,
    ) {
        if selected.is_some() && depth == self.submenus.active_depth() {
            self.submenus.selection_lost = false;
        }
        if depth > 0 {
            self.submenus.panels[depth - 1].selected = selected;
        } else if self.picker_row_menu.is_some() {
            if let Some(index) = self.open_picker_selected_index() {
                *index =
                    selected.and_then(|ix| model.selectable_indices().position(|row| row == ix));
            }
        } else {
            self.context_menu_selected_ix = selected;
        }
    }

    pub(super) fn reveal_menu_row(&self, depth: usize, ix: usize, ui_scale: ui_scale::UiScale) {
        let (scroll, rows) = self.menu_geometry(depth);
        let Some((top, height)) = rows.borrow().get(ix).copied().flatten() else {
            return;
        };
        let offset = scroll.offset();
        let target = reveal_scroll(
            top,
            top + height,
            scroll.bounds().size.height,
            scroll.max_offset().y,
            -offset.y,
            ui_scale.px(components::MENU_SCROLL_ARROW_HEIGHT_PX),
        );
        if target != -offset.y {
            scroll.set_offset(point(offset.x, -target));
        }
    }

    fn open_menu_row(
        &mut self,
        depth: usize,
        model: &ContextMenuModel,
        ix: usize,
        keyboard: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.submenus.pending = None;
        self.submenus.panels.truncate(depth);
        self.set_menu_selection(depth, model, Some(ix));
        if let Some(ContextMenuItem::Submenu { label, menu, .. }) = model.items.get(ix)
            && model.is_selectable(ix)
        {
            if keyboard {
                self.reveal_menu_row(depth, ix, popover_ui_scale(cx));
            }
            let parent_offset = self.menu_geometry(depth).0.offset().y;
            self.submenus.panels.push(Panel {
                parent: ix,
                label: label.clone(),
                model: menu.clone(),
                selected: if keyboard {
                    menu.first_selectable()
                } else {
                    None
                },
                scroll: ScrollHandle::new(),
                placement: Default::default(),
                arrows: Default::default(),
                rows: Default::default(),
                parent_offset,
                awaiting_layout: false,
            });
        }
        cx.notify();
    }

    /// Replaces the tooltip of a row whose text changed while the pointer
    /// rested on it, as when a refresh changes what the row can do.
    pub(super) fn refresh_menu_row_tooltip(
        &self,
        depth: usize,
        ix: usize,
        text: Option<&SharedString>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.submenus.hovered != Some((depth, ix))
            || self.submenus.tooltip.as_ref().map(|shown| &shown.text) == text
        {
            return;
        }
        let (view, text) = (cx.weak_entity(), text.cloned());
        cx.defer(move |cx| {
            let _ = view.update(cx, |this, cx| {
                if this.submenus.hovered == Some((depth, ix)) {
                    this.show_menu_row_tooltip(depth, ix, text, cx);
                }
            });
        });
    }

    pub(super) fn menu_row_hover_changed(
        &mut self,
        depth: usize,
        ix: usize,
        hovered: bool,
        text: Option<SharedString>,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if hovered {
            self.submenus.hovered = Some((depth, ix));
        } else {
            self.submenus.hovered.take_if(|row| *row == (depth, ix));
            self.submenus.leave(depth, ix);
        }
        if hovered {
            if text.is_some() {
                let _ = self.tooltip_host.update(cx, |host, cx| {
                    host.on_mouse_moved(window.mouse_position(), cx);
                });
            }
            self.show_menu_row_tooltip(depth, ix, text, cx);
        } else if let Some(previous) = self
            .submenus
            .tooltip
            .take_if(|previous| (previous.depth, previous.ix) == (depth, ix))
        {
            self.clear_menu_row_tooltip(&previous.text, cx);
        }
    }

    fn show_menu_row_tooltip(
        &mut self,
        depth: usize,
        ix: usize,
        text: Option<SharedString>,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(text) = text {
            self.submenus.tooltip = Some(RowTooltip {
                depth,
                ix,
                text: text.clone(),
            });
            let _ = self.tooltip_host.update(cx, |host, cx| {
                host.set_tooltip_text_if_changed(Some(text), cx);
            });
        } else if let Some(previous) = self.submenus.tooltip.take() {
            self.clear_menu_row_tooltip(&previous.text, cx);
        }
    }

    fn clear_menu_row_tooltip(&self, text: &SharedString, cx: &mut gpui::Context<Self>) {
        let _ = self
            .tooltip_host
            .update(cx, |host, cx| host.clear_tooltip_if_matches(text, cx));
    }

    pub(super) fn hover_menu_row(
        &mut self,
        depth: usize,
        model: &Rc<ContextMenuModel>,
        ix: usize,
        cx: &mut gpui::Context<Self>,
    ) {
        if depth > self.submenus.panels.len()
            || self
                .submenus
                .pending
                .as_ref()
                .is_some_and(|pending| (pending.depth, pending.ix) == (depth, ix))
        {
            return;
        }
        self.submenus.pending = None;
        if self.submenus.expanded(depth, ix) {
            return;
        }
        let switching = self.submenus.panels.len() > depth;
        if !switching {
            if self.menu_selection(depth, model) != Some(ix) {
                self.set_menu_selection(depth, model, Some(ix));
                cx.notify();
            }
            if !matches!(model.items[ix], ContextMenuItem::Submenu { .. })
                || !model.is_selectable(ix)
            {
                return;
            }
        }
        let delay = Duration::from_millis(if switching { 275 } else { 175 });
        let model = model.clone();
        let generation = self.menu_generation;
        let timer = cx.spawn(async move |host, cx| {
            cx.background_executor().timer(delay).await;
            let _ = host.update(cx, |this, cx| {
                if this.menu_generation == generation && depth <= this.submenus.panels.len() {
                    this.open_menu_row(depth, &model, ix, false, cx);
                }
            });
        });
        self.submenus.pending = Some(PendingHover {
            depth,
            ix,
            _timer: timer,
        });
    }

    pub(super) fn activate_menu_row(
        &mut self,
        generation: u64,
        depth: usize,
        model: &ContextMenuModel,
        ix: usize,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.menu_generation != generation
            || depth > self.submenus.panels.len()
            || !model.is_selectable(ix)
        {
            return;
        }
        if matches!(model.items[ix], ContextMenuItem::Submenu { .. }) {
            self.open_menu_row(depth, model, ix, true, cx);
            return;
        }
        self.submenus.clear();
        if self.picker_row_menu.is_some() {
            if let Some(action) = context_menu::context_menu_entry_action_at(model, ix) {
                picker_row_menu::activate(self, action, window, cx);
            }
        } else {
            self.context_menu_activate_model_entry(generation, model, ix, window, cx);
        }
    }

    fn back_one_menu(&mut self, cx: &mut gpui::Context<Self>) {
        self.submenus.pending = None;
        self.submenus.panels.pop();
        self.submenus.selection_lost = false;
        cx.notify();
    }

    pub(super) fn menu_key(
        &mut self,
        generation: u64,
        key: &str,
        mods: gpui::Modifiers,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.menu_generation != generation
            || mods.control
            || mods.platform
            || (mods.alt && (mods.shift || !key.eq_ignore_ascii_case("e")))
            || mods.function
        {
            return;
        }
        self.submenus.pending = None;
        let Some(root) = self.submenus.root.as_ref() else {
            return;
        };
        let depth = self.submenus.panels.len();
        let model = self
            .submenus
            .panels
            .last()
            .map(|panel| panel.model.clone())
            .unwrap_or_else(|| root.clone());
        if mods.alt {
            if let Some(ix) = model.items.iter().position(|item| {
                matches!(
                    item,
                    ContextMenuItem::Entry { action, shortcut: Some(_), disabled_reason: None, .. }
                        if matches!(action.as_ref(), ContextMenuAction::EditFile { .. })
                )
            }) {
                self.activate_menu_row(generation, depth, &model, ix, window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        let selected = self.menu_selection(depth, &model);
        let navigate = matches!(
            key,
            "up" | "down" | "tab" | "home" | "end" | "pageup" | "pagedown"
        );
        let activate = matches!(key, "right" | "enter" | "space");
        if depth == 0 && self.picker_row_menu.is_some() {
            let open_child = matches!(key, "right" | "space")
                && selected
                    .is_some_and(|ix| matches!(model.items[ix], ContextMenuItem::Submenu { .. }));
            let recover_selection = self.submenus.selection_lost && (navigate || activate);
            if !open_child && !recover_selection {
                return;
            }
        }
        self.latch_context_menu_placement();
        match key {
            "escape" | "left" if depth > 0 => self.back_one_menu(cx),
            "escape" => self.close_popover_and_restore_focus(window, cx),
            "left" => {
                let Some(target) = self.expanded_history_ref.clone() else {
                    return;
                };
                self.context_menu_activate_action(
                    ContextMenuAction::ToggleHistoryRefGroup { target },
                    window,
                    cx,
                );
            }
            _ if navigate => {
                let backwards = key == "up" || (key == "tab" && mods.shift);
                let next = match key {
                    "home" | "pageup" => model.first_selectable(),
                    "end" | "pagedown" => model.last_selectable(),
                    _ => model.next_selectable(selected, if backwards { -1 } else { 1 }),
                };
                self.set_menu_selection(depth, &model, next);
                if let Some(ix) = next {
                    self.reveal_menu_row(depth, ix, popover_ui_scale(cx));
                }
                cx.notify();
            }
            _ if activate => {
                let Some(ix) = context_menu::context_menu_activate_entry_ix(&model, selected)
                    .filter(|_| !self.submenus.selection_lost)
                else {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                };
                if key == "right"
                    && !matches!(model.items[ix], ContextMenuItem::Submenu { .. })
                    && !matches!(context_menu::context_menu_entry_action_at(&model, ix),
                        Some(ContextMenuAction::ToggleHistoryRefGroup { target }) if self.expanded_history_ref.as_ref() != Some(&target))
                {
                    return;
                }
                self.activate_menu_row(generation, depth, &model, ix, window, cx);
            }
            _ => {
                let Some((target, ix)) = context_menu::context_menu_shortcut_target(&model, key)
                else {
                    return;
                };
                self.activate_menu_row(generation, depth, target, ix, window, cx);
            }
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    pub(super) fn submenu_layers(
        &mut self,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let mut layers = Vec::new();
        if self.submenus.panels.is_empty() {
            return layers;
        }
        let theme = AppTheme::current(cx);
        let ui_scale = popover_ui_scale(cx);
        let limits = menu_layer::menu_limits(window, ui_scale.px(16.0));
        let inset = window.rem_size() * 0.25 + px(1.);
        for index in 0..self.submenus.panels.len() {
            let panel = &mut self.submenus.panels[index];
            if std::mem::take(&mut panel.awaiting_layout) {
                cx.notify();
                return layers;
            }
            let panel = &self.submenus.panels[index];
            let depth = index + 1;
            let (parent, extents) = self.menu_geometry(index);
            let Some((top, height)) = extents.borrow().get(panel.parent).copied().flatten() else {
                break;
            };
            if panel.parent_offset != parent.offset().y {
                break;
            }
            let bounds = parent.bounds();
            let top = bounds.top() + parent.offset().y + top;
            if top + height <= bounds.top() || top >= bounds.bottom() {
                break;
            }
            let side_inset = if index == 0 && self.picker_row_menu.is_some() {
                px(1.)
            } else {
                inset
            };
            let row = Bounds::from_corners(
                point(bounds.left() - side_inset, top - inset),
                point(bounds.right() + side_inset, top + height),
            );
            let request = MenuRequest {
                anchor: MenuAnchor::Submenu(row),
                prefer_below: true,
                prefer_right: true,
                gap: px(1.),
            };
            let max_width = (limits.size.width - inset * 2.).max(px(0.));
            let width = submenu_width(&panel.model, window, ui_scale)
                .max(components::context_menu_min_width(ui_scale) - inset * 2.)
                .min(max_width);
            let room = (limits.right() - row.right()).max(row.left() - limits.left());
            let overlaps = room < width + inset * 2. + request.gap;
            let label = panel.label.clone();
            let back = overlaps.then(|| {
                components::ContextMenuEntry::new("context_submenu_back", label.clone())
                    .icon(components::ContextMenuIconSlot::Icon(
                        "icons/chevron_left.svg".into(),
                    ))
                    .on_select(theme, ui_scale, cx, move |this, _, _, cx| {
                        this.submenus.panels.truncate(index);
                        this.submenus.pending = None;
                        cx.notify();
                    })
                    .role(gpui::Role::MenuItem)
                    .aria_label(format!("Back from {label}"))
                    .debug_selector(|| "context_submenu_back".to_owned())
            });
            let outer_height = (limits.size.height - inset * 2.).max(px(0.));
            let back_height = if overlaps {
                ui_scale.row_height(28., 32.)
            } else {
                px(0.)
            };
            let max_height = (outer_height - back_height).max(px(0.));
            let scroll = &panel.scroll;
            panel
                .arrows
                .drive(scroll, window, ui_scale, cx.background_executor().now());
            let arrow = |direction, cx: &mut gpui::Context<Self>| {
                panel.arrows.arrow(
                    direction,
                    scroll,
                    &panel.placement,
                    "context_submenu_scroll",
                    theme,
                    ui_scale,
                    cx,
                )
            };
            let up = arrow(components::MenuScrollDirection::Up, cx);
            let down = arrow(components::MenuScrollDirection::Down, cx);
            let rows = self.menu_rows(panel.model.clone(), depth, cx).w(width);
            let area = crate::view::restrict_scroll_to_vertical_axis(
                div()
                    .id("context_submenu_scroll")
                    .min_h(px(0.))
                    .max_h(max_height)
                    .track_scroll(scroll)
                    .overflow_y_scroll()
                    .on_scroll(cx.listener(move |this, _: &ScrollEvent, _, cx| {
                        this.submenus.panels.truncate(depth);
                        this.submenus.pending = None;
                        cx.notify();
                    })),
            )
            .child(rows);
            let surface = components::context_menu_surface(theme, ui_scale)
                .id(("context_submenu", depth))
                .role(gpui::Role::Menu)
                .aria_label(label)
                .debug_selector(move || format!("context_submenu_{depth}"))
                .p_1()
                .occlude()
                .on_any_mouse_down(|_, window, cx| {
                    crate::text_selection_owner::preserve(cx);
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                    if this
                        .submenus
                        .pending
                        .as_ref()
                        .is_some_and(|pending| pending.depth < depth)
                    {
                        this.submenus.pending = None;
                    }
                    let _ = this
                        .tooltip_host
                        .update(cx, |host, cx| host.on_mouse_moved(event.position, cx));
                }))
                .children(back)
                .child(menu_layer::scroll_area_with_arrows(area, up, down));
            layers.push(
                menu_placement(panel.placement.clone(), request, limits, surface)
                    .into_any_element(),
            );
        }
        if layers.len() < self.submenus.panels.len() {
            self.submenus.panels.truncate(layers.len());
            self.submenus.pending = None;
            cx.notify();
        }
        layers
    }
}
