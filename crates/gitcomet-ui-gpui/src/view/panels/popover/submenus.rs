use super::*;
use crate::kit::menu_placement::{
    MenuAnchor, MenuPlacementState, MenuRequest, menu_placement, reveal_scroll,
};
use context_menu::RowExtents;
use std::cell::RefCell;
use std::time::Duration;

#[derive(Default)]
pub(super) struct Submenus {
    pub(super) root: Option<Rc<ContextMenuModel>>,
    panels: Vec<Panel>,
    pending: Option<PendingHover>,
}

struct Panel {
    parent: usize,
    label: &'static str,
    model: Rc<ContextMenuModel>,
    selected: Option<usize>,
    scroll: ScrollHandle,
    placement: Rc<RefCell<MenuPlacementState>>,
    arrows: menu_layer::MenuArrows,
    rows: RowExtents,
    parent_offset: Pixels,
}

struct PendingHover {
    depth: usize,
    ix: usize,
    _timer: gpui::Task<()>,
}

impl Submenus {
    pub(super) fn clear(&mut self) {
        self.root = None;
        self.panels.clear();
        self.pending = None;
    }

    pub(super) fn sync(&mut self, root: &Rc<ContextMenuModel>) {
        if self.pending.is_some() && self.root.as_ref() != Some(root) {
            self.pending = None;
        }
        self.root = Some(root.clone());
        let mut current = root.clone();
        let mut valid = 0;
        for panel in &mut self.panels {
            let Some(ContextMenuItem::Submenu { label, menu, .. }) =
                current.items.get(panel.parent)
            else {
                break;
            };
            if *label != panel.label || menu.first_selectable().is_none() {
                break;
            }
            if menu != &panel.model {
                panel.selected = panel.selected.and_then(|ix| {
                    let key = context_menu::selection_key(&panel.model, ix)?;
                    (0..menu.items.len()).find(|&ix| {
                        menu.is_selectable(ix)
                            && context_menu::selection_key(menu, ix).as_ref() == Some(&key)
                    })
                });
                panel.model = menu.clone();
            }
            current = menu.clone();
            valid += 1;
        }
        if valid < self.panels.len() {
            self.panels.truncate(valid);
            self.pending = None;
        }
    }

    pub(super) fn expanded(&self, depth: usize, ix: usize) -> bool {
        self.panels
            .get(depth)
            .is_some_and(|panel| panel.parent == ix)
    }

    pub(super) fn leave(&mut self, depth: usize, ix: usize) {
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

    fn set_menu_selection(
        &mut self,
        depth: usize,
        model: &ContextMenuModel,
        selected: Option<usize>,
    ) {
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
                label,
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
            });
        }
        cx.notify();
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
            || mods.alt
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
        let selected = self.menu_selection(depth, &model);
        if depth == 0
            && self.picker_row_menu.is_some()
            && !(matches!(key, "right" | "space")
                && selected
                    .is_some_and(|ix| matches!(model.items[ix], ContextMenuItem::Submenu { .. })))
        {
            return;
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
            "up" | "down" | "tab" | "home" | "end" => {
                let backwards = key == "up" || (key == "tab" && mods.shift);
                let next = match key {
                    "home" => model.first_selectable(),
                    "end" => model.last_selectable(),
                    _ => model.next_selectable(selected, if backwards { -1 } else { 1 }),
                };
                self.set_menu_selection(depth, &model, next);
                if let Some(ix) = next {
                    self.reveal_menu_row(depth, ix, popover_ui_scale(cx));
                }
                cx.notify();
            }
            "right" | "enter" | "space" => {
                let Some(ix) = context_menu::context_menu_activate_entry_ix(&model, selected)
                else {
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
                let Some(ix) = context_menu::context_menu_shortcut_entry_ix(&model, key) else {
                    return;
                };
                self.activate_menu_row(generation, depth, &model, ix, window, cx);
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
        for (index, panel) in self.submenus.panels.iter().enumerate() {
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
            let width = ui_scale.ui_text(276.).min(max_width);
            let room = (limits.right() - row.right()).max(row.left() - limits.left());
            let overlaps = room < width + inset * 2. + request.gap;
            let label = panel.label;
            let back = overlaps.then(|| {
                components::ContextMenuEntry::new("context_submenu_back", label)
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
                    .on_scroll_wheel(cx.listener(move |this, _: &ScrollWheelEvent, _, cx| {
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
