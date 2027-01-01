use super::{
    AppTheme, ClickEvent, ConfirmDialog, DIALOG_540_WIDTH, PopoverHost, SharedString,
    SubmoduleLeaveBehindPrompt, Window, components, dialog_cancel_button, div,
};
use crate::view::file_operations::path_label;
use crate::view::gitcomet_view_requests::{RootRequest, RootRequests as _};
use gitcomet_state::model::SubmoduleShelve;
use gpui::prelude::*;

/// One submodule is named, several are counted.
struct PromptCopy {
    title: String,
    body: String,
    stash_message: String,
    shelve_note: String,
}

fn copy(prompt: &SubmoduleLeaveBehindPrompt, parent: &str) -> PromptCopy {
    let (title, subject) = match prompt.submodules.as_slice() {
        [path] => {
            let name = path_label(path);
            (
                format!("Leave the changes in {name} behind?"),
                name.to_string(),
            )
        }
        paths => (
            format!("Leave the changes in {} submodules behind?", paths.len()),
            "each submodule".to_string(),
        ),
    };
    let stash_message = if prompt.subject.is_empty() {
        format!("Shelved while committing {parent}")
    } else {
        format!("Shelved while committing {parent}: {}", prompt.subject)
    };
    PromptCopy {
        title,
        body: format!(
            "These uncommitted changes are not part of the commit in {parent}, and are easy to forget."
        ),
        shelve_note: format!(
            "Shelve and commit: the changes to tracked files are stashed in {subject} as \"{stash_message}\"."
        ),
        stash_message,
    }
}

pub(super) fn panel(
    this: &mut PopoverHost,
    prompt: SubmoduleLeaveBehindPrompt,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let parent = this.state.repo_name(prompt.repo_id).unwrap_or_default();
    let copy = copy(&prompt, &parent);
    let paths: Vec<SharedString> = prompt
        .submodules
        .iter()
        .map(|path| path.display().to_string().into())
        .collect();
    let dialog = ConfirmDialog::new(copy.title, DIALOG_540_WIDTH)
        .text(theme, copy.body)
        .file_list(theme, &paths)
        .note(theme, copy.shelve_note);

    let SubmoduleLeaveBehindPrompt {
        repo_id,
        submodules,
        push_after_commit,
        palette_message,
        ..
    } = prompt;
    let answer = move |shelve: Option<SubmoduleShelve>| {
        let palette_message = palette_message.clone();
        move |this: &mut PopoverHost,
              _: &ClickEvent,
              window: &mut Window,
              cx: &mut gpui::Context<PopoverHost>| {
            // The palette asked: its message commits, not the form's.
            if let Some(message) = palette_message.clone() {
                this.close_popover_and_restore_focus(window, cx);
                this.commit_from_palette(repo_id, message, shelve.clone(), cx);
                return;
            }
            let root_view = this.root_view.clone();
            let request = RootRequest::CommitPastSubmoduleGuard {
                repo_id,
                push_after_commit,
                shelve: shelve.clone(),
            };
            this.close_popover_and_restore_focus(window, cx);
            cx.defer(move |cx| {
                let _ = root_view.request(request, None, cx);
            });
        }
    };
    let shelve = SubmoduleShelve {
        paths: submodules,
        message: copy.stash_message,
    };
    let actions = div()
        .flex()
        .items_center()
        .gap_1()
        .child(
            components::Button::new("submodule_leave_behind_commit", "Leave and commit")
                .style(components::ButtonStyle::Outlined)
                .on_click(theme, cx, answer(None)),
        )
        .child(
            components::Button::new("submodule_leave_behind_shelve", "Shelve and commit")
                .style(components::ButtonStyle::Filled)
                .on_click(theme, cx, answer(Some(shelve))),
        );
    dialog.render(
        theme,
        dialog_cancel_button(
            "submodule_leave_behind_cancel",
            "submodule_leave_behind_cancel_hint",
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
    use std::path::PathBuf;

    fn prompt(submodules: &[&str], subject: &str) -> SubmoduleLeaveBehindPrompt {
        SubmoduleLeaveBehindPrompt {
            repo_id: RepoId(1),
            submodules: submodules.iter().map(PathBuf::from).collect(),
            subject: subject.to_string(),
            push_after_commit: false,
            palette_message: None,
        }
    }

    #[test]
    fn one_submodule_left_behind_is_named() {
        let copy = copy(
            &prompt(&["fixtures/syntax_test"], "test: use new fixtures"),
            "GitComet",
        );
        assert_eq!(copy.title, "Leave the changes in syntax_test behind?");
        assert_eq!(
            copy.stash_message,
            "Shelved while committing GitComet: test: use new fixtures"
        );
        assert_eq!(
            copy.shelve_note,
            "Shelve and commit: the changes to tracked files are stashed in syntax_test as \"Shelved while committing GitComet: test: use new fixtures\"."
        );
    }

    #[test]
    fn several_submodules_left_behind_are_counted() {
        let copy = copy(&prompt(&["a", "vendor/b"], ""), "app");
        assert_eq!(copy.title, "Leave the changes in 2 submodules behind?");
        assert_eq!(copy.stash_message, "Shelved while committing app");
    }
}
