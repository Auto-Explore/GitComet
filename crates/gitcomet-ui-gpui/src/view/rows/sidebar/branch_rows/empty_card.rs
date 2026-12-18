//! The dashed card an empty Worktrees / Submodules / Stashes section shows,
//! with a short pitch and, but for Stashes, a quick action: one row, three
//! lines tall (two without the action), under a single outline. The list
//! shows the same card when every section is hidden.

use super::*;
use crate::view::branch_sidebar::EmptySection;
use crate::view::commands::Command;

const EMPTY_CARD_TOP_GAP_PX: f32 = 8.0;

/// What a card's button does.
#[derive(Clone, Copy)]
enum CardAction {
    Run(Command),
    AddWorktree,
    AddSubmodule,
    /// Settings on the Sidebar page, where hidden sections come back.
    SidebarSettings,
}

/// One card: its icon and two lines, and its button's label, icon and action.
struct Card {
    icon: &'static str,
    title: &'static str,
    detail: &'static str,
    action: Option<(&'static str, &'static str, CardAction)>,
}

impl Card {
    fn of(section: EmptySection) -> Self {
        const PLUS: &str = "icons/plus.svg";
        let (icon, title, detail, action) = match section {
            EmptySection::Branches => (
                "icons/git_branch.svg",
                "No branches yet",
                "Create one to start working.",
                Some(("New branch", PLUS, CardAction::Run(Command::CreateBranch))),
            ),
            EmptySection::Remotes => (
                "icons/cloud.svg",
                "Nothing to sync with",
                "Add a remote to push and pull.",
                Some(("Add remote", PLUS, CardAction::Run(Command::AddRemote))),
            ),
            EmptySection::Worktrees => (
                WORKTREE_ICON_PATH,
                "Two branches, two folders",
                "Fix a bug beside your work.",
                Some(("New worktree", PLUS, CardAction::AddWorktree)),
            ),
            EmptySection::Submodules => (
                crate::view::icons::SUBMODULE_ICON_PATH,
                "Repositories inside repositories",
                "Track another repo in this one.",
                Some(("Add submodule", PLUS, CardAction::AddSubmodule)),
            ),
            // Stashing is offered from the header's menu and the toolbar.
            EmptySection::Stashes => (
                STASH_ICON_PATH,
                "Set changes aside",
                "Come back to them later.",
                None,
            ),
            EmptySection::AllHidden => (
                "icons/eye_off.svg",
                "Every section is hidden",
                "Show them again in Settings.",
                Some((
                    "Sidebar settings",
                    "icons/cog.svg",
                    CardAction::SidebarSettings,
                )),
            ),
        };
        Self {
            icon,
            title,
            detail,
            action,
        }
    }
}

impl SidebarPaneView {
    pub(super) fn sidebar_empty_card_row(
        this: &Self,
        ctx: &SidebarRowContext,
        ix: usize,
        section: EmptySection,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let _ = this;
        let theme = ctx.theme;
        let repo_id = ctx.repo_id;
        let Card {
            icon,
            title,
            detail,
            action,
        } = Card::of(section);
        // The row's height was chosen by whether the card has a button.
        debug_assert_eq!(action.is_some(), section.has_action());
        let row_height = ctx.row_height();
        let line = || div().w_full().flex().items_center();

        let title_line = line()
            .flex_1()
            .min_h(px(0.0))
            .gap(ctx.gap())
            .child(ctx.tree_icon_slot(icon, ctx.icon_primary, BRANCH_TREE_ICON_PX))
            .child(
                div()
                    .min_w(px(0.0))
                    .line_clamp(1)
                    .whitespace_nowrap()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.colors.foreground.primary)
                    .child(title),
            );
        // The outline's bottom edge sits inside the last slot.
        let detail_line = line()
            .h(if action.is_some() {
                row_height
            } else {
                row_height - px(1.0)
            })
            .child(div().line_clamp(1).whitespace_nowrap().child(detail));
        let action_line = action.map(|(label, button_icon, action)| {
            line().h(row_height - px(1.0)).child(
                components::Button::new(format!("empty_card_action_{}", ix), label)
                    .start_slot(ctx.svg_icon(button_icon, theme.colors.foreground.primary, 12.0))
                    .on_click(theme, cx, move |this, e, window, cx| {
                        let kind = match action {
                            CardAction::Run(command) => {
                                this.run_command(command.id(), window, cx);
                                return;
                            }
                            CardAction::SidebarSettings => {
                                cx.defer(
                                    crate::view::settings_window::open_settings_window_to_sidebar,
                                );
                                return;
                            }
                            CardAction::AddWorktree => {
                                PopoverKind::worktree(repo_id, WorktreePopoverKind::AddPrompt)
                            }
                            CardAction::AddSubmodule => {
                                PopoverKind::submodule(repo_id, SubmodulePopoverKind::AddPrompt)
                            }
                        };
                        this.open_popover_at(kind, e.position(), window, cx);
                    })
                    .w_full(),
            )
        });

        div()
            .id(("empty_section_card", ix))
            .debug_selector(move || format!("empty_section_card_{ix}"))
            .size_full()
            .px(ctx.px(ctx.content_inset + BRANCH_TREE_BASE_PAD_PX))
            // Air between the section header and the card's outline.
            .pt(ctx.px(EMPTY_CARD_TOP_GAP_PX))
            .child(
                div()
                    .size_full()
                    .px_2()
                    .flex()
                    .flex_col()
                    .border_1()
                    .border_dashed()
                    .rounded(ctx.px(6.0))
                    .border_color(theme.colors.stroke.default)
                    .text_size(theme.ui_text(13.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(title_line)
                    .child(detail_line)
                    .children(action_line),
            )
            .into_any_element()
    }
}
