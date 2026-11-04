//! Branch sidebar row assembly: sections, branches, remotes, stashes,
//! worktrees and submodules.

use super::*;
use crate::view::lane_colors::{LaneSelection, LaneTone, lane_rgba};
use crate::view::sidebar_details::DetailsToggle;
use gitcomet_state::history_filter::HistoryFilterMsg;

mod all_hidden_card;
mod annex;
mod branch;
mod details;
mod extension;
mod headers;
mod items;
mod stash;
mod submodule;

/// The "⋮" button that opens a menu, for a section header and for an item
/// row: one glyph and one open state. Callers add [`MORE_ACTIONS_TOOLTIP`].
pub(in crate::view) fn more_actions_button(
    id: impl Into<SharedString>,
    theme: AppTheme,
    ui_scale_percent: u32,
    open: bool,
) -> components::Button {
    let glyph = if open {
        theme.colors.sidebar.foreground
    } else {
        theme.colors.sidebar.secondary
    };
    components::Button::new(id, "")
        .borderless()
        .open(open)
        .selected_bg(with_alpha(
            theme.colors.sidebar.accent,
            if theme.is_dark { 0.34 } else { 0.24 },
        ))
        .start_slot(crate::view::icons::svg_icon(
            "icons/more_vertical.svg",
            glyph,
            ui_scale::scaler(ui_scale_percent)(MORE_ACTIONS_GLYPH_PX),
        ))
}

fn sidebar_menu_click(
    request: PopoverRequest,
    extension_key: Option<gitcomet_extension_api::BuiltinRowKey>,
    cx: &gpui::Context<SidebarPaneView>,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |this, e: &MouseDownEvent, window, cx| {
        cx.stop_propagation();
        let mut menu = request.clone();
        if let Some(key) = &extension_key {
            menu = menu.with_extension_items(this.extension_row_menu(key.clone(), cx));
        }
        this.open_popover_at(menu, e.position, window, cx);
    })
}

const STASH_ICON_PATH: &str = crate::view::icons::STASH_ICON_PATH;

const BRANCH_TREE_BASE_PAD_PX: f32 = 4.0;
const SECTION_INSET_PX: f32 = 17.0;
const BRANCH_TREE_DEPTH_STEP_PX: f32 = 12.0;
const BRANCH_TREE_ICON_SLOT_PX: f32 = 16.0;
const BRANCH_TREE_ICON_PX: f32 = 14.0;
const BRANCH_TREE_GAP_PX: f32 = 4.0;
/// Extra indent every row takes while the history is focused, making room for
/// the eye column on the left. Reserved on every row, not just branch rows, so
/// the sections keep lining up with each other.
const BRANCH_TREE_FOCUS_GUTTER_PX: f32 = 16.0;
/// Where the eye's slot starts inside that gutter.
const BRANCH_TREE_FOCUS_EYE_LEFT_PX: f32 = 4.0;
/// Widest a branch row's worktree pill may grow before its label starts
/// truncating. Wide enough for the folder names worktrees usually carry,
/// narrow enough that the pill always fits the pane — which is what
/// keeps every row's badge on one right edge.
const BRANCH_WORKTREE_BADGE_MAX_W_PX: f32 = 140.0;
/// The least a branch row keeps for its name before its worktree badge folds
/// to its icon: about ten letters, enough to tell sibling branches apart.
const BRANCH_NAME_FLOOR_PX: f32 = 80.0;
/// A worktree badge folded to its icon: the icon, its padding and its border.
const BRANCH_WORKTREE_ICON_BADGE_W_PX: f32 = 23.0;
/// Gap between an item's trailing badge and the row's right edge.
/// The expanded sidebar adds its content inset here so full-width
/// backgrounds still leave room for the overlay scrollbar.
const BRANCH_ROW_TRAILING_PAD_PX: f32 = 6.0;
/// Between the parts of a one-line row: its name group, its counts and its time.
const ROW_PART_GAP_PX: f32 = 8.0;
/// The least a note that gives way is drawn at: its mark, about four
/// characters and an ellipsis. Narrower, it is left out whole.
const ROW_NOTE_MIN_W_PX: f32 = 48.0;
/// Between a name and a "·" note after it.
const ROW_NOTE_GAP_PX: f32 = 6.0;
/// The least a name keeps before the status after it gives way: three letters
/// at each end and the ellipsis between them.
const ROW_NAME_FLOOR_PX: f32 = 60.0;
/// The least a name keeps beside a state that never gives way: a letter or
/// two and the ellipsis.
const ROW_NAME_KEPT_PX: f32 = 30.0;
const MORE_ACTIONS_GLYPH_PX: f32 = 15.0;

/// Whether `name` is surely wider than `floor` px: no letter is under 3px
/// wide. Spares laying out a copy to measure it.
fn name_past_floor(name: &str, floor: f32) -> bool {
    name.len() as f32 * 3.0 > floor
}
const OPEN_ENTRY_HOVER_OPACITY: f32 = 0.78;
pub(in crate::view) const MORE_ACTIONS_TOOLTIP: &str = "More actions";

/// What every row of one `render_sidebar_rows` call shares, built once per
/// call. Its methods are the shared row pieces (icons, slots, indents).
pub(in crate::view) struct SidebarRowContext {
    repo_id: RepoId,
    /// The list's surface, before a row's pinned override.
    surface: SidebarRowSurface,
    pub(in crate::view) theme: AppTheme,
    pub(in crate::view) ui_scale_percent: u32,
    scale: ui_scale::UiScale,
    is_collapsed_popover: bool,
    keyboard_focus: Option<usize>,
    filter_query: std::rc::Rc<crate::view::sidebar_search::SidebarSearch>,
    pin_count: usize,
    row_keys: std::rc::Rc<[SharedString]>,
    worktree_badges: crate::view::sidebar_presentation::WorktreeBadgeIndex,
    sync_column_width: Option<Pixels>,
    repo_workdir: Option<std::path::PathBuf>,
    worktree_badge_palette: WorktreeBadgePalette,
    lane_colors: Arc<crate::view::lane_colors::BranchLaneColors>,
    /// The lane the log highlights; other lanes' badges fade beside it.
    lane_selection: LaneSelection,
    icon_primary: gpui::Rgba,
    icon_muted: gpui::Rgba,
    selected_branch_commit_id: Option<CommitId>,
    selected_commit: Option<CommitId>,
    selected_graph_commit: Option<CommitId>,
    /// The worktree selected in history and its checked-out branch.
    selected_worktree: Option<std::path::PathBuf>,
    selected_worktree_branch: Option<SharedString>,
    history_focus: gitcomet_core::domain::HistoryFocusSet,
    /// Whether rows carry the eye column: while the history is focused, and
    /// never in the collapsed rail's popover, which has no room for it.
    focus_eyes: bool,
    content_inset: f32,
    /// One clock read per frame, for the rows' relative times.
    pub(in crate::view) now: std::time::SystemTime,
    timezone: date_time::Timezone,
    /// Extensions' changes to built-in rows, looked up for visible rows only.
    overrides: Option<std::rc::Rc<gitcomet_extension_api::SidebarOverrides>>,
    /// The row whose context menu is open, which draws as open.
    active_menu: Option<SharedString>,
    /// The list's rows, to tell which items have their details open.
    rows: std::rc::Rc<Vec<BranchSidebarRow>>,
    /// How details write a full date.
    date_time_format: date_time::DateTimeFormat,
    show_timezone: bool,
}

/// `tooltip`, with an extension's text for the row as a muted last line.
pub(super) fn with_extension_tooltip_line(
    tooltip: gitcomet_ui_kit::tooltip::RichTooltip,
    extension: Option<&SharedString>,
) -> gitcomet_ui_kit::tooltip::RichTooltip {
    match extension {
        Some(text) => tooltip
            .line()
            .text(text.clone(), gitcomet_ui_kit::tooltip::TooltipTone::Muted),
        None => tooltip,
    }
}

/// What a row's eye shows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FocusEyeState {
    /// The ref is focused, or every member of the group is.
    Focused,
    /// Some members of the group are focused, some are not.
    Partly,
    Unfocused,
}

/// A section header's fold state, section key and item count.
#[derive(Clone)]
struct SectionFold {
    collapsed: bool,
    collapse_key: SharedString,
    count: Option<usize>,
}

impl SectionFold {
    fn new(collapsed: bool, collapse_key: SharedString, count: Option<usize>) -> Self {
        Self {
            collapsed,
            collapse_key,
            count,
        }
    }
}

/// One row's list index and resolved background.
#[derive(Clone, Copy)]
struct SidebarRowSlot {
    ix: usize,
    stuck: bool,
    row_style: components::InteractiveRowStyle,
    row_surface: gpui::Rgba,
}

impl SidebarRowContext {
    fn new(
        this: &mut SidebarPaneView,
        repo_id: RepoId,
        surface: SidebarRowSurface,
        presentation: SidebarPresentation,
        keyboard_focus: Option<usize>,
        cx: &mut App,
    ) -> Self {
        let is_collapsed_popover = surface == SidebarRowSurface::Rail;
        let (theme, ui_scale_percent) = (AppTheme::current(cx), ui_scale::current(cx).percent);
        let history_focus = this
            .active_repo()
            .map(|repo| repo.history_state.history_focus.clone())
            .unwrap_or_default();
        let (selected_worktree, selected_graph_commit) = this.selected_worktree_and_tip();
        let selected_worktree_branch = selected_worktree.as_deref().and_then(|path| {
            let tree = this.listed_worktree(path)?;
            let branch = tree.branch.as_deref().map(SharedString::new);
            WorktreeHead::of(
                branch.as_ref(),
                tree.detached,
                this.open_repo_for_workdir(path),
            )
            .branch()
            .cloned()
        });
        let lane_selection = this.selected_lanes.read(cx).for_repo(repo_id);
        Self {
            rows: std::rc::Rc::clone(&presentation.rows),
            date_time_format: this.date_time_format,
            show_timezone: this.show_timezone,
            repo_id,
            surface,
            theme,
            ui_scale_percent,
            scale: ui_scale_percent.into(),
            is_collapsed_popover,
            keyboard_focus,
            filter_query: presentation.search,
            pin_count: presentation.pins.len(),
            row_keys: presentation.row_keys,
            worktree_badges: presentation.worktree_badges,
            sync_column_width: if is_collapsed_popover {
                None
            } else {
                presentation
                    .sync_column
                    .width_for(this.sidebar_width(cx), ui_scale_percent)
            },
            repo_workdir: this.active_repo().map(|r| r.spec.workdir.clone()),
            worktree_badge_palette: worktree_badge_palette(theme),
            lane_colors: this.branch_lane_colors(&lane_selection),
            lane_selection,
            icon_primary: theme.colors.sidebar.secondary,
            icon_muted: theme.colors.sidebar.icon,
            selected_branch_commit_id: this.sidebar_selected_tip(),
            selected_commit: this
                .active_repo()
                .and_then(|repo| repo.history_state.selected_commit.clone()),
            selected_graph_commit,
            selected_worktree,
            selected_worktree_branch,
            focus_eyes: !history_focus.is_empty() && !is_collapsed_popover,
            history_focus,
            content_inset: if is_collapsed_popover {
                0.0
            } else {
                components::ROW_HIGHLIGHT_INSET_PX
            },
            now: std::time::SystemTime::now(),
            timezone: this.timezone,
            overrides: this.sidebar_overrides(),
            active_menu: this.active_context_menu_invoker.clone(),
        }
    }

    fn px(&self, value: f32) -> Pixels {
        self.scale.px(value)
    }

    pub(in crate::view) fn row_height(&self) -> Pixels {
        sidebar_list_row_height(self.theme, self.ui_scale_percent)
    }

    pub(in crate::view) fn trailing_pad(&self) -> Pixels {
        self.px(self.content_inset + BRANCH_ROW_TRAILING_PAD_PX)
    }

    pub(in crate::view) fn indent_px(&self, depth: usize) -> Pixels {
        let inset = if self.is_collapsed_popover {
            BRANCH_TREE_BASE_PAD_PX
        } else {
            SECTION_INSET_PX
        };
        let gutter = if self.focus_eyes {
            BRANCH_TREE_FOCUS_GUTTER_PX
        } else {
            0.0
        };
        self.px(inset + gutter + depth as f32 * BRANCH_TREE_DEPTH_STEP_PX)
    }

    pub(in crate::view) fn leading_pad(&self) -> Pixels {
        self.indent_px(0)
    }

    pub(in crate::view) fn label_indent_px(&self) -> Pixels {
        self.leading_pad() + self.px(BRANCH_TREE_ICON_SLOT_PX) + self.part_gap()
    }

    /// The eye toggle for one row, pinned to the left of the focus gutter so
    /// every eye lands in one column whatever the row's depth. `None` while the
    /// history is not focused. The caller gives it an id and its click.
    ///
    /// Open and in the accent colour when focused, open but dim when only part
    /// of a group is, crossed out otherwise.
    fn focus_eye_slot(&self, state: FocusEyeState) -> Option<gpui::Div> {
        if !self.focus_eyes {
            return None;
        }
        let (path, color) = match state {
            FocusEyeState::Focused => ("icons/eye.svg", self.theme.colors.sidebar.accent),
            FocusEyeState::Partly => ("icons/eye.svg", self.theme.colors.sidebar.secondary),
            FocusEyeState::Unfocused => ("icons/eye_off.svg", self.icon_muted),
        };
        Some(
            div()
                .absolute()
                .top_0()
                .left(self.px(self.content_inset + BRANCH_TREE_FOCUS_EYE_LEFT_PX))
                .w(self.px(BRANCH_TREE_ICON_SLOT_PX))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(self.svg_icon(path, color, 12.0)),
        )
    }

    /// The eye for a row that names one ref: toggles `target` in the focus.
    /// `target` is only built when the eye is shown, not for every painted row.
    fn ref_focus_eye(
        &self,
        ix: usize,
        in_history_focus: bool,
        target: impl FnOnce() -> gitcomet_core::domain::HistoryFocus,
        cx: &mut gpui::Context<SidebarPaneView>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let repo_id = self.repo_id;
        let state = if in_history_focus {
            FocusEyeState::Focused
        } else {
            FocusEyeState::Unfocused
        };
        self.focus_eye_slot(state).map(|eye| {
            let target = target();
            eye.id(("sidebar_focus_eye", ix))
                .debug_selector(move || format!("sidebar_focus_eye_{ix}"))
                .gitcomet_tooltip(
                    self.theme,
                    if in_history_focus {
                        "Stop focus"
                    } else {
                        "Focus"
                    }
                    .into(),
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Nested,
                    cx.listener(move |this, _, _, _| {
                        this.store.dispatch(HistoryFilterMsg::ToggleFocus {
                            repo_id,
                            target: target.clone(),
                        });
                    }),
                )
        })
    }

    fn svg_icon(
        &self,
        path: impl Into<SharedString>,
        color: gpui::Rgba,
        size_px: f32,
    ) -> gpui::Svg {
        crate::view::icons::svg_icon(path, color, self.px(size_px))
    }

    fn svg_spinner(
        &self,
        id: (&'static str, u64),
        color: gpui::Rgba,
        size_px: f32,
    ) -> impl IntoElement + use<> {
        crate::view::icons::svg_spinner(id, color, self.px(size_px))
    }

    fn svg_collapse(&self, collapsed: bool, color: gpui::Rgba) -> gpui::Svg {
        self.svg_icon(
            crate::view::file_icons::chevron_icon(!collapsed),
            color,
            BRANCH_TREE_ICON_PX,
        )
    }

    fn section_toggle_slot(&self, ix: usize, collapsed: bool) -> gpui::Div {
        div()
            .flex_none()
            .size(self.px(15.0))
            .child(self.svg_icon(
                crate::view::file_icons::chevron_icon(!collapsed),
                self.icon_muted,
                15.0,
            ))
            .debug_selector(move || format!("sidebar_header_toggle_{ix}"))
    }

    fn section_row(&self, ix: usize, id: SharedString) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .relative()
            .h(sidebar_section_height(self.theme, self.ui_scale_percent))
            .w_full()
            .pl(self.leading_pad())
            .pr(self.px(6.0))
            .flex()
            .items_center()
            .gap(self.gap())
            .group(self.section_row_group(ix))
    }

    /// The hover group of one section header.
    fn section_row_group(&self, ix: usize) -> SharedString {
        format!("sidebar_section_row_{}_{ix}", self.repo_id.0).into()
    }

    /// The "⋮" that ends a section header and opens the header's menu, shown
    /// while the pointer is on the header or the menu is open. Its slot is
    /// always there, so the title and the count stay where they are. A
    /// section without a menu has no button.
    fn section_actions(
        &self,
        this: &SidebarPaneView,
        ix: usize,
        section_key: &str,
        cx: &mut gpui::Context<SidebarPaneView>,
    ) -> AnyElement {
        let section = CollapsedSidebarSection::for_key(section_key);
        let Some((invoker, kind)) = this.section_header_menu(&section, self.repo_id) else {
            return div().into_any_element();
        };
        let open = self.active_menu.as_ref() == Some(&invoker);
        let menu = kind.invoked_by(invoker);
        more_actions_button(
            format!("sidebar_section_{ix}_actions"),
            self.theme,
            self.ui_scale_percent,
            open,
        )
        .square(components::in_row_control_height(
            ui_scale::UiScale::current(cx),
        ))
        .on_click(
            self.theme,
            cx,
            move |this: &mut SidebarPaneView, e, window, cx| {
                cx.stop_propagation();
                this.open_popover_at(menu.clone(), e.position(), window, cx);
            },
        )
        .when(!open, |button| {
            button
                .invisible()
                .group_hover_style(self.section_row_group(ix), |button| button.visible())
        })
        .gitcomet_tooltip(self.theme, MORE_ACTIONS_TOOLTIP.into())
        .into_any_element()
    }

    fn section_title(
        &self,
        ix: usize,
        title: impl Into<SharedString>,
        fold: &SectionFold,
    ) -> gpui::Div {
        self.section_label(ix, title, fold.count)
            .child(self.section_toggle_slot(ix, fold.collapsed))
    }

    fn section_label(
        &self,
        ix: usize,
        title: impl Into<SharedString>,
        count: Option<usize>,
    ) -> gpui::Div {
        let theme = self.theme;
        div()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .flex()
            .items_center()
            .gap(self.px(7.0))
            .child(
                div()
                    .min_w(px(0.0))
                    .debug_selector(move || format!("sidebar_section_title_{ix}"))
                    .text_size(theme.ui_text(13.35))
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.colors.sidebar.heading)
                    .group_hover_style(self.section_row_group(ix), |title| {
                        title.text_color(theme.colors.sidebar.foreground)
                    })
                    .child(title.into()),
            )
            .when_some(count, |title, count| {
                title.child(
                    div()
                        .flex_none()
                        .debug_selector(move || format!("sidebar_section_count_{ix}"))
                        .flex()
                        .items_center()
                        .justify_center()
                        .min_w(self.px(18.0))
                        .h(self.px(18.0))
                        .px(self.px(5.0))
                        .rounded(self.px(4.0))
                        .bg(theme.colors.sidebar.count_background)
                        .text_size(theme.ui_text(12.0))
                        .line_height(self.px(16.0))
                        .text_color(theme.colors.sidebar.count_foreground)
                        .font_weight(FontWeight::NORMAL)
                        .child(count.to_string()),
                )
            })
    }

    fn icon_slot(&self, icon: impl IntoElement) -> gpui::Div {
        div()
            .w(self.px(BRANCH_TREE_ICON_SLOT_PX))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(icon)
    }

    fn tree_icon_slot(
        &self,
        path: impl Into<SharedString>,
        color: gpui::Rgba,
        size_px: f32,
    ) -> gpui::Div {
        self.icon_slot(self.svg_icon(path, color, size_px))
    }

    /// The part of a one-line row that gives way first: it takes only the
    /// room the parts before it leave, and is not drawn once that is too
    /// little to read. Layout alone decides, so a row costs no measuring.
    /// `gap` is the line's own gap: the part brings it along as a spacer, so
    /// that, left out, it costs the line nothing.
    pub(in crate::view) fn gives_way(
        &self,
        part: gpui::Div,
        gap: Pixels,
    ) -> components::PaintedWhen {
        components::painted_when_at_least(
            self.px(ROW_NOTE_MIN_W_PX) + gap,
            div()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .ml(-gap)
                .flex()
                .items_center()
                .child(div().flex_none().w(gap))
                .child(part.flex_1().min_w(px(0.0)).overflow_hidden()),
        )
    }

    /// A line of a one-line row whose parts stay whole: a [`Self::lead_box`],
    /// then the parts the caller adds. In a pane too narrow for them all, the
    /// last parts wrap onto a second line the row never shows, and the lead
    /// gets their room. Lines nest, a line as the next one's lead, and the
    /// inner line's parts are then the first to go. Layout alone decides, so
    /// a row costs no measuring.
    pub(in crate::view) fn fitted_line(&self, gap: Pixels) -> gpui::Div {
        div()
            .flex()
            .flex_wrap()
            .content_start()
            .items_center()
            .overflow_hidden()
            .gap_x(gap)
            .gap_y(px(0.0))
    }

    /// The lead of a [`Self::fitted_line`]: it takes the room the line's
    /// parts leave, and never less than `floor`, which is laid out in it.
    /// `content` is laid over the box, so its own width asks for nothing.
    pub(in crate::view) fn lead_box(&self, floor: gpui::Div, content: gpui::Div) -> gpui::Div {
        div()
            .relative()
            .h_full()
            .flex_1()
            .flex()
            .child(floor)
            .child(content.absolute().inset_0())
    }

    /// The least room a row keeps for `name`: `floor`, or the name's own
    /// width when that is less, taken from a copy of the name that is laid
    /// out and never drawn.
    pub(in crate::view) fn name_floor(&self, name: &SharedString, floor: f32) -> gpui::Div {
        let strut = div().flex_none().h(px(0.0));
        if name_past_floor(name, floor) {
            return strut.w(self.px(floor));
        }
        strut
            .max_w(self.px(floor))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(self.theme.ui_text(13.5))
            .child(components::painted_when(|| false, name.clone()))
    }

    fn dot_note(&self, selector: String, parts: impl IntoIterator<Item = AnyElement>) -> gpui::Div {
        div()
            .debug_selector(|| selector.clone())
            .flex()
            .items_center()
            .gap(self.px(ROW_NOTE_GAP_PX))
            .text_size(self.theme.ui_text(12.5))
            .text_color(self.theme.colors.sidebar.muted)
            .child(
                div()
                    .debug_selector(|| format!("{selector}_dot"))
                    .flex_none()
                    .child("\u{b7}"),
            )
            .children(parts)
    }

    fn text_note(
        &self,
        selector: String,
        text: components::TruncatedText,
        cx: &gpui::Context<SidebarPaneView>,
    ) -> gpui::Div {
        let text = text.text_color(self.theme.colors.sidebar.muted).render(cx);
        self.dot_note(
            selector,
            [div()
                .min_w(px(0.0))
                .overflow_hidden()
                .child(text)
                .into_any_element()],
        )
    }

    fn branch_note(
        &self,
        selector: String,
        text_id: impl Into<gpui::ElementId>,
        branch: Option<SharedString>,
        cx: &gpui::Context<SidebarPaneView>,
    ) -> gpui::Div {
        let text = match branch {
            Some(branch) => components::TruncatedText::new(branch, self.theme.ui_text(12.5))
                .profile(REF_NAME_TRUNCATION),
            None => components::TruncatedText::new("detached", self.theme.ui_text(12.5)),
        }
        .id(text_id);
        self.text_note(selector, text, cx)
    }

    fn state_note(
        &self,
        selector: String,
        text: impl Into<SharedString>,
        color: gpui::Rgba,
    ) -> gpui::Div {
        self.dot_note(
            selector,
            [div()
                .flex_none()
                .whitespace_nowrap()
                .text_color(color)
                .child(text.into())
                .into_any_element()],
        )
        .flex_none()
    }

    fn name_state_notes(
        &self,
        name: impl IntoElement,
        state: Option<gpui::Div>,
        notes: Option<gpui::Div>,
    ) -> gpui::Div {
        let Some(state) = state else {
            return self.name_and_note(name, notes);
        };
        let gap = self.px(ROW_NOTE_GAP_PX);
        self.fitted_line(gap)
            .child(
                div()
                    .h_full()
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .child(name),
            )
            .child(state)
            .children(notes.map(|notes| self.gives_way(notes, gap)))
    }

    /// [`Self::name_state_notes`] for a state that explains a warning glyph:
    /// the notes go first, then the name `label` is cut down to
    /// [`ROW_NAME_KEPT_PX`]; the state never gives way. In the narrowest panes
    /// the row clips it.
    fn name_kept_state_notes(
        &self,
        label: &SharedString,
        name: impl IntoElement,
        state: gpui::Div,
        notes: Option<gpui::Div>,
    ) -> gpui::Div {
        let gap = self.px(ROW_NOTE_GAP_PX);
        let name_box = div()
            .h_full()
            .flex()
            .items_center()
            .overflow_hidden()
            .child(name);
        // A name under the floor is never cut.
        let name_box = if name_past_floor(label, ROW_NAME_KEPT_PX) {
            name_box.min_w(self.px(ROW_NAME_KEPT_PX))
        } else {
            name_box.flex_none()
        };
        self.fitted_line(gap)
            .child(
                div()
                    .h_full()
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .gap(gap)
                    .overflow_hidden()
                    .child(name_box)
                    .child(state),
            )
            .children(notes.map(|notes| self.gives_way(notes, gap)))
    }

    pub(in crate::view) fn part_gap(&self) -> Pixels {
        self.px(ROW_PART_GAP_PX)
    }

    pub(in crate::view) fn gap(&self) -> Pixels {
        self.px(BRANCH_TREE_GAP_PX)
    }

    pub(in crate::view) fn header_chevron_slot(&self, collapsed: bool) -> gpui::Div {
        self.icon_slot(self.svg_collapse(collapsed, self.icon_muted))
    }

    /// The invoker of the context menu open now, if any.
    pub(in crate::view) fn active_menu(&self) -> Option<&SharedString> {
        self.active_menu.as_ref()
    }

    fn branch_patch(
        &self,
        target: &BranchMenuTarget,
    ) -> Option<&gitcomet_extension_api::BranchRowPatch> {
        let overrides = self.overrides.as_deref()?;
        let key = crate::view::sidebar_presentation::branch_row_key(target);
        match overrides.branches.get(&key)? {
            gitcomet_extension_api::BranchRowOverride::Decorate(patch) => Some(patch),
            _ => None,
        }
    }

    /// An extension's spans as one status part of a row's line, at the size
    /// of the row's other status text; `None` when there are none.
    pub(in crate::view) fn trailing_spans(
        &self,
        spans: &[gitcomet_extension_api::SidebarSpan],
        selector: String,
    ) -> Option<gpui::Div> {
        self.trailing_spans_but(spans, None, selector)
    }

    /// [`Self::trailing_spans`] leaving out span `skip`, such as a time drawn
    /// elsewhere.
    pub(in crate::view) fn trailing_spans_but(
        &self,
        spans: &[gitcomet_extension_api::SidebarSpan],
        skip: Option<usize>,
        selector: String,
    ) -> Option<gpui::Div> {
        (spans.len() > usize::from(skip.is_some())).then(|| {
            let elements = self.spans(spans, skip, &selector);
            div()
                .debug_selector(move || selector.clone())
                .flex_none()
                .flex()
                .items_center()
                .gap(self.gap())
                .text_size(self.theme.ui_text(12.5))
                .text_color(self.theme.colors.sidebar.secondary)
                .children(elements)
        })
    }

    /// A row's tooltip with an extension's line after its own, so either
    /// alone or both read as one tooltip on every row kind.
    pub(in crate::view) fn with_extension_tooltip(
        &self,
        own: Option<SharedString>,
        extension: Option<&SharedString>,
    ) -> Option<SharedString> {
        match (own, extension) {
            (Some(own), Some(extension)) => Some(format!("{own}\n{extension}").into()),
            (own, extension) => own.or_else(|| extension.cloned()),
        }
    }

    /// The decoration an extension adds to the built-in row with `key`.
    pub(in crate::view) fn patch_for(
        &self,
        key: &gitcomet_extension_api::BuiltinRowKey,
    ) -> Option<&gitcomet_extension_api::SidebarRowPatch> {
        match self.overrides.as_deref()?.rows.get(key)? {
            gitcomet_extension_api::SidebarRowOverride::Decorate(patch) => Some(patch),
            _ => None,
        }
    }

    /// Spans laid out left to right, but for span `skip`; text truncates
    /// before icons, marks and times do.
    /// `id` names the line; a button span's element id and selector derive
    /// from it.
    pub(in crate::view) fn spans(
        &self,
        spans: &[gitcomet_extension_api::SidebarSpan],
        skip: Option<usize>,
        id: &str,
    ) -> Vec<AnyElement> {
        spans
            .iter()
            .enumerate()
            .filter(|(ix, _)| Some(*ix) != skip)
            .map(|(ix, span)| self.span(span, id, ix))
            .collect()
    }

    /// Span `ix` of the spans [`Self::spans`] lays out.
    fn span(&self, span: &gitcomet_extension_api::SidebarSpan, id: &str, ix: usize) -> AnyElement {
        let ctx = self;
        let theme = ctx.theme;
        match span {
            gitcomet_extension_api::SidebarSpan::Text { text, tone } => div()
                .min_w(px(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(tone_color(theme, *tone))
                .child(text.clone())
                .into_any_element(),
            gitcomet_extension_api::SidebarSpan::Icon { path, tone } => ctx
                .tinted_icon_slot(path.clone(), tone_color(theme, *tone))
                .into_any_element(),
            gitcomet_extension_api::SidebarSpan::Mark(mark) => div()
                .flex_none()
                .child(crate::view::hosted::row_mark(
                    mark,
                    ui_scale::UiScale::from_percent(ctx.ui_scale_percent)
                        .with_appearance(theme.metrics),
                ))
                .into_any_element(),
            gitcomet_extension_api::SidebarSpan::Time(at) => div()
                .flex_none()
                .whitespace_nowrap()
                .child(ctx.short_time(*at))
                .into_any_element(),
            gitcomet_extension_api::SidebarSpan::Button {
                icon,
                tooltip,
                action,
            } => {
                let action = action.clone();
                let selector = format!("{id}_button_{ix}");
                let button = div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .flex_none()
                    .size(ctx.px(BRANCH_TREE_ICON_SLOT_PX + BRANCH_TREE_GAP_PX))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(theme.radii.control))
                    .control_interaction(
                        controls::InteractionStyle::new(theme),
                        controls::InteractionState::default(),
                    )
                    .gitcomet_tooltip(theme, tooltip.clone())
                    .child(ctx.svg_icon(icon.clone(), theme.colors.sidebar.secondary, 12.0))
                    // Its own click, never the row's.
                    .on_activate(
                        false,
                        controls::ControlActivation::Action,
                        move |_, _, cx| {
                            cx.stop_propagation();
                            action.invoke(cx);
                        },
                    );
                components::painted_when_in_view(button).into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

    /// An extension icon's colour; the default keeps the sidebar's icon colour.
    pub(in crate::view) fn icon_tone_color(
        &self,
        tone: gitcomet_extension_api::SidebarTone,
    ) -> gpui::Rgba {
        match tone {
            gitcomet_extension_api::SidebarTone::Primary => self.icon_primary,
            tone => tone_color(self.theme, tone),
        }
    }

    pub(in crate::view) fn tinted_icon_slot(
        &self,
        path: SharedString,
        color: gpui::Rgba,
    ) -> gpui::Div {
        self.tree_icon_slot(path, color, BRANCH_TREE_ICON_PX)
    }

    /// Whether item row `ix` has its details open under it.
    pub(in crate::view) fn details_open(&self, ix: usize) -> bool {
        matches!(
            self.rows.get(ix + 1),
            Some(BranchSidebarRow::ItemDetails { .. })
        )
    }

    fn entry_open(&self, slot: SidebarRowSlot) -> bool {
        !slot.stuck && self.details_open(slot.ix)
    }

    fn entry_background(&self, surface: gpui::Rgba, selected: bool) -> gpui::Rgba {
        if selected {
            return selected_row_bg(self.theme);
        }
        let hover = self.theme.colors.interaction.hover_background;
        composite_over(
            surface,
            with_alpha(hover, hover.alpha * OPEN_ENTRY_HOVER_OPACITY),
        )
    }

    fn item_row_look(
        &self,
        slot: SidebarRowSlot,
        selected: bool,
        menu_open: bool,
    ) -> (
        components::InteractiveRowStyle,
        components::InteractiveRowState,
    ) {
        let state = components::InteractiveRowState::default().open(menu_open);
        if self.entry_open(slot) {
            let fill = (!menu_open).then(|| self.entry_background(slot.row_surface, selected));
            (slot.row_style.tinted(fill), state)
        } else {
            (
                slot.row_style,
                state.selected(selected, selected_row_bg(self.theme)),
            )
        }
    }

    /// What a click on an item row does to its details. `None` in the
    /// rail's flyout and for a copy held at the list's edge: neither opens
    /// details, since they would open out of sight.
    /// An extension's replacement takes the row's place, key and indentation.
    fn replacement_row(
        &self,
        row: &BranchSidebarRow,
        ix: usize,
        cx: &mut gpui::Context<SidebarPaneView>,
    ) -> Option<AnyElement> {
        let overrides = self.overrides.as_deref()?;
        let replacement = crate::view::sidebar_presentation::row_replacement(overrides, row)?;
        let depth = match row {
            BranchSidebarRow::Branch { depth, .. } => usize::from(*depth),
            _ => 0,
        };
        Some(SidebarPaneView::extension_row(
            self,
            format!("sidebar_replaced_{ix}"),
            &replacement,
            depth,
            cx,
        ))
    }

    fn details_toggle(&self, slot: SidebarRowSlot) -> Option<DetailsToggle> {
        if self.surface == SidebarRowSurface::Rail || slot.stuck {
            return None;
        }
        DetailsToggle::for_row(
            slot.ix,
            self.row_keys.get(slot.ix)?,
            self.rows.get(slot.ix)?,
        )
    }

    fn commit_icon_color(&self, id: &CommitId, selected: bool) -> gpui::Rgba {
        self.lane_selection
            .commits
            .commit_color(self.theme, id)
            .unwrap_or_else(|| {
                // While loading or outside the current scope, use the same seed
                // as a new graph lane starting at this commit.
                let index = crate::view::lane_colors::commit_color(id.as_ref());
                let tone = if selected {
                    LaneTone::Full
                } else {
                    LaneTone::beside(index, self.lane_selection.focus)
                };
                lane_rgba(self.theme, index, tone)
            })
    }

    fn commit_icon(
        &self,
        path: &'static str,
        lane: Option<&CommitId>,
        selected: bool,
        toggle: Option<&DetailsToggle>,
        row_group: SharedString,
    ) -> gpui::Div {
        let color = lane.map_or(self.icon_muted, |id| self.commit_icon_color(id, selected));
        self.item_icon(
            self.tree_icon_slot(path, color, BRANCH_TREE_ICON_PX),
            toggle,
            row_group,
            selected.then_some(color),
        )
    }

    fn item_icon(
        &self,
        icon: gpui::Div,
        toggle: Option<&DetailsToggle>,
        row_group: SharedString,
        active_color: Option<gpui::Rgba>,
    ) -> gpui::Div {
        let Some(toggle) = toggle else {
            return icon;
        };
        let ix = toggle.ix;
        let open = self.details_open(ix);
        let focused = self.keyboard_focus == Some(ix);
        let toggle_color = active_color.unwrap_or(self.icon_muted);
        div()
            .relative()
            .flex_none()
            .size(self.px(BRANCH_TREE_ICON_SLOT_PX))
            .flex()
            .items_center()
            .child(
                div()
                    .flex()
                    .when(focused, |item| item.invisible())
                    .group_hover_style(row_group.clone(), |item| item.invisible())
                    .child(icon.debug_selector(move || format!("sidebar_item_glyph_{ix}"))),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!focused, |item| {
                        item.invisible()
                            .group_hover_style(row_group, |item| item.visible())
                    })
                    .child(
                        div()
                            .debug_selector(move || {
                                let state = if open { "open" } else { "closed" };
                                format!("sidebar_fold_{state}_{ix}")
                            })
                            .flex()
                            .child(self.svg_collapse(!open, toggle_color)),
                    ),
            )
    }

    fn row_slot(&self, ix: usize, stuck: bool) -> SidebarRowSlot {
        let row_surface = if self.is_collapsed_popover {
            self.theme.colors.surface.raised
        } else {
            self.theme.colors.sidebar.background
        };
        SidebarRowSlot {
            ix,
            stuck,
            row_style: components::InteractiveRowStyle::sidebar(self.theme, row_surface),
            row_surface,
        }
    }

    fn branch_tree_color(&self, section: BranchSection) -> gpui::Rgba {
        match section {
            BranchSection::Local => self.theme.colors.sidebar.foreground,
            BranchSection::Remote => self.theme.colors.sidebar.secondary,
        }
    }

    fn paint_header(&self, row: AnyElement, background: gpui::Rgba) -> AnyElement {
        if self.is_collapsed_popover {
            row
        } else {
            div().w_full().bg(background).child(row).into_any_element()
        }
    }

    /// A small dashed card around the message (and optional action) an empty
    /// or unloaded section shows.
    fn placeholder_card(&self, id: &'static str, ix: usize, inner: gpui::Div) -> AnyElement {
        div()
            .id((id, ix))
            .h(self.row_height())
            .w_full()
            .px(self.px(self.content_inset + BRANCH_TREE_BASE_PAD_PX))
            .pt(self.px(8.0))
            .pb(self.px(2.0))
            .child(
                inner
                    .size_full()
                    .px_2()
                    .flex()
                    .items_center()
                    .gap(self.px(6.0))
                    .border_1()
                    .border_dashed()
                    .border_color(self.theme.colors.stroke.default)
                    .rounded(self.px(6.0))
                    .text_size(self.theme.ui_text(13.0))
                    .text_color(self.theme.colors.sidebar.secondary),
            )
            .into_any_element()
    }

    /// The muted message an empty or unloaded section shows.
    fn placeholder_row(&self, id: &'static str, ix: usize, message: SharedString) -> AnyElement {
        self.placeholder_card(
            id,
            ix,
            div().child(
                div()
                    .min_w(px(0.0))
                    .line_clamp(1)
                    .whitespace_nowrap()
                    .child(message),
            ),
        )
    }

    /// The worktree icon and its local branch badge follow the same lane.
    /// A selected clean worktree can share a tip owned by a different branch.
    fn worktree_lane(&self, path: &std::path::Path, branch: &str) -> (gpui::Rgba, LaneTone) {
        self.worktree_color(path, Some(branch), self.lane_colors.branch(branch))
    }

    fn worktree_color(
        &self,
        path: &std::path::Path,
        branch: Option<&str>,
        color: crate::view::history_graph::LaneColorIx,
    ) -> (gpui::Rgba, LaneTone) {
        let tone = if self.repo_workdir.as_deref() == Some(path) {
            self.lane_selection.worktree_tone(color)
        } else if self.selected_worktree.as_deref() == Some(path)
            && self.selected_graph_commit.is_none()
        {
            // A linked changes row owns its lane even at a shared commit.
            LaneTone::beside(color, self.lane_selection.focus)
        } else if self
            .lane_selection
            .washed_worktrees
            .iter()
            .any(|tree| tree == path)
        {
            LaneTone::Washed
        } else if let Some(branch) = branch {
            self.lane_selection.branch_tone(branch, color)
        } else {
            LaneTone::beside(color, self.lane_selection.focus)
        };
        (lane_rgba(self.theme, color, tone), tone)
    }

    fn worktree_marker(&self, ix: usize) -> gpui::Div {
        head_marker(self.theme, self.scale).debug_selector(move || format!("worktree_marker_{ix}"))
    }

    fn badge_chip(&self, colors: WorktreeBadgeColors) -> gpui::Div {
        let theme = self.theme;
        div()
            .flex()
            .items_center()
            .gap(self.px(3.0))
            .px(self.px(6.0))
            .h(worktree_badge_height(
                ui_scale::UiScale::from_percent(self.ui_scale_percent)
                    .with_appearance(theme.metrics),
            ))
            .rounded(px(theme.radii.control))
            .text_size(theme.ui_text(11.0))
            .text_color(colors.text)
            .bg(colors.bg)
            .border_1()
            .border_color(colors.border)
    }

    /// `id` names the row kind and index for selectors.
    fn sync_marks(
        &self,
        id: &str,
        ix: usize,
        ahead: Option<NonZeroU32>,
        behind: Option<NonZeroU32>,
        upstream: crate::view::branch_sidebar::SidebarUpstream,
    ) -> smallvec::SmallVec<[AnyElement; 3]> {
        use crate::view::branch_sidebar::SidebarUpstream;
        let theme = self.theme;
        let colors = theme.colors.sidebar;
        // A details row follows its owner. Only expanded worktrees use
        // directional colours, including the ↑ beside “No upstream”.
        let (push_color, pull_color) = match &self.rows[..=ix] {
            [
                ..,
                BranchSidebarRow::WorktreeItem { .. },
                BranchSidebarRow::ItemDetails { .. },
            ] => (colors.success, colors.warning),
            _ if upstream == SidebarUpstream::Tracked => (colors.secondary, colors.secondary),
            _ => (colors.muted, colors.secondary),
        };
        let mut marks = smallvec::SmallVec::new();
        if let Some(behind) = behind {
            marks.push(
                self.divergence_badge(
                    "icons/arrow_down.svg",
                    pull_color,
                    behind,
                    Some(format!("{id}_pull_badge_{ix}")),
                )
                .flex_none()
                .into_any_element(),
            );
        }
        if let Some(ahead) = ahead {
            marks.push(
                self.divergence_badge(
                    "icons/arrow_up.svg",
                    push_color,
                    ahead,
                    Some(format!("{id}_push_badge_{ix}")),
                )
                .flex_none()
                .into_any_element(),
            );
        }
        if upstream == SidebarUpstream::Unlinked {
            let debug_selector = format!("{id}_unlinked_{ix}");
            marks.push(
                div()
                    .id(SharedString::from(debug_selector.clone()))
                    .debug_selector(move || debug_selector.clone())
                    .flex_none()
                    .child(self.svg_icon(
                        gitcomet_ui_kit::icons::NO_UPSTREAM_ICON_PATH,
                        colors.secondary,
                        11.0,
                    ))
                    .gitcomet_tooltip(theme, "No upstream; every commit is on a remote".into())
                    .into_any_element(),
            );
        }
        if upstream == SidebarUpstream::Gone {
            let debug_selector = format!("{id}_upstream_gone_{ix}");
            marks.push(
                div()
                    .id(SharedString::from(debug_selector.clone()))
                    .debug_selector(move || debug_selector.clone())
                    .flex_none()
                    .child(self.svg_icon(
                        "icons/cloud_off.svg",
                        with_alpha(colors.secondary, 0.7),
                        11.0,
                    ))
                    .gitcomet_tooltip(theme, "Its remote branch was deleted".into())
                    .into_any_element(),
            );
        }
        marks
    }

    pub(in crate::view) fn short_time(&self, at: std::time::SystemTime) -> SharedString {
        date_time::format_relative_time_short(date_time::unix_seconds(at), self.now).into()
    }

    /// The end of an item row: its time, which gives way to the row's actions
    /// button while the pointer is on the row or its menu is open. The two
    /// share one slot, so nothing in the row moves.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::view) fn time_or_actions(
        &self,
        time_selector: String,
        row_group: SharedString,
        time: Option<SharedString>,
        menu_open: bool,
        // The row's details are open, which keeps the button shown too.
        details_open: bool,
        menu: PopoverRequest,
        extension_key: Option<gitcomet_extension_api::BuiltinRowKey>,
        cx: &mut gpui::Context<SidebarPaneView>,
    ) -> gpui::Div {
        let theme = self.theme;
        let actions_selector = format!("{time_selector}_actions");
        let time_gap = time.is_some().then(|| self.px(10.0) - self.part_gap());
        let time = time.map(|time| {
            div()
                .debug_selector(move || time_selector.clone())
                .whitespace_nowrap()
                .text_size(theme.ui_text(12.5))
                .text_color(theme.colors.sidebar.muted)
                .font_weight(FontWeight::NORMAL)
                .child(time)
        });
        self.end_or_actions(
            actions_selector,
            row_group,
            time,
            menu_open,
            details_open,
            menu,
            extension_key,
            cx,
        )
        .when_some(time_gap, |slot, gap| slot.ml(gap))
    }

    /// [`Self::time_or_actions`] for any text that ends a row, such as a
    /// submodule's SHA.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::view) fn end_or_actions(
        &self,
        actions_selector: String,
        row_group: SharedString,
        end: Option<gpui::Div>,
        menu_open: bool,
        details_open: bool,
        menu: PopoverRequest,
        extension_key: Option<gitcomet_extension_api::BuiltinRowKey>,
        cx: &mut gpui::Context<SidebarPaneView>,
    ) -> gpui::Div {
        self.end_or_menu_button(
            actions_selector,
            row_group,
            end,
            menu_open,
            details_open,
            move |this, e, window, cx| {
                let mut menu = menu.clone();
                if let Some(key) = &extension_key {
                    menu = menu.with_extension_items(this.extension_row_menu(key.clone(), cx));
                }
                this.open_popover_at(menu, e.position(), window, cx);
            },
            cx,
        )
    }

    /// [`Self::end_or_actions`] whose button runs `open`, for a menu that is
    /// not a popover, such as an extension row's.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::view) fn end_or_menu_button(
        &self,
        actions_selector: String,
        row_group: SharedString,
        end: Option<gpui::Div>,
        menu_open: bool,
        details_open: bool,
        open: impl Fn(
            &mut SidebarPaneView,
            &ClickEvent,
            &mut Window,
            &mut gpui::Context<SidebarPaneView>,
        ) + 'static,
        cx: &mut gpui::Context<SidebarPaneView>,
    ) -> gpui::Div {
        let theme = self.theme;
        // The button's own scale, density included, so the slot is as wide
        // as the button and it cannot reach over the status before it.
        let slot = self.px(24.0).min(self.row_height());
        let button = more_actions_button(
            actions_selector.clone(),
            theme,
            self.ui_scale_percent,
            menu_open,
        )
        .square(slot)
        .on_click(
            theme,
            cx,
            move |this: &mut SidebarPaneView, e, window, cx| {
                cx.stop_propagation();
                open(this, e, window, cx);
            },
        )
        .gitcomet_tooltip(theme, MORE_ACTIONS_TOOLTIP.into());
        let actions = div()
            .debug_selector(move || actions_selector.clone())
            .absolute()
            .right_0()
            .top_0()
            .bottom_0()
            .flex()
            .items_center()
            .child(button);
        let (end, actions) = if menu_open || details_open {
            (end.map(|end| end.invisible()), actions)
        } else {
            (
                end.map(|end| end.group_hover_style(row_group.clone(), |end| end.invisible())),
                actions
                    .invisible()
                    .group_hover_style(row_group, |actions| actions.visible()),
            )
        };
        div()
            .relative()
            .flex_none()
            .min_w(slot)
            .h(slot)
            .flex()
            .items_center()
            .justify_end()
            .children(end)
            .child(actions)
    }

    /// Push and pull counts are plain coloured text, no chip.
    fn divergence_badge(
        &self,
        icon_path: &'static str,
        color: gpui::Rgba,
        count: NonZeroU32,
        debug_selector: Option<String>,
    ) -> gpui::Div {
        let mut badge = div()
            .flex()
            .items_center()
            .gap(self.px(2.0))
            .text_size(self.theme.ui_text(12.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(color)
            .child(self.svg_icon(icon_path, color, 12.0))
            .child(crate::view::branch_sidebar::branch_sidebar_divergence_label(count));
        if let Some(debug_selector) = debug_selector {
            badge = badge.debug_selector(move || debug_selector.clone());
        }
        badge
    }

    fn upstream_badge(
        &self,
        lane: Option<(gpui::Rgba, LaneTone)>,
        ix: usize,
        menu_open: bool,
    ) -> gpui::Stateful<gpui::Div> {
        // The active upstream is a ref relationship, but it
        // uses the same compact control-shaped chip as the
        // worktree badge so the sidebar's status badges read as
        // one family.
        let colors = lane_badge_colors(
            self.theme,
            upstream_badge_colors(self.worktree_badge_palette),
            lane,
        )
        .with_menu_open(self.theme, menu_open);
        self.badge_chip(colors)
            .id(("branch_upstream_badge", ix))
            .debug_selector(move || format!("branch_upstream_badge_{ix}"))
            .child(self.svg_icon("icons/cloud.svg", colors.icon, 9.0))
            .child("Upstream")
    }
}

/// Whether the history focus covers this branch row. Asked on every paint, so
/// it matches names in place rather than building a target to compare.
fn branch_in_history_focus(
    focus: &gitcomet_core::domain::HistoryFocusSet,
    target: &BranchMenuTarget,
) -> bool {
    match target {
        BranchMenuTarget::Local { name } => focus.covers_local_branch(name),
        BranchMenuTarget::Remote { remote, branch } => focus.covers_remote_branch(remote, branch),
    }
}

impl SidebarPaneView {
    pub(in crate::view) fn render_branch_sidebar_rows(
        this: &mut Self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let surface = if this.collapsed_popover_section.is_some() {
            SidebarRowSurface::Rail
        } else {
            SidebarRowSurface::Tree
        };
        let Some(presentation) = this.branch_sidebar_presentation_cached() else {
            return Vec::new();
        };
        Self::render_sidebar_rows(
            this,
            range.map(|ix| (ix, false)),
            surface,
            presentation,
            _window,
            cx,
        )
    }

    pub(in crate::view) fn render_sidebar_rows(
        this: &mut Self,
        // Decorated rows may still be at their natural position. The flag
        // identifies rows actually held at an edge, not just eligible ones.
        range: impl Iterator<Item = (usize, bool)>,
        surface: SidebarRowSurface,
        presentation: SidebarPresentation,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        #[cfg(any(test, feature = "benchmarks"))]
        {
            this.rendered_rows += range.size_hint().0;
        }
        let Some(repo_id) = this.active_repo_id() else {
            return Vec::new();
        };
        let rows = presentation.rows.clone();
        let focus = this.branch_row_focus(&rows, window);
        let stepped = this.stepped_search_row(window, cx);
        let ctx = SidebarRowContext::new(this, repo_id, surface, presentation, focus, cx);
        let decorated: std::rc::Rc<[usize]> = if surface == SidebarRowSurface::Tree {
            this.decorated_sidebar_rows()
        } else {
            std::rc::Rc::from([])
        };
        range
            .filter_map(|(ix, stuck)| {
                rows.get(ix).cloned().map(|row| {
                    (
                        ix,
                        if decorated.binary_search(&ix).is_ok() {
                            BranchSidebarRow::SectionSpacer
                        } else {
                            row
                        },
                        stuck,
                    )
                })
            })
            .map(|(ix, row, stuck)| {
                let slot = ctx.row_slot(ix, stuck);
                let spacer = matches!(row, BranchSidebarRow::SectionSpacer);
                let tree = surface != SidebarRowSurface::Rail;
                let dock_section = dock_section_of(&row).filter(|_| tree);
                let element = Self::render_sidebar_row(this, &ctx, row, slot, cx);
                let element = match dock_section {
                    Some(section) => dock_section_header(section, ix, element, ctx.theme),
                    None => element,
                };
                if !spacer && (tree || stepped == Some(ix)) {
                    Self::branch_row_surface(
                        element,
                        &rows[ix],
                        tree.then_some(&ctx.row_keys[ix]),
                        ix,
                        (tree && focus == Some(ix)) || stepped == Some(ix),
                        cx,
                    )
                } else {
                    element
                }
            })
            .collect()
    }

    fn branch_selected(
        &self,
        ctx: &SidebarRowContext,
        ix: usize,
        name: &str,
        target: &BranchMenuTarget,
        section: BranchSection,
    ) -> bool {
        let pin_key = (ix < ctx.pin_count).then(|| &ctx.row_keys[ix]);
        branch_row_is_selected(
            self.selected_branch_for_row(pin_key),
            ctx.repo_id,
            target,
            ctx.selected_commit.as_ref(),
            ctx.selected_branch_commit_id.as_ref(),
        ) || (section == BranchSection::Local
            && ctx.selected_worktree_branch.as_deref() == Some(name))
    }

    fn item_menu(&self, ctx: &SidebarRowContext, ix: usize) -> PopoverKind {
        let repo_id = ctx.repo_id;
        match &ctx.rows[ix] {
            BranchSidebarRow::Branch { target, .. } => PopoverKind::BranchMenu {
                repo_id,
                target: target.clone(),
            },
            BranchSidebarRow::WorktreeItem {
                path,
                branch,
                detached,
                ..
            } => {
                let head = WorktreeHead::of(
                    branch.as_ref().filter(|_| !*detached),
                    *detached,
                    self.open_repo_for_workdir(path),
                );
                PopoverKind::worktree(
                    repo_id,
                    WorktreePopoverKind::Menu {
                        path: path.clone(),
                        branch: head.branch().map(ToString::to_string),
                    },
                )
            }
            BranchSidebarRow::StashItem { stash, .. } => PopoverKind::StashMenu {
                repo_id,
                stash: stash.clone(),
            },
            BranchSidebarRow::TagItem { name, target, .. } => PopoverKind::TagMenu {
                repo_id,
                commit_id: target.clone(),
                name: Some(name.to_string()),
            },
            BranchSidebarRow::SubmoduleItem { path, .. } => {
                PopoverKind::submodule(repo_id, SubmodulePopoverKind::Menu { path: path.clone() })
            }
            _ => unreachable!("only expandable items have a row menu"),
        }
    }

    fn item_selected(&self, ctx: &SidebarRowContext, ix: usize) -> bool {
        let row = &ctx.rows[ix];
        if let Some(selected) = self.explicit_item_selection(row) {
            return selected;
        }
        match row {
            BranchSidebarRow::Branch {
                name,
                target,
                section,
                ..
            } => self.branch_selected(ctx, ix, name, target, *section),
            BranchSidebarRow::WorktreeItem {
                path,
                branch,
                detached,
                ..
            } => self.worktree_row_selected(
                ctx,
                path,
                self.listed_worktree(path)
                    .and_then(|tree| tree.head.as_ref()),
                branch.as_deref().filter(|_| !detached),
            ),
            BranchSidebarRow::StashItem { stash, .. } => {
                ctx.selected_commit.as_ref() == Some(&stash.key.id)
            }
            BranchSidebarRow::TagItem { target, .. } => {
                ctx.selected_commit.as_ref() == Some(target)
                    && ctx.selected_branch_commit_id.as_ref() != Some(target)
                    && ctx.selected_worktree.is_none()
            }
            _ => false,
        }
    }

    // One method per row kind keeps each kind's builder temporaries in
    // its own stack frame (opt-level 0 gives every temporary a slot).
    fn render_sidebar_row(
        this: &mut Self,
        ctx: &SidebarRowContext,
        row: BranchSidebarRow,
        slot: SidebarRowSlot,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        if let Some(replacement) = ctx.replacement_row(&row, slot.ix, cx) {
            return replacement;
        }
        match row {
            BranchSidebarRow::ContributionHeader {
                section,
                title,
                collapsed,
                collapse_key,
                count,
            } => {
                let fold = SectionFold::new(collapsed, collapse_key, count);
                Self::sidebar_contribution_header_row(this, ctx, slot, section, title, fold, cx)
            }
            BranchSidebarRow::ContributionItem {
                section,
                group,
                row,
                ..
            } => this.contributed_row(ctx, section, group, row, cx),
            BranchSidebarRow::ContributionGroup {
                label,
                collapsed,
                collapse_key,
                ..
            } => this.contributed_group(ctx, slot.ix, label, collapsed, collapse_key, cx),
            BranchSidebarRow::ContributionCaption { text, .. } => {
                Self::contributed_caption(ctx, slot.ix, text)
            }
            BranchSidebarRow::SectionHeader {
                section,
                collapsed,
                collapse_key,
                count,
            } => {
                let fold = SectionFold::new(collapsed, collapse_key, count);
                Self::sidebar_section_header_row(this, ctx, slot, section, fold, cx)
            }
            BranchSidebarRow::AllSectionsHidden => {
                Self::sidebar_all_hidden_card_row(ctx, slot.ix, cx)
            }
            BranchSidebarRow::SectionSpacer => div()
                .id(("branch_section_spacer", slot.ix))
                .size_full()
                .into_any_element(),
            BranchSidebarRow::StashHeader {
                collapsed,
                collapse_key,
                count,
            } => {
                let fold = SectionFold::new(collapsed, collapse_key, count);
                Self::sidebar_stash_header_row(this, ctx, slot, fold, cx)
            }
            BranchSidebarRow::StashPlaceholder { message } => {
                ctx.placeholder_row("stash_placeholder", slot.ix, message)
            }
            BranchSidebarRow::StashItem {
                stash,
                title,
                branch,
            } => Self::sidebar_stash_item_row(this, ctx, slot, stash, title, branch, cx),
            BranchSidebarRow::TagsHeader {
                collapsed,
                collapse_key,
                count,
            } => {
                let fold = SectionFold::new(collapsed, collapse_key, count);
                Self::sidebar_tags_header_row(this, ctx, slot, fold, cx)
            }
            BranchSidebarRow::TagPlaceholder { message } => {
                ctx.placeholder_row("tag_placeholder", slot.ix, message)
            }
            BranchSidebarRow::TagItem {
                name,
                target,
                created,
            } => Self::sidebar_tag_item_row(this, ctx, slot, name, target, created, cx),
            BranchSidebarRow::ItemDetails { lines } => {
                Self::sidebar_item_details_row(this, ctx, slot, lines, cx)
            }
            BranchSidebarRow::Placeholder {
                section: _,
                message,
            } => ctx.placeholder_row("branch_placeholder", slot.ix, message),
            BranchSidebarRow::WorktreesHeader {
                collapsed,
                collapse_key,
                count,
            } => {
                let fold = SectionFold::new(collapsed, collapse_key, count);
                Self::sidebar_worktrees_header_row(this, ctx, slot, fold, cx)
            }
            BranchSidebarRow::WorktreePlaceholder { message } => {
                ctx.placeholder_row("worktree_placeholder", slot.ix, message)
            }
            BranchSidebarRow::WorktreeItem {
                path,
                branch,
                detached,
                is_active,
            } => Self::sidebar_worktree_item_row(
                this, ctx, slot, path, branch, detached, is_active, cx,
            ),
            BranchSidebarRow::SubmodulesHeader {
                collapsed,
                collapse_key,
                count,
            } => {
                let fold = SectionFold::new(collapsed, collapse_key, count);
                Self::sidebar_submodules_header_row(this, ctx, slot, fold, cx)
            }
            BranchSidebarRow::AnnexHeader {
                collapsed,
                collapse_key,
                count,
                summary,
            } => {
                let fold = SectionFold::new(collapsed, collapse_key, count);
                Self::sidebar_annex_header_row(this, ctx, slot, fold, summary, cx)
            }
            BranchSidebarRow::AnnexPlaceholder {
                message,
                can_init,
                can_restage,
            } => Self::sidebar_annex_placeholder_row(ctx, slot, message, can_init, can_restage, cx),
            BranchSidebarRow::AnnexRepositoryItem {
                uuid,
                name,
                detail,
                here,
                untrusted,
            } => Self::sidebar_annex_repository_row(
                this, ctx, slot, uuid, name, detail, here, untrusted, cx,
            ),
            BranchSidebarRow::SubmodulePlaceholder { message, can_load } => {
                Self::sidebar_submodule_placeholder_row(ctx, slot.ix, message, can_load, cx)
            }
            BranchSidebarRow::SubmoduleItem {
                path,
                status,
                recorded_head,
                checked_out_head,
                branch,
                sync,
                ..
            } => {
                let submodule = submodule::SubmoduleRowData {
                    path,
                    status,
                    recorded_head,
                    checked_out_head,
                    branch,
                    sync,
                };
                Self::sidebar_submodule_item_row(this, ctx, slot, submodule, cx)
            }
            BranchSidebarRow::RemoteHeader {
                name,
                count,
                collapsed,
                collapse_key,
                hidden_in_history,
            } => Self::sidebar_remote_header_row(
                this,
                ctx,
                slot,
                name,
                count,
                collapsed,
                collapse_key,
                hidden_in_history,
                cx,
            ),
            BranchSidebarRow::GroupHeader {
                label,
                count,
                path,
                remote,
                section,
                depth,
                collapsed,
                collapse_key,
            } => Self::sidebar_group_header_row(
                this,
                ctx,
                slot,
                label,
                count,
                path,
                remote,
                section,
                depth,
                collapsed,
                collapse_key,
                cx,
            ),
            BranchSidebarRow::Branch {
                name,
                target,
                section,
                depth,
                muted,
                divergence_ahead,
                divergence_behind,
                upstream,
                is_head,
                is_upstream,
                committed_at,
            } => Self::sidebar_branch_row(
                this,
                ctx,
                slot,
                name,
                target,
                section,
                depth,
                muted,
                divergence_ahead,
                divergence_behind,
                upstream,
                is_head,
                is_upstream,
                committed_at,
                cx,
            ),
        }
    }
}

/// The dock layout section a built-in section's header stands for.
fn dock_section_of(row: &BranchSidebarRow) -> Option<&'static str> {
    use gitcomet_state::session::section_ids;
    Some(match row {
        BranchSidebarRow::SectionHeader {
            section: BranchSection::Local,
            ..
        } => section_ids::LOCAL_BRANCHES,
        BranchSidebarRow::SectionHeader {
            section: BranchSection::Remote,
            ..
        } => section_ids::REMOTE_BRANCHES,
        BranchSidebarRow::StashHeader { .. } => section_ids::STASHES,
        BranchSidebarRow::TagsHeader { .. } => section_ids::TAGS,
        BranchSidebarRow::WorktreesHeader { .. } => section_ids::WORKTREES,
        BranchSidebarRow::SubmodulesHeader { .. } => section_ids::SUBMODULES,
        BranchSidebarRow::AnnexHeader { .. } => section_ids::ANNEX,
        _ => return None,
    })
}

/// A section header that can be dragged to another panel. Its right-click
/// opens the section's own menu, which leads to the layout menu.
fn dock_section_header(
    section: &'static str,
    ix: usize,
    header: AnyElement,
    theme: AppTheme,
) -> AnyElement {
    let section = gitcomet_state::session::SectionId::from(section);
    let drag = crate::view::dock::DockSectionDrag {
        title: section.title().to_owned().into(),
        section,
    };
    div()
        .id(("dock_section_header", ix))
        .w_full()
        .child(header)
        .on_drag(drag, move |drag, _offset, _window, cx| {
            cx.new(|_| crate::view::dock::DockDragPreview {
                title: drag.title.clone(),
                theme,
            })
        })
        .into_any_element()
}

fn tone_color(theme: AppTheme, tone: gitcomet_extension_api::SidebarTone) -> gpui::Rgba {
    match tone {
        gitcomet_extension_api::SidebarTone::Secondary => theme.colors.sidebar.secondary,
        gitcomet_extension_api::SidebarTone::Muted => theme.colors.sidebar.muted,
        gitcomet_extension_api::SidebarTone::Accent => theme.colors.sidebar.accent,
        gitcomet_extension_api::SidebarTone::Success => theme.colors.sidebar.success,
        gitcomet_extension_api::SidebarTone::Warning => theme.colors.sidebar.warning,
        gitcomet_extension_api::SidebarTone::Danger => theme.colors.sidebar.danger,
        _ => theme.colors.sidebar.foreground,
    }
}

/// Whether a worktree's folder is named after its branch, as `repo-leaf`,
/// `leaf` or the branch with its slashes flattened: such a folder says nothing
/// the branch has not said, so the row leaves it out.
pub(in crate::view::rows) fn folder_repeats_branch(folder: &str, branch: &str) -> bool {
    let tidy = |text: &str| -> String {
        text.chars()
            .map(|c| match c {
                '_' | '.' | ' ' | '/' => '-',
                c => c.to_ascii_lowercase(),
            })
            .collect()
    };
    let folder = tidy(folder);
    let leaf = tidy(branch.rsplit('/').next().unwrap_or(branch));
    let ends_with_name = |name: &str| {
        folder
            .strip_suffix(name)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('-'))
    };
    !leaf.is_empty() && (ends_with_name(&leaf) || ends_with_name(&tidy(branch)))
}

/// The name of a worktree's folder, or its whole path when it has none.
pub(in crate::view::rows) fn worktree_folder_name(path: &std::path::Path) -> SharedString {
    match path.file_name() {
        Some(name) => name.to_string_lossy().into_owned().into(),
        None => crate::view::path_display::home_relative_display(path),
    }
}
