//! Picker opened by the action bar's upstream badge.

use super::*;
use gitcomet_core::domain::Upstream;
use std::rc::Rc;

pub(super) const UPSTREAM_PICKER_LIST_MAX_HEIGHT_PX: f32 = components::PICKER_LIST_MAX_HEIGHT_PX;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct UpstreamTarget {
    pub(super) remote: String,
    pub(super) branch: String,
}

impl UpstreamTarget {
    fn display_name(&self) -> String {
        format!("{}/{}", self.remote, self.branch)
    }

    fn display_name_for(&self, repo: &RepoState) -> String {
        let lookup = self.display_name();
        let ambiguous = repo.remote_branches.ready().is_some_and(|branches| {
            branches.iter().any(|other| {
                (other.remote != self.remote || other.name != self.branch)
                    && format!("{}/{}", other.remote, other.name) == lookup
            })
        });
        if ambiguous {
            format!("{} / {}", self.remote, self.branch)
        } else {
            lookup
        }
    }
}

impl From<UpstreamTarget> for Upstream {
    fn from(target: UpstreamTarget) -> Self {
        Self {
            remote: target.remote,
            branch: target.branch,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum UpstreamNavTarget {
    Branch(UpstreamTarget),
    CreateNew,
    Sort(super::branch_picker_sort::BranchPickerSort),
}

fn repo_for(this: &PopoverHost, repo_id: RepoId) -> Option<&RepoState> {
    this.state.repos.iter().find(|repo| repo.id == repo_id)
}

fn current_upstream<'a>(repo: &'a RepoState, branch: &str) -> Option<&'a Upstream> {
    repo.branches
        .ready()?
        .iter()
        .find(|candidate| candidate.name == branch)?
        .upstream
        .as_ref()
}

fn pinned_target(this: &PopoverHost, repo_id: RepoId, branch: &str) -> Option<UpstreamTarget> {
    let repo = repo_for(this, repo_id)?;
    if !captured_branch_is_current(repo, branch) {
        return None;
    }
    let upstream = current_upstream(repo, branch)?;
    Some(UpstreamTarget {
        remote: upstream.remote.clone(),
        branch: upstream.branch.clone(),
    })
}

fn can_unlink(repo: &RepoState, branch: &str) -> bool {
    captured_branch_is_current(repo, branch) && current_upstream(repo, branch).is_some()
}

fn can_create_new(repo: &RepoState, branch: &str) -> bool {
    captured_branch_is_current(repo, branch) && current_upstream(repo, branch).is_none()
}

fn rows_signature(
    repo: &RepoState,
    branch: &str,
    sort: super::branch_picker_sort::BranchPickerSort,
) -> u64 {
    use std::hash::Hash;

    super::rows_cache::signature(|hasher| {
        sort.hash(hasher);
        super::rows_cache::date_bucket(std::time::SystemTime::now()).hash(hasher);
        repo.id.hash(hasher);
        branch.hash(hasher);
        repo.branches_rev.hash(hasher);
        repo.remotes_rev.hash(hasher);
        repo.remote_branches_rev.hash(hasher);
        repo.ref_metadata_rev.hash(hasher);
        repo.annex_refs_hidden.hash(hasher);
        super::rows_cache::loadable_kind(&repo.branches).hash(hasher);
        super::rows_cache::loadable_kind(&repo.remotes).hash(hasher);
        super::rows_cache::loadable_kind(&repo.remote_branches).hash(hasher);
    })
}

pub(super) fn cached(
    this: &PopoverHost,
    repo_id: RepoId,
    branch: &str,
    query: &str,
) -> Rc<super::rows_cache::CachedRows<UpstreamTarget>> {
    let Some(repo) = repo_for(this, repo_id) else {
        return super::rows_cache::CachedRows::empty();
    };
    let key = super::rows_cache::RowsCacheKey::new(
        super::rows_cache::RowsCacheOwner::Upstream,
        rows_signature(repo, branch, this.branch_picker_sort),
        query,
    )
    .with_order(components::PickerPromptOrder::Source);
    super::rows_cache::get_or_build(&this.upstream_picker_rows_cache, key, |now| {
        let Some(remote_branches) = repo.remote_branches.ready() else {
            return (Vec::new(), Vec::new(), None);
        };
        let Some(remotes) = repo.remotes.ready() else {
            return (Vec::new(), Vec::new(), None);
        };
        let current = current_upstream(repo, branch);
        let mut items = Vec::with_capacity(remote_branches.len());
        let mut targets = Vec::with_capacity(remote_branches.len());

        for remote_branch in remote_branches.iter() {
            if !remotes
                .iter()
                .any(|remote| remote.name == remote_branch.remote)
            {
                continue;
            }
            if remote_branch.name == "HEAD" || repo.hides_annex_ref(&remote_branch.name) {
                continue;
            }
            if current.is_some_and(|upstream| {
                upstream.remote == remote_branch.remote && upstream.branch == remote_branch.name
            }) {
                continue;
            }
            targets.push(UpstreamTarget {
                remote: remote_branch.remote.clone(),
                branch: remote_branch.name.clone(),
            });
        }

        let targets = this
            .branch_picker_sort
            .ordered(repo, targets, UpstreamTarget::display_name);
        let mut name_counts = rustc_hash::FxHashMap::default();
        for target in &targets {
            *name_counts.entry(target.display_name()).or_insert(0usize) += 1;
        }
        if let Some(upstream) = current {
            *name_counts
                .entry(format!("{}/{}", upstream.remote, upstream.branch))
                .or_insert(0usize) += 1;
        }
        for target in &targets {
            let lookup_name = target.display_name();
            let display_name = if name_counts.get(&lookup_name) == Some(&1) {
                lookup_name.clone()
            } else {
                format!("{} / {}", target.remote, target.branch)
            };
            items.push(branch_picker::remote_branch_row(
                repo,
                display_name,
                &lookup_name,
                now,
            ));
        }

        (items, targets, None)
    })
}

pub(super) fn nav_targets(
    this: &PopoverHost,
    repo_id: RepoId,
    branch: &str,
    query: &str,
) -> Vec<UpstreamNavTarget> {
    if this.branch_picker_sort_menu_open {
        return super::branch_picker_sort::BranchPickerSort::ALL
            .into_iter()
            .map(UpstreamNavTarget::Sort)
            .collect();
    }
    let mut targets = Vec::new();
    if let Some(target) = pinned_target(this, repo_id, branch) {
        targets.push(UpstreamNavTarget::Branch(target));
    } else if repo_for(this, repo_id).is_some_and(|repo| can_create_new(repo, branch)) {
        targets.push(UpstreamNavTarget::CreateNew);
    }
    targets.extend(
        cached(this, repo_id, branch, query)
            .filtered_payloads()
            .into_iter()
            .map(UpstreamNavTarget::Branch),
    );
    targets
}

/// A disappearing branch selection must never clamp onto a fixed action.
/// Keep explicit action selections so keyboard navigation still works without
/// matching branches. Apply this before both rendering and keyboard handling.
pub(super) fn clear_missing_branch_selection(
    selected: &mut Option<usize>,
    branch_count: usize,
    leading_action_count: usize,
) {
    if branch_count == 0 && selected.is_some_and(|index| index >= leading_action_count) {
        *selected = None;
    }
}

pub(super) fn leading_action_count(this: &PopoverHost, repo_id: RepoId, branch: &str) -> usize {
    usize::from(
        repo_for(this, repo_id)
            .is_some_and(|repo| can_unlink(repo, branch) || can_create_new(repo, branch)),
    )
}

/// Select the pinned upstream when present; otherwise select the first
/// candidate, keeping Create new neutral until the user navigates to it.
pub(super) fn initial_selected_index(
    this: &PopoverHost,
    repo_id: RepoId,
    branch: &str,
) -> Option<usize> {
    if pinned_target(this, repo_id, branch).is_some() {
        return Some(0);
    }
    let leading_actions = leading_action_count(this, repo_id, branch);
    if !cached(this, repo_id, branch, "")
        .layout
        .item_indices
        .is_empty()
    {
        Some(leading_actions)
    } else {
        None
    }
}

fn captured_branch_is_current(repo: &RepoState, branch: &str) -> bool {
    matches!(&repo.head_branch, Loadable::Ready(head) if head == branch)
        && repo
            .branches
            .ready()
            .is_some_and(|branches| branches.iter().any(|candidate| candidate.name == branch))
}

fn activate_branch(
    this: &mut PopoverHost,
    repo_id: RepoId,
    branch: &str,
    target: UpstreamTarget,
    cx: &mut gpui::Context<PopoverHost>,
) {
    let Some(repo) = repo_for(this, repo_id) else {
        this.close_popover(cx);
        return;
    };
    let target_is_live = repo
        .remotes
        .ready()
        .is_some_and(|remotes| remotes.iter().any(|remote| remote.name == target.remote))
        && repo.remote_branches.ready().is_some_and(|remote_branches| {
            remote_branches.iter().any(|candidate| {
                candidate.remote == target.remote && candidate.name == target.branch
            })
        });
    if !captured_branch_is_current(repo, branch) || !target_is_live {
        this.close_popover(cx);
        return;
    }
    if current_upstream(repo, branch).is_some_and(|upstream| {
        upstream.remote == target.remote && upstream.branch == target.branch
    }) {
        this.close_popover(cx);
        return;
    }

    this.store.dispatch(Msg::SetUpstreamBranch {
        repo_id,
        branch: branch.to_string(),
        upstream: target.into(),
    });
    this.close_popover(cx);
}

pub(super) fn activate(
    this: &mut PopoverHost,
    repo_id: RepoId,
    branch: &str,
    target: UpstreamNavTarget,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    match target {
        UpstreamNavTarget::Branch(target) => activate_branch(this, repo_id, branch, target, cx),
        UpstreamNavTarget::CreateNew => create_new(this, repo_id, branch, window, cx),
        UpstreamNavTarget::Sort(sort) => super::branch_picker_sort::apply(this, sort, window, cx),
    }
}

fn create_new(
    this: &mut PopoverHost,
    repo_id: RepoId,
    branch: &str,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    let Some(remote) = repo_for(this, repo_id).and_then(|repo| {
        can_create_new(repo, branch)
            .then(|| push_set_upstream_prompt::selected_remote(repo, "origin").unwrap_or_default())
    }) else {
        this.close_popover(cx);
        return;
    };
    this.open_popover_centered(
        PopoverKind::PushSetUpstreamPrompt {
            repo_id,
            remote,
            configure_only_for: Some(branch.to_string()),
        },
        window,
        cx,
    );
}

pub(super) fn unlink(
    this: &mut PopoverHost,
    repo_id: RepoId,
    branch: &str,
    cx: &mut gpui::Context<PopoverHost>,
) {
    let can_unlink_branch = repo_for(this, repo_id).is_some_and(|repo| can_unlink(repo, branch));
    if can_unlink_branch {
        this.store.dispatch(Msg::UnsetUpstreamBranch {
            repo_id,
            branch: branch.to_string(),
        });
    }
    this.close_popover(cx);
}

pub(super) fn panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    branch: String,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = this.theme;
    let ui_scale = super::popover_ui_scale(cx);
    let ui_scale_percent = ui_scale.percent();
    let scaled_px = crate::ui_scale::scaler(ui_scale_percent);
    let width = super::LARGE_PICKER_WIDTH;
    let can_unlink_branch = repo_for(this, repo_id).is_some_and(|repo| can_unlink(repo, &branch));
    let can_create_new_branch =
        repo_for(this, repo_id).is_some_and(|repo| can_create_new(repo, &branch));

    let mut content = div()
        .flex()
        .flex_col()
        .min_w(width.min_px(ui_scale))
        .max_w(width.max_px(ui_scale))
        .child(popover_title(
            theme,
            if can_unlink_branch {
                "Change Upstream"
            } else {
                "Set Upstream"
            },
        ))
        .child(super::popover_rule(theme))
        .child(
            div()
                .px_2()
                .pt_1()
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                .child(format!("Local branch: {branch}")),
        );

    let Some(search) = this.remote_picker_search_input.clone() else {
        return components::context_menu(
            theme,
            content.child(components::context_menu_label(
                theme,
                ui_scale,
                "Search input not initialized",
                Some(this.tooltip_host.clone()),
                cx,
            )),
        )
        .w(width.preferred_px(ui_scale));
    };
    search.update(cx, |input, cx| {
        input.set_chromeless(false, cx);
        input.set_leading_icon(Some("icons/cloud.svg"), cx);
    });
    let query = search.read(cx).text().trim().to_string();
    let built = cached(this, repo_id, &branch, &query);
    let leading_action_count = usize::from(can_unlink_branch || can_create_new_branch);
    // Tracking configuration may arrive after the picker opens. Select its
    // harmless pinned row once available, without moving a search selection.
    if query.is_empty() && this.upstream_picker_selected_index.is_none() && can_unlink_branch {
        this.upstream_picker_selected_index = Some(0);
    }
    let targets = Rc::clone(&built.payloads);
    let branch_count = built.layout.item_indices.len();
    let nav_count = branch_count + leading_action_count;
    clear_missing_branch_selection(
        &mut this.upstream_picker_selected_index,
        branch_count,
        leading_action_count,
    );
    let selected_index = this
        .upstream_picker_selected_index
        .filter(|_| nav_count > 0)
        .map(|selected| selected.min(nav_count - 1));
    let branch_selected_index = selected_index
        .and_then(|selected| selected.checked_sub(leading_action_count))
        .filter(|selected| *selected < branch_count);
    let empty_text = match repo_for(this, repo_id) {
        Some(repo)
            if matches!(repo.remotes, Loadable::Loading | Loadable::NotLoaded)
                || matches!(
                    repo.remote_branches,
                    Loadable::Loading | Loadable::NotLoaded
                ) =>
        {
            "Loading remote branches"
        }
        Some(repo)
            if matches!(repo.remotes, Loadable::Error(_))
                || matches!(repo.remote_branches, Loadable::Error(_)) =>
        {
            "Could not list remote branches"
        }
        Some(_) if !query.is_empty() => "No matching remote branches",
        Some(_) => "No remote branches",
        None => "No repository",
    };
    if let Some(target) = pinned_target(this, repo_id, &branch) {
        let repo = repo_for(this, repo_id).expect("pinned upstream has a repository");
        let item = branch_picker::remote_branch_row(
            repo,
            target.display_name_for(repo),
            &target.display_name(),
            std::time::SystemTime::now(),
        );
        let unlink_branch = branch.clone();
        let select_branch = branch.clone();
        let unlink_button = super::button_tooltip(
            components::Button::new("upstream_unlink", "")
                .style(components::ButtonStyle::Transparent)
                .focus_handle(this.upstream_unlink_focus_handle.clone())
                .start_slot(crate::view::icons::svg_icon(
                    "icons/unlink.svg",
                    theme.colors.foreground.secondary,
                    ui_scale.px(14.0),
                ))
                .on_click(theme, cx, move |this, _event, _window, cx| {
                    cx.stop_propagation();
                    unlink(this, repo_id, &unlink_branch, cx);
                })
                .debug_selector(|| "upstream_unlink".to_string()),
            this.tooltip_host.clone(),
            "Unlink upstream branch".into(),
            cx,
        );
        let row = components::picker_row(
            theme,
            ui_scale,
            &item,
            components::PickerRowSpec {
                id: "upstream_current_row".into(),
                selector_prefix: "upstream_current",
                key: components::PickerRowKey::Index(0),
                row_selector: Some("upstream_current_row".into()),
                selected: !this.branch_picker_sort_menu_open && selected_index == Some(0),
                marked: true,
                match_range: None,
                leading_icon: None,
            },
            Some(this.tooltip_host.clone()),
            cx,
        )
        .child(div().flex_none().self_start().child(unlink_button))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_click(cx.listener(move |this, _event: &ClickEvent, _window, cx| {
            activate_branch(this, repo_id, &select_branch, target.clone(), cx);
        }));
        content = content.child(
            div()
                .px_1()
                .pt_1()
                .child(
                    div()
                        .text_size(theme.ui_text(12.0))
                        .text_color(theme.colors.foreground.secondary)
                        .child("Current upstream"),
                )
                .child(row),
        );
    } else if can_create_new_branch {
        let create_branch = branch.clone();
        let create_entry = components::ContextMenuEntry::new(
            "upstream_create_new",
            components::ContextMenuText::new("Create new").max_lines(1),
        )
        .icon(components::ContextMenuIconSlot::Icon(
            "icons/plus.svg".into(),
        ))
        .selected(selected_index == Some(0))
        .tooltip_host(this.tooltip_host.clone())
        .on_select(theme, ui_scale, cx, move |this, _e, window, cx| {
            create_new(this, repo_id, &create_branch, window, cx);
        })
        .debug_selector(|| "upstream_create_new".to_string());
        content = content.child(create_entry);
    }
    if leading_action_count > 0 {
        content = content
            .child(components::context_menu_separator(theme, ui_scale))
            .child(div().h(scaled_px(4.0)));
    }

    let select_branch = branch.clone();
    let mut prompt = components::PickerPrompt::new(search, this.picker_prompt_scroll.clone())
        .query_row_trailing(super::branch_picker_sort::button(this, cx))
        .prebuilt_items(Rc::clone(&built.items), Rc::clone(&built.layout))
        .tooltip_host(this.tooltip_host.clone())
        .empty_text(empty_text)
        .max_height(scaled_px(UPSTREAM_PICKER_LIST_MAX_HEIGHT_PX))
        .selected_index(branch_selected_index)
        .marked_index(built.marked_index);
    if this.branch_picker_sort_menu_open {
        prompt = prompt.list_override(super::branch_picker_sort::menu(this, cx));
    }
    content = content.child(prompt.render(
        theme,
        ui_scale_percent,
        cx,
        move |this, ix, _e, window, cx| {
            let Some(target) = targets.get(ix).cloned() else {
                return;
            };
            activate(
                this,
                repo_id,
                &select_branch,
                UpstreamNavTarget::Branch(target),
                window,
                cx,
            );
        },
    ));

    components::context_menu(theme, content).w(width.preferred_px(ui_scale))
}
