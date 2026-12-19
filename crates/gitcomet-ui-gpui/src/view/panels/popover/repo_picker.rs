use super::super::super::path_display;
use super::*;
use crate::kit::interaction as controls;
use crate::view::repository_names::{self, RepositoryNames};
use std::collections::BTreeSet;

impl PopoverHost {
    /// The real input and cached filter result. This witness must not build rows
    /// or run filtering itself: doing so would hide missing production updates.
    pub(in crate::view) fn scenario_repo_picker_state(
        &self,
        cx: &App,
    ) -> Option<(String, Option<usize>, Option<usize>)> {
        if !matches!(self.popover, Some(PopoverKind::RepoPicker { .. })) {
            return None;
        }
        let query = self
            .repo_picker_search_input
            .as_ref()?
            .read(cx)
            .text()
            .to_string();
        let count = (self.repo_picker_search_query == query.trim())
            .then(|| {
                self.repo_picker_rows_cache
                    .filtered_len_for_query(query.trim())
            })
            .flatten();
        Some((query, count, self.repo_picker_selected_index))
    }
}

/// Height this picker caps its row list at. Taller than the badge pickers'
/// [`components::PICKER_LIST_MAX_HEIGHT_PX`] because three sections share the
/// list. Shared between the panel that renders the list and the keyboard
/// navigation that scrolls it: the windowed list builds its rows for exactly
/// this viewport, so a navigation that assumed another one would scroll to the
/// wrong place.
pub(super) const REPO_PICKER_LIST_MAX_HEIGHT_PX: f32 = 360.0;

pub(super) const PINNED_SECTION: &str = "Pinned";
pub(super) const WORKSPACES_SECTION: &str = "Workspaces";
pub(super) const OPEN_SECTION: &str = "Open Repositories";
pub(super) const RECENTLY_CLOSED_SECTION: &str = "Recently Closed";

/// Sections in render order, paired with the key their collapse state persists
/// under. The keys are deliberately not the labels, so the headings can be
/// reworded without stranding everyone's folded sections.
const SECTIONS: [(&str, &str); 4] = [
    // Historical key from when workspaces were called window groups.
    (WORKSPACES_SECTION, "window_groups"),
    (PINNED_SECTION, "pinned"),
    (OPEN_SECTION, "open"),
    (RECENTLY_CLOSED_SECTION, "recently_closed"),
];

fn section_storage_key(label: &str) -> Option<&'static str> {
    SECTIONS
        .into_iter()
        .find_map(|(section, key)| (section == label).then_some(key))
}

/// One row of the repository picker: either a repository that is already open
/// (switch to it) or one that is not (open it). A pinned repository is whichever
/// of the two it happens to be — the pin only decides which section it sits in.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum RepoPickerEntry {
    Workspace(session::WorkspaceId),
    Open(RepoId),
    Closed(std::path::PathBuf),
}

impl RepoPickerEntry {
    pub(super) fn workdir(&self, this: &PopoverHost) -> Option<std::path::PathBuf> {
        match self {
            Self::Workspace(_) => None,
            Self::Open(repo_id) => this.workdir_for_repo(*repo_id),
            Self::Closed(path) => Some(path.clone()),
        }
    }
}

/// Row order inside each picker section. Recency means last activated for open
/// repositories and session MRU position for closed ones — the two sections are
/// ordered independently, so the sections themselves never interleave.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(super) enum RepoPickerSort {
    #[default]
    Newest,
    Oldest,
    Name,
    Path,
}

impl RepoPickerSort {
    pub(super) const ALL: [Self; 4] = [Self::Newest, Self::Oldest, Self::Name, Self::Path];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Newest => "Newest",
            Self::Oldest => "Oldest",
            Self::Name => "Name (A–Z)",
            Self::Path => "Path (A–Z)",
        }
    }

    fn storage_key(self) -> &'static str {
        match self {
            Self::Newest => "newest",
            Self::Oldest => "oldest",
            Self::Name => "name",
            Self::Path => "path",
        }
    }

    fn from_storage_key(raw: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|sort| sort.storage_key() == raw.trim())
    }
}

/// Reads the persisted picker sort, falling back to the default when the
/// session has no (or an unrecognized) value.
pub(super) fn sort_from_session(session: &session::UiSession) -> RepoPickerSort {
    session
        .repo_picker_sort
        .as_deref()
        .and_then(RepoPickerSort::from_storage_key)
        .unwrap_or_default()
}

pub(super) fn persist_sort(sort: RepoPickerSort) {
    let _ = crate::session_writes::persist_ui_settings(session::UiSettings {
        repo_picker_sort: Some(sort.storage_key().to_owned()),
        ..Default::default()
    });
}

/// The open picker's scope; `All` when the picker is not what is open.
fn scope(this: &PopoverHost) -> RepoPickerScope {
    match this.popover {
        Some(PopoverKind::RepoPicker { scope }) => scope,
        _ => RepoPickerScope::All,
    }
}

fn show_workspaces(this: &PopoverHost, query: &str) -> bool {
    !this.cached_workspaces.is_empty()
        && (scope(this) == RepoPickerScope::WorkspacesOnly || query.trim().is_empty())
}

/// Section labels the picker should fold away right now. A query overrides
/// collapse entirely: typing searches every repository section, the way the
/// branch sidebar's filter force-expands its own. The workspace chooser ignores a
/// fold made in the full picker, or it could open to an empty list.
fn collapsed_sections(this: &PopoverHost, query: &str) -> BTreeSet<gpui::SharedString> {
    if !query.is_empty() || scope(this) == RepoPickerScope::WorkspacesOnly {
        return BTreeSet::new();
    }
    SECTIONS
        .into_iter()
        .filter(|(_, key)| this.cached_collapsed_picker_sections.contains(*key))
        .map(|(section, _)| gpui::SharedString::from(section))
        .collect()
}

/// Folds a section away, or unfolds it. Keyed by the label the header carries;
/// an unknown label is a no-op.
pub(super) fn toggle_section(
    this: &mut PopoverHost,
    label: &gpui::SharedString,
    cx: &mut gpui::Context<PopoverHost>,
) {
    let Some(key) = section_storage_key(label.as_ref()) else {
        return;
    };
    if !this.cached_collapsed_picker_sections.insert(key.to_owned()) {
        this.cached_collapsed_picker_sections.remove(key);
    }
    // Rows above the selection come and go, so a kept index would highlight a
    // different repository than the one it was on.
    this.repo_picker_selected_index = None;
    let _ = crate::session_writes::persist_ui_settings(session::UiSettings {
        repo_picker_collapsed_sections: Some(this.cached_collapsed_picker_sections.clone()),
        ..Default::default()
    });
    cx.notify();
}

/// Sort keys for one picker row. `recency` is a per-section rank where 0 is the
/// most recent, so both sections can share one comparator.
struct SortableRow {
    entry: RepoPickerEntry,
    item: components::PickerPromptItem,
    name_key: String,
    path_key: String,
    recency: usize,
}

fn sort_rows(rows: &mut [SortableRow], sort: RepoPickerSort) {
    match sort {
        RepoPickerSort::Newest => rows.sort_by_key(|row| row.recency),
        RepoPickerSort::Oldest => rows.sort_by_key(|row| std::cmp::Reverse(row.recency)),
        RepoPickerSort::Name => rows.sort_by(|a, b| {
            a.name_key
                .cmp(&b.name_key)
                .then_with(|| a.path_key.cmp(&b.path_key))
        }),
        RepoPickerSort::Path => rows.sort_by(|a, b| a.path_key.cmp(&b.path_key)),
    }
}

/// A repo row rendered as `name - parent path`, mirroring the recent-repository
/// picker so both switchers read the same way.
fn repo_picker_item(
    workdir: &std::path::Path,
    alias: Option<&str>,
) -> components::PickerPromptItem {
    let (name, detail) = match alias {
        Some(alias) => (Some(alias), Some(workdir)),
        None => (
            workdir.file_name().and_then(|n| n.to_str()),
            workdir.parent(),
        ),
    };
    match (name, detail) {
        (Some(name), Some(parent)) => components::PickerPromptItem::from_parts([
            components::PickerPromptItemPart::new(name.to_owned())
                .profile(components::TextTruncationProfile::End)
                .flexible(false),
            components::PickerPromptItemPart::separator(" - "),
            components::PickerPromptItemPart::path(parent.display().to_string()),
        ]),
        (Some(name), None) => {
            components::PickerPromptItem::from_parts([components::PickerPromptItemPart::new(
                name.to_owned(),
            )
            .profile(components::TextTruncationProfile::End)
            .flexible(false)])
        }
        _ => components::PickerPromptItem::single(
            crate::view::path_display::home_relative_display(workdir).to_string(),
            components::TextTruncationProfile::Path,
        ),
    }
}

/// Pinned repositories first, then the ones that are open, then the session's
/// recent repositories that are neither — i.e. recently closed. A repository
/// appears exactly once: pinning lifts it out of its home section rather than
/// duplicating it, so every row is a distinct arrow-key target.
///
/// The three sections live in one flat list so the rendered rows, keyboard
/// navigation and Enter target share an index space.
/// Workspaces lead the list when browsing or choosing a workspace, but are
/// omitted before matching during a repository search.
pub(super) fn entries(
    this: &PopoverHost,
    query: &str,
) -> Vec<(RepoPickerEntry, components::PickerPromptItem)> {
    let sort = this.repo_picker_sort;
    // Pins, recents and open workdirs are all canonicalized before they are
    // stored, so plain equality is enough to match them up.
    let is_pinned = |path: &std::path::Path| this.cached_pinned_repos.iter().any(|p| p == path);
    let open_repo_for = |path: &std::path::Path| {
        this.state
            .repos
            .iter()
            .find(|repo| repo.spec.workdir == path)
    };

    let workspace_rows = if show_workspaces(this, query) {
        workspace_rows(this.cached_workspaces.clone(), sort)
    } else {
        Vec::new()
    };
    if scope(this) == RepoPickerScope::WorkspacesOnly {
        return workspace_rows
            .into_iter()
            .map(|row| (row.entry, row.item))
            .collect();
    }

    // A pin outlives both the recents cap and the repository being closed, so
    // this section is built from the pin list itself and nothing else.
    //
    // Pins are stored oldest-first, but `recency` counts the other way in every
    // section, so the index is flipped here — otherwise "Newest" would list the
    // oldest pin at the top while the two sections below it read newest-first.
    let last_pin = this.cached_pinned_repos.len().saturating_sub(1);
    let mut pinned_rows = this
        .cached_pinned_repos
        .iter()
        .enumerate()
        .map(|(pin_ix, path)| {
            let open = open_repo_for(path);
            let entry = match open {
                Some(repo) => RepoPickerEntry::Open(repo.id),
                None => RepoPickerEntry::Closed(path.clone()),
            };
            // Unpinning is a context-menu action, so a pinned row has no `x`:
            // one trailing button cannot mean both "unpin" and "forget".
            sortable_row(
                entry,
                path,
                &this.repository_names,
                open,
                PINNED_SECTION,
                last_pin - pin_ix,
                false,
            )
        })
        .collect::<Vec<_>>();

    // Open repositories rank by last activation, newest first; repos that were
    // never activated (no timestamp) sort as the oldest.
    let mut open_by_recency = this
        .state
        .repos
        .iter()
        .filter(|repo| !is_pinned(&repo.spec.workdir))
        .collect::<Vec<_>>();
    open_by_recency.sort_by(|a, b| match (a.last_active_at, b.last_active_at) {
        (Some(a), Some(b)) => b.cmp(&a),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });

    let mut open_rows = open_by_recency
        .into_iter()
        .enumerate()
        .map(|(recency, repo)| {
            sortable_row(
                RepoPickerEntry::Open(repo.id),
                &repo.spec.workdir,
                &this.repository_names,
                Some(repo),
                OPEN_SECTION,
                recency,
                false,
            )
        })
        .collect::<Vec<_>>();

    // The session's recent list is already most-recent-first, so its index is
    // the recency rank.
    let mut recent_rows = this
        .cached_recent_repos
        .iter()
        .filter(|path| open_repo_for(path).is_none() && !is_pinned(path))
        .enumerate()
        .map(|(recency, path)| {
            sortable_row(
                RepoPickerEntry::Closed(path.clone()),
                path,
                &this.repository_names,
                None,
                RECENTLY_CLOSED_SECTION,
                recency,
                // Only recents can be forgotten; open repositories leave the
                // list by being closed.
                true,
            )
        })
        .collect::<Vec<_>>();

    sort_rows(&mut pinned_rows, sort);
    sort_rows(&mut open_rows, sort);
    sort_rows(&mut recent_rows, sort);

    workspace_rows
        .into_iter()
        .chain(pinned_rows)
        .chain(open_rows)
        .chain(recent_rows)
        .map(|row| (row.entry, row.item))
        .collect()
}

fn workspace_rows(
    mut workspaces: Vec<session::Workspace>,
    sort: RepoPickerSort,
) -> Vec<SortableRow> {
    crate::workspaces::sort_workspaces(&mut workspaces);
    let mut rows = workspaces
        .into_iter()
        .enumerate()
        .map(|(recency, workspace)| workspace_row(workspace, recency))
        .collect::<Vec<_>>();
    sort_rows(&mut rows, sort);
    rows
}

fn workspace_row(workspace: session::Workspace, recency: usize) -> SortableRow {
    let name_key = workspace.display_name().to_lowercase();
    let path_key = workspace
        .repositories
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase();
    SortableRow {
        entry: RepoPickerEntry::Workspace(workspace.id),
        item: crate::view::workspace_picker::workspace_picker_item(&workspace)
            .section(WORKSPACES_SECTION),
        name_key,
        path_key,
        recency,
    }
}

fn sortable_row(
    entry: RepoPickerEntry,
    workdir: &std::path::Path,
    names: &RepositoryNames,
    open: Option<&RepoState>,
    section: &'static str,
    recency: usize,
    removable: bool,
) -> SortableRow {
    let (name, linked) = match names.target(workdir) {
        Some(target) => (target.custom_name.as_deref(), target.linked),
        None => (
            open.and_then(repository_names::custom_name),
            open.is_some_and(|repo| repo.is_linked_worktree),
        ),
    };
    let alias = name.map(|name| repository_names::label(workdir, Some(name), linked));
    let folder = path_display::repo_path_name(workdir);
    let item = repo_picker_item(workdir, alias.as_deref())
        .repository_badge(components::RepositoryBadge::for_name(
            name.unwrap_or(&folder),
            open.map_or_else(|| names.is_submodule(workdir), RepoState::is_submodule),
        ))
        .section(section);
    SortableRow {
        entry,
        item: if removable { item.removable() } else { item },
        name_key: alias.as_ref().unwrap_or(&folder).to_lowercase(),
        path_key: workdir.display().to_string().to_lowercase(),
        recency,
    }
}

/// Digest of everything [`entries`] reads, for the rows cache to key on.
///
/// Held as a hash rather than by value because these are lists: pins are
/// uncapped, so a key that owned them would clone every path on every render —
/// more than the rebuild it is there to avoid. Miss an input here and the picker
/// shows a stale list with nothing to say so, the trap
/// [`super::rows_cache`] and [`super::fingerprint`] both carry.
fn rows_signature(this: &PopoverHost, query: &str) -> u64 {
    use std::hash::Hash;

    super::rows_cache::signature(|hasher| {
        this.repo_picker_sort.hash(hasher);
        this.repository_names.label_revision.hash(hasher);
        scope(this).hash(hasher);
        // Search changes the model only when there are workspace rows to omit.
        // Later query edits reuse the repository rows without building them again.
        let show_workspaces = show_workspaces(this, query);
        show_workspaces.hash(hasher);
        if show_workspaces {
            this.cached_workspaces.hash(hasher);
            this.cached_workspace_id.hash(hasher);
        }
        this.cached_pinned_repos.hash(hasher);
        this.cached_recent_repos.hash(hasher);
        // Marks the row for the repository that is active.
        this.state.active_repo.hash(hasher);
        this.state.repos.len().hash(hasher);
        for repo in &this.state.repos {
            repo.id.hash(hasher);
            repo.spec.workdir.hash(hasher);
            repository_names::custom_name(repo).hash(hasher);
            repo.is_linked_worktree.hash(hasher);
            repo.is_submodule().hash(hasher);
            // The open section ranks by last activation, so a bump reorders it.
            repo.last_active_at.hash(hasher);
        }
    })
}

/// The picker's rows, built once per change to the data behind them.
///
/// `PopoverHost` is an uncached overlay view — a hover moving between rows
/// re-renders the whole popover — and every caller here goes through the cache,
/// so those frames reuse the rows instead of rebuilding a `PickerPromptItem`
/// and two lowercased sort keys per repository.
pub(super) fn cached(
    this: &PopoverHost,
    query: &str,
) -> std::rc::Rc<super::rows_cache::CachedRows<RepoPickerEntry>> {
    let query = query.trim();
    let key = super::rows_cache::RowsCacheKey::new(
        super::rows_cache::RowsCacheOwner::RepoPicker,
        rows_signature(this, query),
        query,
    )
    // Must match what `panel` renders with, or Enter activates a different row
    // than the highlighted one.
    .with_collapsed(&collapsed_sections(this, query));
    super::rows_cache::get_or_build(&this.repo_picker_rows_cache, key, |_now| {
        let entries = entries(this, query);
        let marked_index = this
            .cached_workspace_id
            .and_then(|workspace_id| {
                entries
                    .iter()
                    .position(|(entry, _)| *entry == RepoPickerEntry::Workspace(workspace_id))
            })
            .or_else(|| {
                this.state.active_repo.and_then(|active| {
                    entries
                        .iter()
                        .position(|(entry, _)| *entry == RepoPickerEntry::Open(active))
                })
            });
        let (payloads, items) = entries.into_iter().unzip();
        (items, payloads, marked_index)
    })
}

/// Keeps an open "all repositories" picker's labels current.
pub(super) fn observe_names(cx: &mut gpui::Context<PopoverHost>) {
    gitcomet_ui_kit::globals::subscribe::<RepositoryNames, _>(cx, names_changed).detach();
}

fn names_changed(this: &mut PopoverHost, cx: &mut gpui::Context<PopoverHost>) {
    if !matches!(
        this.popover,
        Some(PopoverKind::RepoPicker {
            scope: RepoPickerScope::All
        })
    ) {
        return;
    }
    let names = RepositoryNames::snapshot(cx);
    if names.label_revision == this.repository_names.label_revision {
        return;
    }
    if this.repo_picker_sort_menu_open {
        this.repository_names = names;
        return;
    }
    let previous = this
        .picker_row_menu
        .as_ref()
        .map(|menu| menu.display_index)
        .or(this.repo_picker_selected_index);
    let next = if this.picker_row_menu.is_some() {
        this.repository_names = names;
        picker_row_menu::relocate(this, cx)
    } else {
        let query = &this.repo_picker_search_query;
        let selection = previous.and_then(|ix| cached(this, query).filtered_payload(ix).cloned());
        this.repository_names = names;
        let rows = cached(this, query);
        this.repo_picker_selected_index = selection
            .and_then(|entry| {
                (0..rows.filtered_len()).find(|ix| rows.filtered_payload(*ix) == Some(&entry))
            })
            .or_else(|| (!query.is_empty() && rows.filtered_len() > 0).then_some(0));
        this.repo_picker_selected_index
    };
    if next != previous
        && let Some(index) = next
    {
        this.reveal_repo_picker_row(index, cx);
    }
    cx.notify();
}

/// The picker rows in display order for the current query, paired with the
/// scroll-child index each row occupies (section headers take child slots too).
#[cfg(test)]
pub(super) fn filtered_layout(
    this: &PopoverHost,
    query: &str,
) -> (Vec<RepoPickerEntry>, components::PickerPromptLayout) {
    let rows = cached(this, query);
    (rows.filtered_payloads(), (*rows.layout).clone())
}

/// Open a workspace row from this picker's window: an empty window adopts it,
/// otherwise its own window is focused or opened.
pub(super) fn activate_workspace(
    this: &mut PopoverHost,
    workspace_id: session::WorkspaceId,
    cx: &mut gpui::Context<PopoverHost>,
) {
    this.close_popover(cx);
    let root_view = this.root_view.clone();
    cx.defer(move |cx| {
        let Ok(window_id) = root_view.read_with(cx, |root, _| root.window_handle.window_id())
        else {
            return;
        };
        crate::app::open_workspace_in_window(cx, window_id, workspace_id);
    });
}

/// What the arrow keys walk in the picker: repository rows normally, sort
/// options while the sort menu covers the list, and the row actions while a
/// repository's context menu floats over it.
#[derive(Clone, Debug)]
pub(super) enum RepoPickerNavTarget {
    Entry(RepoPickerEntry),
    Sort(RepoPickerSort),
    RowAction(usize),
}

pub(super) enum NavRows {
    Entries(std::rc::Rc<super::rows_cache::CachedRows<RepoPickerEntry>>),
    Sort,
    RowMenu(usize),
}

impl super::picker_nav::PickerNavRows for NavRows {
    type Item = RepoPickerNavTarget;

    fn len(&self) -> usize {
        match self {
            Self::Entries(rows) => rows.len(),
            Self::Sort => RepoPickerSort::ALL.len(),
            Self::RowMenu(count) => *count,
        }
    }

    fn get(&self, index: usize) -> Option<Self::Item> {
        match self {
            Self::Entries(rows) => rows.get(index).map(RepoPickerNavTarget::Entry),
            Self::Sort => RepoPickerSort::ALL
                .get(index)
                .copied()
                .map(RepoPickerNavTarget::Sort),
            Self::RowMenu(count) => {
                (index < *count).then_some(RepoPickerNavTarget::RowAction(index))
            }
        }
    }
}

pub(super) fn nav_targets(
    this: &PopoverHost,
    query: &str,
    cx: &gpui::Context<PopoverHost>,
) -> NavRows {
    if let Some(nav_len) = picker_row_menu::nav_len(this, cx) {
        NavRows::RowMenu(nav_len)
    } else if this.repo_picker_sort_menu_open {
        NavRows::Sort
    } else {
        NavRows::Entries(cached(this, query))
    }
}

pub(super) fn activate_nav_target(
    this: &mut PopoverHost,
    target: RepoPickerNavTarget,
    window: &mut Window,
    cx: &mut gpui::Context<PopoverHost>,
) {
    match target {
        RepoPickerNavTarget::Entry(entry) => activate(this, entry, cx),
        RepoPickerNavTarget::Sort(sort) => apply_sort(this, sort, cx),
        RepoPickerNavTarget::RowAction(ix) => picker_row_menu::activate_nth(this, ix, window, cx),
    }
}

/// Escape backs out of whatever is layered over the repository list — the row
/// menu, then the sort menu — and only closes the picker once the list itself is
/// showing again.
pub(super) fn dismiss(this: &mut PopoverHost, cx: &mut gpui::Context<PopoverHost>) {
    if this.picker_row_menu.is_some() {
        picker_row_menu::close(this, cx);
        return;
    }
    if this.repo_picker_sort_menu_open {
        toggle_sort_menu(this, cx);
        return;
    }
    this.close_popover(cx);
}

pub(super) fn toggle_sort_menu(this: &mut PopoverHost, cx: &mut gpui::Context<PopoverHost>) {
    this.repo_picker_sort_menu_open = !this.repo_picker_sort_menu_open;
    // The selection index is shared between the repo list and the sort menu, so
    // reset it whenever the two swap places.
    this.repo_picker_selected_index = None;
    cx.notify();
}

pub(super) fn apply_sort(
    this: &mut PopoverHost,
    sort: RepoPickerSort,
    cx: &mut gpui::Context<PopoverHost>,
) {
    this.repo_picker_sort = sort;
    this.repo_picker_sort_menu_open = false;
    this.repo_picker_selected_index = None;
    persist_sort(sort);
    cx.notify();
}

/// The `Sort ▾` toggle that sits at the right edge of the query row.
fn sort_toggle(this: &PopoverHost, cx: &mut gpui::Context<PopoverHost>) -> impl IntoElement {
    let theme = AppTheme::current(cx);
    let ui_scale = super::popover_ui_scale(cx);
    let scaled_px = crate::ui_scale::scaler(ui_scale);
    let menu_open = this.repo_picker_sort_menu_open;

    div()
        .id("repo_picker_sort_toggle")
        .debug_selector(|| "repo_picker_sort_toggle".to_string())
        .flex()
        .items_center()
        .gap(scaled_px(4.0))
        .h(scaled_px(24.0))
        .px(scaled_px(8.0))
        .rounded(px(theme.radii.control))
        .text_size(theme.ui_text(12.0))
        .text_color(if menu_open {
            theme.colors.foreground.primary
        } else {
            theme.colors.foreground.secondary
        })
        .control_interaction(
            controls::InteractionStyle::new(theme),
            controls::InteractionState::default().open(menu_open),
        )
        .child(sort_toggle_label(this.repo_picker_sort))
        .child(crate::view::icons::svg_icon(
            "icons/chevron_down.svg",
            theme.colors.foreground.secondary,
            scaled_px(12.0),
        ))
        .on_activate(
            false,
            controls::ControlActivation::Action,
            cx.listener(|this, _e: &ClickEvent, _w, cx| {
                toggle_sort_menu(this, cx);
            }),
        )
}

fn sort_toggle_label(sort: RepoPickerSort) -> String {
    format!("Sort: {}", sort.label())
}

/// The sort options, rendered in place of the repository rows while the menu is
/// open. Picking one collapses the menu back to the list.
fn sort_menu(this: &PopoverHost, cx: &mut gpui::Context<PopoverHost>) -> impl IntoElement {
    let theme = AppTheme::current(cx);
    let ui_scale_percent = super::popover_ui_scale(cx).percent();
    let current = this.repo_picker_sort;
    let selected_index = this.repo_picker_selected_index;

    let mut menu = div()
        .id("repo_picker_sort_menu")
        .flex()
        .flex_col()
        .w_full()
        .p(crate::ui_scale::design_px_from_percent(
            4.0,
            ui_scale_percent,
        ));
    for (ix, sort) in RepoPickerSort::ALL.into_iter().enumerate() {
        menu = menu.child(
            components::ContextMenuEntry::new(
                ("repo_picker_sort_option", ix),
                components::ContextMenuText::new(sort.label()),
            )
            .icon(if sort == current {
                components::ContextMenuIconSlot::Icon("icons/check.svg".into())
            } else {
                components::ContextMenuIconSlot::Reserved
            })
            .tone(components::ContextMenuTone::Accent)
            .selected(selected_index == Some(ix))
            .on_select(theme, ui_scale_percent, cx, move |this, _e, _w, cx| {
                apply_sort(this, sort, cx);
            })
            .debug_selector(move || format!("repo_picker_sort_option_{ix}")),
        );
    }
    menu
}

pub(super) fn activate(
    this: &mut PopoverHost,
    entry: RepoPickerEntry,
    cx: &mut gpui::Context<PopoverHost>,
) {
    // Deferred: activation can run inside a root-view update.
    let root_view = this.root_view.clone();
    cx.defer(move |cx| {
        let _ = root_view.request(RootRequest::ShowRepositoryCanvas, None, cx);
    });
    match entry {
        RepoPickerEntry::Workspace(workspace_id) => activate_workspace(this, workspace_id, cx),
        RepoPickerEntry::Open(repo_id) => {
            this.store.dispatch(Msg::SetActiveRepo { repo_id });
            this.close_popover(cx);
        }
        RepoPickerEntry::Closed(path) => {
            this.close_popover(cx);
            let root_view = this.root_view.clone();
            cx.defer(move |cx| {
                let _ = root_view.request(RootRequest::OpenRepoPath(path), None, cx);
            });
        }
    }
}

/// Drops a recently-closed entry from the session's recent list. Open and pinned
/// repositories have no `x` and no menu entry for this, and the guards below
/// keep it that way: a pin is what keeps a closed repository listed at all, so
/// forgetting one would drop it out of the picker with nothing to bring it back.
pub(super) fn forget(
    this: &mut PopoverHost,
    entry: &RepoPickerEntry,
    cx: &mut gpui::Context<PopoverHost>,
) {
    let RepoPickerEntry::Closed(path) = entry else {
        return;
    };
    if this.cached_pinned_repos.iter().any(|pin| pin == path) {
        return;
    }
    this.store.forget_recent_repo(path);
    this.cached_recent_repos.retain(|recent| recent != path);
    // The rows below the removed one shift up, so a stale selection would
    // point at a different repository than the one it highlighted.
    this.repo_picker_selected_index = None;
    cx.notify();
}

pub(super) fn panel(this: &mut PopoverHost, cx: &mut gpui::Context<PopoverHost>) -> gpui::Div {
    let theme = AppTheme::current(cx);
    let ui_scale = super::popover_ui_scale(cx);
    let ui_scale_percent = ui_scale.percent();
    let scaled_px = crate::ui_scale::scaler(ui_scale_percent);
    let width = super::PICKER_WIDTH;

    if let Some(search) = this.repo_picker_search_input.clone() {
        // Match the Create Branch search field: a chromeless input, here with a
        // leading magnifier to read as a search box, sitting in the popover card.
        search.update(cx, |input, cx| {
            input.set_chrome(components::TextInputChrome::None, cx);
            input.set_leading_icon(Some("icons/zoom.svg"), cx);
        });

        let query = search.read(cx).text().trim().to_string();
        let built = cached(this, &query);
        // One list behind all three row callbacks: each closure lives as long as
        // the elements it is attached to, so cloning the vector per callback
        // would hold three copies of every path for the frame.
        let row_entries = std::rc::Rc::clone(&built.payloads);
        let select_entries = std::rc::Rc::clone(&built.payloads);
        let remove_entries = std::rc::Rc::clone(&built.payloads);

        let row_menu = this.picker_row_menu.as_ref();
        let workspaces_only = scope(this) == RepoPickerScope::WorkspacesOnly;
        let mut prompt = components::PickerPrompt::new(search, this.picker_prompt_scroll.clone())
            // Prebuilt items and layout: the cache already filtered, sorted and
            // folded them, so `render` must not repeat that work. The collapsed
            // sections are baked into that layout rather than handed to the
            // picker separately.
            .prebuilt_items(
                std::rc::Rc::clone(&built.items),
                std::rc::Rc::clone(&built.layout),
            )
            // A long pin list renders only what is on screen; keyboard
            // navigation scrolls by the row geometry to match
            // (`scroll_picker_prompt_to_row`), which has to be told the same
            .tooltip_host(this.tooltip_host.clone())
            .empty_text(match (workspaces_only, query.is_empty()) {
                (true, _) => "No workspaces",
                (false, true) => "No workspaces or repositories",
                (false, false) => "No repositories",
            })
            .max_height(scaled_px(REPO_PICKER_LIST_MAX_HEIGHT_PX))
            // While a row menu is open the arrow keys walk its actions, so the
            // list's highlight marks the invoking row instead — without the
            // Enter hint, which now belongs to the menu.
            .selected_index(
                row_menu
                    .map(|menu| menu.display_index)
                    .or(this.repo_picker_selected_index),
            )
            .marked_index(built.marked_index)
            .padded_query_row()
            .remove_tooltip("Remove from recently closed")
            .on_context_menu(cx.listener(
                move |this, event: &components::PickerPromptContextMenuEvent, _window, cx| {
                    let Some(entry) = row_entries.get(event.original_index).cloned() else {
                        return;
                    };
                    let target = picker_row_menu::PickerRowMenuTarget::Repo(entry);
                    if !target.has_menu(this) {
                        return;
                    }
                    picker_row_menu::open(this, target, event.display_index, event.position, cx);
                },
            ));
        if !workspaces_only {
            prompt = prompt.query_row_trailing(sort_toggle(this, cx));
        }
        // A query suspends collapse, so the headers are plain labels while one
        // is active: leaving them clickable would let a click flip the persisted
        // fold with nothing moving on screen to show for it.
        if query.is_empty() {
            prompt = prompt.on_toggle_section(cx.listener(
                |this, label: &gpui::SharedString, _window, cx| {
                    toggle_section(this, label, cx);
                },
            ));
        }
        // The row a menu was opened on gets the plain highlight every other
        // right-clicked row in the app gets: no Enter hint.
        if row_menu.is_none() {
            prompt = prompt.selected_hint("Enter");
        }
        if this.repo_picker_sort_menu_open {
            prompt = prompt.list_override(sort_menu(this, cx));
        }

        components::context_menu(
            theme,
            prompt.render_with_remove(
                theme,
                ui_scale_percent,
                cx,
                move |this, ix, _e, _w, cx| {
                    if let Some(entry) = select_entries.get(ix).cloned() {
                        activate(this, entry, cx);
                    }
                },
                move |this, ix, _w, cx| {
                    if let Some(entry) = remove_entries.get(ix).cloned() {
                        forget(this, &entry, cx);
                    }
                },
            ),
        )
        // Fixed width: PickerPrompt rows size with `w_full`, which does not
        // stretch under fit-content parents.
        .w(width.preferred_px(ui_scale))
    } else {
        // No search input yet, so no cache key to build one against: this is the
        // plain menu the picker falls back to, and it is not windowed.
        let entries = entries(this, "");
        let mut menu = div()
            .flex()
            .flex_col()
            .min_w(width.min_px(ui_scale))
            .max_w(width.max_px(ui_scale));
        let mut section: Option<&str> = None;
        for (ix, (entry, item)) in entries.iter().enumerate() {
            let entry_section = item.section_label().map_or(OPEN_SECTION, |s| s.as_ref());
            if section != Some(entry_section) {
                section = Some(entry_section);
                menu = menu.child(components::context_menu_header(
                    theme,
                    ui_scale_percent,
                    entry_section.to_owned(),
                    None,
                    cx,
                ));
            }
            // A workspace is named, a repository is shown by its path.
            let label = match entry {
                RepoPickerEntry::Workspace(workspace_id) => this
                    .cached_workspaces
                    .iter()
                    .find(|workspace| workspace.id == *workspace_id)
                    .map(|workspace| (gpui::SharedString::from(workspace.display_name()), false)),
                RepoPickerEntry::Open(repo_id) => this
                    .state
                    .repos
                    .iter()
                    .find(|repo| repo.id == *repo_id)
                    .map(|repo| (path_display::path_display_shared(&repo.spec.workdir), true)),
                RepoPickerEntry::Closed(path) => {
                    Some((path_display::path_display_shared(path), true))
                }
            };
            let Some((label, is_path)) = label else {
                continue;
            };
            let entry = entry.clone();
            menu = menu.child(
                components::ContextMenuEntry::new(
                    ("repo_item", ix),
                    if is_path {
                        components::ContextMenuText::path_single_line(label)
                    } else {
                        components::ContextMenuText::new(label)
                            .max_lines(1)
                            .tooltip_mode(components::TruncatedTextTooltipMode::FullTextIfTruncated)
                    },
                )
                .tooltip_host(this.tooltip_host.clone())
                .on_select(theme, ui_scale_percent, cx, move |this, _e, _w, cx| {
                    activate(this, entry.clone(), cx);
                }),
            );
        }
        components::context_menu(theme, menu)
    }
}

#[cfg(test)]
mod tests;
