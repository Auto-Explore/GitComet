//! The commit card at the top of the commit details: author, dates and the
//! short SHA on one row, and the parents with the refs on this commit below.

use super::*;
use crate::theme::composite_over;
use crate::view::branch_sidebar::BranchMenuTarget;
use crate::view::commit_card_refs::{CardRef, CardRefRow};
use crate::view::lane_colors::chip_surface;
use gitcomet_core::domain::CommitDetails;
use std::cell::Cell;
use std::rc::Rc;

pub(super) mod containing;

const MAX_REF_PILLS: usize = 4;
/// Wrapping measures every badge. Switch to a virtual list for long sets.
const MAX_WRAPPED_REFS: usize = 32;
const CHIP_HEIGHT_PX: f32 = 22.0;
const REF_LIST_ROW_HEIGHT_PX: f32 = CHIP_HEIGHT_PX + 4.0;
/// The narrowest a ref badge gets before it wraps: badges pack onto a line
/// at this width, then share what the line has left up to their whole names.
const REF_PILL_MIN_WIDTH_PX: f32 = 100.0;

// A badge's parts. The styles use these, and so does the natural width a
// badge grows to, which flex layout cannot read off the content itself.
const REF_LABEL_PAD_X: gpui::Rems = gpui::rems(0.5);
const REF_LABEL_GAP_PX: f32 = 6.0;
const REF_ICON_PX: f32 = 14.0;
const REF_TEXT_PX: f32 = 14.0;
const CHIP_BORDER_PX: f32 = 1.0;
const CHIP_DIVIDER_PX: f32 = 1.0;
const CHIP_CHEVRON_PAD_X: gpui::Rems = gpui::rems(0.25);
const CHIP_CHEVRON_ICON_PX: f32 = 12.0;
const REF_GAP: gpui::Rems = gpui::rems(0.5);
const REF_TOGGLE_SPACING: gpui::Rems = gpui::rems(0.25);
/// The rule between the parents and the refs.
const REF_DIVIDER_WIDTH_PX: f32 = 1.0;
const REF_DIVIDER_HEIGHT_PX: f32 = 14.0;

#[derive(Clone, Copy)]
enum ShaChip {
    /// Washed when the history find query matched the SHA.
    Commit {
        find_matched: bool,
    },
    Parent {
        number: usize,
    },
}

impl ShaChip {
    fn id(self) -> SharedString {
        match self {
            Self::Commit { .. } => "commit_card_sha".into(),
            Self::Parent { number: 1 } => "commit_card_parent".into(),
            Self::Parent { number } => format!("commit_card_parent_{number}").into(),
        }
    }

    fn menu_id(self) -> SharedString {
        match self {
            Self::Commit { .. } => "commit_card_sha_menu".into(),
            Self::Parent { number: 1 } => "commit_card_parent_menu".into(),
            Self::Parent { number } => format!("commit_card_parent_menu_{number}").into(),
        }
    }

    fn tooltip(self) -> SharedString {
        match self {
            Self::Commit { .. } => "Copy commit SHA".into(),
            Self::Parent { number: 1 } => "Go to parent commit".into(),
            Self::Parent { number } => format!("Go to parent {number}").into(),
        }
    }

    fn icon(self) -> Option<&'static str> {
        match self {
            Self::Commit { .. } => Some("icons/copy.svg"),
            Self::Parent { .. } => None,
        }
    }

    fn washed(self) -> bool {
        matches!(self, Self::Commit { find_matched: true })
    }
}

/// What a chip's chevron opens, anchored under the whole chip. `invoker`
/// also names the chevron element.
struct ChipMenu {
    invoker: SharedString,
    kind: PopoverKind,
    tooltip: &'static str,
    enabled: bool,
}

/// Keep the total for the disclosure even when most refs are hidden.
/// Stashes, HEAD and remote defaults already arrive in priority order.
/// Defer the other branches until those have taken their places.
fn commit_refs(repo: &RepoState, commit: &CommitId, limit: usize) -> (Vec<CardRef>, usize) {
    let mut shown = Vec::new();
    let mut total = 0;
    if let Some(entries) = repo.stashes.ready() {
        total = entries.iter().filter(|entry| &entry.id == commit).count();
        if total > 0 {
            shown.extend(
                repo.stash_targets()
                    .filter(|target| &target.key.id == commit)
                    .take(limit)
                    .map(|target| CardRef::Stash {
                        target,
                        show_index: total > 1,
                    }),
            );
        }
    }

    let mut locals = Vec::new();
    if let Some(branches) = repo.branches.ready() {
        let head = repo.head_branch.ready();
        for branch in branches.iter().filter(|b| &b.target == commit) {
            total += 1;
            if head == Some(&branch.name) {
                if shown.len() < limit {
                    shown.push(CardRef::Branch(BranchMenuTarget::local(&branch.name)));
                }
            } else if locals.len() < limit {
                locals.push(&branch.name);
            }
        }
    }

    let mut remotes = Vec::new();
    let remote_ref = |branch: &gitcomet_core::domain::RemoteBranch| {
        CardRef::Branch(BranchMenuTarget::remote(&branch.remote, &branch.name))
    };
    if let Some(branches) = repo.remote_branches.ready() {
        for branch in branches.iter().filter(|b| &b.target == commit) {
            total += 1;
            if shown.len() == limit {
                continue;
            }
            if repo.remotes.ready().is_some_and(|remotes| {
                remotes.iter().any(|remote| {
                    remote.name == branch.remote
                        && remote.default_branch.as_deref() == Some(branch.name.as_str())
                })
            }) {
                shown.push(remote_ref(branch));
            } else if remotes.len() < limit {
                remotes.push(branch);
            }
        }
    }
    let rest = locals
        .into_iter()
        .map(|name| CardRef::Branch(BranchMenuTarget::local(name)))
        .chain(remotes.into_iter().map(remote_ref));
    shown.extend(rest.take(limit - shown.len()));
    if let Some(tags) = repo.tags.ready() {
        for tag in tags.iter().filter(|tag| &tag.target == commit) {
            total += 1;
            if shown.len() < limit {
                shown.push(CardRef::Tag(tag.name.clone()));
            }
        }
    }
    (shown, total)
}

fn card_text_width(
    text: SharedString,
    font: gpui::Font,
    size: gpui::Rems,
    window: &Window,
) -> Pixels {
    let run = gpui::TextRun {
        len: text.len(),
        font,
        ..Default::default()
    };
    window
        .text_system()
        .shape_line(text, size.to_pixels(window.rem_size()), &[run])
        .width
}

const PREVIOUS_COMMIT_REASON: &str =
    "This card still shows the previous selection. Wait for the selected commit to load.";

impl DetailsPaneView {
    /// A short SHA whose body runs the chip's click and whose chevron opens
    /// the commit menu under the whole chip. While the card still shows the
    /// previous selection (`!current`) only copying stays live.
    fn commit_card_sha_chip(
        &self,
        chip: ShaChip,
        repo_id: RepoId,
        commit_id: CommitId,
        current: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Div {
        let theme = AppTheme::current(cx);
        let body_enabled = current || matches!(chip, ShaChip::Commit { .. });
        let ui_scale = self.ui_scale();
        let menu_id = chip.menu_id();

        let body = div()
            .id(chip.id())
            .debug_selector(move || chip.id().to_string())
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .h_full()
            .font_family(crate::view::UI_MONOSPACE_FONT_FAMILY)
            .text_size(theme.ui_text(12.0))
            .control_interaction_with_help(
                theme,
                components::InteractionStyle::new(theme),
                components::InteractionState::default(),
                (!body_enabled).then(|| PREVIOUS_COMMIT_REASON.into()),
                Some((chip.tooltip(), Vec::new())),
            )
            .child(crate::view::caches::short_commit_sha(commit_id.as_ref()).to_owned())
            .when_some(chip.icon(), |d, icon| {
                d.child(svg_icon(
                    icon,
                    theme.colors.foreground.secondary,
                    ui_scale.px(12.0),
                ))
            })
            .on_activate(
                !body_enabled,
                components::ControlActivation::Action,
                cx.listener({
                    let commit_id = commit_id.clone();
                    move |this, e: &ClickEvent, _w, cx| {
                        if !e.standard_click() {
                            return;
                        }
                        match chip {
                            ShaChip::Commit { .. } => this.copy_commit_sha(commit_id.clone(), cx),
                            ShaChip::Parent { .. } => {
                                this.reveal_commit_in_history(repo_id, commit_id.clone(), cx)
                            }
                        }
                    }
                }),
            );

        let menu = ChipMenu {
            invoker: menu_id,
            kind: PopoverKind::CommitShaLinkMenu {
                repo_id,
                commit_id: commit_id.clone(),
                edit_message: matches!(chip, ShaChip::Commit { .. }),
            },
            tooltip: "Commit actions",
            enabled: current,
        };
        self.commit_card_chip(body, chip.washed(), menu, cx)
            .when(chip.washed(), |d| {
                d.debug_selector(|| "commit_card_sha_find_wash".to_string())
            })
    }

    /// A bordered chip: `body`, a divider and a chevron that opens `menu`
    /// under the whole chip.
    fn commit_card_chip(
        &self,
        body: impl IntoElement,
        find_matched: bool,
        menu: ChipMenu,
        cx: &mut gpui::Context<Self>,
    ) -> Div {
        let theme = AppTheme::current(cx);
        let ui_scale = self.ui_scale();
        let ChipMenu {
            invoker,
            kind,
            tooltip,
            enabled,
        } = menu;
        let open = self.active_context_menu_invoker.as_ref() == Some(&invoker);
        let surface = chip_surface(theme);
        let fill = if open || find_matched {
            composite_over(surface, theme.active_overlay())
        } else {
            surface
        };
        let chip_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::default();
        let chevron = div()
            .id(invoker.clone())
            .debug_selector({
                let invoker = invoker.clone();
                move || invoker.to_string()
            })
            .flex()
            .items_center()
            .justify_center()
            .px(CHIP_CHEVRON_PAD_X)
            .h_full()
            .control_interaction_with_help(
                theme,
                components::InteractionStyle::new(theme),
                components::InteractionState::default().open(open),
                (!enabled).then(|| PREVIOUS_COMMIT_REASON.into()),
                Some((tooltip.into(), Vec::new())),
            )
            .child(svg_icon(
                "icons/chevron_down.svg",
                if open {
                    theme.colors.foreground.primary
                } else {
                    theme.colors.foreground.secondary
                },
                ui_scale.px(CHIP_CHEVRON_ICON_PX),
            ))
            .on_activate(
                !enabled,
                components::ControlActivation::Action,
                cx.listener({
                    let chip_bounds = Rc::clone(&chip_bounds);
                    move |this, e: &ClickEvent, window, cx| {
                        let Some(bounds) = chip_bounds.get().filter(|_| e.standard_click()) else {
                            return;
                        };
                        this.open_popover_for_bounds(
                            kind.clone().invoked_by(invoker.clone()),
                            bounds,
                            window,
                            cx,
                        );
                    }
                }),
            );

        div()
            .flex_none()
            .on_children_prepainted(move |children, _window, _cx| {
                chip_bounds.set(children.first().copied());
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w(px(0.0))
                    .max_w_full()
                    .h(ui_scale.px(CHIP_HEIGHT_PX))
                    .rounded(px(theme.radii.control))
                    .border(px(CHIP_BORDER_PX))
                    .border_color(theme.colors.stroke.default)
                    .bg(fill)
                    .overflow_hidden()
                    .text_color(theme.colors.foreground.primary)
                    .child(body)
                    .child(
                        div()
                            .flex_none()
                            .w(px(CHIP_DIVIDER_PX))
                            .h_full()
                            .bg(theme.colors.stroke.default),
                    )
                    .child(chevron.flex_none()),
            )
    }

    /// What [`Self::commit_card_chip`] adds around its body: the border, the
    /// divider and the chevron.
    fn commit_card_chip_chrome_width(&self, window: &Window) -> Pixels {
        let rem = window.rem_size();
        px(CHIP_BORDER_PX) * 2.0
            + px(CHIP_DIVIDER_PX)
            + CHIP_CHEVRON_PAD_X.to_pixels(rem) * 2.0
            + self.ui_scale().px(CHIP_CHEVRON_ICON_PX)
    }

    /// Each ref wraps independently. A long label keeps its final component
    /// and gives way to the chevron on narrow cards.
    fn commit_card_ref_pill(
        &self,
        row: CardRefRow,
        repo_id: RepoId,
        current: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> (Div, Pixels) {
        let prefix = row.id_prefix();
        let CardRefRow { item, tip } = row;
        let theme = AppTheme::current(cx);
        let ui_scale = self.ui_scale();
        let primary = theme.colors.foreground.primary;
        let secondary = theme.colors.foreground.secondary;
        // Local branches, remote branches and tags may share a display
        // name. Keep their menus and truncated-label state independent.
        let (name, key, icon, label_color, menu) = match item {
            CardRef::Branch(target) => {
                let name = target.label();
                let key = target.key();
                let (icon, color) = match &target {
                    BranchMenuTarget::Local { .. } => ("icons/git_branch.svg", primary),
                    BranchMenuTarget::Remote { .. } => ("icons/cloud.svg", secondary),
                };
                let menu = ChipMenu {
                    invoker: format!("{prefix}_ref_menu_{key}").into(),
                    kind: PopoverKind::BranchMenu { repo_id, target },
                    tooltip: "Branch actions",
                    enabled: current,
                };
                (name, key, icon, color, Some(menu))
            }
            CardRef::Stash {
                target: stash,
                show_index,
            } => {
                let index = stash.index;
                let menu = ChipMenu {
                    invoker: format!("commit_card_stash_menu_{index}").into(),
                    kind: PopoverKind::StashMenu { repo_id, stash },
                    tooltip: "Stash actions",
                    enabled: current,
                };
                (
                    if show_index {
                        format!("stash@{{{index}}}")
                    } else {
                        "Stash".to_owned()
                    },
                    format!("stash:{index}"),
                    crate::view::icons::STASH_ICON_PATH,
                    primary,
                    Some(menu),
                )
            }
            CardRef::Tag(name) => {
                let key = format!("tag:{name}");
                (name, key, "icons/tag.svg", secondary, None)
            }
        };
        let key: SharedString = key.into();
        let name: SharedString = name.into();
        let font = crate::font_preferences::current_ui_font(cx);
        let text_size = theme.ui_text(REF_TEXT_PX);
        let text_width = card_text_width(name.clone(), font.clone(), text_size, window);
        let label_width = REF_LABEL_PAD_X.to_pixels(window.rem_size()) * 2.0
            + ui_scale.px(REF_ICON_PX)
            + px(REF_LABEL_GAP_PX)
            + text_width;
        let label = div()
            .debug_selector({
                let key = key.clone();
                move || format!("{prefix}_ref_{key}")
            })
            .flex()
            .items_center()
            .gap(px(REF_LABEL_GAP_PX))
            .min_w(px(0.0))
            .px(REF_LABEL_PAD_X)
            .h_full()
            .text_size(text_size)
            .text_color(label_color)
            .whitespace_nowrap()
            .child(svg_icon(icon, secondary, ui_scale.px(REF_ICON_PX)))
            .child(
                components::TruncatedText::new(name, text_size)
                    .profile(components::TextTruncationProfile::RefLeaf)
                    .font_family(font.family)
                    .id(SharedString::from(format!("{prefix}_ref_label_{key}")))
                    // Explicit: the line is shaped in a deferred closure that
                    // never sees the label's `.text_color`.
                    .text_color(label_color)
                    .flex(components::TruncatedTextFlex::Shrink)
                    .full_text_tooltip(self.tooltip_host.clone())
                    .render(cx),
            );
        let label = label
            .id(SharedString::from(format!("{prefix}_ref_name_{key}")))
            .when_some(tip, |label, tip| {
                label
                    .control_interaction_with_help(
                        theme,
                        components::InteractionStyle::new(theme),
                        components::InteractionState::default(),
                        (!current).then(|| PREVIOUS_COMMIT_REASON.into()),
                        None,
                    )
                    .on_activate(
                        !current,
                        components::ControlActivation::Action,
                        cx.listener(move |this, e: &ClickEvent, _window, cx| {
                            if e.standard_click() {
                                this.reveal_commit_in_history(repo_id, tip.clone(), cx);
                            }
                        }),
                    )
            });
        let (badge, natural) = if let Some(menu) = menu {
            (
                self.commit_card_chip(label, false, menu, cx),
                label_width + self.commit_card_chip_chrome_width(window),
            )
        } else {
            (
                div().flex().child(
                    label
                        .h(ui_scale.px(CHIP_HEIGHT_PX))
                        .rounded(px(theme.radii.row)),
                ),
                label_width,
            )
        };
        // One spare pixel keeps rounding from cutting the last glyph.
        let natural = natural.ceil() + px(1.0);
        let badge = badge
            .debug_selector(move || format!("{prefix}_ref_badge_{key}"))
            .flex_grow(1.0)
            .flex_shrink(1.0)
            .flex_basis(natural.min(ui_scale.px(REF_PILL_MIN_WIDTH_PX)))
            .min_w(natural - text_width)
            .max_w(natural);
        (badge, natural)
    }

    /// Keep the full names beside the parents when they fit. Otherwise
    /// start a fresh line before the badges begin sharing the available width.
    fn append_commit_refs(
        &self,
        parents: Div,
        commit: &CommitId,
        repo_id: RepoId,
        current: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let Some(repo) = self.active_repo() else {
            return parents.into_any_element();
        };
        let expanded = self
            .commit_refs_expanded
            .as_ref()
            .filter(|(id, shown, _)| *id == repo_id && shown == commit);
        let limit = if expanded.is_some() {
            usize::MAX
        } else {
            MAX_REF_PILLS
        };
        let (refs, total) = commit_refs(repo, commit, limit);
        if refs.is_empty() {
            return parents.into_any_element();
        }
        let hidden = total.saturating_sub(MAX_REF_PILLS);
        let expanded = expanded.filter(|_| hidden > 0);
        let max_height = self.commit_card_ref_list_max_height(window);
        if let Some((_, _, scroll)) = expanded
            && refs.len() > MAX_WRAPPED_REFS
        {
            // Keep Show less reachable without scrolling to the last ref.
            let (toggle, _) =
                self.commit_card_refs_toggle((repo_id, commit.clone()), true, hidden, window, cx);
            let refs = refs.into_iter().map(CardRefRow::from).collect();
            let list = self.commit_card_ref_list(refs, repo_id, current, scroll, cx);
            return div()
                .flex()
                .flex_col()
                .gap(REF_GAP)
                .w_full()
                .min_w(px(0.0))
                .child(parents.child(toggle))
                .child(list.flex_none().h(max_height))
                .into_any_element();
        }
        let gap = REF_GAP.to_pixels(window.rem_size());
        let mut natural = gap * (refs.len() - 1) as f32;
        let mut list = div()
            .relative()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(REF_GAP)
            .min_w(px(0.0));
        for item in refs {
            let (badge, width) =
                self.commit_card_ref_pill(item.into(), repo_id, current, window, cx);
            natural += width;
            list = list.child(badge);
        }
        if hidden > 0 {
            let (toggle, width) = self.commit_card_refs_toggle(
                (repo_id, commit.clone()),
                expanded.is_some(),
                hidden,
                window,
                cx,
            );
            natural += gap + width;
            list = list.child(toggle);
        }
        // The parent row clips the divider when the refs begin a fresh line.
        let divider = div()
            .debug_selector(|| "commit_card_refs_divider".to_string())
            .absolute()
            .top_0()
            .left(-(gap + px(REF_DIVIDER_WIDTH_PX)) * 0.5)
            .w(px(REF_DIVIDER_WIDTH_PX))
            .h(self.ui_scale().px(CHIP_HEIGHT_PX))
            .flex()
            .items_center()
            .child(
                div()
                    .w_full()
                    .h(px(REF_DIVIDER_HEIGHT_PX))
                    .bg(AppTheme::current(cx).colors.stroke.default),
            );
        let row = parents.child(
            list.flex_basis(natural)
                .flex_grow(1.0)
                .flex_shrink(1.0)
                .child(divider),
        );
        let Some((_, _, scroll)) = expanded else {
            return row.into_any_element();
        };
        components::ScrollContainer::vertical(
            ("commit_card_refs", repo_id.0),
            ("commit_card_refs_scrollbar", repo_id.0),
            scroll.0.borrow().base_handle.clone(),
            max_height,
        )
        .debug_selector("commit_card_refs_scroll")
        .render(AppTheme::current(cx), row)
    }

    /// Leaves the message and changed files reachable in short windows.
    fn commit_card_ref_list_max_height(&self, window: &Window) -> Pixels {
        let row = self.ui_scale().px(REF_LIST_ROW_HEIGHT_PX);
        let rows = (window.viewport_size().height / 3. / row).floor();
        // Whole rows: the edge of a cut one reads as a stray line.
        row * rows.clamp(1.0, 6.0)
    }

    fn commit_card_ref_list(
        &self,
        refs: Rc<[CardRefRow]>,
        repo_id: RepoId,
        current: bool,
        scroll: &UniformListScrollHandle,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<Div> {
        let prefix = refs.first().map_or("commit_card", CardRefRow::id_prefix);
        let id = |part: &str| SharedString::from(format!("{prefix}_{part}_{}", repo_id.0));
        let list = uniform_list(
            id("ref_list"),
            refs.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                refs[range]
                    .iter()
                    .map(|row| {
                        let (badge, _) =
                            this.commit_card_ref_pill(row.clone(), repo_id, current, window, cx);
                        div()
                            .flex()
                            .items_center()
                            .w_full()
                            .h(this.ui_scale().px(REF_LIST_ROW_HEIGHT_PX))
                            .child(badge)
                    })
                    .collect()
            }),
        );
        Self::vertical_scroll_frame(
            AppTheme::current(cx),
            id("refs"),
            id("refs_scrollbar"),
            scroll,
            list,
        )
        .debug_selector(move || format!("{prefix}_refs_scroll"))
    }

    /// Show every ref on the commit or fold the list back to the first four.
    fn commit_card_refs_toggle(
        &self,
        target: (RepoId, CommitId),
        expanded: bool,
        hidden_refs: usize,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> (Stateful<Div>, Pixels) {
        let theme = AppTheme::current(cx);
        let ui_scale = self.ui_scale();
        let (label, icon, tooltip): (SharedString, _, _) = if expanded {
            (
                "Show less".into(),
                "icons/chevron_up.svg",
                "Show fewer refs",
            )
        } else {
            (
                format!("+{hidden_refs}").into(),
                "icons/chevron_down.svg",
                "Show every ref on this commit",
            )
        };
        let font = crate::font_preferences::current_ui_font(cx);
        let text_size = theme.ui_text(12.0);
        let icon_size = ui_scale.px(CHIP_CHEVRON_ICON_PX);
        let width = card_text_width(label.clone(), font, text_size, window).ceil()
            + REF_TOGGLE_SPACING.to_pixels(window.rem_size()) * 3.0
            + icon_size;
        let toggle = div()
            .id("commit_card_refs_toggle")
            .debug_selector(|| "commit_card_refs_toggle".to_string())
            .flex()
            .flex_none()
            .items_center()
            .gap(REF_TOGGLE_SPACING)
            .px(REF_TOGGLE_SPACING)
            .h(ui_scale.px(CHIP_HEIGHT_PX))
            .rounded(px(theme.radii.control))
            .text_size(text_size)
            .text_color(theme.colors.foreground.secondary)
            .control_interaction(
                components::InteractionStyle::new(theme),
                components::InteractionState::default(),
            )
            .child(label)
            .child(svg_icon(icon, theme.colors.foreground.secondary, icon_size))
            .on_activate(
                false,
                components::ControlActivation::Action,
                cx.listener(move |this, e: &ClickEvent, _window, cx| {
                    if !e.standard_click() {
                        return;
                    }
                    this.commit_refs_expanded = (!expanded)
                        .then(|| (target.0, target.1.clone(), UniformListScrollHandle::new()));
                    cx.notify();
                }),
            )
            .gitcomet_tooltip(theme, tooltip.into());
        (toggle, width)
    }

    /// The parent commits, on the row that the commit's refs join.
    fn commit_card_parents(
        &mut self,
        details: &CommitDetails,
        repo_id: RepoId,
        current: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Div {
        let theme = AppTheme::current(cx);
        let mut row = div()
            .debug_selector(|| "commit_card_ref_row".to_string())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(REF_GAP)
            .overflow_hidden()
            .pt_2()
            .border_t_1()
            .border_color(theme.colors.stroke.subtle)
            .child(
                div()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(if details.parent_ids.len() > 1 {
                        "Parents"
                    } else {
                        "Parent"
                    }),
            );
        if details.parent_ids.is_empty() {
            row = row.child(
                div()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child("none (root commit)"),
            );
        }
        for (index, parent) in details.parent_ids.iter().enumerate() {
            row = row.child(self.commit_card_sha_chip(
                ShaChip::Parent { number: index + 1 },
                repo_id,
                parent.clone(),
                current,
                cx,
            ));
        }
        row
    }

    pub(super) fn commit_details_card(
        &mut self,
        details: &CommitDetails,
        signature: Option<&gitcomet_core::domain::CommitSignature>,
        name_matches: &[std::ops::Range<usize>],
        sha_matched: bool,
        repo_id: RepoId,
        current: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<Div> {
        let theme = AppTheme::current(cx);
        let ui_scale = self.ui_scale();
        let date = self.commit_details_date_display(details);
        let relative = (details.authored_at_unix != 0).then(|| {
            crate::view::date_time::format_relative_time(
                details.authored_at_unix,
                std::time::SystemTime::now(),
            )
        });
        let when = match (relative, date.is_empty()) {
            (Some(relative), false) => format!("{relative} · {date}"),
            (Some(relative), true) => relative,
            (None, _) => date,
        };

        let display_name = commit_details_author_display_name(details).to_owned();
        let wash = crate::view::rows::query_highlight_style(theme);
        let mut name_highlights: crate::view::commit_message_text::TextHighlights = name_matches
            .iter()
            .map(|range| (range.clone(), wash))
            .collect();
        crate::text_runs::sanitize_highlights(&display_name, &mut name_highlights);

        let sha_chip = self.commit_card_sha_chip(
            ShaChip::Commit {
                find_matched: sha_matched,
            },
            repo_id,
            details.id.clone(),
            current,
            cx,
        );

        let author = div()
            .debug_selector(|| "commit_card_author".to_string())
            .flex()
            .flex_auto()
            .items_center()
            .gap_2()
            .min_w(px(0.0))
            .child(components::author_avatar(theme, ui_scale, &display_name))
            .child(
                div()
                    .flex()
                    .flex_auto()
                    .flex_col()
                    .min_w(px(0.0))
                    .child(
                        div()
                            .text_size(theme.ui_text(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .line_clamp(1)
                            .truncate()
                            .unicode_bidi(gpui::UnicodeBidi::Plaintext)
                            .child(
                                gpui::StyledText::new(display_name)
                                    .with_highlights(name_highlights),
                            ),
                    )
                    .child(
                        div()
                            .text_size(theme.ui_text(12.0))
                            .text_color(theme.colors.foreground.secondary)
                            .line_clamp(1)
                            .whitespace_nowrap()
                            .child(when),
                    ),
            );
        let badges = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .when_some(signature, |row, signature| {
                row.child(commit_details_signature_badge(theme, signature))
            })
            .child(sha_chip);
        let top = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .w_full()
            .min_w(px(0.0))
            .child(author)
            .child(badges);

        let bottom = self.commit_card_parents(details, repo_id, current, cx);
        let bottom = self.append_commit_refs(bottom, &details.id, repo_id, current, window, cx);
        let containing = self.commit_containing_refs(&details.id, repo_id, current, window, cx);

        div()
            .id("commit_details_card")
            .debug_selector(|| "commit_details_card".to_string())
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .min_w(px(0.0))
            .p_2()
            .border_1()
            .border_color(theme.colors.stroke.default)
            .rounded(px(theme.radii.panel))
            .child(top)
            .child(bottom)
            .children(containing)
    }
}

#[cfg(test)]
mod tests;
