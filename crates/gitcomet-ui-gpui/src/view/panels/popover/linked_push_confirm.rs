use super::*;
use crate::view::file_operations::path_label;
use gitcomet_state::model::{LinkedPushChoice, LinkedPushPrompt};

struct PromptCopy {
    title: String,
    body: String,
}

fn copy(child: &str, parent: &str) -> PromptCopy {
    PromptCopy {
        title: format!("Pull {child} and push again?"),
        body: format!(
            "Pushing {child} stopped, so {parent} was not pushed either: it records the new {child} commit, which others could not fetch yet."
        ),
    }
}

fn tab_name(this: &PopoverHost, repo_id: RepoId) -> SharedString {
    this.state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .map(|repo| path_label(&repo.spec.workdir))
        .unwrap_or_default()
}

pub(super) fn panel(
    this: &mut PopoverHost,
    prompt: LinkedPushPrompt,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let copy = copy(
        &tab_name(this, prompt.child),
        &tab_name(this, prompt.parent),
    );
    let dialog = ConfirmDialog::new(copy.title, DIALOG_440_WIDTH)
        .text(theme, copy.body)
        .command(theme, prompt.error.clone());
    let answer = move |choice: LinkedPushChoice| {
        let prompt = prompt.clone();
        move |this: &mut PopoverHost,
              _: &ClickEvent,
              _: &mut Window,
              cx: &mut gpui::Context<PopoverHost>| {
            this.store.dispatch(Msg::AnswerLinkedPushPrompt {
                prompt: prompt.clone(),
                choice,
            });
            this.close_resolved_popover(cx);
        }
    };
    let actions = div()
        .flex()
        .items_center()
        .gap_1()
        .child(
            components::Button::new("linked_push_merge", "Pull with merge")
                .style(components::ButtonStyle::Outlined)
                .on_click(theme, cx, answer(LinkedPushChoice::Merge)),
        )
        .child(
            components::Button::new("linked_push_rebase", "Pull with rebase")
                .style(components::ButtonStyle::Filled)
                .on_click(theme, cx, answer(LinkedPushChoice::Rebase)),
        );
    // Esc and Keep local both close it; the host answers Keep local then.
    let keep_local = cancel_button_labeled(
        "linked_push_keep_local",
        "linked_push_keep_local_hint",
        "Keep local",
        theme,
    )
    .on_click(theme, cx, |this, _e, window, cx| {
        this.close_popover_and_restore_focus(window, cx);
    });
    dialog.render(theme, keep_local, actions, cx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prompt_names_both_tabs() {
        let copy = copy("syntax_test", "GitComet");
        assert_eq!(copy.title, "Pull syntax_test and push again?");
        assert_eq!(
            copy.body,
            "Pushing syntax_test stopped, so GitComet was not pushed either: it records the new syntax_test commit, which others could not fetch yet."
        );
    }
}
