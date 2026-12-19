#![expect(
    clippy::disallowed_methods,
    reason = "checks whether a submodule is checked out while its menu is built"
)]
use super::*;
use gitcomet_core::domain::{Submodule, SubmoduleStatus, SubmoduleSync};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct SubmoduleMenuState {
    pub(super) open_path: Option<std::path::PathBuf>,
    pub(super) status: Option<SubmoduleStatus>,
    /// How the checkout stands, for the status line the sidebar row shows.
    pub(super) sync: Option<SubmoduleSync>,
    /// Listed inside another submodule, which the guarded update does not
    /// reach.
    pub(super) nested: bool,
    pub(super) can_open: bool,
    pub(super) show_load: bool,
}

impl SubmoduleMenuState {
    pub(super) fn disabled_reason(&self) -> Option<SharedString> {
        (!self.can_open).then_some(
            match self.status {
                _ if self.show_load => "Load the submodule first",
                Some(SubmoduleStatus::MissingMapping) => {
                    "This submodule is missing from .gitmodules."
                }
                Some(SubmoduleStatus::MergeConflict) => "Resolve the submodule conflict first.",
                _ => "Resolve its status first",
            }
            .into(),
        )
    }
}

fn fallback_submodule_initialized(path: Option<&std::path::Path>) -> bool {
    path.is_some_and(|path| path.join(".git").exists())
}

pub(super) fn menu_state(
    this: &PopoverHost,
    repo_id: RepoId,
    path: &std::path::Path,
) -> SubmoduleMenuState {
    state_and_listing(this, repo_id, path).0
}

fn state_and_listing<'a>(
    this: &'a PopoverHost,
    repo_id: RepoId,
    path: &std::path::Path,
) -> (SubmoduleMenuState, Option<&'a Submodule>) {
    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id);
    let open_path = repo.map(|repo| repo.spec.workdir.join(path));
    let listed = repo
        .and_then(|repo| repo.submodules.ready())
        .and_then(|submodules| submodules.iter().find(|submodule| submodule.path == path));
    let status = listed.map(|submodule| submodule.status);
    let sync = listed.and_then(|submodule| submodule.sync);
    let nested = listed.is_some_and(|submodule| submodule.nested);

    let fallback_initialized = fallback_submodule_initialized(open_path.as_deref());
    let initialized = status.map_or(
        fallback_initialized,
        crate::view::repo_open::submodule_can_open,
    );
    let show_load = matches!(status, Some(SubmoduleStatus::NotInitialized))
        || (status.is_none() && !fallback_initialized);
    let can_open = open_path.is_some() && initialized;

    let state = SubmoduleMenuState {
        open_path,
        status,
        sync,
        nested,
        can_open,
        show_load,
    };
    (state, listed)
}

/// The menu's status line, in the sidebar row's words ("2 ahead",
/// "Changes").
pub(super) fn status_label(state: &SubmoduleMenuState) -> Option<SharedString> {
    crate::view::submodule_state::submodule_state(state.status?, state.sync)
        .map(|state| state.menu_line)
}

/// A first-level checkout off its recorded commit goes back through the
/// guarded update, which asks before it overwrites work in it.
fn update_to_recorded_entry(
    state: &SubmoduleMenuState,
    repo_id: RepoId,
    path: &std::path::Path,
) -> Option<ContextMenuItem> {
    (state.status == Some(SubmoduleStatus::HeadMismatch) && !state.nested).then(|| {
        ContextMenuItem::Entry {
            label: "Update to recorded commit".into(),
            icon: Some("icons/arrow_down_to_line.svg".into()),
            shortcut: Some("U".into()),
            disabled_reason: None,
            action: Box::new(ContextMenuAction::UpdateSubmoduleToRecorded {
                repo_id,
                path: path.to_path_buf(),
            }),
        }
    })
}

/// What a status means for the submodule, under its name in the menu.
fn status_description(status: Option<SubmoduleStatus>) -> Option<&'static str> {
    match status? {
        SubmoduleStatus::NotInitialized => Some("Not cloned or checked out yet."),
        SubmoduleStatus::HeadMismatch => {
            Some("Its checked-out commit differs from the one this repository records.")
        }
        SubmoduleStatus::MergeConflict => Some("Its pointer is in a merge conflict."),
        SubmoduleStatus::MissingMapping => Some("Not listed in .gitmodules."),
        SubmoduleStatus::UpToDate | SubmoduleStatus::Unknown(_) => None,
    }
}

/// The menu a submodule popover shows; the others are dialogs and pickers.
pub(super) fn menu_model(
    this: &PopoverHost,
    repo_id: RepoId,
    kind: &SubmodulePopoverKind,
) -> Option<ContextMenuModel> {
    match kind {
        SubmodulePopoverKind::SectionMenu => Some(super::submodule_section::model(repo_id)),
        SubmodulePopoverKind::Menu { path } => Some(model(this, repo_id, path)),
        SubmodulePopoverKind::AddPrompt
        | SubmodulePopoverKind::ChangePointerPrompt { .. }
        | SubmodulePopoverKind::TrustConfirm
        | SubmodulePopoverKind::OpenPicker
        | SubmodulePopoverKind::RemovePicker
        | SubmodulePopoverKind::RemoveConfirm { .. } => None,
    }
}

/// A submodule's menu: what its status means, using it (open, load or check
/// out the recorded commit, change the pointer), finding it on disk, copying
/// it, and removing it.
pub(super) fn model(
    this: &PopoverHost,
    repo_id: RepoId,
    path: &std::path::Path,
) -> ContextMenuModel {
    let (state, listed) = state_and_listing(this, repo_id, path);
    let mut items = vec![ContextMenuItem::Header("Submodule".into())];
    items.push(ContextMenuItem::Label(
        components::ContextMenuText::path_single_line(path.display().to_string()),
    ));
    if let Some(status_label) = status_label(&state) {
        items.push(ContextMenuItem::Label(status_label.into()));
    }
    if let Some(description) = status_description(state.status) {
        items.push(ContextMenuItem::Description(description.into()));
    }
    items.push(ContextMenuItem::Separator);

    items.push(ContextMenuItem::Entry {
        label: "Open submodule".into(),
        icon: Some(crate::view::icons::SUBMODULE_ICON_PATH.into()),
        shortcut: Some("O".into()),
        disabled_reason: state.disabled_reason(),
        action: Box::new(ContextMenuAction::OpenRepo {
            path: state.open_path.clone().unwrap_or_default(),
        }),
    });
    // Why nothing in the submodule's folder can be opened yet.

    items.extend(update_to_recorded_entry(&state, repo_id, path));
    // Loading runs `git submodule update --init` for this path, which also
    // moves a nested mismatched checkout back to the recorded commit.
    let load_label = match state.status {
        Some(SubmoduleStatus::HeadMismatch) if state.nested => Some("Check out recorded commit"),
        _ if state.show_load => Some("Load submodule"),
        _ => None,
    };
    if let Some(label) = load_label {
        items.push(ContextMenuItem::Entry {
            label: label.into(),
            icon: Some("icons/arrow_down_to_line.svg".into()),
            shortcut: Some("L".into()),
            disabled_reason: None,
            action: Box::new(ContextMenuAction::LoadSubmodule {
                repo_id,
                path: path.to_path_buf(),
            }),
        });
    }

    items.push(ContextMenuItem::Entry {
        label: "Change pointer".into(),
        icon: Some("icons/swap.svg".into()),
        shortcut: None,
        disabled_reason: state.disabled_reason(),
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::submodule(
                repo_id,
                SubmodulePopoverKind::ChangePointerPrompt {
                    path: path.to_path_buf(),
                },
            ),
        }),
    });

    if let Some(open_path) = state.open_path.clone() {
        items.push(ContextMenuItem::Separator);
        if this.external_editor_available() {
            items.push(ContextMenuItem::Entry {
                label: "Open in code editor".into(),
                icon: Some("icons/code.svg".into()),
                shortcut: Some(crate::kit::components::secondary_shortcut("Shift+E").into()),
                disabled_reason: state.disabled_reason(),
                action: Box::new(ContextMenuAction::OpenInCodeEditor {
                    repo_id: None,
                    path: open_path.clone(),
                }),
            });
        }
        items.push(ContextMenuItem::Entry {
            label: "Reveal in file manager".into(),
            icon: Some("icons/folder.svg".into()),
            shortcut: None,
            disabled_reason: state.disabled_reason(),
            action: Box::new(ContextMenuAction::OpenRepositoryLocation { path: open_path }),
        });
    }

    items.push(ContextMenuItem::Separator);
    items.push(ContextMenuItem::Entry {
        label: "Copy path".into(),
        icon: Some("icons/copy.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::copy_text(
            "Submodule path",
            path.display().to_string(),
        )),
    });
    if let Some(url) = listed.and_then(|submodule| submodule.url.as_deref()) {
        items.push(ContextMenuItem::Entry {
            label: "Copy URL".into(),
            icon: Some("icons/link.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::copy_text(
                "Submodule URL",
                url.to_owned(),
            )),
        });
    }
    if let Some(submodule) =
        listed.filter(|submodule| submodule.recorded_head.as_ref().bytes().any(|b| b != b'0'))
    {
        items.push(ContextMenuItem::Entry {
            label: ShaKind::Recorded.label().into(),
            icon: Some("icons/copy.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ShaKind::Recorded.action(submodule.recorded_head.clone())),
        });
    }

    let extension_slot = items.len();
    items.push(ContextMenuItem::Separator);
    items.push(ContextMenuItem::Entry {
        label: "Remove".into(),
        icon: Some("icons/trash.svg".into()),
        shortcut: None,
        disabled_reason: None,
        action: Box::new(ContextMenuAction::OpenPopover {
            kind: PopoverKind::submodule(
                repo_id,
                SubmodulePopoverKind::RemoveConfirm {
                    path: path.to_path_buf(),
                },
            ),
        }),
    });

    ContextMenuModel::new(items).with_extension_slot(extension_slot)
}
