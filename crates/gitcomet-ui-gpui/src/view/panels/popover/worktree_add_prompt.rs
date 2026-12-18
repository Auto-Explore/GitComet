use super::*;
use crate::kit::interaction as controls;
use gitcomet_core::domain::{Remote, RemoteBranch, Upstream};
use gitcomet_core::services::WorktreeCheckout;
use gitcomet_state::model::RepoState;
use std::path::{Path, PathBuf};

/// Why Add is off: a field still needs input, git would refuse the request, or
/// the branch is checked out at the path already, which the dialog offers to open.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum WorktreeAddBlocked {
    RepositoryClosed,
    CheckoutRequired,
    BranchNameRequired,
    FolderRequired,
    FolderInUse,
    Refused(String),
    CheckedOut(PathBuf),
}

impl WorktreeAddBlocked {
    fn disabled_reason(&self) -> Option<SharedString> {
        let reason = match self {
            Self::RepositoryClosed => OPEN_REPO_REASON,
            Self::CheckoutRequired => "Select a branch to check out.",
            Self::BranchNameRequired => "Enter a new branch name.",
            Self::FolderRequired => "Choose a folder for the worktree.",
            Self::FolderInUse => "Choose a folder that is not already a worktree.",
            Self::Refused(reason) => return Some(reason.clone().into()),
            Self::CheckedOut(_) => return None,
        };
        Some(reason.into())
    }
}

pub(super) struct WorktreeAddFields<'a> {
    pub(super) folder: &'a str,
    pub(super) source: &'a WorktreeSource,
    pub(super) create_branch: bool,
    pub(super) new_branch: &'a str,
}

impl WorktreeSource {
    pub(super) fn local(name: &str) -> Self {
        Self::Revision(format!("refs/heads/{name}"))
    }

    pub(super) fn remote(remote: &str, branch: &str) -> Self {
        Self::Remote(Upstream {
            remote: remote.to_owned(),
            branch: branch.to_owned(),
        })
    }

    pub(super) fn head_branch(repo: &RepoState) -> Self {
        match &repo.head_branch {
            Loadable::Ready(head) if head != "HEAD" => Self::local(head),
            _ => Self::Revision("HEAD".to_owned()),
        }
    }

    pub(super) fn label(&self) -> String {
        match self {
            Self::Revision(source) => branch_picker::source_label(source).to_owned(),
            Self::Remote(upstream) => {
                BranchMenuTarget::remote(upstream.remote.clone(), upstream.branch.clone()).label()
            }
        }
    }

    fn revision<'a>(&'a self, repo: &'a RepoState) -> Result<&'a str, WorktreeAddBlocked> {
        match self {
            Self::Revision(reference) => Ok(reference.trim()),
            Self::Remote(upstream) => repo
                .remote_branch(&upstream.remote, &upstream.branch)
                .map(|branch| branch.target.as_ref())
                .ok_or_else(|| {
                    WorktreeAddBlocked::Refused(format!(
                        "Remote branch '{}' is unavailable",
                        self.label()
                    ))
                }),
        }
    }
}

/// The ref the dialog starts from: the remote's default branch, preferring the
/// local branch that tracks it, then a local `main` or `master`, then HEAD's branch.
pub(super) fn default_worktree_source(repo: &RepoState) -> WorktreeSource {
    let branches = repo.branches.ready().map_or(&[][..], |b| b.as_slice());
    let remotes = repo.remotes.ready().map_or(&[][..], |r| r.as_slice());
    let remote_branches = repo.remote_branches.ready().map(|b| b.as_slice());
    let head = match &repo.head_branch {
        Loadable::Ready(head) if head != "HEAD" => Some(head.as_str()),
        _ => None,
    };
    let head_remote = head
        .and_then(|head| branches.iter().find(|branch| branch.name == head))
        .and_then(|branch| branch.upstream.as_ref())
        .map(|upstream| upstream.remote.as_str());
    if let Some((remote, default)) = preferred_remote_default(remotes, remote_branches, head_remote)
    {
        let tracking = branches.iter().find(|branch| {
            branch
                .upstream
                .as_ref()
                .is_some_and(|upstream| upstream.remote == remote && upstream.branch == default)
        });
        if let Some(tracking) = tracking {
            return WorktreeSource::local(&tracking.name);
        }
        if branches.iter().any(|branch| branch.name == default) {
            return WorktreeSource::local(default);
        }
        return WorktreeSource::remote(remote, default);
    }
    ["main", "master"]
        .into_iter()
        .find(|name| branches.iter().any(|branch| branch.name == *name))
        .or(head)
        .map_or_else(
            || WorktreeSource::Revision(String::new()),
            WorktreeSource::local,
        )
}

/// The first remote with a known default branch, as `(remote, branch)`: the one
/// HEAD's branch tracks, then `origin`, then any other. A default whose branch is
/// no longer fetched (pruned since `refs/remotes/<remote>/HEAD` was set) is skipped.
fn preferred_remote_default<'a>(
    remotes: &'a [Remote],
    remote_branches: Option<&[RemoteBranch]>,
    head_remote: Option<&str>,
) -> Option<(&'a str, &'a str)> {
    let fetched = |remote: &str, branch: &str| {
        remote_branches.is_none_or(|fetched| {
            fetched
                .iter()
                .any(|candidate| candidate.remote == remote && candidate.name == branch)
        })
    };
    let default_of = |remote: &'a Remote| {
        remote
            .default_branch
            .as_deref()
            .filter(|branch| fetched(&remote.name, branch))
            .map(|branch| (remote.name.as_str(), branch))
    };
    let named = |name: &str| {
        remotes
            .iter()
            .filter(|remote| remote.name == name)
            .find_map(default_of)
    };
    head_remote
        .and_then(named)
        .or_else(|| named("origin"))
        .or_else(|| remotes.iter().find_map(default_of))
}

fn suggested_worktree_folder(workdir: &Path, source: &WorktreeSource, new_branch: &str) -> PathBuf {
    let branch = match new_branch.trim() {
        "" => match source {
            WorktreeSource::Revision(reference) => branch_picker::source_label(reference),
            WorktreeSource::Remote(upstream) => &upstream.branch,
        },
        name => name,
    };
    let Some(base) = workdir.file_name().filter(|_| !branch.is_empty()) else {
        return workdir.to_owned();
    };
    let base = base.to_string_lossy();
    let separator = if base.ends_with('-') { "" } else { "-" };
    let suffix = branch.replace(['/', '\\'], "-");
    workdir.with_file_name(format!("{base}{separator}{suffix}"))
}

impl PopoverHost {
    pub(super) fn update_worktree_folder(&mut self, repo_id: RepoId, cx: &mut gpui::Context<Self>) {
        let current = self.worktree_path_input.read(cx).text_snapshot();
        if self.worktree_suggested_path.as_ref() != Some(&current) {
            return;
        }
        let Some(repo) = self.state.repos.iter().find(|repo| repo.id == repo_id) else {
            return;
        };
        let name = if self.worktree_add_create_branch {
            self.worktree_new_branch_input.read(cx).text()
        } else {
            ""
        };
        let folder =
            suggested_worktree_folder(&repo.spec.workdir, &self.worktree_ref_source_target, name);
        self.worktree_suggested_path = Some(self.worktree_path_input.update(cx, |input, cx| {
            input.set_text(folder.display().to_string(), cx);
            input.text_snapshot()
        }));
    }
}

/// The `git worktree add` the fields describe. A refusal shows as soon as it is
/// known, even before the folder is filled in.
pub(super) fn worktree_add_request(
    repo: &RepoState,
    open_repos: &[RepoState],
    fields: &WorktreeAddFields<'_>,
) -> Result<(PathBuf, WorktreeCheckout), WorktreeAddBlocked> {
    let folder = fields.folder.trim();
    let path = PathBuf::from(folder);
    let source = fields.source.revision(repo)?;
    let checkout = if fields.create_branch {
        new_branch_checkout(repo, source, fields)?
    } else {
        existing_checkout(repo, open_repos, source)?
    };
    if folder.is_empty() {
        return Err(WorktreeAddBlocked::FolderRequired);
    }
    if is_listed_worktree(repo, &path) {
        return Err(WorktreeAddBlocked::FolderInUse);
    }
    Ok((path, checkout))
}

/// Compared lexically: a filesystem check here would run on every render.
fn is_listed_worktree(repo: &RepoState, path: &Path) -> bool {
    let path = lexically_normalized(&repo.spec.workdir.join(path));
    path == repo.spec.workdir
        || repo
            .worktrees
            .ready()
            .is_some_and(|worktrees| worktrees.iter().any(|worktree| worktree.path == path))
}

fn lexically_normalized(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            component => normalized.push(component),
        }
    }
    normalized
}

/// Unticked with a source that is no local branch, git starts the worktree on a
/// detached HEAD.
fn checks_out_detached(repo: &RepoState, create_branch: bool, source: &WorktreeSource) -> bool {
    if create_branch {
        return false;
    }
    let WorktreeSource::Revision(source) = source else {
        return true;
    };
    let source = source.trim();
    let source = source.strip_prefix("refs/heads/").unwrap_or(source);
    !source.is_empty() && repo.branches.ready().is_some() && repo.local_branch(source).is_none()
}

fn existing_checkout(
    repo: &RepoState,
    open_repos: &[RepoState],
    source: &str,
) -> Result<WorktreeCheckout, WorktreeAddBlocked> {
    // A qualified branch name would check out detached in an existing
    // worktree. Only a new branch takes its starting point as a revision.
    let source = source.strip_prefix("refs/heads/").unwrap_or(source);
    if source.is_empty() {
        return Err(WorktreeAddBlocked::CheckoutRequired);
    }
    if let Some(at) = crate::view::worktree_checkouts::WorktreeCheckouts::new(repo, open_repos)
        .checked_out_at(repo, source)
    {
        return Err(WorktreeAddBlocked::CheckedOut(at));
    }
    Ok(WorktreeCheckout::Existing {
        reference: source.to_string(),
    })
}

/// A new branch named like the remote branch it starts from tracks that branch.
fn new_branch_checkout(
    repo: &RepoState,
    source: &str,
    fields: &WorktreeAddFields<'_>,
) -> Result<WorktreeCheckout, WorktreeAddBlocked> {
    let name = fields.new_branch.trim().to_owned();
    if name.is_empty() {
        return Err(WorktreeAddBlocked::BranchNameRequired);
    }
    if !gitcomet_core::branch_name::is_valid_branch_name(&name) {
        return Err(WorktreeAddBlocked::Refused(format!(
            "'{name}' is not a valid branch name"
        )));
    }
    if repo
        .branches
        .ready()
        .is_some_and(|branches| branches.iter().any(|branch| branch.name == name))
    {
        return Err(WorktreeAddBlocked::Refused(format!(
            "Branch '{name}' already exists"
        )));
    }
    let tracked = match fields.source {
        WorktreeSource::Remote(upstream) => (upstream.branch == name).then(|| upstream.clone()),
        WorktreeSource::Revision(_) if source.starts_with("refs/") => None,
        // The ref field also accepts a remote name typed by hand.
        WorktreeSource::Revision(_) => source
            .strip_suffix(&name)
            .and_then(|prefix| prefix.strip_suffix('/'))
            .and_then(|remote| repo.remote_branch(remote, &name))
            .map(|branch| Upstream {
                remote: branch.remote.clone(),
                branch: branch.name.clone(),
            }),
    };
    Ok(match tracked {
        Some(upstream) => WorktreeCheckout::TrackRemote { name, upstream },
        None => WorktreeCheckout::NewBranch {
            name,
            start: (!source.is_empty()).then(|| {
                if !source.starts_with("refs/") && repo.local_branch(source).is_some() {
                    format!("refs/heads/{source}")
                } else {
                    source.to_owned()
                }
            }),
        },
    })
}

fn browse_folder(
    this: &mut PopoverHost,
    repo_id: RepoId,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    cx.stop_propagation();
    let view = cx.weak_entity();
    let generation = this.menu_generation;
    let workdir = this
        .state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .map(|repo| repo.spec.workdir.clone());
    let directory = crate::view::path_prompt::existing_folder(
        this.worktree_path_input.read(cx).text(),
        workdir.as_deref(),
    );
    let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some("Select worktree folder".into()),
        directory,
    });

    window
        .spawn(cx, async move |cx| {
            let result = rx.await;
            let paths = match result {
                Ok(Ok(Some(paths))) => paths,
                Ok(Ok(None)) => return,
                Ok(Err(_)) | Err(_) => return,
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = view.update(cx, |this, cx| {
                if this.menu_generation != generation {
                    return;
                }
                this.worktree_suggested_path = None;
                this.worktree_path_input.update(cx, |input, cx| {
                    input.set_text(path.display().to_string(), cx);
                });
                cx.notify();
            });
        })
        .detach();
}

fn submit_button(theme: AppTheme, blocked: Option<&WorktreeAddBlocked>) -> components::Button {
    match blocked {
        Some(WorktreeAddBlocked::CheckedOut(_)) => {
            components::Button::new("worktree_add_open", "Open worktree")
                .separated_end_slot(super::hotkey_hint(theme, "worktree_add_open_hint", "Enter"))
        }
        _ => components::Button::new("worktree_add_go", "Add")
            .disabled_reason(blocked.and_then(WorktreeAddBlocked::disabled_reason))
            .separated_end_slot(super::hotkey_hint(theme, "worktree_add_go_hint", "Enter")),
    }
}

pub(super) fn panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    window: &Window,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let blocked = this.worktree_add_request(repo_id, cx).err();
    let submit = submit_button(theme, blocked.as_ref());
    let (refused, checked_out_at) = match blocked {
        Some(WorktreeAddBlocked::Refused(reason)) => (Some(reason), None),
        Some(WorktreeAddBlocked::CheckedOut(at)) => (None, Some(at)),
        _ => (None, None),
    };
    let checked_out = checked_out_at.map(|at| {
        format!(
            "'{}' is already checked out in {}.",
            this.worktree_ref_source_target.label(),
            at.display()
        )
    });
    // Unticked, a branch that is checked out already opens where it is.
    let create_branch = this.worktree_add_create_branch;
    let detached = this
        .state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .is_some_and(|repo| {
            checks_out_detached(repo, create_branch, &this.worktree_ref_source_target)
        });
    let ui_scale_percent = super::popover_ui_scale_percent(cx);
    let scaled_px = crate::ui_scale::scaler(ui_scale_percent);

    let ref_row = if let Some(search) = this.branch_picker_search_input.clone() {
        let is_focused = search
            .read_with(cx, |input, _| input.focus_handle())
            .is_focused(window);
        search.update(cx, |input, cx| {
            input.set_chromeless(is_focused, cx);
            input.set_leading_icon(is_focused.then_some("icons/git_branch.svg"), cx);
        });

        if is_focused {
            let query = search.read(cx).text().trim().to_string();
            let built = branch_picker::ref_rows_cached(
                this,
                branch_picker::RefRowsSpec::source_ref(),
                &query,
            );
            let names = std::rc::Rc::clone(&built.payloads);

            div().px_2().pb_1().w_full().min_w(px(0.0)).child(
                branch_picker::ref_picker_prompt(
                    search,
                    this.picker_prompt_scroll.clone(),
                    &built,
                    cx,
                )
                .tooltip_host(this.tooltip_host.clone())
                .empty_text("No matches")
                .max_height(scaled_px(branch_picker::REF_PICKER_LIST_MAX_HEIGHT_PX))
                .selected_index(this.branch_picker_selected_index)
                .render(
                    theme,
                    ui_scale_percent,
                    cx,
                    move |this, ix, _e, window, cx| {
                        let Some(name) = names.get(ix).cloned() else {
                            return;
                        };
                        this.handle_inline_branch_picker_select(name, repo_id, window, cx);
                    },
                ),
            )
        } else {
            div().px_2().pb_1().w_full().min_w(px(0.0)).child(search)
        }
    } else {
        div()
            .px_2()
            .pb_1()
            .w_full()
            .min_w(px(0.0))
            .child(this.worktree_ref_input.clone())
    };

    div()
        .flex()
        .flex_col()
        .w(scaled_px(640.0))
        .child(popover_title(theme, "Add worktree"))
        .child(super::popover_rule(theme))
        .child(
            div().px_1().py_1().child(
                checkbox_row(
                    "worktree_add_create_branch",
                    "worktree_add_create_branch",
                    "Create new branch",
                    create_branch,
                    &this.worktree_add_create_branch_focus_handle,
                    theme,
                    cx,
                )
                .on_activate(
                    false,
                    controls::ControlActivation::Action,
                    cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                        this.worktree_add_create_branch = !this.worktree_add_create_branch;
                        this.update_worktree_folder(repo_id, cx);
                        cx.notify();
                    }),
                ),
            ),
        )
        .when(create_branch, |panel| {
            panel.child(input_label(theme, "New branch name")).child(
                div()
                    .debug_selector(|| "worktree_add_new_branch".to_string())
                    .px_2()
                    .pb_1()
                    .w_full()
                    .min_w(px(0.0))
                    .child(this.worktree_new_branch_input.clone()),
            )
        })
        .child(input_label(
            theme,
            if create_branch {
                "Start from"
            } else {
                "Checkout branch"
            },
        ))
        .child(ref_row)
        .when(detached, |panel| {
            panel.child(
                div()
                    .debug_selector(|| "worktree_add_detached".to_string())
                    .px_2()
                    .pb_1()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child("Not a local branch: the worktree starts on a detached HEAD."),
            )
        })
        .child(input_label(theme, "Worktree folder"))
        .child(
            div()
                .px_2()
                .pb_1()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(this.worktree_path_input.clone()),
                )
                .child(
                    components::Button::new("worktree_browse", "Browse")
                        .focus_handle(this.worktree_browse_focus_handle.clone())
                        .style(components::ButtonStyle::Outlined)
                        .on_click(theme, cx, move |this, _e, window, cx| {
                            browse_folder(this, repo_id, window, cx);
                        }),
                ),
        )
        .when_some(checked_out, |panel, notice| {
            panel.child(
                div()
                    .debug_selector(|| "worktree_add_checked_out".to_string())
                    .px_2()
                    .pb_1()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.foreground.secondary)
                    .child(notice),
            )
        })
        .when_some(refused, |panel, reason| {
            panel.child(
                div()
                    .debug_selector(|| "worktree_add_refused".to_string())
                    .px_2()
                    .pb_1()
                    .text_size(theme.ui_text(12.0))
                    .text_color(theme.colors.status.danger.foreground)
                    .child(reason),
            )
        })
        .child(super::popover_rule(theme))
        .child(
            super::prompt_footer_row()
                .child(
                    cancel_button("worktree_add_cancel", "worktree_add_cancel_hint", theme)
                        .focus_handle(this.worktree_focus.cancel.clone())
                        .on_click(theme, cx, |this, _e, window, cx| {
                            this.dismiss_prompt_popover(window, cx);
                        }),
                )
                .child(
                    submit
                        .focus_handle(this.worktree_focus.submit.clone())
                        .style(components::ButtonStyle::Filled)
                        .on_click(theme, cx, |this, _e, _w, cx| {
                            this.submit_worktree_add(cx);
                        }),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitcomet_core::domain::{Branch, CommitId, Remote, RemoteBranch, RepoSpec, Worktree};
    use std::sync::Arc;

    fn branch(name: &str, upstream: Option<(&str, &str)>) -> Branch {
        Branch {
            name: name.to_string(),
            target: CommitId(Arc::from("1111111111111111111111111111111111111111")),
            upstream: upstream.map(|(remote, branch)| Upstream {
                remote: remote.to_string(),
                branch: branch.to_string(),
            }),
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        }
    }

    fn remote(name: &str, default_branch: Option<&str>) -> Remote {
        Remote {
            name: name.to_string(),
            url: None,
            default_branch: default_branch.map(str::to_string),
        }
    }

    fn repo(head: &str, branches: Vec<Branch>, remotes: Vec<Remote>) -> RepoState {
        let mut repo = RepoState::new_opening(
            RepoId(1),
            RepoSpec {
                workdir: PathBuf::from("/tmp/ws/main"),
            },
        );
        repo.head_branch = Loadable::Ready(head.to_string());
        repo.branches = Loadable::Ready(Arc::new(branches));
        repo.remotes = Loadable::Ready(Arc::new(remotes));
        repo
    }

    #[test]
    fn suggested_folders_are_siblings_with_a_single_branch_component() {
        let local = WorktreeSource::local("feature/login");
        let remote = WorktreeSource::remote("origin", "feature/login");
        for checkout in ["/code/Comet", "/code/Comet-"] {
            for source in [&local, &remote] {
                assert_eq!(
                    suggested_worktree_folder(Path::new(checkout), source, " "),
                    Path::new("/code/Comet-feature-login")
                );
                assert_eq!(
                    suggested_worktree_folder(Path::new(checkout), source, " fix/ä/session "),
                    Path::new("/code/Comet-fix-ä-session")
                );
            }
        }
        let no_source = WorktreeSource::Revision(String::new());
        assert_eq!(
            suggested_worktree_folder(Path::new("/code/Comet"), &no_source, ""),
            Path::new("/code/Comet")
        );
    }

    #[test]
    fn default_source_is_the_local_branch_tracking_the_remote_default() {
        let repo = repo(
            "feature",
            vec![
                branch("feature", None),
                branch("trunk", Some(("origin", "main"))),
            ],
            vec![remote("origin", Some("main"))],
        );
        assert_eq!(default_worktree_source(&repo).label(), "trunk");
    }

    #[test]
    fn default_source_is_the_remote_default_when_no_local_branch_has_it() {
        let repo = repo(
            "feature",
            vec![branch("feature", None)],
            vec![remote("origin", Some("main"))],
        );
        assert_eq!(default_worktree_source(&repo).label(), "origin/main");
    }

    #[test]
    fn default_source_prefers_the_remote_the_current_branch_tracks() {
        let repo = repo(
            "feature",
            vec![branch("feature", Some(("upstream", "feature")))],
            vec![
                remote("origin", Some("main")),
                remote("upstream", Some("develop")),
            ],
        );
        assert_eq!(default_worktree_source(&repo).label(), "upstream/develop");
    }

    #[test]
    fn default_source_falls_back_to_main_master_then_head() {
        let with_master = repo(
            "feature",
            vec![branch("feature", None), branch("master", None)],
            vec![remote("origin", None)],
        );
        assert_eq!(default_worktree_source(&with_master).label(), "master");
        let bare = repo("feature", vec![branch("feature", None)], Vec::new());
        assert_eq!(default_worktree_source(&bare).label(), "feature");
    }

    /// A repo on `main` with `origin/x` fetched and `main` also listed as a worktree.
    fn request_repo() -> RepoState {
        let mut repo = repo(
            "main",
            vec![
                branch("main", Some(("origin", "main"))),
                branch("free", None),
            ],
            vec![remote("origin", Some("main"))],
        );
        repo.remote_branches = Loadable::Ready(Arc::new(vec![RemoteBranch {
            remote: "origin".to_string(),
            name: "x".to_string(),
            target: CommitId(Arc::from("2222222222222222222222222222222222222222")),
        }]));
        repo.worktrees = Loadable::Ready(Arc::new(vec![Worktree {
            bare: false,
            path: PathBuf::from("/tmp/ws/main"),
            head: None,
            branch: Some("main".to_string()),
            detached: false,
            last_activity: None,
            missing: false,
        }]));
        repo
    }

    fn request(
        folder: &str,
        source: &str,
        create_branch: bool,
        new_branch: &str,
    ) -> Result<(PathBuf, WorktreeCheckout), WorktreeAddBlocked> {
        worktree_add_request(
            &request_repo(),
            &[],
            &WorktreeAddFields {
                folder,
                source: &WorktreeSource::Revision(source.into()),
                create_branch,
                new_branch,
            },
        )
    }

    #[test]
    fn pruned_remote_cannot_fall_back_to_an_existing_local_worktree_source() {
        let mut repo = request_repo();
        let source = WorktreeSource::remote("origin", "x");
        assert!(checks_out_detached(&repo, false, &source));
        repo.remote_branches = Loadable::Ready(Arc::new(vec![]));
        for create_branch in [false, true] {
            let request = worktree_add_request(
                &repo,
                &[],
                &WorktreeAddFields {
                    folder: "/tmp/ws/new",
                    source: &source,
                    create_branch,
                    new_branch: "x",
                },
            );
            assert!(matches!(request, Err(WorktreeAddBlocked::Refused(_))));
        }
    }

    #[test]
    fn checkout_branch_names_the_existing_branch() {
        assert_eq!(
            request("/tmp/ws/free", "free", false, "ignored"),
            Ok((
                PathBuf::from("/tmp/ws/free"),
                WorktreeCheckout::Existing {
                    reference: "free".to_string()
                }
            ))
        );
    }

    #[test]
    fn the_source_picker_keeps_branches_attached_and_tags_distinct() {
        for source in ["refs/heads/free", "refs/tags/free"] {
            let folder = "/tmp/ws/new";
            let existing = request(folder, source, false, "").unwrap().1;
            assert_eq!(
                existing,
                WorktreeCheckout::Existing {
                    reference: source
                        .strip_prefix("refs/heads/")
                        .unwrap_or(source)
                        .to_owned()
                }
            );
            assert_eq!(
                checks_out_detached(
                    &request_repo(),
                    false,
                    &WorktreeSource::Revision(source.into())
                ),
                source == "refs/tags/free"
            );
            let new = request(folder, source, true, "next").unwrap().1;
            assert_eq!(
                new,
                WorktreeCheckout::NewBranch {
                    name: "next".into(),
                    start: Some(source.into()),
                }
            );
        }
    }

    #[test]
    fn checkout_branch_offers_the_worktree_that_has_the_branch() {
        assert_eq!(
            request("/tmp/ws/again", "main", false, ""),
            Err(WorktreeAddBlocked::CheckedOut(PathBuf::from(
                "/tmp/ws/main"
            )))
        );
    }

    #[test]
    fn a_checked_out_branch_can_start_a_new_branch() {
        assert_eq!(
            request("/tmp/ws/next", "main", true, "next"),
            Ok((
                PathBuf::from("/tmp/ws/next"),
                WorktreeCheckout::NewBranch {
                    name: "next".to_string(),
                    start: Some("refs/heads/main".to_string()),
                }
            ))
        );
    }

    #[test]
    fn a_new_branch_named_like_its_remote_start_tracks_it() {
        assert_eq!(
            request("/tmp/ws/x", "origin/x", true, "x"),
            Ok((
                PathBuf::from("/tmp/ws/x"),
                WorktreeCheckout::TrackRemote {
                    name: "x".to_string(),
                    upstream: Upstream {
                        remote: "origin".to_string(),
                        branch: "x".to_string(),
                    },
                }
            ))
        );
    }

    #[test]
    fn a_differently_named_new_branch_only_starts_from_the_remote() {
        assert_eq!(
            request("/tmp/ws/y", "origin/x", true, "y"),
            Ok((
                PathBuf::from("/tmp/ws/y"),
                WorktreeCheckout::NewBranch {
                    name: "y".to_string(),
                    start: Some("origin/x".to_string()),
                }
            ))
        );
    }

    #[test]
    fn a_new_branch_requires_a_name_even_with_a_manual_folder() {
        assert_eq!(
            request("/tmp/ws/shiny", "main", true, "  "),
            Err(WorktreeAddBlocked::BranchNameRequired)
        );
    }

    #[test]
    fn a_new_branch_that_exists_is_refused() {
        assert_eq!(
            request("/tmp/ws/free", "main", true, "free"),
            Err(WorktreeAddBlocked::Refused(
                "Branch 'free' already exists".to_string()
            ))
        );
        assert_eq!(
            request("/tmp/ws/other", "main", true, " free "),
            Err(WorktreeAddBlocked::Refused(
                "Branch 'free' already exists".to_string()
            )),
            "a different folder cannot mask an existing branch"
        );
    }

    #[test]
    fn checkout_branch_offers_another_worktree_that_has_the_branch() {
        let mut repo = request_repo();
        repo.worktrees = Loadable::Ready(Arc::new(vec![Worktree {
            bare: false,
            path: PathBuf::from("/tmp/ws/held"),
            head: None,
            branch: Some("free".to_string()),
            detached: false,
            last_activity: None,
            missing: false,
        }]));
        assert_eq!(
            worktree_add_request(
                &repo,
                &[],
                &WorktreeAddFields {
                    folder: "/tmp/ws/again",
                    source: &WorktreeSource::local("free"),
                    create_branch: false,
                    new_branch: "",
                },
            ),
            Err(WorktreeAddBlocked::CheckedOut(PathBuf::from(
                "/tmp/ws/held"
            )))
        );
    }

    #[test]
    fn an_invalid_branch_name_is_refused() {
        assert_eq!(
            request("/tmp/ws/other", "main", true, "my feature"),
            Err(WorktreeAddBlocked::Refused(
                "'my feature' is not a valid branch name".to_string()
            )),
            "a valid folder cannot mask an invalid branch"
        );
        assert_eq!(
            request("/tmp/ws/x", "main", true, "a..b"),
            Err(WorktreeAddBlocked::Refused(
                "'a..b' is not a valid branch name".to_string()
            ))
        );
    }

    #[test]
    fn a_detached_head_can_be_checked_out_again() {
        let mut repo = request_repo();
        repo.head_branch = Loadable::Ready("HEAD".to_string());
        repo.worktrees = Loadable::Ready(Arc::new(vec![Worktree {
            bare: false,
            path: PathBuf::from("/tmp/ws/main"),
            head: None,
            branch: None,
            detached: true,
            last_activity: None,
            missing: false,
        }]));
        assert_eq!(
            worktree_add_request(
                &repo,
                &[],
                &WorktreeAddFields {
                    folder: "/tmp/ws/detached",
                    source: &WorktreeSource::Revision("HEAD".into()),
                    create_branch: false,
                    new_branch: "",
                },
            ),
            Ok((
                PathBuf::from("/tmp/ws/detached"),
                WorktreeCheckout::Existing {
                    reference: "HEAD".to_string()
                }
            ))
        );
    }

    #[test]
    fn relative_spellings_of_the_current_worktree_still_need_a_new_folder() {
        for folder in [".", "../main", "./sub/.."] {
            assert_eq!(
                request(folder, "free", false, ""),
                Err(WorktreeAddBlocked::FolderInUse),
                "{folder} names the current worktree"
            );
        }
        assert!(request("../sibling", "free", false, "").is_ok());
    }

    #[test]
    fn a_dangling_remote_default_is_not_preselected() {
        let mut repo = repo(
            "feature",
            vec![branch("feature", None), branch("master", None)],
            vec![remote("origin", Some("gone"))],
        );
        repo.remote_branches = Loadable::Ready(Arc::new(Vec::new()));
        assert_eq!(default_worktree_source(&repo).label(), "master");
    }

    #[test]
    fn a_refusal_shows_before_the_folder_is_filled_in() {
        assert!(matches!(
            request("", "main", true, "a..b"),
            Err(WorktreeAddBlocked::Refused(_))
        ));
        assert_eq!(
            request("", "main", false, ""),
            Err(WorktreeAddBlocked::CheckedOut(PathBuf::from(
                "/tmp/ws/main"
            ))),
            "opening the worktree that has the branch needs no folder"
        );
    }

    #[test]
    fn an_existing_worktree_folder_blocks_add() {
        assert_eq!(
            request("/tmp/ws/main", "free", false, ""),
            Err(WorktreeAddBlocked::FolderInUse),
            "the current worktree cannot be the destination"
        );
        assert_eq!(
            request("/tmp/ws/main/", "main", true, "fresh"),
            Err(WorktreeAddBlocked::FolderInUse)
        );
        assert_eq!(
            request("/tmp/ws/main", "main", true, ""),
            Err(WorktreeAddBlocked::BranchNameRequired),
            "a blank branch is incomplete even if the current folder names a branch"
        );
    }

    #[test]
    fn missing_fields_explain_what_is_required() {
        assert_eq!(
            request("  ", "main", true, "x"),
            Err(WorktreeAddBlocked::FolderRequired)
        );
        assert_eq!(
            request("/tmp/ws/z", "", false, ""),
            Err(WorktreeAddBlocked::CheckoutRequired)
        );
    }
}
