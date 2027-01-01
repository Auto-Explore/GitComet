//! The dialog's wording: row labels and the body, for each state.

use super::*;

fn window() -> gpui::WindowId {
    gpui::WindowId::from(1)
}

/// The deletes a row can stand for.
#[derive(Clone, Copy)]
enum Kind {
    Trash,
    Delete,
    RemoveWorktree,
}

/// A row as the dialog's own constructors make it, in `status`.
fn row(kind: Kind, status: DeleteStatus) -> DeleteRow {
    let sources = vec![PathBuf::from("/work/item")];
    let mut row = match kind {
        Kind::Trash => {
            DeleteRow::for_request(&Request::new(Operation::Trash { sources })).remove(0)
        }
        Kind::Delete => DeleteRow::for_request(&Request::new(Operation::DeletePermanently {
            sources,
            confirmed: true,
        }))
        .remove(0),
        Kind::RemoveWorktree => DeleteRow::for_worktree_removal(
            window(),
            &WorktreeRemovalRecord {
                id: 0,
                repo_id: gitcomet_state::model::RepoId(1),
                path: "/work/item".into(),
                status: WorktreeRemovalStatus::Running,
            },
        ),
    };
    row.status = status;
    row
}

/// The body of a close that ends the app only when it is a quit.
fn body(action: CloseDeletesAction, phase: ClosePhase, rows: Vec<DeleteRow>) -> String {
    let ends_app = action == CloseDeletesAction::QuitApp;
    CloseDeletes {
        action,
        ends_app,
        rows,
        phase,
    }
    .body()
}

/// The asking body of closing a window, the app's last one or not.
fn closing_window(last: bool, rows: Vec<DeleteRow>) -> String {
    CloseDeletes {
        action: CloseDeletesAction::CloseWindow(window()),
        ends_app: last,
        rows,
        phase: ClosePhase::Asking,
    }
    .body()
}

fn asking(rows: Vec<DeleteRow>) -> String {
    body(CloseDeletesAction::QuitApp, ClosePhase::Asking, rows)
}

fn actions() -> [CloseDeletesAction; 3] {
    [
        CloseDeletesAction::QuitApp,
        CloseDeletesAction::CloseWindow(window()),
        CloseDeletesAction::DeleteWorkspace {
            window_id: window(),
            workspace_id: gitcomet_state::session::Workspace::new(Vec::new()).id,
        },
    ]
}

use DeleteStatus::{Failed, Finished, Running, Stopped};
use Kind::{Delete, RemoveWorktree, Trash};

#[test]
fn a_row_says_what_runs_and_what_was_done() {
    for (kind, doing, done) in [
        (Trash, "Moving to Trash", "Moved to Trash"),
        (Delete, "Deleting", "Deleted"),
        (RemoveWorktree, "Removing worktree", "Removed worktree"),
    ] {
        let key = row(kind, Running).key;
        assert_eq!(key.label(Running), doing);
        assert_eq!(key.label(Finished), done);
        // The note beside the row says how it ended; the label does not
        // claim the delete happened.
        assert_eq!(key.label(Failed), doing);
        assert_eq!(key.label(Stopped), doing);
    }
}

#[test]
fn the_asking_body_says_what_the_button_does_to_what_is_listed() {
    let verbs = ["Quitting", "Closing the window", "Deleting the workspace"];
    for (action, closing) in actions().into_iter().zip(verbs) {
        let ask = |rows| body(action.clone(), ClosePhase::Asking, rows);
        assert_eq!(
            ask(vec![row(Trash, Running)]),
            format!("{closing} stops the file delete that is still running.")
        );
        assert_eq!(
            ask(vec![
                row(Trash, Running),
                row(Delete, Running),
                row(Delete, Finished)
            ]),
            format!("{closing} stops the file deletes that are still running.")
        );
        assert_eq!(
            ask(vec![row(Delete, Running), row(RemoveWorktree, Running)]),
            format!(
                "{closing} stops the file delete that is still running. \
                 The worktree removal cannot be stopped."
            )
        );
    }
    // Only what is listed and still runs is spoken of.
    assert_eq!(
        asking(vec![row(RemoveWorktree, Running), row(Trash, Failed)]),
        "The worktree removal cannot be stopped."
    );
}

#[test]
fn removals_waiting_their_turn_are_dropped_only_where_the_close_ends_the_app() {
    let removals = |n| vec![row(RemoveWorktree, Running); n];
    // The queue outlives a window that is not the last, and a deleted
    // workspace, whose window stays.
    assert_eq!(
        closing_window(false, removals(3)),
        "Worktree removals cannot be stopped."
    );
    let [_, _, delete_workspace] = actions();
    assert_eq!(
        body(delete_workspace, ClosePhase::Asking, removals(2)),
        "Worktree removals cannot be stopped."
    );

    assert_eq!(
        asking(removals(2)),
        "The worktree removal Git is running cannot be stopped. \
         Quitting drops the ones that have not started."
    );
    assert_eq!(
        closing_window(true, removals(3)),
        "The worktree removal Git is running cannot be stopped. \
         Closing the window drops the ones that have not started."
    );
    // One removal is the one Git is running: nothing waits behind it.
    assert_eq!(
        closing_window(true, removals(1)),
        "The worktree removal cannot be stopped."
    );
    assert_eq!(
        asking(removals(1)),
        "The worktree removal cannot be stopped."
    );
    // A removal that has ended is not counted.
    assert_eq!(
        asking(vec![
            row(RemoveWorktree, Running),
            row(RemoveWorktree, Finished)
        ]),
        "The worktree removal cannot be stopped."
    );

    let mut with_files = removals(2);
    with_files.push(row(Trash, Running));
    assert_eq!(
        asking(with_files.clone()),
        "Quitting stops the file delete and drops worktree removals not yet started. \
         The running one cannot be stopped."
    );
    with_files.push(row(Delete, Running));
    assert_eq!(
        closing_window(true, with_files),
        "Closing the window stops the file deletes and drops worktree removals not yet \
         started. The running one cannot be stopped."
    );
}

#[test]
fn the_stopping_body_says_what_happens_once_the_deletes_stop() {
    let then = [
        "The app quits",
        "The window closes",
        "The workspace is deleted",
    ];
    for (action, then) in actions().into_iter().zip(then) {
        assert_eq!(
            body(
                action.clone(),
                ClosePhase::Stopping,
                vec![row(Trash, Running)]
            ),
            format!("Stopping the file delete. {then} once it has stopped.")
        );
        assert_eq!(
            body(
                action,
                ClosePhase::Stopping,
                vec![
                    row(Trash, Running),
                    row(Delete, Running),
                    row(RemoveWorktree, Running)
                ]
            ),
            format!("Stopping the file deletes. {then} once they have stopped.")
        );
    }
}

#[test]
fn the_settled_body_counts_what_did_not_finish() {
    assert_eq!(
        asking(vec![row(Trash, Finished), row(RemoveWorktree, Finished)]),
        "Deleting has finished."
    );
    assert_eq!(
        asking(vec![row(Trash, Finished), row(Delete, Failed)]),
        "1 delete failed."
    );
    assert_eq!(
        asking(vec![row(RemoveWorktree, Failed), row(Delete, Failed)]),
        "2 deletes failed."
    );
    assert_eq!(asking(vec![row(Trash, Stopped)]), "1 delete was stopped.");
    assert_eq!(
        asking(vec![row(Trash, Stopped), row(Delete, Stopped)]),
        "2 deletes were stopped."
    );
    assert_eq!(
        asking(vec![row(Trash, Failed), row(Delete, Stopped)]),
        "1 delete failed and 1 was stopped."
    );
    assert_eq!(
        asking(vec![
            row(Trash, Failed),
            row(Trash, Failed),
            row(Delete, Stopped),
            row(Delete, Stopped),
            row(Delete, Finished)
        ]),
        "2 deletes failed and 2 were stopped."
    );
}
