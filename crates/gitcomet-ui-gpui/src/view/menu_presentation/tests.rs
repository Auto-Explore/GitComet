use super::*;
use crate::view::panes::ExplorerAction;
use crate::view::{RepoId, StatusSection};
use gitcomet_core::domain::DiffArea;

const REPO: RepoId = RepoId(1);

fn fetch() -> ContextMenuAction {
    ContextMenuAction::FetchAll { repo_id: REPO }
}

fn hosted(label: &str) -> ContextMenuAction {
    ContextMenuAction::Hosted(gitcomet_extension_api::HostedAction::new(
        label.to_owned(),
        |_| {},
    ))
}

#[test]
fn a_host_entry_looks_the_same_whatever_its_label_says() {
    // What a translation of "Delete", "Push" or "Discard" would do to an
    // entry: nothing. Colour and icon come from the icon and the action.
    let entries = [
        (Some("icons/trash.svg"), fetch()),
        (Some("icons/arrow_up.svg"), fetch()),
        (Some("icons/arrow_down.svg"), fetch()),
        (Some("icons/warning.svg"), fetch()),
        (Some("icons/copy.svg"), fetch()),
        (None, fetch()),
        (
            Some("icons/warning.svg"),
            ContextMenuAction::OpenPopover {
                kind: PopoverKind::ForcePushConfirm { repo_id: REPO },
            },
        ),
        (
            Some("icons/undo.svg"),
            ContextMenuAction::DiscardFileEdits {
                repo_id: REPO,
                path: "a.txt".into(),
            },
        ),
        (
            Some("icons/repo_tab_close.svg"),
            ContextMenuAction::CloseRepo { repo_id: REPO },
        ),
    ];
    for (icon, action) in entries {
        let english = [
            "Delete",
            "Force push",
            "Push",
            "Pull",
            "Discard",
            "Stage",
            "Copy",
        ]
        .map(|label| entry_presentation(label, icon.map(Into::into), &action, false));
        let translated = ["حذف", "Löschen", "削除", "Удалить", ""]
            .map(|label| entry_presentation(label, icon.map(Into::into), &action, false));
        for presentation in english.iter().chain(&translated) {
            assert_eq!(presentation, &english[0], "{icon:?}");
        }
    }
}

#[test]
fn icons_imply_their_tones() {
    for (icon, tone) in [
        ("icons/trash.svg", ContextMenuTone::Danger),
        ("icons/repo_tab_close.svg", ContextMenuTone::Danger),
        ("icons/warning.svg", ContextMenuTone::Warning),
        ("icons/arrow_down.svg", ContextMenuTone::Warning),
        ("icons/minus.svg", ContextMenuTone::Warning),
        ("icons/arrow_up.svg", ContextMenuTone::Success),
        ("icons/plus.svg", ContextMenuTone::Success),
        ("icons/refresh.svg", ContextMenuTone::Neutral),
        ("icons/undo.svg", ContextMenuTone::Neutral),
        ("icons/copy.svg", ContextMenuTone::Neutral),
        ("icons/cloud.svg", ContextMenuTone::Neutral),
    ] {
        assert_eq!(icon_tone(Some(icon)), tone, "{icon}");
        assert_eq!(
            entry_presentation("", Some(icon.into()), &fetch(), false),
            (ContextMenuIconSlot::Icon(icon.into()), tone),
            "{icon}"
        );
    }
    assert_eq!(icon_tone(None), ContextMenuTone::Neutral);
}

#[test]
fn actions_whose_colour_is_not_their_icons_say_so() {
    let cases = [
        (
            "icons/warning.svg",
            ContextMenuAction::OpenPopover {
                kind: PopoverKind::ForcePushConfirm { repo_id: REPO },
            },
            ContextMenuTone::Danger,
        ),
        (
            "icons/refresh.svg",
            ContextMenuAction::DiscardWorktreeChangesSelectionOrPath {
                repo_id: REPO,
                area: DiffArea::Unstaged,
                path: "a.txt".into(),
            },
            ContextMenuTone::Danger,
        ),
        (
            "icons/refresh.svg",
            ContextMenuAction::OpenPopover {
                kind: PopoverKind::DiscardFolderChangesConfirm {
                    repo_id: REPO,
                    section: StatusSection::Unstaged,
                    folder: std::path::Path::new("src").into(),
                },
            },
            ContextMenuTone::Danger,
        ),
        (
            "icons/refresh.svg",
            ContextMenuAction::ApplyWorktreePatch {
                repo_id: REPO,
                patch: "discard patch".into(),
                reverse: true,
            },
            ContextMenuTone::Danger,
        ),
        (
            "icons/undo.svg",
            ContextMenuAction::DiscardFileEdits {
                repo_id: REPO,
                path: "a.txt".into(),
            },
            ContextMenuTone::Danger,
        ),
        (
            "icons/trash.svg",
            ContextMenuAction::Explorer {
                repo_id: REPO,
                path: "a.txt".into(),
                action: ExplorerAction::Trash,
            },
            ContextMenuTone::Danger,
        ),
        (
            "icons/repo_tab_close.svg",
            ContextMenuAction::CloseRepo { repo_id: REPO },
            ContextMenuTone::Neutral,
        ),
        (
            "icons/repo_tab_close.svg",
            ContextMenuAction::OpenPopover {
                kind: PopoverKind::CloseRepoGroupConfirm(
                    crate::view::RepoGroupClose {
                        key: std::path::Path::new("/work/app/.git").into(),
                        name: "App".into(),
                        tabs: Vec::new(),
                    }
                    .into(),
                ),
            },
            ContextMenuTone::Neutral,
        ),
    ];
    for (icon, action, tone) in cases {
        assert_eq!(
            entry_presentation("", Some(icon.into()), &action, false).1,
            tone,
            "{icon}"
        );
    }
}

#[test]
fn icon_slots_come_from_the_icon_alone() {
    assert_eq!(
        entry_presentation("Copy", None, &fetch(), false),
        (ContextMenuIconSlot::None, ContextMenuTone::Neutral),
    );
    assert_eq!(
        entry_presentation("Copy", None, &fetch(), true),
        (ContextMenuIconSlot::Reserved, ContextMenuTone::Neutral),
    );
    // An icon that is not an asset path keeps the column but draws nothing;
    // the label no longer picks one.
    assert_eq!(
        entry_presentation("Pull", Some("↓".into()), &fetch(), false),
        (ContextMenuIconSlot::Reserved, ContextMenuTone::Neutral),
    );
}

#[test]
fn context_menu_icon_path_trims_and_keeps_paths_without_checking_assets() {
    // Whether the asset exists is `every_icon_path_literal_in_the_crate_loads`'s job.
    for (icon, path) in [
        ("  icons/trash.svg ", "icons/trash.svg"),
        ("icons/not_an_asset.svg", "icons/not_an_asset.svg"),
        (
            "extensions/com.example.review/icons/review.svg",
            "extensions/com.example.review/icons/review.svg",
        ),
        ("link", "icons/link.svg"),
        ("unlink", "icons/unlink.svg"),
    ] {
        assert_eq!(context_menu_icon_path(icon), Some(path), "{icon}");
    }
    assert_eq!(context_menu_icon_path("↓"), None);
}

#[test]
fn destructive_extension_entries_without_icons_keep_a_warning_cue() {
    for (label, icon) in [
        ("Remove review", "icons/trash.svg"),
        ("Delete draft", "icons/trash.svg"),
        ("Discard", "icons/refresh.svg"),
        ("Discard…", "icons/refresh.svg"),
        ("Discard changes", "icons/refresh.svg"),
        ("Force push review", "icons/warning.svg"),
    ] {
        assert_eq!(
            entry_presentation(label, None, &hosted(label), false),
            (
                ContextMenuIconSlot::Icon(icon.into()),
                ContextMenuTone::Danger
            ),
        );
    }
}

#[test]
fn extension_entries_keep_their_label_colours_until_the_api_can_say() {
    let path = "extensions/com.example.review/icons/review.svg";
    assert_eq!(
        entry_presentation(
            "Remove review",
            Some(path.into()),
            &hosted("Remove review"),
            false
        ),
        (
            ContextMenuIconSlot::Icon(path.into()),
            ContextMenuTone::Danger
        ),
    );
    assert_eq!(
        entry_presentation("Push review", None, &hosted("Push review"), false),
        (ContextMenuIconSlot::None, ContextMenuTone::Success),
    );
    assert_eq!(
        entry_presentation(
            "Pull review",
            Some("↓".into()),
            &hosted("Pull review"),
            false
        ),
        (
            ContextMenuIconSlot::Icon("icons/arrow_down.svg".into()),
            ContextMenuTone::Warning,
        ),
    );
    assert_eq!(
        entry_presentation("Copy review", None, &hosted("Copy review"), true),
        (ContextMenuIconSlot::Reserved, ContextMenuTone::Neutral),
    );
}
