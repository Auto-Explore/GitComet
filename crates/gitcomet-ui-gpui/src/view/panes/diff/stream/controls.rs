use super::{DiffStreamView, StreamSection};
use crate::kit::interaction::{ControlActivation, ControlInteractionExt as _};
use crate::ui_scale::UiScale;
use crate::view::panes::diff::services::DiffCommand;
use crate::view::text_width::single_line_text_width;
use crate::view::{
    DiffContentMode, DiffViewMode, GitCometTooltipExt, RenderedPreviewKind, RenderedPreviewMode,
    RenderedPreviewModes, components, preview_path_rendered_kind,
    should_bypass_text_file_preview_for_path, svg_icon, with_alpha,
};
use gitcomet_core::domain::FileStatusKind;
use gitcomet_extension_api::{
    DiffHeaderButton, DiffHeaderButtonStyle, DiffHeaderItem, HostedAction, HostedMenuItem,
};
use gitcomet_state::diff_session::DiffViewId;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, Pixels, Point, Rems, SharedString, Stateful, Window, div, px,
    rems,
};

const HEADING_TEXT_PX: f32 = 13.0;
const HEADING_GAP: Rems = rems(0.5);
const COMPACT_HEADING_GAP: Rems = rems(0.25);

/// Width a heading part needs before the heading turns to shorter forms:
/// `fixed` follows the UI scale and `text` the UI text size.
#[derive(Clone, Copy)]
struct Room {
    fixed: f32,
    text: f32,
}

impl Room {
    const NONE: Self = Self::new(0.0, 0.0);

    const fn new(fixed: f32, text: f32) -> Self {
        Self { fixed, text }
    }

    fn plus(self, other: Self) -> Self {
        Self::new(self.fixed + other.fixed, self.text + other.text)
    }

    fn times(self, count: usize) -> Self {
        Self::new(self.fixed * count as f32, self.text * count as f32)
    }
}

// The host's own heading, path with view controls and Stage, turns compact
// under 160 + 160 and folds its view toggles into the View menu under
// 156 + 48 a toggle and 120 + 74 a toggle + its button's label.
const PATH_ROOM: Room = Room::new(132.0, 64.0);
const STAGE_ROOM: Room = Room::new(24.0, 56.0);
const VIEW_MENU_ROOM: Room = Room::new(4.0, 40.0);
const VIEW_TOGGLE_ROOM: Room = Room::new(48.0, 74.0);
const BLAME_ROOM: Room = Room::new(0.0, 48.0);
const LOAD_IMAGES_ROOM: Room = Room::new(0.0, 104.0);

#[derive(Clone, Copy)]
pub(super) struct HeadingLayout {
    pub(super) scale: UiScale,
    /// The stream's width, zero until it is measured.
    width: Pixels,
    /// The owner's buttons with their labels, each with the gap before it.
    buttons: Pixels,
    view_controls: bool,
    stage_toggle: bool,
}

impl HeadingLayout {
    /// A listed host control takes its room whether or not this file draws it.
    pub(super) fn new(
        scale: UiScale,
        width: Pixels,
        items: &[DiffHeaderItem],
        window: &Window,
        cx: &mut App,
    ) -> Self {
        let mut layout = Self {
            scale,
            width,
            buttons: px(0.0),
            view_controls: false,
            stage_toggle: false,
        };
        for item in items {
            match item {
                DiffHeaderItem::Button(button) => {
                    layout.buttons += HEADING_GAP.to_pixels(window.rem_size())
                        + heading_action_room(button, scale, window, cx);
                }
                DiffHeaderItem::ViewControls => layout.view_controls = true,
                DiffHeaderItem::StageToggle => layout.stage_toggle = true,
            }
        }
        layout
    }

    fn fits(self, room: Room) -> bool {
        self.width <= px(0.0)
            || self.width
                >= self.buttons + self.scale.px(room.fixed) + self.scale.ui_text(room.text)
    }

    fn path_and_stage(self) -> Room {
        PATH_ROOM.plus(STAGE_ROOM.times(usize::from(self.stage_toggle)))
    }

    pub(super) fn compact(self) -> bool {
        let view_menu = VIEW_MENU_ROOM.times(usize::from(self.view_controls));
        !self.fits(self.path_and_stage().plus(view_menu))
    }

    fn fits_view_toggles(self, toggles: Room) -> bool {
        !self.compact() && self.fits(self.path_and_stage().plus(toggles))
    }

    pub(super) fn gap(self) -> Rems {
        if self.compact() {
            COMPACT_HEADING_GAP
        } else {
            HEADING_GAP
        }
    }
}

pub(super) fn heading_button(button: Stateful<Div>, scale: UiScale) -> Stateful<Div> {
    button
        .flex_none()
        .h(components::in_row_control_height(scale))
        .px_2()
        .py_0()
        .text_size(scale.ui_text(HEADING_TEXT_PX))
}

fn heading_action_room(
    button: &DiffHeaderButton,
    scale: UiScale,
    window: &Window,
    cx: &mut App,
) -> Pixels {
    let icon = components::in_row_control_height(scale) + components::icon_pad_x(scale) * 2.0;
    let Some(label) = &button.label else {
        return icon;
    };
    icon + single_line_text_width(
        label.clone(),
        crate::font_preferences::current_ui_font(cx),
        scale.ui_text(HEADING_TEXT_PX),
        window,
    )
}

/// How a style draws through the kit's button.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ActionLook {
    button: components::ButtonStyle,
    selected: bool,
    icon: gpui::Rgba,
}

impl ActionLook {
    fn of(style: DiffHeaderButtonStyle, theme: crate::theme::AppTheme) -> Self {
        let crate::theme::Colors {
            foreground,
            accent,
            status,
            ..
        } = theme.colors;
        let plain = Self {
            button: components::ButtonStyle::Subtle,
            selected: false,
            icon: foreground.secondary,
        };
        match style {
            DiffHeaderButtonStyle::Plain => plain,
            DiffHeaderButtonStyle::Accent => Self {
                button: components::ButtonStyle::Filled,
                icon: accent.foreground,
                ..plain
            },
            DiffHeaderButtonStyle::Selected => Self {
                selected: true,
                icon: foreground.primary,
                ..plain
            },
            DiffHeaderButtonStyle::Danger => Self {
                button: components::ButtonStyle::Danger,
                icon: status.danger.foreground,
                ..plain
            },
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct SectionDisplay {
    pub(super) layout: Option<DiffViewMode>,
    pub(super) content: Option<DiffContentMode>,
    pub(super) preview: RenderedPreviewModes,
    pub(super) annotate: Option<bool>,
    pub(super) annotation_width: Option<f32>,
    kind: Option<RenderedPreviewKind>,
    pub(super) picture: bool,
}

impl SectionDisplay {
    pub(super) fn for_path(path: &std::path::Path) -> Self {
        Self {
            kind: preview_path_rendered_kind(path),
            picture: should_bypass_text_file_preview_for_path(path),
            ..Self::default()
        }
    }

    pub(super) fn shows_blame(self) -> bool {
        self.annotate.unwrap_or(false)
    }

    pub(super) fn uses_media_viewport(self) -> bool {
        match self.kind {
            Some(kind @ (RenderedPreviewKind::Svg | RenderedPreviewKind::Diagram)) => {
                self.preview.get(kind) == RenderedPreviewMode::Rendered
            }
            _ => self.picture,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Content(DiffContentMode),
    Layout(DiffViewMode),
    Preview(RenderedPreviewKind, RenderedPreviewMode),
    Blame,
    LoadImages,
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Self::Content(mode) => mode.label(),
            Self::Layout(mode) => mode.settings_label(),
            Self::Preview(kind, RenderedPreviewMode::Rendered) => kind.rendered_label(),
            Self::Preview(kind, RenderedPreviewMode::Source) => kind.source_label(),
            Self::Blame => "Blame",
            Self::LoadImages => "Load all images",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Content(DiffContentMode::Collapsed) => "collapsed",
            Self::Content(DiffContentMode::Full) => "full",
            Self::Layout(mode) => mode.key(),
            Self::Preview(_, RenderedPreviewMode::Rendered) => "preview",
            Self::Preview(_, RenderedPreviewMode::Source) => "source",
            Self::Blame => "blame",
            Self::LoadImages => "load_images",
        }
    }

    fn segment(self, id: &str, ix: usize, selected: bool) -> components::Segment {
        let segment = components::Segment::new(format!("{id}_{}_{ix}", self.key()), self.label())
            .selected(selected);
        match self {
            Self::Layout(DiffViewMode::Inline) => segment.icon("icons/diff_inline.svg").tooltip(
                "Inline diff view",
                vec![components::alt_shortcut("I").into()],
            ),
            Self::Layout(DiffViewMode::Split) => segment.icon("icons/diff_split.svg").tooltip(
                "Split diff view",
                vec![components::alt_shortcut("S").into()],
            ),
            Self::Content(DiffContentMode::Full) => segment.tooltip("Show the full file", vec![]),
            Self::Content(DiffContentMode::Collapsed) => {
                segment.tooltip("Collapse unchanged lines", vec![])
            }
            Self::Preview(_, RenderedPreviewMode::Rendered) => {
                segment.tooltip("Show rendered preview", vec![])
            }
            Self::Preview(_, RenderedPreviewMode::Source) => {
                segment.tooltip("Show source text", vec![])
            }
            _ => segment,
        }
    }
}

struct FileTools {
    groups: Vec<([Action; 2], Action)>,
    button: Option<Action>,
}

impl StreamSection {
    pub(super) fn one_sided(&self) -> bool {
        !self.entry.is_submodule
            && self.entry.target.old_file_path().is_none()
            && matches!(
                self.entry.kind,
                FileStatusKind::Untracked | FileStatusKind::Added | FileStatusKind::Deleted
            )
    }

    fn file_tools(&self, cx: &App) -> Option<FileTools> {
        let pane = self.renderer()?.read(cx);
        let pair = !self.one_sided() && !pane.one_sided_layout() && !pane.is_file_preview_active();
        let media = self.display.uses_media_viewport();
        let mut groups = Vec::new();
        if pair && !media {
            groups.push((
                [
                    Action::Content(DiffContentMode::Full),
                    Action::Content(DiffContentMode::Collapsed),
                ],
                Action::Content(pane.diff_content_mode),
            ));
        }
        let mut markdown = false;
        if let Some(kind) = self.display.kind {
            let mode = if kind == RenderedPreviewKind::Markdown
                && pair
                && pane.diff_content_mode == DiffContentMode::Collapsed
            {
                RenderedPreviewMode::Source
            } else {
                pane.rendered_preview_modes.get(kind)
            };
            markdown =
                kind == RenderedPreviewKind::Markdown && mode == RenderedPreviewMode::Rendered;
            groups.push((
                [
                    Action::Preview(kind, RenderedPreviewMode::Rendered),
                    Action::Preview(kind, RenderedPreviewMode::Source),
                ],
                Action::Preview(kind, mode),
            ));
        }
        if pair && !media {
            groups.push((
                [
                    Action::Layout(DiffViewMode::Inline),
                    Action::Layout(DiffViewMode::Split),
                ],
                Action::Layout(pane.diff_view),
            ));
        }
        let button = if markdown && pane.has_blocked_remote_markdown_images() {
            Some(Action::LoadImages)
        } else if !media && !markdown && pane.store.policy.allow_annotate {
            Some(Action::Blame)
        } else {
            None
        };
        (!groups.is_empty() || button.is_some()).then_some(FileTools { groups, button })
    }
}

impl DiffStreamView {
    pub(in crate::view) fn reset_layout_overrides(
        &mut self,
        next: DiffViewMode,
        cx: &mut Context<Self>,
    ) {
        self.reset_overrides(
            |display| display.layout.take().is_some_and(|mode| mode != next),
            cx,
        );
    }

    pub(in crate::view) fn reset_content_overrides(
        &mut self,
        next: DiffContentMode,
        cx: &mut Context<Self>,
    ) {
        self.reset_overrides(
            |display| display.content.take().is_some_and(|mode| mode != next),
            cx,
        );
    }

    fn reset_overrides(
        &mut self,
        clear: impl Fn(&mut SectionDisplay) -> bool,
        cx: &mut Context<Self>,
    ) {
        for section in &mut self.sections {
            if !clear(&mut section.display) {
                continue;
            }
            section.forget_measurement();
            self.dimensions = None;
            if let Some(search) = &mut self.search {
                search.forget(&section.entry.key);
            }
            if let Some(renderer) = section.renderer() {
                renderer.update(cx, |pane, _| pane.stream_search_clear());
            }
        }
        cx.notify();
    }

    pub(in crate::view) fn file_shortcut(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(view) = self
            .sections
            .get(self.viewed_section())
            .and_then(StreamSection::view)
        else {
            return false;
        };
        let action = match key {
            "i" => Action::Layout(DiffViewMode::Inline),
            "s" => Action::Layout(DiffViewMode::Split),
            "b" => Action::Blame,
            _ => return false,
        };
        self.choose(view, action, cx)
    }

    fn choose(&mut self, view: DiffViewId, action: Action, cx: &mut Context<Self>) -> bool {
        let Some(ix) = self
            .sections
            .iter()
            .position(|section| section.view() == Some(view))
        else {
            return false;
        };
        let section = &self.sections[ix];
        let Some(tools) = section.file_tools(cx) else {
            return false;
        };
        if self.placeholder(section).is_some()
            || !(tools.button == Some(action)
                || tools
                    .groups
                    .iter()
                    .any(|(group, _)| group.contains(&action)))
        {
            return false;
        }
        let preferences = self.preferences(cx);
        let section = &mut self.sections[ix];
        let Some(renderer) = section.renderer().cloned() else {
            return false;
        };
        let mut changed = !tools.groups.iter().any(|(_, selected)| *selected == action);
        match action {
            Action::Content(mode) => section.display.content = Some(mode),
            Action::Layout(mode) => section.display.layout = Some(mode),
            Action::Preview(kind, mode) => {
                changed |= renderer.read(cx).rendered_preview_modes.get(kind) != mode;
                if kind == RenderedPreviewKind::Markdown && mode == RenderedPreviewMode::Rendered {
                    section.display.content = Some(DiffContentMode::Full);
                }
                section.display.preview.set(kind, mode);
            }
            Action::Blame => {
                if renderer.read(cx).displays_converted_payload() {
                    return false;
                }
                section.display.annotate = Some(!section.display.shows_blame());
            }
            Action::LoadImages => {
                renderer.update(cx, |pane, cx| pane.approve_all_remote_markdown_images(cx));
                return true;
            }
        }
        self.active = Some(section.entry.key.clone());
        self.selection = super::Selection::FollowViewport;
        self.focus_step = self.active.clone();
        if !changed {
            cx.notify();
            return true;
        }
        section.forget_measurement();
        self.dimensions = None;
        if let Some(search) = &mut self.search {
            search.forget(&section.entry.key);
        }
        renderer.update(cx, |pane, cx| {
            pane.stream_search_clear();
            if let Action::Preview(kind, mode) = action {
                pane.rendered_preview_modes.set(kind, mode);
                pane.clear_diff_selection_state();
            }
            Self::apply_display(pane, &preferences, section.display, cx);
            pane.ensure_file_diff_cache(cx);
            cx.notify();
        });
        cx.notify();
        true
    }

    pub(super) fn heading_icon(
        &self,
        id: String,
        icon: &'static str,
        scale: UiScale,
    ) -> Stateful<Div> {
        let id = SharedString::from(id);
        let icon_size = scale.px(HEADING_TEXT_PX);
        components::inline_icon_button(
            id.clone(),
            self.theme,
            components::in_row_control_height(scale),
            icon,
            icon_size,
            self.theme.colors.foreground.secondary,
            true,
        )
        .flex_none()
        .w(icon_size + components::icon_pad_x(scale) * 2.0)
        .debug_selector(move || id.to_string())
    }

    /// An owner's button: its icon with its label, or the icon alone in a
    /// compact heading, in the look of its style.
    pub(super) fn section_action(
        &self,
        button: DiffHeaderButton,
        id: &'static str,
        ix: usize,
        layout: HeadingLayout,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let scale = layout.scale;
        let name = format!("{id}_action_{ix}_{}", button.id);
        let label = button
            .label
            .filter(|_| !layout.compact())
            .unwrap_or_default();
        let icon_only = label.is_empty();
        let icon_size = scale.px(HEADING_TEXT_PX);
        let look = ActionLook::of(button.style, theme);
        let icon = svg_icon(button.icon, look.icon, icon_size);
        let disabled = button.disabled_reason.is_some();
        let control = components::Button::new(name, label)
            .start_slot(icon)
            .borderless()
            .style(look.button)
            .selected(look.selected)
            .tooltip(button.action.label().clone())
            .disabled_reason(button.disabled_reason)
            .render(theme, scale);
        let control = if icon_only {
            control
                .flex_none()
                .size(components::in_row_control_height(scale))
                .min_w(px(0.0))
                .w(icon_size + components::icon_pad_x(scale) * 2.0)
                .p_0()
        } else {
            heading_button(control, scale)
        };
        control.on_activate(disabled, ControlActivation::Nested, move |_, _, cx| {
            button.action.invoke(cx)
        })
    }

    pub(super) fn section_path(
        &self,
        text: SharedString,
        ix: usize,
        id: &'static str,
        scale: UiScale,
        cx: &Context<Self>,
    ) -> Div {
        let theme = self.theme;
        let path = components::TruncatedText::path(text, theme.ui_text(HEADING_TEXT_PX))
            .id((id, ix))
            .path_colors(theme)
            .flex(components::TruncatedTextFlex::Shrink)
            .full_text_tooltip(self.environment.services.tooltip.clone())
            .render(cx);
        let path = div()
            .id(SharedString::from(format!("{id}_path_{ix}")))
            .debug_selector(move || format!("{id}_path_{ix}"))
            .min_w_0()
            .flex()
            .items_center()
            .cursor_pointer()
            .tab_index(0)
            .on_activate(
                false,
                ControlActivation::Nested,
                cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
                    this.open_file_menu(ix, e.position(), window, cx)
                }),
            )
            .child(path);
        let absolute = self.source.absolute_path(&self.sections[ix].entry);
        div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .items_center()
            .gap_1()
            .child(path)
            .when_some(absolute, |row, path| {
                row.child(
                    self.heading_icon(format!("{id}_copy_{ix}"), "icons/copy.svg", scale)
                        .tab_index(0)
                        .on_activate(false, ControlActivation::Nested, move |_, window, cx| {
                            crate::view::file_paths::copy_absolute_path(&path, window, cx)
                        })
                        .gitcomet_tooltip(theme, "Copy absolute path".into()),
                )
            })
    }

    pub(super) fn open_file_menu(
        &self,
        ix: usize,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(section) = self.sections.get(ix) else {
            return;
        };
        let items = self.left_out_of_the_heading(section, anchor, cx);
        self.source
            .open_file_menu(&section.entry, items, anchor, window, cx);
    }

    /// Menu entries for the host controls the section's heading leaves out:
    /// Stage or Unstage, then the view choices.
    fn left_out_of_the_heading(
        &self,
        section: &StreamSection,
        anchor: Point<Pixels>,
        cx: &Context<Self>,
    ) -> Vec<HostedMenuItem> {
        let heading = self.source.header_items(&section.entry.target, cx);
        let lists = |control: fn(&DiffHeaderItem) -> bool| heading.iter().any(control);
        let mut groups = Vec::new();
        if !lists(|item| matches!(item, DiffHeaderItem::StageToggle))
            && let Some(stage) = self.stage_action(&section.entry)
        {
            let toggle_at = stage.toggle.toggle_at;
            let run = HostedAction::new(stage.label, move |cx| toggle_at(anchor, cx));
            groups.push(vec![HostedMenuItem::action(run).with_icon(stage.icon)]);
        }
        if !lists(|item| matches!(item, DiffHeaderItem::ViewControls)) {
            groups.push(self.view_menu_items(section, cx));
        }
        groups.retain(|group| !group.is_empty());
        groups.join(&HostedMenuItem::Separator)
    }

    pub(super) fn section_controls(
        &self,
        ix: usize,
        id: &'static str,
        layout: HeadingLayout,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let section = &self.sections[ix];
        if self.placeholder(section).is_some() {
            return None;
        }
        let view = section.view()?;
        let tools = section.file_tools(cx)?;
        let theme = self.theme;
        let scale = layout.scale;
        let toggles = VIEW_TOGGLE_ROOM
            .times(tools.groups.len())
            .plus(match tools.button {
                Some(Action::LoadImages) => LOAD_IMAGES_ROOM,
                Some(_) => BLAME_ROOM,
                None => Room::NONE,
            });
        let mut controls = div()
            .id((id, view.0))
            .flex()
            .items_center()
            .flex_none()
            .gap_1();
        if !layout.fits_view_toggles(toggles) {
            let name = format!("{id}_view_{ix}");
            let menu = if layout.compact() {
                self.heading_icon(name, "icons/more_vertical.svg", scale)
            } else {
                let button = components::Button::new(name, "View")
                    .end_slot(svg_icon(
                        "icons/chevron_down.svg",
                        theme.colors.foreground.secondary,
                        scale.px(12.0),
                    ))
                    .borderless()
                    .render(theme, scale);
                heading_button(button, scale)
            }
            .on_activate(
                false,
                ControlActivation::Nested,
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    this.open_view_menu(view, event.position(), window, cx);
                }),
            )
            .gitcomet_tooltip(theme, "File view options".into());
            return Some(controls.child(menu).into_any_element());
        }
        for (pair, selected) in tools.groups {
            let toggle =
                components::SegmentedControl::new(format!("{id}_{}_toggle_{ix}", pair[0].key()))
                    .segment(pair[0].segment(id, ix, pair[0] == selected))
                    .segment(pair[1].segment(id, ix, pair[1] == selected))
                    .render(theme, scale, cx, move |this, index, _, cx| {
                        this.choose(view, pair[index], cx);
                    });
            controls = controls.child(toggle.h(components::in_row_control_height(scale)));
        }
        if let Some(action) = tools.button {
            let name = format!("{id}_{}_{ix}", action.key());
            let button = if action == Action::Blame {
                let bg = with_alpha(
                    theme.colors.accent.foreground,
                    if theme.is_dark { 0.26 } else { 0.20 },
                );
                section.renderer()?.read(cx).blame_button(name, theme, bg)
            } else {
                components::Button::new(name, action.label())
                    .borderless()
                    .tooltip("Load all remote images in this file")
            };
            let button = button.on_click(theme, cx, move |this, _, _, cx| {
                this.choose(view, action, cx);
            });
            controls = controls.child(heading_button(button, scale));
        }
        Some(controls.into_any_element())
    }

    fn open_view_menu(
        &self,
        view: DiffViewId,
        anchor: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(section) = self
            .sections
            .iter()
            .find(|section| section.view() == Some(view))
        else {
            return;
        };
        let items = self.view_menu_items(section, cx);
        if items.is_empty() {
            return;
        }
        self.environment.services.commands.defer(
            DiffCommand::OpenHostedMenu {
                id: crate::view::extension_host::next_dialog_id(),
                items,
                anchor,
                window: window.window_handle(),
            },
            cx,
        );
    }

    /// The section's view choices as menu entries, for the View menu and for
    /// the file's menu under a heading that leaves the view controls out.
    fn view_menu_items(&self, section: &StreamSection, cx: &Context<Self>) -> Vec<HostedMenuItem> {
        if self.placeholder(section).is_some() {
            return Vec::new();
        }
        let (Some(view), Some(tools)) = (section.view(), section.file_tools(cx)) else {
            return Vec::new();
        };
        let make_item = |action: Action, selected: bool| {
            let stream = cx.entity().downgrade();
            let item = HostedMenuItem::action(HostedAction::new(action.label(), move |cx| {
                let _ = stream.update(cx, |stream, cx| stream.choose(view, action, cx));
            }));
            if selected {
                item.with_icon("icons/check.svg")
            } else {
                item
            }
        };
        let mut items = Vec::new();
        for (pair, selected) in tools.groups {
            if !items.is_empty() {
                items.push(HostedMenuItem::Separator);
            }
            items.extend(pair.map(|action| make_item(action, selected == action)));
        }
        if let Some(action) = tools.button {
            if !items.is_empty() {
                items.push(HostedMenuItem::Separator);
            }
            let disabled = action == Action::Blame
                && section
                    .renderer()
                    .is_some_and(|r| r.read(cx).displays_converted_payload());
            let item = make_item(
                action,
                section.display.shows_blame() && action == Action::Blame,
            );
            items.push(if disabled {
                item.disabled(true)
                    .with_tooltip(crate::view::DiffRenderer::CONVERTED_BLAME_REASON)
            } else {
                item
            });
        }
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ICON_ROOM: f32 = 30.0;
    const LABELLED_ROOM: f32 = 130.0;

    fn heading(width: f32, buttons: f32) -> HeadingLayout {
        HeadingLayout {
            scale: UiScale::from_percent(100),
            width: px(width),
            buttons: px(buttons),
            view_controls: true,
            stage_toggle: true,
        }
    }

    #[test]
    fn the_host_heading_turns_compact_under_320_and_folds_its_toggles_by_their_room() {
        assert!(heading(319.0, 0.0).compact());
        assert!(!heading(320.0, 0.0).compact());
        let two_toggles_and_blame = VIEW_TOGGLE_ROOM.times(2).plus(BLAME_ROOM);
        assert!(!heading(567.0, 0.0).fits_view_toggles(two_toggles_and_blame));
        assert!(heading(568.0, 0.0).fits_view_toggles(two_toggles_and_blame));
        let one_toggle_and_images = VIEW_TOGGLE_ROOM.plus(LOAD_IMAGES_ROOM);
        assert!(!heading(501.0, 0.0).fits_view_toggles(one_toggle_and_images));
        assert!(heading(502.0, 0.0).fits_view_toggles(one_toggle_and_images));
    }

    #[test]
    fn a_heading_without_the_host_controls_keeps_its_labels_in_less_room() {
        let with_host_controls = heading(400.0, LABELLED_ROOM);
        let buttons_alone = HeadingLayout {
            view_controls: false,
            stage_toggle: false,
            ..with_host_controls
        };
        assert!(with_host_controls.compact());
        assert!(!buttons_alone.compact());
        assert!(
            HeadingLayout {
                width: px(325.0),
                ..buttons_alone
            }
            .compact()
        );
    }

    #[test]
    fn each_button_style_has_a_look_of_its_own() {
        let looks = [
            DiffHeaderButtonStyle::Plain,
            DiffHeaderButtonStyle::Accent,
            DiffHeaderButtonStyle::Selected,
            DiffHeaderButtonStyle::Danger,
        ]
        .map(|style| ActionLook::of(style, crate::theme::AppTheme::gitcomet_dark()));
        for (ix, look) in looks.iter().enumerate() {
            assert!(!looks[..ix].contains(look), "{look:?} is drawn twice");
        }
    }

    #[test]
    fn a_labelled_action_makes_its_heading_compact_at_a_width_an_icon_still_fits() {
        assert!(!heading(400.0, ICON_ROOM).compact());
        assert!(heading(400.0, LABELLED_ROOM).compact());
        assert!(!heading(500.0, LABELLED_ROOM).compact());
    }

    #[test]
    fn a_stream_narrower_than_its_action_is_compact_and_an_unmeasured_one_is_not() {
        assert!(heading(100.0, LABELLED_ROOM).compact());
        assert!(!heading(0.0, LABELLED_ROOM).compact());
    }
}
