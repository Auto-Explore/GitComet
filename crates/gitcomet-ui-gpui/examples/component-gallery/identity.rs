use crate::preview::{caption, column, input, labeled, popup, row, section};
use gitcomet_core::{
    annex::parse_key,
    issue_links::IssueLinker,
    large_files::{LargeFilePointer, LargeFileState},
    lfs::{LfsOid, LfsPointer},
};
use gitcomet_state::model::RepoId;
use gitcomet_ui_gpui::gallery::{
    CommitLinkMenu, LinkTarget, interactive_commit_message, large_file_chip,
};
use gitcomet_ui_kit::{components::*, theme::AppTheme, ui_scale::UiScale};
use gpui::prelude::*;
use gpui::{Bounds, Context, Div, Entity, Pixels, SharedString, Window, div};

const MESSAGE: &str = "Update the gallery in abc1234\nSee https://example.org/review for details.";

pub struct Identity {
    input: Entity<TextInput>,
    links: Entity<CommitLinkMenu>,
    menu: Option<(LinkTarget, Bounds<Pixels>)>,
    inspected: Option<SharedString>,
}

impl Identity {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let input = input(TextInputOptions::selectable_multiline(), MESSAGE, cx);
        let (_, targets) =
            interactive_commit_message(MESSAGE, AppTheme::current(cx), 40, &IssueLinker::default());
        let view = cx.weak_entity();
        let links = cx.new(|_| {
            CommitLinkMenu::with_opener(
                input.clone(),
                RepoId(0),
                targets,
                "message-links",
                move |_, target, bounds, _, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.menu = Some((target, bounds));
                        cx.notify();
                    });
                },
            )
        });
        Self {
            input,
            links,
            menu: None,
            inspected: None,
        }
    }

    fn repo_badges(theme: AppTheme, scale: UiScale, window: &mut Window) -> Div {
        let initials = |name| repository_initials(name).into();
        let mut badges = row()
            .child(repository_initials_box(
                theme,
                scale,
                initials("Orbit"),
                true,
            ))
            .child(repository_initials_box(
                theme,
                scale,
                initials("ui-kit"),
                false,
            ))
            .child(repository_initials_box_with_color(
                theme,
                scale,
                initials("docs"),
                true,
                Some(theme.syntax.keyword),
            ));
        for (tracking, stale) in [
            (RepositoryTracking::Behind(3), false),
            (RepositoryTracking::Ahead(12), false),
            (RepositoryTracking::Diverged, false),
            (RepositoryTracking::Behind(127), true),
        ] {
            let width = repository_tracking_box_width(tracking, scale, window);
            badges = badges.child(repository_tracking_box(
                theme,
                scale,
                tracking,
                width,
                stale,
                theme.colors.surface.chrome,
            ));
        }
        badges
    }

    fn files(theme: AppTheme, scale: UiScale) -> Div {
        let lfs = LargeFilePointer::Lfs(LfsPointer {
            oid: LfsOid([1; 32]),
            size: 1024,
        });
        let annex = LargeFilePointer::Annex(parse_key("SHA256E-s3--ab.bin").unwrap());
        let file = |pointer, present, locked| {
            large_file_chip(
                theme,
                scale,
                &LargeFileState {
                    pointer,
                    in_local_store: present,
                    worktree: None,
                    lockable: locked,
                },
                locked,
            )
        };
        let mut files = div().flex().flex_col().gap_3();
        for (name, chip, counts) in [
            (
                "logo.svg",
                file(lfs.clone(), Some(true), false),
                diff_stat(theme, scale, 80, 5),
            ),
            (
                "design.psd",
                file(lfs.clone(), Some(true), true),
                diff_stat_optional(theme, scale, None, None),
            ),
            (
                "poster.png",
                file(lfs, Some(false), false),
                diff_stat_optional(theme, scale, Some(4), Some(0)),
            ),
            (
                "manual.pdf",
                file(annex, None, false),
                diff_stat_optional(theme, scale, None, Some(12)),
            ),
        ] {
            files = files.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().truncate().child(name))
                    .child(chip)
                    .child(counts),
            );
        }
        files
    }
}

impl Render for Identity {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let scale = UiScale::current(cx);
        let authors = row()
            .children(
                ["Ada Lovelace", "Lin", "坂本 花", "Zoe García"]
                    .map(|name| author_avatar(theme, scale, name)),
            )
            .child(author_avatar_sized(theme, scale.px(42.), "Ada Lovelace"));
        let badges = div()
            .flex()
            .flex_col()
            .gap_4()
            .child(labeled(theme, scale, "Authors", authors))
            .child(labeled(
                theme,
                scale,
                "Repositories",
                Self::repo_badges(theme, scale, window),
            ));
        let (styles, _) = interactive_commit_message(MESSAGE, theme, 40, &IssueLinker::default());
        self.input
            .update(cx, |input, cx| input.set_highlights(styles, cx));
        let message = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.links.clone())
            .when_some(self.inspected.clone(), |d, value| {
                d.child(caption(theme, format!("Inspected · {value}")))
            });
        let mut content = column()
            .child(section(theme, "Avatars and badges", "Compare default and custom sizes, active and inactive repositories, a color override, and fresh and stale behind counts.", badges))
            .child(section(theme, "File chips and diff counts", "The missing file uses the warning color. Optional counts keep space for each missing value.", Self::files(theme, scale)))
            .child(section(theme, "Commit links", "Click the hash or URL to inspect its target locally. Double-click to select a word, or drag to select text.", message));
        if let Some((target, anchor)) = self.menu.clone() {
            let (action, value) = match target {
                LinkTarget::Commit { commit_id } => (
                    "Inspect commit",
                    SharedString::from(commit_id.as_ref().to_owned()),
                ),
                LinkTarget::Url(url) => ("Inspect URL", url),
            };
            let inspect = ContextMenuEntry::new("inspect", action).on_select(
                theme,
                scale,
                cx,
                move |this, _, _, cx| {
                    this.inspected = Some(value.clone());
                    this.menu = None;
                    cx.notify();
                },
            );
            content = content.child(popup(anchor, window, cx, |this| this.menu = None, inspect));
        }
        content
    }
}
