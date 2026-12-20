use super::{
    AppTheme, ClickEvent, ConfirmDialog, DIALOG_440_WIDTH, Msg, PopoverHost, SharedString, Window,
    components, dialog_cancel_button, div,
};
use gitcomet_core::domain::{SubmodulePointer, short_commit_id};
use gitcomet_state::model::{UnpushedSubmodulesAnswer, UnpushedSubmodulesPrompt};
use gpui::prelude::*;

fn name(pointer: &SubmodulePointer) -> SharedString {
    crate::view::file_operations::path_label(&pointer.path)
}

/// One submodule is named, several are counted.
struct PromptCopy {
    title: String,
    body: String,
    push_first: String,
}

fn copy(prompt: &UnpushedSubmodulesPrompt) -> PromptCopy {
    match prompt.pointers.as_slice() {
        [pointer] => PromptCopy {
            title: format!("Push {} first?", name(pointer)),
            body: format!(
                "The commits you are pushing record {} at {}, which its remote does not have yet. Others would get a submodule commit they cannot fetch.",
                name(pointer),
                short_commit_id(pointer.commit.as_ref())
            ),
            push_first: format!("Push {} first", name(pointer)),
        },
        pointers => PromptCopy {
            title: format!("Push {} submodules first?", pointers.len()),
            body: "The commits you are pushing record submodule commits their remotes do not have yet. Others would get submodule commits they cannot fetch.".to_string(),
            push_first: "Push submodules first".to_string(),
        },
    }
}

pub(super) fn panel(
    _this: &mut PopoverHost,
    prompt: UnpushedSubmodulesPrompt,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let copy = copy(&prompt);
    let commits: Vec<SharedString> = prompt
        .pointers
        .iter()
        .map(|pointer| {
            format!(
                "{}  {}",
                pointer.path.display(),
                short_commit_id(pointer.commit.as_ref())
            )
            .into()
        })
        .collect();
    let dialog = ConfirmDialog::new(copy.title, DIALOG_440_WIDTH)
        .text(theme, copy.body)
        .file_list(theme, &commits);
    let answer = move |answer: UnpushedSubmodulesAnswer| {
        let prompt = prompt.clone();
        move |this: &mut PopoverHost,
              _: &ClickEvent,
              _: &mut Window,
              cx: &mut gpui::Context<PopoverHost>| {
            this.store.dispatch(Msg::AnswerUnpushedSubmodulesPrompt {
                prompt: prompt.clone(),
                answer,
            });
            this.close_resolved_popover(cx);
        }
    };
    let actions = div()
        .flex()
        .items_center()
        .gap_1()
        .child(
            components::Button::new("unpushed_submodules_push_anyway", "Push anyway")
                .style(components::ButtonStyle::Outlined)
                .on_click(theme, cx, answer(UnpushedSubmodulesAnswer::PushAnyway)),
        )
        .child(
            components::Button::new("unpushed_submodules_push_first", copy.push_first)
                .style(components::ButtonStyle::Filled)
                .on_click(
                    theme,
                    cx,
                    answer(UnpushedSubmodulesAnswer::PushSubmodulesFirst),
                ),
        );
    dialog.render(
        theme,
        dialog_cancel_button(
            "unpushed_submodules_cancel",
            "unpushed_submodules_cancel_hint",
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

    fn prompt(paths: &[&str]) -> UnpushedSubmodulesPrompt {
        UnpushedSubmodulesPrompt {
            generation: 1,
            repo_id: RepoId(1),
            pointers: paths
                .iter()
                .map(|path| SubmodulePointer {
                    path: PathBuf::from(path),
                    commit: CommitId("c41f9e2aaaa".into()),
                })
                .collect(),
            push: gitcomet_state::msg::RepoCommandKind::Push,
        }
    }

    #[test]
    fn one_unpushed_submodule_is_named() {
        let copy = copy(&prompt(&["fixtures/syntax_test"]));
        assert_eq!(copy.title, "Push syntax_test first?");
        assert_eq!(copy.push_first, "Push syntax_test first");
        assert!(copy.body.contains("record syntax_test at c41f9e2,"));
    }

    #[test]
    fn several_unpushed_submodules_are_counted() {
        let copy = copy(&prompt(&["a", "vendor/b"]));
        assert_eq!(copy.title, "Push 2 submodules first?");
        assert_eq!(copy.push_first, "Push submodules first");
    }
}
