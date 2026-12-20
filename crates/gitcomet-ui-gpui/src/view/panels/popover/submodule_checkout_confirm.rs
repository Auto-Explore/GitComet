use super::{
    AppTheme, ClickEvent, ConfirmDialog, DIALOG_640_WIDTH, Msg, PopoverHost, SharedString, Window,
    components, dialog_cancel_button, div,
};
use gitcomet_core::domain::short_commit_id;
use gitcomet_core::submodule_checkout::{SubmoduleCheckoutPolicy, SubmoduleCheckoutRisk};
use gitcomet_state::model::{SubmoduleCheckoutOperation, SubmoduleCheckoutPrompt};
use gpui::prelude::*;

fn name(risk: &SubmoduleCheckoutRisk) -> SharedString {
    crate::view::file_operations::path_label(&risk.path)
}

fn short(commit: &gitcomet_core::domain::CommitId) -> &str {
    short_commit_id(commit.as_ref())
}

/// What the guard found across the stopped checkouts.
#[derive(Clone, Copy)]
enum AtRisk {
    Changes,
    Unreferenced,
    Both,
}

impl AtRisk {
    fn of(risks: &[SubmoduleCheckoutRisk]) -> Self {
        let changes = risks.iter().any(|risk| risk.has_inner_changes);
        let unreferenced = risks.iter().any(|risk| risk.unreferenced);
        match (changes, unreferenced) {
            (true, true) => Self::Both,
            (false, true) => Self::Unreferenced,
            _ => Self::Changes,
        }
    }
}

/// One submodule is named, several are counted.
struct PromptCopy {
    title: String,
    body: String,
    keep_work: String,
    keep_work_note: String,
    /// The answer that leaves the checkouts, and what it does; an update
    /// has none.
    keep_checkout: Option<(String, String)>,
}

fn copy(prompt: &SubmoduleCheckoutPrompt) -> PromptCopy {
    let at_risk = AtRisk::of(&prompt.risks);
    let update = matches!(
        prompt.operation,
        SubmoduleCheckoutOperation::UpdateToRecorded { .. }
    );
    let (title, body, keep_work_note) = match prompt.risks.as_slice() {
        [risk] => {
            let (name, target) = (name(risk), short(&risk.target));
            let (moving, sentence_start) = if update {
                (
                    format!("updating to {target}"),
                    format!("Updating to {target}"),
                )
            } else {
                (
                    format!("checking out {target}"),
                    format!("Checking out {target}"),
                )
            };
            let lost = match at_risk {
                AtRisk::Changes => {
                    format!("{name} has uncommitted changes that {moving} would overwrite.")
                }
                AtRisk::Unreferenced => format!(
                    "{name} is on {}, a commit no branch holds. {} would leave it reachable only from the reflog.",
                    short(&risk.checked_out),
                    sentence_start
                ),
                AtRisk::Both => format!(
                    "{name} has uncommitted changes and is on {}, a commit no branch holds. {} would lose both.",
                    short(&risk.checked_out),
                    sentence_start
                ),
            };
            let note = match at_risk {
                AtRisk::Changes => format!("the changes in {name} are stashed first."),
                AtRisk::Unreferenced => {
                    format!("a new branch in {name} keeps the commit first.")
                }
                AtRisk::Both => format!(
                    "the changes in {name} are stashed and a new branch keeps the commit first."
                ),
            };
            let title = if update {
                format!("Update {name} to the recorded commit?")
            } else {
                format!("Check out {name} at {target}?")
            };
            (title, lost, note)
        }
        risks => {
            let lost = match at_risk {
                AtRisk::Changes => {
                    "These submodules have uncommitted changes that checking out the recorded commits would overwrite."
                }
                AtRisk::Unreferenced => {
                    "These submodules are on commits no branch holds. Checking out the recorded commits would leave them reachable only from the reflog."
                }
                AtRisk::Both => {
                    "These submodules have uncommitted changes or are on commits no branch holds. Checking out the recorded commits would lose them."
                }
            };
            let note = match at_risk {
                AtRisk::Changes => "the changes in each submodule are stashed first.",
                AtRisk::Unreferenced => "a new branch in each submodule keeps its commit first.",
                AtRisk::Both => {
                    "changes are stashed and commits no branch holds are kept on new branches first."
                }
            };
            (
                format!("Check out {} submodules?", risks.len()),
                lost.to_string(),
                note.to_string(),
            )
        }
    };
    let keep = match at_risk {
        AtRisk::Changes => "Stash",
        AtRisk::Unreferenced => "Branch",
        AtRisk::Both => "Keep work",
    };
    let verb = if update { "update" } else { "check out" };
    let keep_work = format!("{keep} and {verb}");
    let keep_checkout = match (update, prompt.risks.as_slice()) {
        (true, _) => None,
        (false, [risk]) => Some((
            "Leave checkout as is".to_string(),
            format!(
                "Leave checkout as is: the other changes are discarded and {} stays at {}.",
                name(risk),
                short(&risk.checked_out)
            ),
        )),
        (false, _) => Some((
            "Leave checkouts as is".to_string(),
            "Leave checkouts as is: the other changes are discarded and the submodules stay where they are."
                .to_string(),
        )),
    };
    PromptCopy {
        title,
        body,
        keep_work_note: format!("{keep_work}: {keep_work_note}"),
        keep_work,
        keep_checkout,
    }
}

pub(super) fn panel(
    _this: &mut PopoverHost,
    prompt: SubmoduleCheckoutPrompt,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let copy = copy(&prompt);
    let moves: Vec<SharedString> = prompt
        .risks
        .iter()
        .map(|risk| {
            format!(
                "{}  {} → {}",
                risk.path.display(),
                short(&risk.checked_out),
                short(&risk.target)
            )
            .into()
        })
        .collect();
    let mut dialog = ConfirmDialog::new(copy.title, DIALOG_640_WIDTH)
        .text(theme, copy.body)
        .file_list(theme, &moves)
        .note(theme, copy.keep_work_note);
    if let Some((_, note)) = &copy.keep_checkout {
        dialog = dialog.note(theme, note.clone());
    }
    let answer = move |policy: SubmoduleCheckoutPolicy| {
        let prompt = prompt.clone();
        move |this: &mut PopoverHost,
              _: &ClickEvent,
              _: &mut Window,
              cx: &mut gpui::Context<PopoverHost>| {
            this.store.dispatch(Msg::AnswerSubmoduleCheckoutPrompt {
                prompt: prompt.clone(),
                policy,
            });
            this.close_resolved_popover(cx);
        }
    };
    let actions = div()
        .flex()
        .items_center()
        .gap_1()
        .when_some(copy.keep_checkout, |actions, (label, _)| {
            actions.child(
                components::Button::new("submodule_checkout_keep_checkout", label)
                    .style(components::ButtonStyle::Outlined)
                    .on_click(theme, cx, answer(SubmoduleCheckoutPolicy::KeepCheckout)),
            )
        })
        .child(
            components::Button::new("submodule_checkout_keep_work", copy.keep_work)
                .style(components::ButtonStyle::Filled)
                .on_click(
                    theme,
                    cx,
                    answer(SubmoduleCheckoutPolicy::KeepWorkAndCheckOut),
                ),
        );
    dialog.render(
        theme,
        dialog_cancel_button(
            "submodule_checkout_cancel",
            "submodule_checkout_cancel_hint",
            theme,
            cx,
        ),
        actions,
        cx,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::RepoId;
    use gitcomet_core::domain::CommitId;
    use std::path::PathBuf;

    fn risk(path: &str, changes: bool, unreferenced: bool) -> SubmoduleCheckoutRisk {
        SubmoduleCheckoutRisk {
            path: PathBuf::from(path),
            checked_out: CommitId("c41f9e2aaaa".into()),
            target: CommitId("a1b2c3dbbbb".into()),
            has_inner_changes: changes,
            unreferenced,
        }
    }

    fn discard(risks: Vec<SubmoduleCheckoutRisk>) -> SubmoduleCheckoutPrompt {
        SubmoduleCheckoutPrompt {
            generation: 1,
            repo_id: RepoId(1),
            operation: SubmoduleCheckoutOperation::Discard {
                paths: vec![PathBuf::from("fixtures/syntax_test")],
                target: gitcomet_core::submodule_checkout::DiscardTarget::Index,
            },
            risks,
        }
    }

    #[test]
    fn uncommitted_changes_offer_a_stash_or_leaving_the_checkout() {
        let copy = copy(&discard(vec![risk("fixtures/syntax_test", true, false)]));
        assert_eq!(copy.title, "Check out syntax_test at a1b2c3d?");
        assert_eq!(
            copy.body,
            "syntax_test has uncommitted changes that checking out a1b2c3d would overwrite."
        );
        assert_eq!(copy.keep_work, "Stash and check out");
        assert_eq!(
            copy.keep_work_note,
            "Stash and check out: the changes in syntax_test are stashed first."
        );
        assert_eq!(
            copy.keep_checkout,
            Some((
                "Leave checkout as is".to_string(),
                "Leave checkout as is: the other changes are discarded and syntax_test stays at c41f9e2."
                    .to_string()
            ))
        );
    }

    #[test]
    fn a_commit_on_no_branch_offers_to_keep_it_on_one() {
        let copy = copy(&discard(vec![risk("fixtures/syntax_test", false, true)]));
        assert_eq!(
            copy.body,
            "syntax_test is on c41f9e2, a commit no branch holds. Checking out a1b2c3d would leave it reachable only from the reflog."
        );
        assert_eq!(copy.keep_work, "Branch and check out");
    }

    #[test]
    fn several_submodules_are_counted() {
        let copy = copy(&discard(vec![
            risk("a", true, false),
            risk("vendor/b", false, true),
        ]));
        assert_eq!(copy.title, "Check out 2 submodules?");
        assert_eq!(copy.keep_work, "Keep work and check out");
        assert_eq!(
            copy.keep_checkout.map(|(label, _)| label).as_deref(),
            Some("Leave checkouts as is")
        );
        assert_eq!(
            copy.keep_work_note,
            "Keep work and check out: changes are stashed and commits no branch holds are kept on new branches first."
        );
    }

    #[test]
    fn an_update_has_no_parent_only_answer() {
        let mut update = discard(vec![risk("fixtures/syntax_test", true, true)]);
        update.operation = SubmoduleCheckoutOperation::UpdateToRecorded {
            path: PathBuf::from("fixtures/syntax_test"),
        };
        let copy = copy(&update);
        assert_eq!(copy.title, "Update syntax_test to the recorded commit?");
        assert_eq!(
            copy.body,
            "syntax_test has uncommitted changes and is on c41f9e2, a commit no branch holds. Updating to a1b2c3d would lose both."
        );
        assert_eq!(copy.keep_work, "Keep work and update");
        assert!(copy.keep_checkout.is_none());
    }
}
