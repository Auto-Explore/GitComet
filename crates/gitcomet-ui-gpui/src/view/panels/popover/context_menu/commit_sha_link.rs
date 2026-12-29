use super::*;

/// A commit's actions. `edit_message` adds editing its message, for the
/// commit the details pane shows; the entry is disabled with the reason when
/// the message cannot be edited, the same rule the details pane follows.
pub(super) fn model(
    this: &PopoverHost,
    repo_id: RepoId,
    commit_id: &CommitId,
    edit_message: bool,
) -> ContextMenuModel {
    let edit = edit_message.then(|| {
        let availability = this
            .state
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .and_then(|repo| match &repo.history_state.commit_details {
                Loadable::Ready(details) if &details.id == commit_id => Some(
                    crate::view::panels::commit_reword_availability(repo, details),
                ),
                _ => None,
            });
        match availability {
            None => EditEntry::Blocked("The commit is still loading".into()),
            Some(availability) => match availability.blocker {
                Some(blocker) => EditEntry::Blocked(blocker.into()),
                None => EditEntry::Available {
                    published_on: availability.published_on,
                    rewrites_in_bare: availability.rewrites_in_bare,
                },
            },
        }
    });
    model_with(repo_id, commit_id, edit)
}

/// Whether "Edit commit message" can run, and what its tooltip says.
#[derive(Debug)]
enum EditEntry {
    /// The reason it cannot, worded for the tooltip.
    Blocked(SharedString),
    /// The upstream that already has the commit, if any, and what a bare
    /// repository's edit rewrites where it is.
    Available {
        published_on: Option<String>,
        rewrites_in_bare: Option<String>,
    },
}

fn model_with(repo_id: RepoId, commit_id: &CommitId, edit: Option<EditEntry>) -> ContextMenuModel {
    let mut items = vec![
        ContextMenuItem::Header("Commit".into()),
        ContextMenuItem::Label(commit_id.as_ref().to_owned().into()),
        ContextMenuItem::Separator,
    ];
    let mut tooltips = FxHashMap::default();
    if let Some(edit) = edit {
        let (disabled, tooltip): (bool, SharedString) = match edit {
            EditEntry::Blocked(reason) => (true, reason),
            EditEntry::Available {
                rewrites_in_bare: Some(target),
                ..
            } => (
                false,
                format!(
                    "Edit the message in place. This repository is bare, so updating \
                     it rewrites {target} here straight away."
                )
                .into(),
            ),
            EditEntry::Available {
                published_on: Some(upstream),
                ..
            } => (
                false,
                format!(
                    "Edit the message in place. {upstream} already has this commit, \
                     so updating it needs a force push."
                )
                .into(),
            ),
            EditEntry::Available { .. } => (false, "Edit the message in place".into()),
        };
        let disabled_reason = if disabled {
            Some(tooltip)
        } else {
            tooltips.insert(items.len(), tooltip);
            None
        };
        items.push(ContextMenuItem::Entry {
            label: "Edit commit message".into(),
            icon: Some("icons/pencil.svg".into()),
            shortcut: None,
            disabled_reason,
            action: Box::new(ContextMenuAction::EditCommitMessage {
                repo_id,
                commit_id: commit_id.clone(),
            }),
        });
    }
    items.extend([
        ContextMenuItem::Entry {
            label: "Reveal commit".into(),
            icon: Some("icons/link.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::RevealHistoryCommit {
                repo_id,
                commit_id: commit_id.clone(),
            }),
        },
        ContextMenuItem::Entry {
            label: "Start file browsing".into(),
            icon: Some("icons/history.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ContextMenuAction::BrowseRepositoryAtCommit {
                repo_id,
                commit_id: commit_id.clone(),
            }),
        },
        ContextMenuItem::Entry {
            label: "Copy to clipboard".into(),
            icon: Some("icons/copy.svg".into()),
            shortcut: None,
            disabled_reason: None,
            action: Box::new(ShaKind::Commit.action(commit_id.clone())),
        },
    ]);
    ContextMenuModel::new(items).with_entry_tooltips(tooltips)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_offers_revealing_and_browsing() {
        let commit_id = CommitId("deadbeef".into());
        let model = model_with(RepoId(3), &commit_id, None);

        assert_eq!(
            model.entry_labels(),
            vec!["Reveal commit", "Start file browsing", "Copy to clipboard"]
        );
        // The id is shown so a reference in prose can be checked before acting.
        assert!(model.items.iter().any(|item| matches!(
            item,
            ContextMenuItem::Label(label) if label.as_ref() == "deadbeef"
        )));
    }

    #[test]
    fn entries_carry_the_repo_and_commit_they_act_on() {
        let commit_id = CommitId("deadbeef".into());
        let model = model_with(RepoId(3), &commit_id, None);
        let actions = model
            .items
            .iter()
            .filter_map(|item| match item {
                ContextMenuItem::Entry { action, .. } => Some(action.as_ref()),
                _ => None,
            })
            .collect::<Vec<_>>();

        assert!(matches!(
            actions[0],
            ContextMenuAction::RevealHistoryCommit { repo_id, commit_id }
                if *repo_id == RepoId(3) && commit_id.as_ref() == "deadbeef"
        ));
        assert!(matches!(
            actions[1],
            ContextMenuAction::BrowseRepositoryAtCommit { repo_id, commit_id }
                if *repo_id == RepoId(3) && commit_id.as_ref() == "deadbeef"
        ));
        assert!(matches!(
            actions[2],
            ContextMenuAction::CopyCommitSha { kind: ShaKind::Commit, commit_id } if commit_id.as_ref() == "deadbeef"
        ));
    }

    /// The shown commit's menu leads with editing its message, disabled with
    /// the reason when it cannot be edited.
    #[test]
    fn the_edit_entry_says_why_it_is_off_or_what_it_does() {
        let commit_id = CommitId("deadbeef".into());
        let entry = |edit| {
            let model = model_with(RepoId(3), &commit_id, Some(edit));
            let (ix, disabled) = model
                .items
                .iter()
                .enumerate()
                .find_map(|(ix, item)| match item {
                    ContextMenuItem::Entry {
                        label,
                        disabled_reason,
                        ..
                    } if label.as_ref() == "Edit commit message" => {
                        Some((ix, disabled_reason.is_some()))
                    }
                    _ => None,
                })
                .expect("the edit entry");
            assert_eq!(model.entry_labels()[0], "Edit commit message");
            (disabled, model.tooltip(ix).unwrap().to_string())
        };
        assert_eq!(
            entry(EditEntry::Blocked("A merge after this commit".into())),
            (true, "A merge after this commit".to_owned())
        );
        assert_eq!(
            entry(EditEntry::Available {
                published_on: None,
                rewrites_in_bare: None,
            }),
            (false, "Edit the message in place".to_owned())
        );
        assert!(
            entry(EditEntry::Available {
                published_on: Some("origin/main".into()),
                rewrites_in_bare: None,
            })
            .1
            .contains("origin/main already has this commit")
        );
        // A bare repository's own branch is rewritten first, whatever the
        // upstream has.
        assert!(
            entry(EditEntry::Available {
                published_on: Some("origin/main".into()),
                rewrites_in_bare: Some("main".into()),
            })
            .1
            .contains("rewrites main here straight away")
        );
    }
}
