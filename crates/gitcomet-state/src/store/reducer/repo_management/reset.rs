use crate::model::{Loadable, RepoState};

/// Start fresh reads after opening the active tab or explicitly reloading it.
/// The caller decides which targets and HEAD-dependent caches survive.
pub(in crate::store::reducer) fn reset_repository_reads(repo_state: &mut RepoState) {
    repo_state.set_head_branch(Loadable::Loading);
    repo_state.set_detached_head_commit(None);
    repo_state.set_branches(Loadable::Loading);
    repo_state.set_tags(Loadable::NotLoaded);
    repo_state.set_remote_tags(Loadable::NotLoaded);
    repo_state.set_remotes(Loadable::Loading);
    repo_state.set_remote_branches(Loadable::Loading);
    repo_state.set_status(Loadable::Loading);
    repo_state.set_log(Loadable::Loading);
    repo_state.set_log_loading_more(false);
    repo_state.set_stashes(Loadable::NotLoaded);
    repo_state.worktree_ops.reset();
    repo_state.set_reflog(Loadable::NotLoaded);
    repo_state.set_rebase_in_progress(Loadable::Loading);
    repo_state.set_sequencer_state(Loadable::Loading);
    repo_state.set_merge_commit_message(Loadable::Loading);
    repo_state.history_state.clear_file_history();
    repo_state.diff_state.blame_path = None;
    repo_state.diff_state.blame_source = None;
    repo_state.diff_state.blame = Loadable::NotLoaded;
    repo_state.clear_retained_blame();
    repo_state.set_worktrees(Loadable::NotLoaded);
    repo_state.set_submodules(Loadable::NotLoaded);
    repo_state.set_selected_commit(None);
    repo_state.set_commit_details(Loadable::NotLoaded);
}
