use super::*;
use gitcomet_core::domain::HistoryAuthorFilter;
use gitcomet_state::history_filter::HistoryFilterMsg;
use rustc_hash::FxHashSet;
use std::sync::Arc;

const ALL_AUTHORS_LABEL: &str = "All authors";
const ONLY_MINE_LABEL: &str = "Only my commits";

/// What decides the author list: the repository, its loaded log and author
/// catalog revisions, and the history walk. [`suggestions`] rebuilds the list
/// when it changes, and the cached rows key on it.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct AuthorListKey {
    repo_id: RepoId,
    log_rev: u64,
    authors_rev: u64,
    walk: gitcomet_core::services::HistoryWalk,
}

impl AuthorListKey {
    fn of(repo: &RepoState) -> Self {
        Self {
            repo_id: repo.id,
            log_rev: repo.history_state.log_rev,
            authors_rev: repo.history_state.authors.rev,
            walk: repo.history_walk(),
        }
    }
}

pub(super) struct SuggestionCache {
    key: AuthorListKey,
    names: Arc<[SharedString]>,
}

/// Author names from the loaded log commits: trimmed, non-empty, deduplicated
/// case-insensitively and sorted.
///
/// Runs over the whole accumulated log, which grows without bound as pages are
/// appended, so it avoids per-commit allocation: the exact-spelling gate
/// absorbs nearly every commit for the cost of one hash and a refcount bump
/// (the gix backend interns repeated author names, and history comes in runs by
/// the same person), leaving one lowercase key per distinct spelling.
fn collect_author_suggestions(commits: &[gitcomet_core::domain::Commit]) -> Vec<SharedString> {
    collect_author_names(commits.iter().map(|commit| &commit.author))
}

fn collect_author_names<'a>(names: impl IntoIterator<Item = &'a Arc<str>>) -> Vec<SharedString> {
    let mut seen_spellings: FxHashSet<Arc<str>> = FxHashSet::default();
    let mut seen_folded: FxHashSet<String> = FxHashSet::default();
    let mut authors: Vec<SharedString> = Vec::new();

    for name in names {
        if !seen_spellings.insert(name.clone()) {
            continue;
        }
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        if seen_folded.insert(name.to_ascii_lowercase()) {
            authors.push(SharedString::from(name.to_owned()));
        }
    }

    // ASCII folding throughout — the same rule the dedup above, the active-filter
    // mark below, and the backend's own matcher apply. A Unicode fold here would
    // order names by a key nothing else in the feature agrees with.
    //
    // `sort_by_cached_key` builds one key per author; `sort_by_key` would
    // rebuild it on every comparison.
    authors.sort_by_cached_key(|author| author.to_ascii_lowercase());
    authors
}

/// Reuse the complete scope's author catalog; loaded commits provide initial
/// suggestions while discovery runs. Neither source is rescanned per frame.
pub(super) fn suggestions(this: &mut PopoverHost, repo_id: RepoId) -> Arc<[SharedString]> {
    let empty: Arc<[SharedString]> = Arc::from(Vec::new());
    let Some(repo) = this.state.repos.iter().find(|repo| repo.id == repo_id) else {
        return empty;
    };

    let key = AuthorListKey::of(repo);
    let catalog = &repo.history_state.authors;
    if let Some(cached) = &this.history_author_suggestions
        && cached.key == key
    {
        return cached.names.clone();
    }

    let filtered = repo.history_state.history_author_filter.is_some();
    let cached_for_repo = this
        .history_author_suggestions
        .as_ref()
        .filter(|cached| cached.key.repo_id == repo_id && cached.key.walk == key.walk)
        .map(|cached| cached.names.clone());

    // A filtered log only describes the author already selected, so keep the
    // last list instead — unless there is nothing to keep (a filter restored
    // from the session), where a one-name list still beats an empty one.
    let refreshing_catalog = catalog.matches_walk(&key.walk)
        && matches!(catalog.names, Loadable::Loading | Loadable::Error(_));
    let authors = match &catalog.names {
        Loadable::Ready(names) if catalog.matches_walk(&key.walk) => {
            Arc::from(collect_author_names(names.iter()))
        }
        _ if (filtered || refreshing_catalog) && cached_for_repo.is_some() => {
            cached_for_repo.unwrap()
        }
        _ => match &repo.history_state.log {
            Loadable::Ready(page) => Arc::from(collect_author_suggestions(&page.commits)),
            _ => cached_for_repo.unwrap_or(empty),
        },
    };

    this.history_author_suggestions = Some(SuggestionCache {
        key,
        names: authors.clone(),
    });
    authors
}

/// Every row the dropdown can offer, and the filter each one applies.
/// `items` and `targets` are index-aligned, so a `PickerPrompt` selection index
/// (which is the original, pre-filter index) reads straight out of `targets`.
///
/// Narrowing by the typed query is left to [`components::PickerPrompt`], which
/// filters the items it is handed anyway — doing it here first would scan every
/// author twice per keystroke and give the two passes a chance to disagree.
pub(super) struct AuthorRows {
    pub(super) items: Vec<components::PickerPromptItem>,
    /// The filter each row sets; `None` shows everyone.
    pub(super) targets: Vec<Option<HistoryAuthorFilter>>,
    pub(super) marked_index: Option<usize>,
}

/// `user_email` is the user's own, when known.
pub(super) fn rows(
    authors: &[SharedString],
    user_email: Option<&str>,
    current: Option<&HistoryAuthorFilter>,
) -> AuthorRows {
    // "All authors" is always offered; `PickerPrompt` drops it from the
    // rendered rows when it does not match the query, and the navigation
    // targets are derived from that same layout.
    let mut items = Vec::with_capacity(authors.len() + 2);
    let mut targets = Vec::with_capacity(authors.len() + 2);
    items.push(components::PickerPromptItem::plain(ALL_AUTHORS_LABEL));
    targets.push(None);
    if let Some(email) = user_email {
        items.push(only_mine_item(email));
        targets.push(Some(HistoryAuthorFilter::Email(email.to_owned())));
    }
    for author in authors {
        items.push(components::PickerPromptItem::from(author.clone()));
        targets.push(Some(HistoryAuthorFilter::Name(author.to_string())));
    }
    let marked_index = targets
        .iter()
        .position(|target| match (target.as_ref(), current) {
            (Some(target), Some(current)) => target.is_same_choice(current),
            (target, current) => target == current,
        });

    AuthorRows {
        items,
        targets,
        marked_index,
    }
}

/// Found by its label alone, so that typing a name does not find the address.
fn only_mine_item(email: &str) -> components::PickerPromptItem {
    use components::{PickerPromptItemPart, TextTruncationProfile};
    components::PickerPromptItem::from_parts([
        PickerPromptItemPart::new(ONLY_MINE_LABEL).flexible(false),
        PickerPromptItemPart::separator("  "),
        PickerPromptItemPart::separator(email.to_owned())
            .dim()
            .flexible(true)
            .tooltip(true)
            .profile(TextTruncationProfile::Middle),
    ])
}

/// Digests what the rows are built from: the author list's key, the user's own
/// email, and the active filter that marks a row.
fn rows_signature(this: &PopoverHost, repo_id: RepoId) -> u64 {
    use std::hash::Hash;
    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id);
    super::rows_cache::signature(|hasher| {
        repo_id.hash(hasher);
        if let Some(repo) = repo {
            AuthorListKey::of(repo).hash(hasher);
            repo.commit_authors_rev.hash(hasher);
            repo.history_state.history_author_filter.hash(hasher);
        }
    })
}

/// The rows for `query`, built once per change to the author list, the user's
/// own email or the active filter, though the popover redraws on every blink of
/// its search box.
/// The panel and the arrow keys both read them from here.
pub(super) fn cached(
    this: &mut PopoverHost,
    repo_id: RepoId,
    query: &str,
) -> std::rc::Rc<super::rows_cache::CachedRows<Option<HistoryAuthorFilter>>> {
    let key = super::rows_cache::RowsCacheKey::new(
        super::rows_cache::RowsCacheOwner::AuthorFilter,
        rows_signature(this, repo_id),
        query,
    );
    let authors = suggestions(this, repo_id);
    let repo = this.state.repos.iter().find(|repo| repo.id == repo_id);
    let user_email = repo.and_then(RepoState::user_email);
    let current = repo.and_then(|repo| repo.history_state.history_author_filter.as_ref());
    super::rows_cache::get_or_build(&this.history_author_rows_cache, key, |_now| {
        let rows = rows(&authors, user_email, current);
        (rows.items, rows.targets, rows.marked_index)
    })
}

#[cfg(test)]
thread_local! {
    static NAV_TARGET_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// [`nav_targets`] calls since the last call, which resets the count.
#[cfg(test)]
pub(super) fn take_nav_target_builds_for_tests() -> usize {
    NAV_TARGET_BUILDS.with(|count| count.replace(0))
}

/// What the arrow keys walk, in the order the rows are rendered: the filtered
/// order of the same cached layout the panel draws, so Enter cannot apply a
/// different author than the highlighted row.
pub(super) fn nav_targets(
    this: &mut PopoverHost,
    repo_id: RepoId,
    query: &str,
) -> std::rc::Rc<super::rows_cache::CachedRows<Option<HistoryAuthorFilter>>> {
    #[cfg(test)]
    NAV_TARGET_BUILDS.with(|count| count.set(count.get() + 1));
    cached(this, repo_id, query)
}

/// What Enter applies when no row is highlighted. Author discovery runs in the
/// background and a name matches in part, so any typed text is a useful name,
/// unless **Only my commits** is all it leaves in the list.
pub(super) fn typed_target(
    this: &mut PopoverHost,
    repo_id: RepoId,
    query: &str,
) -> HistoryAuthorFilter {
    let rows = cached(this, repo_id, query);
    if let [only] = rows.layout.item_indices[..]
        && let Some(mine @ HistoryAuthorFilter::Email(_)) = &rows.payloads[only]
    {
        return mine.clone();
    }
    HistoryAuthorFilter::Name(query.to_owned())
}

pub(super) fn apply(
    this: &mut PopoverHost,
    repo_id: RepoId,
    author: Option<HistoryAuthorFilter>,
    cx: &mut gpui::Context<PopoverHost>,
) {
    this.store
        .dispatch(HistoryFilterMsg::SetAuthorFilter { repo_id, author });
    this.close_popover(cx);
}

pub(super) fn panel(
    this: &mut PopoverHost,
    repo_id: RepoId,
    cx: &mut gpui::Context<PopoverHost>,
) -> gpui::Div {
    if this
        .state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .is_some_and(|repo| repo.history_state.authors.needs_load(repo))
    {
        this.store.dispatch(Msg::HistoryAuthors(
            gitcomet_state::history_authors::HistoryAuthorsMsg::Ensure {
                repo_id,
                retry: false,
            },
        ));
    }
    let theme = AppTheme::current(cx);
    let ui_scale = super::popover_ui_scale(cx);
    let ui_scale_percent = ui_scale.percent();
    let scaled_px = crate::ui_scale::scaler(ui_scale_percent);
    let width = super::HISTORY_AUTHOR_FILTER_WIDTH;

    let Some(search) = this.history_author_filter_search_input.clone() else {
        return components::context_menu(
            theme,
            div().w(width.preferred_px(ui_scale)).child(
                components::context_menu_label(
                    theme,
                    ui_scale_percent,
                    "Search input not initialized",
                    Some(this.tooltip_host.clone()),
                    cx,
                )
                .into_any_element(),
            ),
        );
    };

    // A chromeless input with a leading magnifier, matching the repository
    // picker's search field.
    search.update(cx, |input, cx| {
        input.set_chrome(components::TextInputChrome::None, cx);
        input.set_leading_icon(Some("icons/zoom.svg"), cx);
    });

    let query = search.read(cx).text().trim().to_string();
    let rows = cached(this, repo_id, &query);

    // Free-form matching remains available while the full catalog is loading,
    // and for substrings rather than exact author names.
    let empty_text = if query.is_empty() {
        "No authors"
    } else {
        "No match — Enter filters on what you typed"
    };

    let prompt = components::PickerPrompt::new(search, this.picker_prompt_scroll.clone())
        .prebuilt_items(rows.items.clone(), rows.layout.clone())
        .tooltip_host(this.tooltip_host.clone())
        .empty_text(empty_text)
        .max_height(scaled_px(components::PICKER_LIST_MAX_HEIGHT_PX))
        .selected_index(this.history_author_filter_selected_index)
        .marked_index(rows.marked_index)
        // A busy repository has thousands of contributors, and the list windows
        // itself past a couple of viewports: only the rows on screen are built.
        // Keyboard navigation scrolls by the row geometry to match
        // (`scroll_picker_prompt_to_row`).
        .padded_query_row();

    let status = this
        .state
        .repos
        .iter()
        .find(|repo| repo.id == repo_id)
        .and_then(|repo| match &repo.history_state.authors.names {
            Loadable::Loading => Some("Loading authors…"),
            Loadable::Error(_) => Some("Could not load all authors. Reopen to retry."),
            _ => None,
        });

    components::context_menu(
        theme,
        div()
            .child(
                prompt.render(theme, ui_scale_percent, cx, move |this, ix, _e, _w, cx| {
                    let Some(target) = rows.payloads.get(ix).cloned() else {
                        return;
                    };
                    apply(this, repo_id, target, cx);
                }),
            )
            .when_some(status, |body, status| {
                body.child(components::context_menu_label(
                    theme,
                    ui_scale_percent,
                    status,
                    Some(this.tooltip_host.clone()),
                    cx,
                ))
            }),
    )
    // Fixed width: PickerPrompt rows size with `w_full`, which does not stretch
    // under fit-content parents.
    .w(width.preferred_px(ui_scale))
}

#[cfg(test)]
mod tests;
