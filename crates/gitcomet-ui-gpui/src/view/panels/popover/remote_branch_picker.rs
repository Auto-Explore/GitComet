//! Remote branch picker for a local branch: the action bar's upstream badge sets
//! its upstream, and the Pull menu pulls a remote branch into the checked-out one.

use super::picker_nav::NavRows;
use super::*;
use gitcomet_core::domain::Upstream;
use gitcomet_state::msg::BranchOp;
use std::rc::Rc;

pub(super) const REMOTE_BRANCH_PICKER_LIST_MAX_HEIGHT_PX: f32 =
    components::PICKER_LIST_MAX_HEIGHT_PX;

const REMOTE_BRANCH_GONE: &str = "The remote branch no longer exists.";
const CHECKED_OUT_BRANCH_CHANGED: &str = "The checked-out branch changed.";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct RemoteBranchTarget {
    pub(super) remote: String,
    pub(super) branch: String,
}

impl RemoteBranchTarget {
    fn display_name(&self) -> String {
        format!("{}/{}", self.remote, self.branch)
    }
}

impl From<RemoteBranchTarget> for Upstream {
    fn from(target: RemoteBranchTarget) -> Self {
        Self {
            remote: target.remote,
            branch: target.branch,
        }
    }
}

/// `CreateNew` and `Unlink` exist only for `SetUpstream`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum RemoteBranchNavTarget {
    Branch(RemoteBranchTarget),
    CreateNew,
    Unlink,
}

fn repo_for(this: &PopoverHost, repo_id: RepoId) -> Option<&RepoState> {
    this.state.repos.iter().find(|repo| repo.id == repo_id)
}

fn current_upstream<'a>(repo: &'a RepoState, branch: &str) -> Option<&'a Upstream> {
    repo.local_branch(branch)?.upstream.as_ref()
}

fn can_unlink(repo: &RepoState, branch: &str) -> bool {
    current_upstream(repo, branch).is_some()
}

fn can_create_new(repo: &RepoState, branch: &str) -> bool {
    repo.local_branch(branch)
        .is_some_and(|local| local.upstream.is_none())
}

fn rows_signature(repo: &RepoState, spec: &RemoteBranchPickerSpec) -> u64 {
    use std::hash::Hash;

    super::rows_cache::signature(|hasher| {
        repo.id.hash(hasher);
        spec.branch.hash(hasher);
        spec.purpose.hash(hasher);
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

fn live_targets(repo: &RepoState) -> Vec<RemoteBranchTarget> {
    let (Some(remote_branches), Some(remotes)) =
        (repo.remote_branches.ready(), repo.remotes.ready())
    else {
        return Vec::new();
    };
    remote_branches
        .iter()
        .filter(|remote_branch| {
            remotes
                .iter()
                .any(|remote| remote.name == remote_branch.remote)
                && remote_branch.name != "HEAD"
                && !repo.hides_annex_ref(&remote_branch.name)
        })
        .map(|remote_branch| RemoteBranchTarget {
            remote: remote_branch.remote.clone(),
            branch: remote_branch.name.clone(),
        })
        .collect()
}

/// For `SetUpstream`, the current upstream is both the first row and the marked
/// one; stable sorting keeps every other row in backend order.
fn mark_current_upstream(
    targets: &mut [RemoteBranchTarget],
    current: Option<&Upstream>,
) -> Option<usize> {
    let is_current = |target: &RemoteBranchTarget| {
        current.is_some_and(|upstream| {
            upstream.remote == target.remote && upstream.branch == target.branch
        })
    };
    targets.sort_by_key(|target| !is_current(target));
    targets
        .first()
        .filter(|target| is_current(target))
        .map(|_| 0)
}

pub(super) fn cached(
    this: &PopoverHost,
    spec: &RemoteBranchPickerSpec,
    query: &str,
) -> Rc<super::rows_cache::CachedRows<RemoteBranchTarget>> {
    let Some(repo) = repo_for(this, spec.repo_id) else {
        return super::rows_cache::CachedRows::empty();
    };
    let key = super::rows_cache::RowsCacheKey::new(
        super::rows_cache::RowsCacheOwner::RemoteBranch,
        rows_signature(repo, spec),
        query,
    );
    super::rows_cache::get_or_build(&this.remote_branch_picker_rows_cache, key, |now| {
        let mut targets = live_targets(repo);
        let marked_index = match spec.purpose {
            RemoteBranchPurpose::SetUpstream => {
                mark_current_upstream(&mut targets, current_upstream(repo, &spec.branch))
            }
            RemoteBranchPurpose::PullIntoCurrent => None,
        };
        let mut display_name_counts = rustc_hash::FxHashMap::default();
        for target in &targets {
            *display_name_counts
                .entry(target.display_name())
                .or_insert(0usize) += 1;
        }
        let items = targets
            .iter()
            .map(|target| {
                let lookup_name = target.display_name();
                let display_name = if display_name_counts.get(&lookup_name) == Some(&1) {
                    lookup_name.clone()
                } else {
                    format!("{} / {}", target.remote, target.branch)
                };
                branch_picker::remote_branch_row(repo, display_name, &lookup_name, now)
            })
            .collect();

        (items, targets, marked_index)
    })
}

/// The fixed action that leads the list, outside its scroll area.
fn leading_action(
    this: &PopoverHost,
    spec: &RemoteBranchPickerSpec,
) -> Option<RemoteBranchNavTarget> {
    match spec.purpose {
        RemoteBranchPurpose::SetUpstream => repo_for(this, spec.repo_id)
            .and_then(|repo| repo.local_branch(&spec.branch))
            .map(|local| {
                if local.upstream.is_some() {
                    RemoteBranchNavTarget::Unlink
                } else {
                    RemoteBranchNavTarget::CreateNew
                }
            }),
        RemoteBranchPurpose::PullIntoCurrent => None,
    }
}

pub(super) fn nav_targets(
    this: &PopoverHost,
    spec: &RemoteBranchPickerSpec,
    query: &str,
) -> NavRows<RemoteBranchNavTarget> {
    NavRows::rows(cached(this, spec, query), RemoteBranchNavTarget::Branch)
        .with_leading(leading_action(this, spec))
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

pub(super) fn leading_action_count(this: &PopoverHost, spec: &RemoteBranchPickerSpec) -> usize {
    usize::from(leading_action(this, spec).is_some())
}

/// The row selected when nothing is: the current upstream for `SetUpstream`,
/// never the fixed action, so an accidental Enter is not destructive; for
/// `PullIntoCurrent`, the first match once a query is typed, and none before.
fn default_selection(
    this: &PopoverHost,
    spec: &RemoteBranchPickerSpec,
    built: &super::rows_cache::CachedRows<RemoteBranchTarget>,
    query: &str,
) -> Option<usize> {
    match spec.purpose {
        RemoteBranchPurpose::SetUpstream => {
            let marked = built.marked_index.filter(|_| query.is_empty())?;
            let display_index = built.layout.display_index(marked)?;
            Some(leading_action_count(this, spec) + display_index)
        }
        RemoteBranchPurpose::PullIntoCurrent => {
            (!query.is_empty() && built.filtered_len() > 0).then_some(0)
        }
    }
}

pub(super) fn initial_selected_index(
    this: &PopoverHost,
    spec: &RemoteBranchPickerSpec,
) -> Option<usize> {
    let built = cached(this, spec, "");
    match spec.purpose {
        RemoteBranchPurpose::SetUpstream => {
            (built.filtered_len() > 0).then(|| leading_action_count(this, spec))
        }
        RemoteBranchPurpose::PullIntoCurrent => None,
    }
}

/// Whether the local branch the picker names still exists, so its upstream
/// can be set or unlinked; it need not be checked out, and the picker shows
/// which branch it changes.
pub(super) fn local_branch_exists(repo: &RepoState, branch: &str) -> bool {
    repo.local_branch(branch).is_some()
}

fn target_is_live(repo: &RepoState, target: &RemoteBranchTarget) -> bool {
    repo.remotes
        .ready()
        .is_some_and(|remotes| remotes.iter().any(|remote| remote.name == target.remote))
        && repo.remote_branch(&target.remote, &target.branch).is_some()
}

fn set_upstream(
    this: &mut PopoverHost,
    spec: &RemoteBranchPickerSpec,
    target: RemoteBranchTarget,
    cx: &mut gpui::Context<PopoverHost>,
) {
    let Some(repo) = repo_for(this, spec.repo_id) else {
        this.close_popover(cx);
        return;
    };
    if !local_branch_exists(repo, &spec.branch) || !target_is_live(repo, &target) {
        this.close_popover(cx);
        return;
    }
    if current_upstream(repo, &spec.branch).is_some_and(|upstream| {
        upstream.remote == target.remote && upstream.branch == target.branch
    }) {
        this.close_popover(cx);
        return;
    }

    this.store.dispatch(Msg::BranchOp {
        repo_id: spec.repo_id,
        op: BranchOp::SetUpstream {
            branch: spec.branch.clone(),
            upstream: target.into(),
        },
    });
    this.close_popover(cx);
}

fn pull_unavailable(
    this: &PopoverHost,
    spec: &RemoteBranchPickerSpec,
    target: &RemoteBranchTarget,
) -> Option<&'static str> {
    let Some(repo) = repo_for(this, spec.repo_id) else {
        return Some(OPEN_REPO_REASON);
    };
    if let Some(reason) = crate::view::BranchActions::new(repo, &this.state.large_file_settings)
        .pull_branch_unavailable()
    {
        return Some(reason);
    }
    if repo.head_branch.ready() != Some(&spec.branch) {
        return Some(CHECKED_OUT_BRANCH_CHANGED);
    }
    (!target_is_live(repo, target)).then_some(REMOTE_BRANCH_GONE)
}

fn pull_into_current(
    this: &mut PopoverHost,
    spec: &RemoteBranchPickerSpec,
    target: RemoteBranchTarget,
    cx: &mut gpui::Context<PopoverHost>,
) {
    let unavailable = pull_unavailable(this, spec, &target);
    this.close_popover(cx);
    if let Some(reason) = unavailable {
        this.explain_unavailable(reason, cx);
        return;
    }
    this.store.dispatch(Msg::PullBranch {
        repo_id: spec.repo_id,
        remote: target.remote,
        branch: target.branch,
    });
}

pub(super) fn activate(
    this: &mut PopoverHost,
    spec: &RemoteBranchPickerSpec,
    target: RemoteBranchNavTarget,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    match target {
        RemoteBranchNavTarget::Branch(target) => match spec.purpose {
            RemoteBranchPurpose::SetUpstream => set_upstream(this, spec, target, cx),
            RemoteBranchPurpose::PullIntoCurrent => pull_into_current(this, spec, target, cx),
        },
        RemoteBranchNavTarget::CreateNew => create_new(this, spec, window, cx),
        RemoteBranchNavTarget::Unlink => unlink(this, spec, cx),
    }
}

fn create_new(
    this: &mut PopoverHost,
    spec: &RemoteBranchPickerSpec,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    let Some(remote) = repo_for(this, spec.repo_id).and_then(|repo| {
        can_create_new(repo, &spec.branch)
            .then(|| push_set_upstream_prompt::selected_remote(repo, "origin").unwrap_or_default())
    }) else {
        this.close_popover(cx);
        return;
    };
    this.open_popover_centered(
        PopoverKind::PushSetUpstreamPrompt {
            repo_id: spec.repo_id,
            remote,
            configure_only_for: Some(spec.branch.clone()),
        },
        window,
        cx,
    );
}

pub(super) fn unlink(
    this: &mut PopoverHost,
    spec: &RemoteBranchPickerSpec,
    cx: &mut gpui::Context<PopoverHost>,
) {
    let can_unlink_branch =
        repo_for(this, spec.repo_id).is_some_and(|repo| can_unlink(repo, &spec.branch));
    if can_unlink_branch {
        this.store.dispatch(Msg::BranchOp {
            repo_id: spec.repo_id,
            op: BranchOp::UnsetUpstream {
                branch: spec.branch.clone(),
            },
        });
    }
    this.close_popover(cx);
}

fn header(this: &PopoverHost, spec: &RemoteBranchPickerSpec) -> (&'static str, String) {
    match spec.purpose {
        RemoteBranchPurpose::SetUpstream => {
            let tracked =
                repo_for(this, spec.repo_id).is_some_and(|repo| can_unlink(repo, &spec.branch));
            (
                if tracked {
                    "Change Upstream"
                } else {
                    "Set Upstream"
                },
                format!("Local branch: {}", spec.branch),
            )
        }
        RemoteBranchPurpose::PullIntoCurrent => (
            "Pull from Remote Branch",
            format!("Current branch: {}", spec.branch),
        ),
    }
}

fn empty_text(this: &PopoverHost, repo_id: RepoId, query: &str) -> &'static str {
    match repo_for(this, repo_id) {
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
    }
}

fn leading_entry(
    this: &PopoverHost,
    spec: &RemoteBranchPickerSpec,
    action: RemoteBranchNavTarget,
    selected: bool,
    theme: AppTheme,
    ui_scale: ui_scale::UiScale,
    cx: &mut gpui::Context<PopoverHost>,
) -> Option<gpui::Stateful<gpui::Div>> {
    let (id, label, icon, tone) = match action {
        RemoteBranchNavTarget::Unlink => (
            "upstream_unlink",
            "Unlink upstream branch",
            "icons/unlink.svg",
            components::ContextMenuTone::Accent,
        ),
        RemoteBranchNavTarget::CreateNew => (
            "upstream_create_new",
            "Create new",
            "icons/plus.svg",
            components::ContextMenuTone::Success,
        ),
        RemoteBranchNavTarget::Branch(_) => return None,
    };
    let spec = spec.clone();
    Some(
        components::ContextMenuEntry::new(id, components::ContextMenuText::new(label).max_lines(1))
            .icon(components::ContextMenuIconSlot::Icon(icon.into()))
            .tone(tone)
            .selected(selected)
            .tooltip_host(this.tooltip_host.clone())
            .on_select(theme, ui_scale, cx, move |this, _e, window, cx| {
                activate(this, &spec, action.clone(), window, cx);
            })
            .debug_selector(move || id.to_string()),
    )
}

pub(super) fn panel(
    this: &mut PopoverHost,
    spec: RemoteBranchPickerSpec,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let ui_scale = super::popover_ui_scale(cx);
    let ui_scale_percent = ui_scale.percent();
    let scaled_px = crate::ui_scale::scaler(ui_scale_percent);
    let width = super::LARGE_PICKER_WIDTH;
    let (title, context) = header(this, &spec);
    let leading = leading_action(this, &spec);

    let mut content = div()
        .flex()
        .flex_col()
        .min_w(width.min_px(ui_scale))
        .max_w(width.max_px(ui_scale))
        .child(popover_title(theme, title))
        .child(super::popover_rule(theme))
        .child(
            div()
                .px_2()
                .pt_1()
                .text_size(theme.ui_text(12.0))
                .text_color(theme.colors.foreground.secondary)
                // Without a leading action, keep the line with the title, apart from the field.
                .when(leading.is_none(), |line| line.pb_2())
                .child(context),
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
        input.set_chrome(components::TextInputChrome::Field, cx);
        input.set_leading_icon(Some("icons/cloud.svg"), cx);
    });
    let query = search.read(cx).text().trim().to_string();
    let built = cached(this, &spec, &query);
    let leading_action_count = usize::from(leading.is_some());
    let branch_count = built.filtered_len();
    clear_missing_branch_selection(
        &mut this.remote_branch_picker_selected_index,
        branch_count,
        leading_action_count,
    );
    if this.remote_branch_picker_selected_index.is_none() {
        // Rows can land after the picker opens; select the default row then.
        this.remote_branch_picker_selected_index = default_selection(this, &spec, &built, &query);
    }
    let selected_index = components::PickerPrompt::clamp_selection(
        this.remote_branch_picker_selected_index,
        branch_count + leading_action_count,
    );
    let branch_selected_index = selected_index
        .and_then(|selected| selected.checked_sub(leading_action_count))
        .filter(|selected| *selected < branch_count);
    if let Some(entry) = leading.and_then(|action| {
        leading_entry(
            this,
            &spec,
            action,
            selected_index == Some(0),
            theme,
            ui_scale,
            cx,
        )
    }) {
        content = content
            .child(entry)
            .child(components::context_menu_separator(theme, ui_scale))
            .child(div().h(scaled_px(4.0)));
    }

    let targets = Rc::clone(&built.payloads);
    content = content.child(
        components::PickerPrompt::new(search, this.picker_prompt_scroll.clone())
            .prebuilt_items(Rc::clone(&built.items), Rc::clone(&built.layout))
            .tooltip_host(this.tooltip_host.clone())
            .empty_text(empty_text(this, spec.repo_id, &query))
            .max_height(scaled_px(REMOTE_BRANCH_PICKER_LIST_MAX_HEIGHT_PX))
            .selected_index(branch_selected_index)
            .marked_index(built.marked_index)
            .render(
                theme,
                ui_scale_percent,
                cx,
                move |this, ix, _e, window, cx| {
                    let Some(target) = targets.get(ix).cloned() else {
                        return;
                    };
                    activate(
                        this,
                        &spec,
                        RemoteBranchNavTarget::Branch(target),
                        window,
                        cx,
                    );
                },
            ),
    );

    components::context_menu(theme, content).w(width.preferred_px(ui_scale))
}
