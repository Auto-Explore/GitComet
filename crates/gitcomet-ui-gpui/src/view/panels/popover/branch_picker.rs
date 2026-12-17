use super::*;
use std::rc::Rc;

const LOCAL_SECTION: &str = "Local Branches";
const REMOTE_SECTION: &str = "Remote Branches";

/// What activating a row in the branch picker does. Shared with the branch
/// search input, whose subscription is generic over a single payload type and
/// also serves the delete picker, the create-branch source field and the
/// worktree-add ref field — those always produce [`Ref`](Self::Ref).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum BranchPickerNavTarget {
    /// A ref name: check it out, or fill in the field that asked for a ref.
    Ref(String),
    /// A remote-tracking branch; checking it out needs a local branch name.
    RemoteBranch { remote: String, branch: String },
    /// Create (and check out) a branch with this name.
    CreateBranch(String),
    /// The nth entry of the row menu floating over the picker, which takes the
    /// arrow keys while it is up.
    RowAction(usize),
}

pub(super) struct BranchRows {
    pub(super) items: Vec<components::PickerPromptItem>,
    pub(super) rows: Vec<BranchPickerNavTarget>,
    /// Index of the checked-out branch **before filtering** — `PickerPrompt`
    /// compares `marked_index` against the pre-filter index.
    pub(super) marked_index: Option<usize>,
}

/// True for the action-bar branch badge's checkout picker, which renders
/// sectioned rows with metadata and a create row rather than a plain list.
/// Shared with the keyboard side so the rendered list and the Enter list are
/// gated by the very same condition.
pub(super) fn is_checkout_picker(this: &PopoverHost) -> bool {
    matches!(
        this.popover,
        Some(PopoverKind::BranchPicker {
            purpose: BranchPickerPurpose::Checkout
        })
    )
}

/// Author / relative date / summary parts for `refname`, when ref metadata has
/// loaded. These form the row's secondary line. All non-searchable: filtering is
/// by branch name, so typing an author name must not pull in unrelated branches.
fn metadata_parts(
    repo: &RepoState,
    refname: &str,
    now: std::time::SystemTime,
) -> Vec<components::PickerPromptItemPart> {
    let Loadable::Ready(metadata) = &repo.ref_metadata else {
        // Still loading: no detail line yet rather than a placeholder that would
        // be replaced a moment later.
        return Vec::new();
    };
    let Some(entry) = metadata.get(refname) else {
        if metadata.is_empty() {
            // A backend without ref metadata latches an empty map rather than an
            // error (`ref_metadata_loaded`), and the trait documents that callers
            // fall back to name-only rows. Every row claiming "no commits" would
            // be a worse answer than no detail line at all.
            return Vec::new();
        }
        // Metadata did load and this ref simply has none: say so rather than
        // dropping the line, so one branch does not leave a short row in a list
        // of tall ones.
        return vec![
            components::PickerPromptItemPart::new("No commits found")
                .searchable(false)
                .tooltip(false),
        ];
    };

    let mut parts = Vec::new();
    let mut push = |text: String| {
        if text.is_empty() {
            return;
        }
        if !parts.is_empty() {
            parts.push(components::PickerPromptItemPart::separator("  •  "));
        }
        // Fixed-width and never squeezed, so there is no truncation for a
        // tooltip to reveal.
        parts.push(
            components::PickerPromptItemPart::new(text)
                .searchable(false)
                .flexible(false)
                .tooltip(false),
        );
    };

    push(entry.author.clone());
    push(crate::view::date_time::format_relative_time(
        entry.committed_at,
        now,
    ));

    if !entry.summary.is_empty() {
        if !parts.is_empty() {
            parts.push(components::PickerPromptItemPart::separator("  •  "));
        }
        // Last and flexible, so the summary is what gives way when the row is
        // narrower than the whole detail line.
        parts.push(
            components::PickerPromptItemPart::new(entry.summary.clone())
                .searchable(false)
                .profile(components::TextTruncationProfile::End),
        );
    }

    parts
}

fn branch_row(
    repo: &RepoState,
    display_name: String,
    lookup_name: &str,
    icon: &'static str,
    section: &'static str,
    now: std::time::SystemTime,
) -> components::PickerPromptItem {
    // The ref name is the row's title; who touched it last and what they said is
    // supporting detail on a second, quieter line.
    let item = components::PickerPromptItem::from_parts([components::PickerPromptItemPart::new(
        display_name,
    )
    .profile(components::TextTruncationProfile::End)
    .flexible(false)])
    .icon(icon)
    .section(section);
    item.secondary_parts(metadata_parts(repo, lookup_name, now))
}

/// The canonical remote-branch row used by every picker that offers a remote
/// tracking ref. Keeping this here makes the upstream picker inherit the exact
/// icon, section header, two-line metadata, truncation and search behaviour of
/// the Checkout Branch picker.
pub(super) fn remote_branch_row(
    repo: &RepoState,
    display_name: String,
    lookup_name: &str,
    now: std::time::SystemTime,
) -> components::PickerPromptItem {
    branch_row(
        repo,
        display_name,
        lookup_name,
        "icons/cloud.svg",
        REMOTE_SECTION,
        now,
    )
}

/// Rows for the checkout picker: local branches, remote branches, and a create
/// row. Both the panel and keyboard navigation go through this, so the rendered
/// list and the list Enter walks can never disagree.
///
/// Takes the repository rather than the host so the result is a pure function of
/// its inputs: [`rows_cache`](super::rows_cache) memoises it across frames, and
/// benchmarks build it without a popover. `now` is passed in for the same reason
/// — the relative dates on the detail line would otherwise make every call
/// distinct.
pub(super) fn rows(repo: &RepoState, query: &str, now: std::time::SystemTime) -> BranchRows {
    let local_count = repo.branches.ready().map_or(0usize, |values| values.len());
    let remote_count = repo
        .remote_branches
        .ready()
        .map_or(0usize, |values| values.len());
    let capacity = local_count.saturating_add(remote_count).saturating_add(1);
    let mut items = Vec::with_capacity(capacity);
    let mut rows = Vec::with_capacity(capacity);
    let mut marked_index = None;

    let head_branch = match &repo.head_branch {
        Loadable::Ready(head) if head != "HEAD" => Some(head.as_str()),
        _ => None,
    };

    let mut local_names: Vec<&str> = Vec::with_capacity(local_count);
    let branches_ready = matches!(repo.branches, Loadable::Ready(_));
    if let Loadable::Ready(branches) = &repo.branches {
        for branch in branches.iter() {
            local_names.push(branch.name.as_str());
            if repo.hides_annex_ref(&branch.name) && head_branch != Some(branch.name.as_str()) {
                continue;
            }
            if head_branch == Some(branch.name.as_str()) {
                marked_index = Some(items.len());
            }
            items.push(branch_row(
                repo,
                branch.name.clone(),
                &branch.name,
                "icons/git_branch.svg",
                LOCAL_SECTION,
                now,
            ));
            rows.push(BranchPickerNavTarget::Ref(branch.name.clone()));
        }
    }

    if let Loadable::Ready(remote_branches) = &repo.remote_branches {
        for remote_branch in remote_branches.iter() {
            // `refs/remotes/<remote>/HEAD` is a symref, not a branch anyone
            // checks out by that name.
            if remote_branch.name == "HEAD" || repo.hides_annex_ref(&remote_branch.name) {
                continue;
            }
            let display = format!("{}/{}", remote_branch.remote, remote_branch.name);
            items.push(remote_branch_row(repo, display.clone(), &display, now));
            rows.push(BranchPickerNavTarget::RemoteBranch {
                remote: remote_branch.remote.clone(),
                branch: remote_branch.name.clone(),
            });
        }
    }

    // Offer creation whenever the typed name is not already a local branch —
    // not merely when nothing matched, since a query hitting only a remote
    // branch still leaves creating a local branch of that name legal.
    //
    // Gated on the branch list being loaded: with an empty `local_names` an
    // in-flight (or failed) load would turn "switch to main" into "create main",
    // which git then rejects. The comparison is case-insensitive to match how
    // `match_items` filters, so `MAIN` does not offer to create a near-duplicate
    // of `main` (a hard failure on case-insensitive filesystems).
    let query = query.trim();
    let already_exists = local_names
        .iter()
        .any(|name| name.eq_ignore_ascii_case(query));
    if branches_ready && !query.is_empty() && !already_exists {
        // Section-less, so it renders last with no header. Its searchable text
        // is the query itself, so no filter can drop it. The base ref sits on a
        // detail line, which also keeps this row the same height as the branch
        // rows above it.
        let base = head_branch.unwrap_or("HEAD");
        items.push(
            components::PickerPromptItem::from_parts([
                components::PickerPromptItemPart::new("Create branch ")
                    .flexible(false)
                    .searchable(false)
                    .tooltip(false),
                components::PickerPromptItemPart::new(query.to_string()).flexible(false),
            ])
            .secondary_parts([
                components::PickerPromptItemPart::new(format!("Based off {base}"))
                    .searchable(false),
            ])
            .icon("icons/plus.svg"),
        );
        rows.push(BranchPickerNavTarget::CreateBranch(query.to_string()));
    }

    BranchRows {
        items,
        rows,
        marked_index,
    }
}

/// Height the plain ref lists cap their rows at. Shared between the panels that
/// render them and the keyboard navigation that scrolls them: the lists are
/// windowed once they outgrow a couple of viewports, and are built for exactly
/// this viewport.
pub(super) const REF_PICKER_LIST_MAX_HEIGHT_PX: f32 = 240.0;

/// Which refs a plain ref list offers. The two shapes are "pick a source ref"
/// (HEAD, every branch, every tag) for the prompts that branch from one, and
/// "pick a branch" for delete and rebase-onto, which cannot name the branch that
/// is checked out and mark it instead.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct RefRowsSpec {
    with_refs: bool,
    hide_current_branch: bool,
    mark_current_branch: bool,
}

impl RefRowsSpec {
    /// HEAD, branches and tags, none of them marked.
    pub(super) fn source_ref() -> Self {
        Self {
            with_refs: true,
            hide_current_branch: false,
            mark_current_branch: false,
        }
    }

    /// Branches alone, the checked-out one marked — and hidden outright where it
    /// is not a legal target.
    pub(super) fn branches(hide_current_branch: bool) -> Self {
        Self {
            with_refs: false,
            hide_current_branch,
            mark_current_branch: true,
        }
    }

    /// True for the lists that pick a ref to branch from, which also accept a
    /// name that matched nothing so Enter can create it.
    pub(super) fn offers_source_refs(self) -> bool {
        self.with_refs
    }
}

/// Everything the ref rows read.
fn ref_rows_signature(repo: &RepoState, spec: RefRowsSpec) -> u64 {
    use std::hash::Hash;

    super::rows_cache::signature(|hasher| {
        spec.hash(hasher);
        repo.id.hash(hasher);
        repo.head_branch_rev.hash(hasher);
        repo.branches_rev.hash(hasher);
        repo.annex_refs_hidden.hash(hasher);
        if spec.with_refs {
            repo.tags_rev.hash(hasher);
        }
    })
}

/// The plain ref rows for `query` — one row per ref, name and icon, no detail
/// line. Four surfaces share this: branch delete, rebase-onto, create-branch
/// -from-ref and add-worktree.
pub(super) fn ref_rows_cached(
    this: &PopoverHost,
    spec: RefRowsSpec,
    query: &str,
) -> Rc<super::rows_cache::CachedRows<String>> {
    let Some(repo) = this.active_repo() else {
        return super::rows_cache::CachedRows::empty();
    };
    let key = super::rows_cache::RowsCacheKey::new(
        super::rows_cache::RowsCacheOwner::BranchRefs,
        ref_rows_signature(repo, spec),
        query,
    );
    super::rows_cache::get_or_build(&this.branch_ref_rows_cache, key, |_now| {
        let head_branch = repo.head_branch.ready().map(String::as_str);
        let branch_count = repo.branches.ready().map_or(0usize, |values| values.len());
        let tag_count = if spec.with_refs {
            repo.tags.ready().map_or(0usize, |values| values.len())
        } else {
            0
        };
        let capacity = branch_count
            .saturating_add(tag_count)
            .saturating_add(usize::from(spec.with_refs));
        let mut items = Vec::with_capacity(capacity);
        let mut names = Vec::with_capacity(capacity);
        // Source fields are resolved as revisions. Keep the full ref in
        // the payload even if the corresponding section has not loaded yet.
        let mut push = |name: &str, prefix: &str, icon: &'static str| {
            items.push(components::PickerPromptItem::plain(name.to_owned()).icon(icon));
            names.push(format!("{prefix}{name}"));
        };

        if spec.with_refs {
            push("HEAD", "", "icons/git_branch.svg");
        }
        if let Loadable::Ready(branches) = &repo.branches {
            for branch in branches.iter() {
                let is_head = head_branch == Some(branch.name.as_str());
                if (spec.hide_current_branch && is_head)
                    || (repo.hides_annex_ref(&branch.name) && !is_head)
                {
                    continue;
                }
                let prefix = if spec.with_refs { "refs/heads/" } else { "" };
                push(&branch.name, prefix, "icons/git_branch.svg");
            }
        }
        if spec.with_refs
            && let Loadable::Ready(tags) = &repo.tags
        {
            for tag in tags.iter() {
                push(&tag.name, "refs/tags/", "icons/tag.svg");
            }
        }

        let marked_index = spec
            .mark_current_branch
            .then_some(head_branch)
            .flatten()
            .and_then(|head| names.iter().position(|name| name == head));
        (items, names, marked_index)
    })
}

/// Keep the text field searchable by the same label the user just picked.
pub(super) fn source_label(reference: &str) -> &str {
    reference
        .strip_prefix("refs/heads/")
        .or_else(|| reference.strip_prefix("refs/tags/"))
        .unwrap_or(reference)
}

#[cfg(test)]
pub(super) fn ref_nav_targets(this: &PopoverHost, spec: RefRowsSpec, query: &str) -> Vec<String> {
    use super::picker_nav::PickerNavRows as _;

    ref_rows_cached(this, spec, query).to_vec()
}

/// The shared look of a plain ref list: a branch icon in the leading slot, the
/// Enter hint, and the list attached to the search field above it.
pub(super) fn ref_picker_prompt(
    search: Entity<components::TextInput>,
    scroll: gpui::ScrollHandle,
    built: &super::rows_cache::CachedRows<String>,
    cx: &mut gpui::Context<PopoverHost>,
) -> components::PickerPrompt {
    search.update(cx, |input, cx| {
        input.set_chromeless(true, cx);
        input.set_leading_icon(Some("icons/git_branch.svg"), cx);
    });
    components::PickerPrompt::new(search, scroll)
        .prebuilt_items(Rc::clone(&built.items), Rc::clone(&built.layout))
        .marked_index(built.marked_index)
        .leading_icon("icons/git_branch.svg")
        .selected_hint("Enter")
        .attached_list_surface()
}

/// Everything [`rows`] reads, digested for the cache. Mirrors the
/// `PopoverKind::BranchPicker` arm of [`super::fingerprint`], plus the clock:
/// these rows carry relative dates ("3 mins ago") on their detail line, and a
/// raw reading would make every frame a distinct key, so it is bucketed —
/// the dates advance at most once a minute.
pub(super) fn rows_signature(repo: &RepoState) -> u64 {
    use std::hash::Hash;

    super::rows_cache::signature(|hasher| {
        repo.id.hash(hasher);
        repo.head_branch_rev.hash(hasher);
        repo.branches_rev.hash(hasher);
        repo.remote_branches_rev.hash(hasher);
        repo.ref_metadata_rev.hash(hasher);
        repo.annex_refs_hidden.hash(hasher);
        super::rows_cache::date_bucket(std::time::SystemTime::now()).hash(hasher);
    })
}

/// The cached view of the rows for `query`: the items, the filtered layout, and
/// the payload of every row that survived the filter.
///
/// Every caller goes through the cache, so a frame that only repaints (a hover
/// moving between rows is the common one) reuses the rows instead of rebuilding
/// every branch label.
pub(super) fn cached(
    this: &PopoverHost,
    query: &str,
) -> Rc<super::rows_cache::CachedRows<BranchPickerNavTarget>> {
    let Some(repo) = this.active_repo() else {
        return super::rows_cache::CachedRows::empty();
    };
    let key = super::rows_cache::RowsCacheKey::new(
        super::rows_cache::RowsCacheOwner::BranchCheckout,
        rows_signature(repo),
        query,
    )
    .with_query_dependent_model();
    super::rows_cache::get_or_build(&this.branch_picker_rows_cache, key, |now| {
        let built = rows(repo, query, now);
        (built.items, built.rows, built.marked_index)
    })
}

/// The branch search field navigates either of two cached layouts
/// or the menu over a row. Only Enter needs to own the target.
pub(super) enum NavRows {
    Checkout(Rc<super::rows_cache::CachedRows<BranchPickerNavTarget>>),
    Refs(Rc<super::rows_cache::CachedRows<String>>),
    RowMenu(usize),
}

impl super::picker_nav::PickerNavRows for NavRows {
    type Item = BranchPickerNavTarget;

    fn len(&self) -> usize {
        match self {
            Self::Checkout(rows) => rows.filtered_len(),
            Self::Refs(rows) => rows.filtered_len(),
            Self::RowMenu(count) => *count,
        }
    }

    fn get(&self, index: usize) -> Option<Self::Item> {
        match self {
            Self::Checkout(rows) => rows.filtered_payload(index).cloned(),
            Self::Refs(rows) => rows
                .filtered_payload(index)
                .cloned()
                .map(BranchPickerNavTarget::Ref),
            Self::RowMenu(count) => {
                (index < *count).then_some(BranchPickerNavTarget::RowAction(index))
            }
        }
    }
}

pub(super) fn nav_targets(this: &PopoverHost, query: &str) -> NavRows {
    NavRows::Checkout(cached(this, query))
}

/// Where a branch created from the picker starts: the current branch the
/// row names ("Based off main"), fully qualified. The start point is resolved
/// as a revision, which tries `refs/tags/<name>` before `refs/heads/<name>`.
fn create_branch_start_point(repo: Option<&RepoState>) -> String {
    match repo.map(|repo| &repo.head_branch) {
        // `HEAD` is how a detached head is named here; there is no branch.
        Some(Loadable::Ready(head)) if head != "HEAD" => format!("refs/heads/{head}"),
        _ => "HEAD".to_string(),
    }
}

/// Activates a checkout-picker row.
pub(super) fn activate(
    this: &mut PopoverHost,
    repo_id: RepoId,
    target: BranchPickerNavTarget,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    match target {
        // Menu entries never reach here: they run through the row menu itself.
        BranchPickerNavTarget::RowAction(_) => {}
        BranchPickerNavTarget::Ref(name) => {
            this.handle_inline_branch_picker_select(name, repo_id, window, cx);
        }
        BranchPickerNavTarget::RemoteBranch { remote, branch } => {
            // Hand off to the existing prompt, which names the local branch and
            // already guards against colliding with an existing one.
            this.open_popover_centered(
                PopoverKind::CheckoutRemoteBranchPrompt {
                    repo_id,
                    remote,
                    branch,
                },
                window,
                cx,
            );
        }
        BranchPickerNavTarget::CreateBranch(name) => {
            let target = create_branch_start_point(this.active_repo());
            this.store.dispatch(Msg::CreateBranchAndCheckout {
                repo_id,
                name,
                target,
                force: false,
            });
            this.close_popover(cx);
        }
    }
}

pub(super) fn panel(this: &mut PopoverHost, cx: &mut gpui::Context<PopoverHost>) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let ui_scale = super::popover_ui_scale(cx);
    let ui_scale_percent = ui_scale.percent();
    let scaled_px = crate::ui_scale::scaler(ui_scale_percent);
    let is_checkout = is_checkout_picker(this);
    let width = if is_checkout {
        super::LARGE_PICKER_WIDTH
    } else {
        super::PICKER_WIDTH
    };
    let is_delete = matches!(
        this.popover,
        Some(PopoverKind::BranchPicker {
            purpose: BranchPickerPurpose::Delete
        })
    );
    let is_rebase_onto = matches!(
        this.popover,
        Some(PopoverKind::BranchPicker {
            purpose: BranchPickerPurpose::RebaseOnto
        })
    );
    let title = if is_delete {
        "Delete Branch"
    } else if is_rebase_onto {
        "Rebase Onto"
    } else {
        "Checkout Branch"
    };

    let mut menu = div()
        .flex()
        .flex_col()
        .min_w(width.min_px(ui_scale))
        .max_w(width.max_px(ui_scale))
        .child(popover_title(theme, title))
        .child(super::popover_rule(theme));

    // The checkout picker renders sectioned, metadata-bearing rows and a create
    // row, so it drives PickerPrompt directly rather than through
    // BranchRefPicker (which only builds plain single-part rows).
    if is_checkout {
        let Some(search) = this.branch_picker_search_input.clone() else {
            return components::context_menu(theme, menu).w(width.preferred_px(ui_scale));
        };
        let repo_id = this.active_repo().map(|repo| repo.id);
        // Read the query from the same input PickerPrompt filters with, so the
        // rows built here are the rows it displays.
        let query = search.read_with(cx, |input, _| input.text().trim().to_string());
        let built = cached(this, &query);
        let row_payloads = Rc::clone(&built.payloads);
        let menu_payloads = Rc::clone(&built.payloads);
        let empty_text = match this.active_repo().map(|repo| &repo.branches) {
            Some(Loadable::Loading) | Some(Loadable::NotLoaded) => "Loading",
            Some(Loadable::Error(_)) => "Could not list branches",
            _ => "No branches",
        };

        menu = menu.child(
            components::PickerPrompt::new(search, this.picker_prompt_scroll.clone())
                // Prebuilt items and layout: the cache already filtered and
                // sorted them, so `render` must not repeat that work.
                .prebuilt_items(Rc::clone(&built.items), Rc::clone(&built.layout))
                // Long ref lists render only what is on screen; keyboard
                // navigation scrolls by the row geometry to match
                .tooltip_host(this.tooltip_host.clone())
                .empty_text(empty_text)
                .max_height(scaled_px(components::PICKER_LIST_MAX_HEIGHT_PX))
                .selected_index(
                    // While a row menu is open the arrow keys walk its entries,
                    // so the list's highlight marks the invoking row instead.
                    this.picker_row_menu
                        .as_ref()
                        .map(|menu| menu.display_index)
                        .or(this.branch_picker_selected_index),
                )
                .marked_index(built.marked_index)
                // Right-click offers the branch its sidebar row offers, floating
                // over the picker rather than replacing it.
                .on_context_menu(cx.listener(
                    move |this, event: &components::PickerPromptContextMenuEvent, _window, cx| {
                        let (Some(repo_id), Some(row)) = (
                            this.active_repo().map(|repo| repo.id),
                            menu_payloads.get(event.original_index).cloned(),
                        ) else {
                            return;
                        };
                        let target = picker_row_menu::PickerRowMenuTarget::Branch { repo_id, row };
                        if !target.has_menu(this) {
                            return;
                        }
                        picker_row_menu::open(
                            this,
                            target,
                            event.display_index,
                            event.position,
                            cx,
                        );
                    },
                ))
                .render(
                    theme,
                    ui_scale_percent,
                    cx,
                    move |this, ix, _e, window, cx| {
                        let (Some(repo_id), Some(target)) =
                            (repo_id, row_payloads.get(ix).cloned())
                        else {
                            return;
                        };
                        activate(this, repo_id, target, window, cx);
                    },
                ),
        );

        return components::context_menu(theme, menu).w(width.preferred_px(ui_scale));
    }

    if let Some(repo) = this.active_repo() {
        match &repo.branches {
            Loadable::Ready(branches) => {
                if let Some(search) = this.branch_picker_search_input.clone() {
                    let repo_id = repo.id;
                    // The current branch cannot be rebased onto itself; deleting
                    // it is impossible too.
                    let spec = RefRowsSpec::branches(is_delete || is_rebase_onto);
                    let query = search.read(cx).text().trim().to_string();
                    let built = ref_rows_cached(this, spec, &query);
                    let names = Rc::clone(&built.payloads);

                    menu = menu.child(
                        ref_picker_prompt(search, this.picker_prompt_scroll.clone(), &built, cx)
                            .tooltip_host(this.tooltip_host.clone())
                            .empty_text("No branches")
                            .max_height(scaled_px(REF_PICKER_LIST_MAX_HEIGHT_PX))
                            .selected_index(this.branch_picker_selected_index)
                            .render(
                                theme,
                                ui_scale_percent,
                                cx,
                                move |this, ix, _e, window, cx| {
                                    let Some(name) = names.get(ix).cloned() else {
                                        return;
                                    };
                                    this.handle_inline_branch_picker_select(
                                        name, repo_id, window, cx,
                                    );
                                },
                            ),
                    );
                } else {
                    for (ix, branch) in branches
                        .iter()
                        .enumerate()
                        .filter(|(_, branch)| !repo.hides_annex_ref(&branch.name))
                    {
                        let repo_id = repo.id;
                        let name = branch.name.clone();
                        let label: SharedString = name.clone().into();
                        menu = menu.child(
                            components::ContextMenuEntry::new(
                                ("branch_item", ix),
                                components::ContextMenuText::new(label)
                                    .max_lines(1)
                                    .tooltip_mode(
                                        components::TruncatedTextTooltipMode::FullTextIfTruncated,
                                    ),
                            )
                            .tooltip_host(this.tooltip_host.clone())
                            .on_select(
                                theme,
                                ui_scale_percent,
                                cx,
                                move |this, _e, window, cx| {
                                    this.handle_inline_branch_picker_select(
                                        name.clone(),
                                        repo_id,
                                        window,
                                        cx,
                                    );
                                },
                            ),
                        );
                    }
                }
            }
            Loadable::Loading => {
                menu = menu.child(branch_picker_status_panel(this, "Loading", cx));
            }
            Loadable::Error(e) => {
                menu = menu.child(branch_picker_status_panel(this, e.clone(), cx));
            }
            Loadable::NotLoaded => {
                menu = menu.child(branch_picker_status_panel(this, "Not loaded", cx));
            }
        }
    }

    // Fixed width: PickerPrompt rows size with `w_full`, which does not
    // stretch under fit-content parents.
    components::context_menu(theme, menu).w(width.preferred_px(ui_scale))
}

fn branch_picker_status_panel(
    this: &mut PopoverHost,
    empty_text: impl Into<SharedString>,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let ui_scale_percent = super::popover_ui_scale_percent(cx);
    let scaled_px = crate::ui_scale::scaler(ui_scale_percent);

    if let Some(search) = this.branch_picker_search_input.clone() {
        // No rows at all — this panel exists to say why, in the picker's own
        // shape so the search field above it keeps its chrome.
        let empty = super::rows_cache::CachedRows::<String>::empty();
        ref_picker_prompt(search, this.picker_prompt_scroll.clone(), &empty, cx)
            .tooltip_host(this.tooltip_host.clone())
            .empty_text(empty_text)
            .max_height(scaled_px(REF_PICKER_LIST_MAX_HEIGHT_PX))
            .selected_index(this.branch_picker_selected_index)
            .render(theme, ui_scale_percent, cx, |_, _, _, _, _| {})
    } else {
        components::context_menu_label(
            theme,
            ui_scale_percent,
            empty_text.into(),
            Some(this.tooltip_host.clone()),
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitcomet_core::domain::{Branch, CommitId, RemoteBranch};
    use std::sync::Arc;

    fn branch(name: &str) -> Branch {
        Branch {
            name: name.to_string(),
            target: CommitId("a".repeat(40).into()),
            upstream: None,
            divergence: None,
            publication: Default::default(),
            committed_at: None,
        }
    }

    fn targets(repo: &RepoState) -> Vec<String> {
        rows(repo, "", std::time::SystemTime::UNIX_EPOCH)
            .rows
            .into_iter()
            .map(|target| match target {
                BranchPickerNavTarget::Ref(name) => name,
                BranchPickerNavTarget::RemoteBranch { remote, branch } => {
                    format!("{remote}/{branch}")
                }
                BranchPickerNavTarget::CreateBranch(name) => format!("+{name}"),
                BranchPickerNavTarget::RowAction(ix) => format!("#{ix}"),
            })
            .collect()
    }

    /// The start point is resolved later as a revision, and Git and gix try
    /// `refs/tags/<name>` before `refs/heads/<name>`: a tag sharing the
    /// current branch's name would become the new branch's base.
    #[test]
    fn create_branch_starts_at_the_current_branch_not_a_same_named_tag() {
        let mut repo = RepoState::new_opening(
            RepoId(1),
            gitcomet_core::domain::RepoSpec {
                workdir: std::path::PathBuf::from("/tmp/create_branch_picker"),
            },
        );
        repo.head_branch = Loadable::Ready("main".to_string());
        assert_eq!(create_branch_start_point(Some(&repo)), "refs/heads/main");
        // Detached: there is no branch to qualify.
        repo.head_branch = Loadable::Ready("HEAD".to_string());
        assert_eq!(create_branch_start_point(Some(&repo)), "HEAD");
        repo.head_branch = Loadable::NotLoaded;
        assert_eq!(create_branch_start_point(Some(&repo)), "HEAD");
        assert_eq!(create_branch_start_point(None), "HEAD");
    }

    #[test]
    fn checkout_rows_hide_annex_bookkeeping_branches_unless_checked_out() {
        let mut repo = RepoState::new_opening(
            RepoId(1),
            gitcomet_core::domain::RepoSpec {
                workdir: std::path::PathBuf::from("/tmp/annex_picker"),
            },
        );
        repo.head_branch = Loadable::Ready("synced/main".to_string());
        repo.branches = Loadable::Ready(Arc::new(vec![
            branch("main"),
            branch("git-annex"),
            branch("synced/main"),
            branch("synced/other"),
        ]));
        repo.remote_branches = Loadable::Ready(Arc::new(
            ["main", "git-annex", "synced/main"]
                .into_iter()
                .map(|name| RemoteBranch {
                    remote: "origin".to_string(),
                    name: name.to_string(),
                    target: CommitId("a".repeat(40).into()),
                })
                .collect(),
        ));
        let all = targets(&repo);
        assert_eq!(all.len(), 7, "{all:?}");

        repo.annex_refs_hidden = true;
        assert_eq!(targets(&repo), ["main", "synced/main", "origin/main"]);
        let before = rows_signature(&repo);
        repo.annex_refs_hidden = false;
        assert_ne!(before, rows_signature(&repo));
    }
}
