//! The dashed card an empty Worktrees / Submodules / Stashes section shows,
//! with a short pitch and, but for Stashes, a quick action: one row, three
//! lines tall (two without the action), under a single outline.

use super::*;
use crate::view::branch_sidebar::EmptySection;
use crate::view::commands::Command;

const EMPTY_CARD_TOP_GAP_PX: f32 = 8.0;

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
        let (icon, title, detail, action) = match section {
            EmptySection::Branches => (
                "icons/git_branch.svg",
                "No branches yet",
                "Create one to start working.",
                "New branch",
            ),
            EmptySection::Remotes => (
                "icons/cloud.svg",
                "Nothing to sync with",
                "Add a remote to push and pull.",
                "Add remote",
            ),
            EmptySection::Worktrees => (
                WORKTREE_ICON_PATH,
                "Two branches, two folders",
                "Fix a bug beside your work.",
                "New worktree",
            ),
            EmptySection::Submodules => (
                "icons/box.svg",
                "Repositories inside repositories",
                "Track another repo in this one.",
                "Add submodule",
            ),
            EmptySection::Stashes => (
                STASH_ICON_PATH,
                "Set changes aside",
                "Come back to them later.",
                "",
            ),
        };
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
        let has_action = section.has_action();
        let detail_line = line()
            .h(if has_action {
                row_height
            } else {
                row_height - px(1.0)
            })
            .child(div().line_clamp(1).whitespace_nowrap().child(detail));
        let action_line = line().h(row_height - px(1.0)).child(
            components::Button::new(format!("empty_card_action_{}", ix), action)
                .start_slot(ctx.svg_icon("icons/plus.svg", theme.colors.foreground.primary, 12.0))
                .on_click(theme, cx, move |this, e, window, cx| {
                    let command = match section {
                        EmptySection::Branches => Some(Command::CreateBranch),
                        EmptySection::Remotes => Some(Command::AddRemote),
                        _ => None,
                    };
                    if let Some(command) = command {
                        this.run_command(command.id(), window, cx);
                        return;
                    }
                    let kind = match section {
                        EmptySection::Branches | EmptySection::Remotes => return,
                        EmptySection::Worktrees => {
                            PopoverKind::worktree(repo_id, WorktreePopoverKind::AddPrompt)
                        }
                        EmptySection::Submodules => {
                            PopoverKind::submodule(repo_id, SubmodulePopoverKind::AddPrompt)
                        }
                        EmptySection::Stashes => PopoverKind::StashPrompt,
                    };
                    this.open_popover_at(kind, e.position(), window, cx);
                })
                .w_full(),
        );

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
                    .when(has_action, |card| card.child(action_line)),
            )
            .into_any_element()
    }
}
