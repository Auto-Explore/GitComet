use super::*;
use crate::view::components::{QuickSearchBar, QuickSearchStatus};

/// The file query's line height; it grows to three lines, then scrolls.
pub(super) const FILE_SEARCH_LINE_HEIGHT_PX: f32 = 18.0;
const FILE_SEARCH_MAX_LINES: f32 = 3.0;

pub(super) struct SteppedMatch {
    pub(super) index: usize,
    position: usize,
    row_keys: Rc<[SharedString]>,
    last_layout: Option<(Rc<[Pixels]>, f32)>,
}

impl SteppedMatch {
    pub(super) fn follow_after_layout(
        &mut self,
        tops: &sidebar_sticky::RowTops,
        viewport: Range<f32>,
    ) -> bool {
        let offsets = tops.offsets();
        if self
            .last_layout
            .as_ref()
            .is_some_and(|(old, _)| Rc::ptr_eq(old, &offsets))
        {
            return false;
        }
        let center = tops.top(self.index) + tops.line() / 2.0;
        self.last_layout
            .replace((offsets, center))
            .is_none_or(|(_, previous)| viewport.contains(&previous))
    }

    pub(super) fn restore(&mut self, list: &SidebarPresentation) -> bool {
        if Rc::ptr_eq(&self.row_keys, &list.row_keys) {
            return true;
        }
        let key = &self.row_keys[self.index];
        let Some(index) = list.row_keys.iter().position(|row| row == key) else {
            return false;
        };
        self.index = index;
        self.position = list.rows[..index]
            .iter()
            .filter(|row| row.searchable())
            .count();
        self.row_keys = Rc::clone(&list.row_keys);
        true
    }
}

pub(super) struct SectionLocatorCache {
    state: Arc<AppState>,
    section: CollapsedSidebarSection,
    target: Option<sticky::NavigationTarget>,
}

impl SidebarPaneView {
    /// Any press in the sidebar moves focus into it, so Cmd/Ctrl-F opens its
    /// search. Capture runs before children, which may stop the press (a
    /// scrollbar does); a child that focuses itself still wins.
    pub(super) fn focus_sidebar_on_press(
        &mut self,
        _: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.sidebar_focus.contains_focused(window, cx) {
            window.focus(&self.sidebar_focus, cx);
        }
    }

    /// Whether keyboard focus is anywhere in the sidebar.
    pub(in crate::view) fn contains_focus(&self, window: &Window, cx: &gpui::App) -> bool {
        self.sidebar_focus.contains_focused(window, cx)
    }

    /// Whether this pane's search shows the file list (the Files mode or the
    /// collapsed Files flyout) rather than the branch list.
    fn search_targets_files(&self) -> bool {
        self.collapsed_popover_section
            .as_ref()
            .map_or(self.state.sidebar_mode == SidebarMode::Files, |section| {
                *section == CollapsedSidebarSection::Files
            })
    }

    /// Cmd/Ctrl-F with focus in the sidebar: open the search of the list it
    /// shows, or refocus it with its query selected when already open.
    /// Returns false where there is no list to search (the History tab, an
    /// extension tab).
    pub(in crate::view) fn open_search(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let files = self.search_targets_files();
        if self.collapsed_popover_section.is_none()
            && !matches!(
                self.state.sidebar_mode,
                SidebarMode::Files | SidebarMode::Branches
            )
        {
            return false;
        }
        if files {
            self.file_search_open = true;
        } else {
            self.branch_search_open = true;
        }
        let input = if files {
            self.file_browser_search_input.clone()
        } else {
            self.branch_filter_input.clone()
        };
        input.update(cx, |input, cx| input.select_all_text(window, cx));
        window.focus(&input.read(cx).focus_handle(), cx);
        cx.notify();
        true
    }

    /// The search icon: open the shown list's search as Cmd/Ctrl-F does, or
    /// close it as its ✕ does.
    fn toggle_search(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let files = self.search_targets_files();
        if self.sidebar_search_open(files) {
            self.close_sidebar_search(files, window, cx);
        } else {
            self.open_search(window, cx);
        }
    }

    fn sidebar_search_open(&self, files: bool) -> bool {
        if files {
            self.file_search_open
        } else {
            self.branch_search_open
        }
    }

    /// The search icon beside the header's other icons, in the expanded
    /// sidebar's tab strip and in a collapsed section's flyout.
    pub(super) fn render_search_toggle(
        &self,
        id: &'static str,
        tool_size: Pixels,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = AppTheme::current(cx);
        let scale = ui_scale::UiScale::current(cx);
        let files = self.search_targets_files();
        let open = self.sidebar_search_open(files);
        let label = if files {
            "Search files"
        } else {
            "Search branches"
        };
        let (tooltip, keys) = components::quick_search_toggle_tooltip(label, open);
        components::Button::new(id, "")
            .open(open)
            .selection_outline(false)
            .selected_bg(with_alpha(theme.colors.sidebar.foreground, 0.08))
            .start_slot(crate::view::icons::svg_icon(
                components::QUICK_SEARCH_ICON,
                if open {
                    theme.colors.sidebar.foreground
                } else {
                    theme.colors.foreground.secondary
                },
                scale.px(14.0),
            ))
            .borderless()
            .square(tool_size)
            .style(components::ButtonStyle::Subtle)
            .on_click(theme, cx, |this, _, window, cx| {
                this.toggle_search(window, cx)
            })
            .gitcomet_tooltip_keyed(theme, tooltip, keys)
            .debug_selector(move || id.to_owned())
            .into_any_element()
    }

    /// F2/F3 with focus in the sidebar: step its open search. Returns false
    /// when it is closed, so the keys keep their main-pane meaning.
    pub(in crate::view) fn step_search(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let files = self.search_targets_files();
        let open = self.sidebar_search_open(files);
        if open {
            self.sidebar_search_step(files, forward, window, cx);
        }
        open
    }

    /// Close the search: clear its query and hand focus back to the sidebar,
    /// so another Cmd/Ctrl-F reopens it.
    fn close_sidebar_search(
        &mut self,
        files: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if files {
            self.file_search_open = false;
            self.file_search_bar.dismiss_menu();
        } else {
            self.branch_search_open = false;
            self.branch_search_bar.dismiss_menu();
        }
        self.clear_sidebar_search(files, cx);
        window.focus(
            if files {
                &self.explorer_focus
            } else {
                &self.sidebar_focus
            },
            cx,
        );
        cx.notify();
    }

    /// Escape in the bar: close its overflow menu first, then the bar.
    fn sidebar_search_escape(
        &mut self,
        files: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let bar = if files {
            &self.file_search_bar
        } else {
            &self.branch_search_bar
        };
        if bar.dismiss_menu() {
            cx.notify();
        } else {
            self.close_sidebar_search(files, window, cx);
        }
    }

    fn clear_sidebar_search(&mut self, files: bool, cx: &mut gpui::Context<Self>) {
        if files {
            self.file_browser_search_input
                .update(cx, |input, cx| input.set_text("", cx));
            if let Some(repo_id) = self.active_repo_id() {
                self.store.dispatch(Msg::SetFileBrowserSearch {
                    repo_id,
                    query: String::new(),
                });
            }
            self.file_browser_scroll
                .scroll_to_item(0, gpui::ScrollStrategy::Top);
            cx.notify();
        } else {
            self.clear_branch_filter(cx);
        }
    }

    pub(super) fn on_sidebar_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        if event.keystroke.key == "/"
            && (self.sidebar_focus.is_focused(window) || self.explorer_focus.is_focused(window))
            && (self.collapsed_popover_section.is_some()
                || (!self.file_history_shown(cx)
                    && self
                        .extension_tabs
                        .as_ref()
                        .and_then(SidebarExtensionTabs::showing)
                        .is_none()))
        {
            self.open_search(window, cx);
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key != "escape" {
            return;
        }
        let files = self.search_targets_files();
        if self.sidebar_search_open(files) {
            self.sidebar_search_escape(files, window, cx);
        } else if self.collapsed_popover_section.is_some() {
            let root = self.root_view.clone();
            cx.defer(move |cx| {
                let _ = root.update(cx, |root, cx| root.close_sidebar_collapsed_popover(cx));
            });
        } else {
            return;
        }
        cx.stop_propagation();
    }

    pub(super) fn cached_file_matchers(&self) -> Rc<Vec<TextSearchMatcher>> {
        let query = self
            .active_repo()
            .map_or("", |repo| repo.file_browser.search_query.as_str());
        let mut cache = self.file_matchers_cache.borrow_mut();
        if let Some((cached, options, matchers)) = cache.as_ref()
            && cached == query
            && *options == self.file_search_options
        {
            return Rc::clone(matchers);
        }
        let matchers = Rc::new(file_search_matchers(query, self.file_search_options));
        *cache = Some((
            query.to_owned(),
            self.file_search_options,
            Rc::clone(&matchers),
        ));
        matchers
    }

    /// The path a file-browser row shows, for matching and selecting it.
    fn file_browser_row_path<'a>(
        &'a self,
        row: &'a FileBrowserVisibleRow,
    ) -> Option<&'a std::path::Path> {
        match row {
            FileBrowserVisibleRow::FileSetFile { path, .. } => Some(path.as_path()),
            FileBrowserVisibleRow::Entry { entry_index, .. } => self
                .active_repo()
                .and_then(|repo| repo.file_browser.entries.ready())
                .and_then(|entries| entries.get(*entry_index))
                .map(|entry| entry.path.as_path()),
            FileBrowserVisibleRow::FileSetHeader { .. }
            | FileBrowserVisibleRow::NameEntry { .. } => None,
        }
    }

    /// Indices of the file rows the search matches, cached per row
    /// list (the list is rebuilt whenever the query or options change).
    fn file_search_match_rows(&self, cx: &gpui::App) -> Rc<[usize]> {
        let rows = self.file_rows_before_search_folds(cx);
        if let Some((_, matches)) = self
            .file_match_count_cache
            .borrow()
            .as_ref()
            .filter(|(source, _)| Rc::ptr_eq(source, &rows))
        {
            return Rc::clone(matches);
        }
        let matchers = self.cached_file_matchers();
        // Selection is a path. Stepping from an unsaved file to its copy
        // in the tree would land on the same match forever. Prefer the
        // tree, where the selection is drawn. Keep unsaved-only matches
        // in the same path order as the pinned section.
        let mut unsaved = std::collections::BTreeMap::new();
        let mut tree = Vec::new();
        for (ix, row) in rows.iter().enumerate() {
            let Some(path) = self.file_browser_row_path(row) else {
                continue;
            };
            if !file_search_matches(&matchers, &path.to_string_lossy()) {
                continue;
            }
            if matches!(row, FileBrowserVisibleRow::FileSetFile { .. }) {
                unsaved.insert(path, ix);
            } else {
                unsaved.remove(path);
                tree.push(ix);
            }
        }
        let matches: Rc<[usize]> = if unsaved.is_empty() {
            tree.into()
        } else {
            unsaved.into_values().chain(tree).collect()
        };
        *self.file_match_count_cache.borrow_mut() = Some((rows, Rc::clone(&matches)));
        matches
    }

    /// The branch-list rows a search can land on: refs, worktrees,
    /// submodules, annex repositories and stashes, not group headers.
    fn branch_search_match_rows(&mut self) -> Vec<usize> {
        let Some(presentation) = self.branch_sidebar_presentation_cached() else {
            return Vec::new();
        };
        if presentation.search.matcher.is_empty() {
            return Vec::new();
        }
        presentation
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.searchable())
            .map(|(ix, _)| ix)
            .collect()
    }

    /// The zero-based position of the current match among all matches.
    fn sidebar_search_current(&self, files: bool, cx: &gpui::App) -> Option<usize> {
        if files {
            let focused = self.explorer_focused_path()?;
            let rows = self.file_rows_before_search_folds(cx);
            self.file_search_match_rows(cx)
                .iter()
                .position(|&ix| self.file_browser_row_path(&rows[ix]) == Some(focused))
        } else {
            self.branch_search_cursor
                .as_ref()
                .map(|cursor| cursor.position)
        }
    }

    pub(in crate::view) fn stepped_search_row(
        &self,
        window: &Window,
        cx: &gpui::App,
    ) -> Option<usize> {
        let cursor = self.branch_search_cursor.as_ref()?;
        self.branch_filter_input
            .read(cx)
            .focus_handle()
            .is_focused(window)
            .then_some(cursor.index)
    }

    /// ↑/↓ (and Enter, F2/F3) in the bar: move to the previous or next
    /// matching row, wrapping around, as if it had been clicked.
    fn sidebar_search_step(
        &mut self,
        files: bool,
        forward: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if files {
            self.file_search_folds = Default::default();
        } else {
            self.sidebar_presentation_cache.clear_search_folds();
        }
        let matches: Vec<usize> = if files {
            self.file_search_match_rows(cx).to_vec()
        } else {
            self.branch_search_match_rows()
        };
        if matches.is_empty() {
            return;
        }
        let next = match (self.sidebar_search_current(files, cx), forward) {
            (None, true) => 0,
            (None, false) => matches.len() - 1,
            (Some(ix), true) => (ix + 1) % matches.len(),
            (Some(ix), false) => (ix + matches.len() - 1) % matches.len(),
        };
        let row_ix = matches[next];
        let input = if files {
            let rows = self.file_rows_before_search_folds(cx);
            if let Some(path) = self.file_browser_row_path(&rows[row_ix]) {
                self.explorer_select(
                    path.to_owned(),
                    gpui::Modifiers::default(),
                    false,
                    window,
                    cx,
                );
            }
            self.file_browser_scroll
                .scroll_to_item(row_ix, gpui::ScrollStrategy::Center);
            self.file_browser_search_input.clone()
        } else {
            self.select_branch_search_row(row_ix, next, cx);
            self.sticky_context = None;
            self.pending_sidebar_navigation = None;
            self.sidebar_scroll_animation = None;
            self.branch_filter_input.clone()
        };
        // Keep typing in the bar while stepping.
        window.focus(&input.read(cx).focus_handle(), cx);
        cx.notify();
    }

    /// Select a matched branch row the way a click does; other rows (a
    /// worktree, a stash) are only scrolled to.
    fn select_branch_search_row(
        &mut self,
        row_ix: usize,
        position: usize,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(repo_id) = self.active_repo_id() else {
            return;
        };
        let Some(presentation) = self.branch_sidebar_presentation_cached() else {
            return;
        };
        self.branch_search_cursor = Some(SteppedMatch {
            index: row_ix,
            last_layout: None,
            position,
            row_keys: Rc::clone(&presentation.row_keys),
        });
        let BranchSidebarRow::Branch {
            target, is_head, ..
        } = &presentation.rows[row_ix]
        else {
            return;
        };
        let (target, is_head) = (target.clone(), *is_head);
        let pin_key =
            (row_ix < presentation.pins.len()).then(|| presentation.row_keys[row_ix].clone());
        let Some(reveal) = self.active_repo().and_then(|repo| {
            crate::view::rows::sidebar::branch_click_history_reveal_target(repo, &target, is_head)
        }) else {
            return;
        };
        self.select_branch_and_reveal_tip(
            repo_id,
            target,
            reveal.commit_id,
            reveal.fallback_scope,
            pin_key,
            cx,
        );
    }

    /// Whether every row the branch search covers has loaded, so no more
    /// matches can arrive.
    fn branch_search_rows_loaded(&self) -> bool {
        fn loaded<T>(source: &Loadable<T>) -> bool {
            matches!(source, Loadable::Ready(_) | Loadable::Error(_))
        }

        let Some(repo) = self.active_repo() else {
            return false;
        };
        let builtin_ready = |section: SidebarSection| match section {
            SidebarSection::Local => loaded(&repo.branches),
            SidebarSection::Remote => loaded(&repo.remote_branches),
            SidebarSection::Worktrees => loaded(&repo.worktrees),
            SidebarSection::Submodules => loaded(&repo.submodules),
            SidebarSection::Stashes => loaded(&repo.stashes),
            SidebarSection::Tags => loaded(&repo.tags),
            SidebarSection::Annex => loaded(&repo.large_file_support),
        };
        if let Some(section) = &self.collapsed_popover_section {
            return match section {
                CollapsedSidebarSection::Builtin(builtin) => builtin_ready(*builtin),
                CollapsedSidebarSection::Contributed(_) | CollapsedSidebarSection::Files => true,
            };
        }
        SidebarSection::DEFAULT_ORDER.into_iter().all(|section| {
            // Pinned branches remain searchable even when their section is hidden.
            let pinned_source = matches!(section, SidebarSection::Local | SidebarSection::Remote);
            builtin_ready(section)
                || !section.is_available(Some(repo))
                || (!pinned_source
                    && (self.section_is_hidden(&CollapsedSidebarSection::Builtin(section))
                        || self.section_overridden(section.builtin())))
        })
    }

    fn sidebar_search_status(&mut self, files: bool, cx: &gpui::App) -> (QuickSearchStatus, usize) {
        let (empty, invalid, total, complete) = if files {
            let matchers = self.cached_file_matchers();
            let count = self.file_search_match_rows(cx).len();
            (
                matchers.is_empty(),
                matchers.iter().any(|m| m.regex_error().is_some()),
                count,
                self.active_repo().is_some_and(|repo| {
                    matches!(
                        repo.file_browser.entries,
                        Loadable::Ready(_) | Loadable::Error(_)
                    )
                }),
            )
        } else {
            let presentation = self.branch_sidebar_presentation_cached();
            let complete = self.branch_search_rows_loaded();
            presentation.map_or((true, false, 0, complete), |p| {
                (
                    p.search.matcher.is_empty(),
                    p.search.matcher.regex_error().is_some(),
                    p.match_count,
                    complete,
                )
            })
        };
        let status = if files
            && empty
            && file_browser_search_is_active(self.file_browser_search_input.read(cx).text())
        {
            QuickSearchStatus::Searching
        } else if invalid {
            QuickSearchStatus::InvalidRegex
        } else if empty {
            QuickSearchStatus::Empty
        } else if total > 0 {
            QuickSearchStatus::Position {
                current: self.sidebar_search_current(files, cx),
                total,
                complete,
            }
        } else if complete {
            QuickSearchStatus::NoMatches
        } else {
            QuickSearchStatus::Searching
        };
        (status, total)
    }

    pub(super) fn render_sidebar_search(
        &mut self,
        files: bool,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let scale = ui_scale::UiScale::current(cx);
        let (status, total) = self.sidebar_search_status(files, cx);
        let (input, options, bar) = if files {
            (
                self.file_browser_search_input.clone(),
                self.file_search_options,
                Rc::clone(&self.file_search_bar),
            )
        } else {
            (
                self.branch_filter_input.clone(),
                self.branch_search_options,
                Rc::clone(&self.branch_search_bar),
            )
        };
        let input_focus = input.read(cx).focus_handle();
        let input: AnyElement = if files {
            // Pad the first line onto the centre of the bar's control row.
            let file_line = scale.px(FILE_SEARCH_LINE_HEIGHT_PX);
            let file_pad =
                ((components::quick_search_row_height(scale) - file_line) / 2.0).max(px(0.0));
            // An explicit height: the multi-line input fills its parent, so an
            // auto height would take the bar's row instead of the text's lines.
            let file_lines = input.read(cx).text().matches('\n').count() + 1;
            let file_input_height =
                file_line * (file_lines as f32).min(FILE_SEARCH_MAX_LINES) + file_pad * 2.0;
            // The multi-line file query grows to three lines, then scrolls.
            div()
                .id("file_search_input_scroll")
                .relative()
                .w_full()
                .min_w(px(0.0))
                .h(file_input_height)
                .py(file_pad)
                .overflow_y_scroll()
                .track_scroll(&self.file_search_scroll)
                .child(input)
                .into_any_element()
        } else {
            input.into_any_element()
        };
        let step = move |forward: bool| {
            move |this: &mut Self, window: &mut Window, cx: &mut gpui::Context<Self>| {
                this.sidebar_search_step(files, forward, window, cx);
            }
        };
        let bar = QuickSearchBar::new(
            if files {
                "file_search"
            } else {
                "branch_filter"
            },
            &bar,
            status,
        )
        .sidebar(input_focus)
        .input(input)
        .options(
            components::search_toggles(options),
            move |this: &mut Self, toggles, _, cx| {
                let options = components::search_options(toggles);
                if files {
                    this.file_search_options = options;
                    this.file_search_folds = Default::default();
                    this.file_browser_scroll
                        .scroll_to_item(0, gpui::ScrollStrategy::Top);
                } else {
                    this.branch_search_options = options;
                    this.branch_search_cursor = None;
                    this.sticky_context = None;
                    this.pending_sidebar_navigation = None;
                    this.sidebar_scroll_animation = None;
                    this.branches_scroll
                        .scroll_to_item(0, gpui::ScrollStrategy::Top);
                    this.sync_popover_branch_filter(cx);
                }
                cx.notify();
            },
        )
        .navigation(total > 0, step(false), step(true))
        .on_close(move |this, window, cx| this.close_sidebar_search(files, window, cx))
        .render(theme, scale, cx);
        let id = if files {
            "sidebar_files_search"
        } else {
            "sidebar_branches_search"
        };
        div()
            .id(id)
            .debug_selector(move || id.to_owned())
            .flex_none()
            .w_full()
            .min_w(px(0.0))
            .px(scale.px(components::SIDEBAR_INPUT_INSET_PX))
            .pt(scale.px(6.0))
            .pb(scale.px(4.0))
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    let key = &event.keystroke;
                    if key.modifiers.modified() && !(key.modifiers.shift && key.key == "enter") {
                        return;
                    }
                    match key.key.as_str() {
                        "escape" => this.sidebar_search_escape(files, window, cx),
                        // A file query takes newlines; branch queries step back.
                        "enter" if key.modifiers.shift && !files => {
                            this.sidebar_search_step(files, false, window, cx)
                        }
                        "enter" if !key.modifiers.shift => {
                            this.sidebar_search_step(files, true, window, cx)
                        }
                        _ => return,
                    }
                    cx.stop_propagation();
                }),
            )
            .child(bar)
    }

    pub(super) fn section_locator_target(
        &self,
        section: CollapsedSidebarSection,
    ) -> Option<sticky::NavigationTarget> {
        if self.section_is_hidden(&section) {
            return None;
        }
        let mut cache = self.section_locator_cache.borrow_mut();
        if let Some(cached) = cache.as_ref()
            && cached.section == section
            && Arc::ptr_eq(&cached.state, &self.state)
        {
            return cached.target.clone();
        }
        // Resolve against a new snapshot once; scrolling the same list must
        // not walk a large branch/worktree collection just to enable a button.
        let target = self.resolve_section_locator_target(&section);
        *cache = Some(SectionLocatorCache {
            state: Arc::clone(&self.state),
            section,
            target: target.clone(),
        });
        target
    }

    fn resolve_section_locator_target(
        &self,
        section: &CollapsedSidebarSection,
    ) -> Option<sticky::NavigationTarget> {
        use gitcomet_extension_api::{BranchRowOverride, BuiltinRowKey, SidebarRowOverride};
        let repo = self.active_repo()?;
        let overrides = self.sidebar_overrides();
        if let Some(builtin) = section.builtin_section()
            && overrides
                .as_ref()
                .is_some_and(|o| o.sections.contains_key(&builtin))
        {
            return None;
        }
        let row_available = |key| {
            !matches!(
                overrides.as_ref().and_then(|o| o.rows.get(&key)),
                Some(SidebarRowOverride::Hide | SidebarRowOverride::Replace(_))
            )
        };
        let branch_target = |target| {
            if let Some(o) = overrides.as_ref()
                && matches!(
                    o.branches
                        .get(&sidebar_presentation::branch_row_key(&target)),
                    Some(BranchRowOverride::Hide | BranchRowOverride::Replace(_))
                )
            {
                return None;
            }
            Some(sticky::NavigationTarget::Branch(target))
        };
        match section {
            CollapsedSidebarSection::Builtin(SidebarSection::Local) => {
                let (name, _) = active_local_branch_target(repo)?;
                branch_target(BranchMenuTarget::local(name))
            }
            CollapsedSidebarSection::Builtin(SidebarSection::Remote) => {
                let upstream = repo.current_local_branch()?.upstream.as_ref()?;
                let Loadable::Ready(remotes) = &repo.remote_branches else {
                    return None;
                };
                remotes.iter().find(|branch| {
                    branch.remote == upstream.remote && branch.name == upstream.branch
                })?;
                branch_target(BranchMenuTarget::remote(&upstream.remote, &upstream.branch))
            }
            CollapsedSidebarSection::Builtin(SidebarSection::Worktrees) => {
                let Loadable::Ready(worktrees) = &repo.worktrees else {
                    return None;
                };
                worktrees
                    .iter()
                    .find(|tree| tree.path == repo.spec.workdir)
                    .filter(|tree| row_available(BuiltinRowKey::Worktree(tree.path.clone())))
                    .map(|tree| {
                        sticky::NavigationTarget::RowKey(
                            format!("tree:worktree:{}", tree.path.display()).into(),
                        )
                    })
            }
            CollapsedSidebarSection::Builtin(SidebarSection::Submodules) => {
                let path = repo
                    .diff_state
                    .inline_submodule_diff
                    .as_ref()
                    .map(|diff| &diff.parent_submodule_path)
                    .or_else(|| match &repo.diff_state.submodule_summary {
                        Loadable::Ready(summary) => Some(&summary.path),
                        _ => None,
                    })?;
                let Loadable::Ready(submodules) = &repo.submodules else {
                    return None;
                };
                (row_available(BuiltinRowKey::Submodule(path.clone()))
                    && submodules.iter().any(|module| &module.path == path))
                .then(|| {
                    sticky::NavigationTarget::RowKey(
                        format!("tree:submodule:{}", path.display()).into(),
                    )
                })
            }
            CollapsedSidebarSection::Builtin(SidebarSection::Stashes) => {
                let selected = repo.history_state.selected_commit.as_ref()?;
                let key = repo
                    .stash_targets()
                    .find(|stash| &stash.key.id == selected)?
                    .key;
                if !row_available(BuiltinRowKey::Stash(key.id.clone())) {
                    return None;
                }
                let key = branch_sidebar::stash_row_key(&key);
                Some(sticky::NavigationTarget::RowKey(
                    format!("tree:{key}").into(),
                ))
            }
            CollapsedSidebarSection::Builtin(SidebarSection::Annex)
            | CollapsedSidebarSection::Builtin(SidebarSection::Tags)
            | CollapsedSidebarSection::Files
            | CollapsedSidebarSection::Contributed(_) => None,
        }
    }

    pub(super) fn render_section_locator(
        &self,
        section: CollapsedSidebarSection,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let theme = AppTheme::current(cx);
        let scale = ui_scale::UiScale::current(cx);
        let available = if section == CollapsedSidebarSection::Files {
            self.active_repo()
                .and_then(|repo| repo.open_file_path())
                .is_some()
        } else {
            self.section_locator_target(section.clone()).is_some()
        };
        components::Button::new("collapsed_popover_locator", "")
            .borderless()
            .style(components::ButtonStyle::Subtle)
            .disabled_when(
                !available,
                match &section {
                    CollapsedSidebarSection::Files => "Open a file to locate it here.",
                    CollapsedSidebarSection::Builtin(SidebarSection::Local) => {
                        "There is no current local branch in this list."
                    }
                    CollapsedSidebarSection::Builtin(SidebarSection::Remote) => {
                        "The current branch has no visible upstream in this list."
                    }
                    CollapsedSidebarSection::Builtin(SidebarSection::Worktrees) => {
                        "There is no active worktree in this list."
                    }
                    CollapsedSidebarSection::Builtin(SidebarSection::Submodules) => {
                        "There is no active submodule in this list."
                    }
                    CollapsedSidebarSection::Builtin(SidebarSection::Stashes) => {
                        "There is no current stash in this list."
                    }
                    CollapsedSidebarSection::Builtin(SidebarSection::Tags)
                    | CollapsedSidebarSection::Builtin(SidebarSection::Annex)
                    | CollapsedSidebarSection::Contributed(_) => {
                        "This section does not support locating a current item."
                    }
                },
            )
            .tooltip("Show current item")
            .start_slot(icons::svg_icon(
                "icons/locate.svg",
                theme.colors.foreground.secondary,
                scale.px(13.0),
            ))
            .on_click(theme, cx, move |this, _, _, cx| {
                this.locate_sidebar_section(section.clone(), cx)
            })
            .w(components::control_height(scale))
            .h(components::control_height(scale))
            .debug_selector(|| "collapsed_popover_locator".to_owned())
            .into_any_element()
    }

    pub(super) fn locate_active_worktree(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let section = CollapsedSidebarSection::Builtin(SidebarSection::Worktrees);
        let Some(target) = self.section_locator_target(section.clone()) else {
            return;
        };
        self.reveal_locator_target(section, target, cx);
        let Some(list) = self.branch_sidebar_presentation_cached() else {
            return;
        };
        let Some(ix) = list.rows.iter().position(|row| {
            matches!(
                row,
                BranchSidebarRow::WorktreeItem {
                    is_active: true,
                    ..
                }
            )
        }) else {
            return;
        };
        self.focus_sidebar_row(ix, list.row_keys[ix].clone(), window, cx);
        let navigation = self.reveal_sidebar_item(&list.rows[ix], None, cx);
        if let crate::view::review_navigation::ReviewNavigation::Graph { close_diff } = navigation {
            let root = self.root_view.clone();
            window.defer(cx, move |window, cx| {
                let _ = root.update(cx, |root, cx| {
                    root.show_history_view(window, cx);
                    root.show_review_graph(close_diff, cx);
                });
            });
        }
    }

    fn locate_sidebar_section(
        &mut self,
        section: CollapsedSidebarSection,
        cx: &mut gpui::Context<Self>,
    ) {
        if section == CollapsedSidebarSection::Files {
            self.locate_open_file(cx);
            return;
        }
        if let Some(target) = self.section_locator_target(section.clone()) {
            if section == CollapsedSidebarSection::Builtin(SidebarSection::Local) {
                self.locate_active_local_branch(cx);
            } else {
                self.reveal_locator_target(section, target, cx);
            }
        }
    }

    fn reveal_locator_target(
        &mut self,
        section: CollapsedSidebarSection,
        target: sticky::NavigationTarget,
        cx: &mut gpui::Context<Self>,
    ) {
        self.clear_branch_filter(cx);
        if let Some((repo_id, path)) = self
            .active_repo()
            .map(|repo| (repo.id, branch_sidebar::layout_path(repo).to_owned()))
        {
            let before = self
                .sidebar_collapsed_items_by_repo
                .get(&path)
                .cloned()
                .unwrap_or_default();
            let collapsed = self
                .sidebar_collapsed_items_by_repo
                .entry(path.clone())
                .or_default();
            // A folded section hides the row this scrolls to.
            if let Some(section_key) = section.storage_key() {
                branch_sidebar::unfold_section(collapsed, section_key);
            }
            if let sticky::NavigationTarget::Branch(BranchMenuTarget::Remote { remote, branch }) =
                &target
            {
                branch_sidebar::set_collapse_state(
                    collapsed,
                    &branch_sidebar::remote_header_storage_key(remote),
                    false,
                );
                for end in branch
                    .match_indices('/')
                    .map(|(ix, _)| ix)
                    .chain(std::iter::once(branch.len()))
                {
                    branch_sidebar::set_collapse_state(
                        collapsed,
                        &branch_sidebar::remote_group_storage_key(remote, &branch[..end]),
                        false,
                    );
                }
            }
            if collapsed.is_empty() {
                self.sidebar_collapsed_items_by_repo.remove(&path);
            }
            self.sidebar_presentation_cache = SidebarPresentationCache::default();
            self.publish_sidebar_collapse_changes(repo_id, &before);
            self.dispatch_sidebar_data_request_if_needed(cx);
        }
        self.pending_sidebar_navigation = Some(target);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::test_support::{self, TestBackend};

    #[gpui::test]
    fn search_excludes_a_section_superseded_by_a_decorator(cx: &mut gpui::TestAppContext) {
        use gitcomet_extension_api::{
            BuiltinSection, Extension, ExtensionId, Registrar, Registry, SectionOverride,
            SidebarDecorator, SidebarOverrides, SlotSignal,
        };
        struct HideStashes(SlotSignal);
        impl Extension for HideStashes {
            fn id(&self) -> ExtensionId {
                ExtensionId::new("com.example.hide-stashes").unwrap()
            }
            fn register(&self, registrar: &mut Registrar) {
                let signal = self.0.clone();
                registrar.sidebar_decorator(
                    "stashes",
                    SidebarDecorator::new(signal.clone(), move |_, _| {
                        let overrides = SidebarOverrides::new();
                        if signal.revision() == 1 {
                            overrides.with_section(BuiltinSection::Stashes, SectionOverride::Hide)
                        } else {
                            overrides
                        }
                    }),
                );
            }
        }
        let signal = SlotSignal::default();
        cx.update(|app| {
            crate::view::extension_host::install(
                Registry::build(vec![Box::new(HideStashes(signal.clone()))]).unwrap(),
                app,
            )
        });
        let mut state = super::super::long_list_tests::branch_fixture(1);
        Arc::make_mut(&mut state).repos[0].stashes = Loadable::NotLoaded;
        let (pane, view, cx) = mount_sidebar(cx, state);
        cx.update(|_, app| crate::view::extension_host::window_opened(&view, app));
        cx.update(|_, app| {
            pane.update(app, |pane, cx| {
                pane.set_extension_branch_search("nothing-here".into(), Default::default(), cx);
                signal.bump();
                assert!(pane.sync_contributed_rows(cx));
                assert_eq!(
                    pane.sidebar_search_status(false, cx),
                    (QuickSearchStatus::NoMatches, 0)
                );
            })
        });
        let store = cx.update(|_, app| view.read(app).store.clone());
        test_support::drain_store_worker(&view, cx);
        assert!(!store.snapshot().repos[0].sidebar_data_request.stashes);
        signal.bump();
        cx.update(|_, app| {
            pane.update(app, |pane, cx| {
                assert!(pane.sync_contributed_rows(cx));
            })
        });
        test_support::drain_store_worker(&view, cx);
        assert!(store.snapshot().repos[0].sidebar_data_request.stashes);
    }

    #[gpui::test]
    fn search_waits_only_for_visible_lazy_sections(cx: &mut gpui::TestAppContext) {
        let mut state = super::super::long_list_tests::branch_fixture(1);
        let repo = &mut Arc::make_mut(&mut state).repos[0];
        repo.tags = Loadable::NotLoaded;
        repo.stashes = Loadable::NotLoaded;
        repo.submodules = Loadable::NotLoaded;
        let (pane, _view, cx) = mount_sidebar(cx, state);
        cx.update(|_, app| {
            pane.update(app, |pane, cx| {
                let mut hidden = BTreeSet::from([
                    branch_sidebar::tags_section_storage_key().to_owned(),
                    branch_sidebar::stash_section_storage_key().to_owned(),
                    branch_sidebar::submodules_section_storage_key().to_owned(),
                ]);
                pane.set_sidebar_preferences(SidebarPreferences::hiding(hidden.clone()), cx);
                pane.set_extension_branch_search("nothing-here".into(), Default::default(), cx);
                assert_eq!(
                    pane.sidebar_search_status(false, cx),
                    (QuickSearchStatus::NoMatches, 0)
                );
                pane.set_extension_branch_search("topic".into(), Default::default(), cx);
                assert!(matches!(
                    pane.sidebar_search_status(false, cx),
                    (QuickSearchStatus::Position { complete: true, .. }, 2)
                ));
                hidden.remove(branch_sidebar::tags_section_storage_key());
                pane.set_sidebar_preferences(SidebarPreferences::hiding(hidden), cx);
                assert!(matches!(
                    pane.sidebar_search_status(false, cx),
                    (
                        QuickSearchStatus::Position {
                            complete: false,
                            ..
                        },
                        2
                    )
                ));
            });
        });
    }

    /// The match count includes an extension's rows, so stepping through the
    /// matches has to stop on them too; in a contributed section's rail
    /// popover they are the only rows there are.
    #[test]
    fn search_steps_onto_contributed_rows_and_not_their_headings() {
        let item = BranchSidebarRow::ContributionItem {
            section: 0,
            group: None,
            row: 0,
            label: "session".into(),
            search_text: "session".into(),
            key: "section:extension:test/sessions/session".into(),
        };
        assert!(item.searchable());
        assert!(
            !BranchSidebarRow::ContributionHeader {
                section: 0,
                title: "Sessions".into(),
                collapsed: false,
                collapse_key: "section:extension:test/sessions".into(),
                count: None,
            }
            .searchable()
        );
    }

    fn bind_keys(app: &mut gpui::App) {
        app.clear_key_bindings();
        crate::app::bind_app_keys_for_test(app);
        crate::app::bind_text_input_keys_for_test(app);
    }

    #[gpui::test]
    fn sidebar_files_search_shares_options_and_clears_on_close(cx: &mut gpui::TestAppContext) {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.activate();
            GitCometView::new(store, events, None, window, cx)
        });
        let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
        let mut state = super::super::long_list_tests::file_fixture(100);
        Arc::make_mut(&mut state).sidebar_mode = SidebarMode::Files;
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.store.replace_snapshot_for_test(state.clone());
                test_support::push_test_state(view, state, cx);
                view.set_sidebar_collapsed(false, cx);
                // Wide enough for the bar to show its toggles inline.
                test_support::set_sidebar_width_for_test(view, px(520.0), cx);
            })
        });
        test_support::redraw(cx);
        assert!(cx.debug_bounds("sidebar_files_search").is_none());
        cx.update(|window, app| {
            bind_keys(app);
            let focus = pane.read(app).sidebar_focus.clone();
            window.focus(&focus, app)
        });
        cx.simulate_keystrokes("secondary-f");
        test_support::redraw(cx);
        test_support::redraw(cx);
        assert!(cx.debug_bounds("file_search_match_case").is_some());
        cx.simulate_keystrokes("f i l e _ 0 0 0 0 0 3");
        test_support::redraw(cx);
        for id in [
            "file_search_match_case",
            "file_search_whole_word",
            "file_search_regex",
        ] {
            let bounds = cx.debug_bounds(id).unwrap();
            cx.simulate_click(bounds.center(), gpui::Modifiers::default());
            test_support::redraw(cx);
        }
        test_support::drain_store_worker(&view, cx);
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                test_support::sync_store_snapshot(view, cx);
                view.set_sidebar_collapsed(true, cx);
                view.open_sidebar_collapsed_popover(CollapsedSidebarSection::Files, cx);
            })
        });
        test_support::redraw(cx);
        assert!(cx.debug_bounds("sidebar_files_search").is_some());
        cx.update(|_, app| {
            let pane = pane.read(app);
            assert_eq!(
                pane.active_repo().unwrap().file_browser.search_query,
                "file_000003"
            );
            assert!(
                pane.file_search_options.match_case
                    && pane.file_search_options.whole_word
                    && pane.file_search_options.regex
            );
            assert_eq!(pane.file_browser_visible_rows(app).len(), 1);
            assert!(!pane.branch_search_open);
            assert!(pane.branch_filter_query.is_empty());
        });
        let close = cx.debug_bounds("file_search_close").unwrap();
        cx.simulate_click(close.center(), gpui::Modifiers::default());
        test_support::drain_store_worker(&view, cx);
        test_support::redraw_from_store(&view, cx);
        assert!(cx.debug_bounds("sidebar_files_search").is_none());
        cx.update(|window, app| {
            let pane = pane.read(app);
            assert!(
                pane.active_repo()
                    .unwrap()
                    .file_browser
                    .search_query
                    .is_empty()
            );
            // Closing hands focus back to the sidebar, so Cmd/Ctrl-F reopens
            // this search rather than the main pane's.
            assert!(pane.contains_focus(window, app));
        });
        cx.simulate_keystrokes("secondary-f");
        test_support::redraw(cx);
        assert!(cx.debug_bounds("sidebar_files_search").is_some());
        cx.simulate_keystrokes("f i l e");
        test_support::drain_store_worker(&view, cx);
        cx.simulate_keystrokes("escape");
        test_support::drain_store_worker(&view, cx);
        test_support::redraw_from_store(&view, cx);
        assert!(cx.debug_bounds("sidebar_files_search").is_none());
        cx.update(|_, app| {
            let pane = pane.read(app);
            assert!(
                pane.active_repo()
                    .unwrap()
                    .file_browser
                    .search_query
                    .is_empty()
            );
            assert!(pane.file_search_options.regex);
            assert!(view.read(app).sidebar_collapsed_popover.is_some());
        });
    }

    #[gpui::test]
    fn sidebar_search_shares_query_options_visibility_and_focus_across_modes(
        cx: &mut gpui::TestAppContext,
    ) {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.activate();
            GitCometView::new(store, events, None, window, cx)
        });
        let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
        let state = super::super::long_list_tests::branch_fixture(100);
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.store.replace_snapshot_for_test(state.clone());
                test_support::push_test_state(view, state, cx);
                view.set_sidebar_collapsed(false, cx);
                // Wide enough for the bar to show its toggles inline.
                test_support::set_sidebar_width_for_test(view, px(520.0), cx);
            })
        });
        test_support::redraw(cx);
        assert!(cx.debug_bounds("sidebar_branches_search").is_none());
        cx.update(|window, app| {
            bind_keys(app);
            let focus = pane.read(app).sidebar_focus.clone();
            window.focus(&focus, app)
        });
        cx.simulate_keystrokes("secondary-f");
        test_support::redraw(cx);
        test_support::redraw(cx);
        cx.simulate_keystrokes("t o p i c - 0 0 0 0 0 3");
        test_support::redraw(cx);
        for id in [
            "branch_filter_match_case",
            "branch_filter_whole_word",
            "branch_filter_regex",
        ] {
            let bounds = cx.debug_bounds(id).unwrap();
            cx.simulate_click(bounds.center(), gpui::Modifiers::default());
            test_support::redraw(cx);
        }
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.set_sidebar_collapsed(true, cx);
                view.open_sidebar_collapsed_popover(
                    CollapsedSidebarSection::Builtin(SidebarSection::Local),
                    cx,
                );
            })
        });
        test_support::redraw(cx);
        for section in [
            CollapsedSidebarSection::Builtin(SidebarSection::Local),
            CollapsedSidebarSection::Builtin(SidebarSection::Remote),
            CollapsedSidebarSection::Builtin(SidebarSection::Worktrees),
        ] {
            cx.update(|_, app| {
                view.update(app, |view, cx| {
                    view.open_sidebar_collapsed_popover(section.clone(), cx)
                })
            });
            test_support::redraw(cx);
            assert!(cx.debug_bounds("sidebar_branches_search").is_some());
            cx.update(|_, app| {
                pane.update(app, |pane, _| {
                    assert_eq!(pane.branch_filter_query, "topic-000003");
                    assert!(
                        pane.branch_search_options.match_case
                            && pane.branch_search_options.whole_word
                            && pane.branch_search_options.regex
                    );
                    let p = pane.branch_sidebar_presentation_cached().unwrap();
                    let count = p
                        .rows
                        .iter()
                        .filter(|row| matches!(row, BranchSidebarRow::Branch { .. }))
                        .count();
                    assert_eq!(
                        count,
                        usize::from(
                            section != CollapsedSidebarSection::Builtin(SidebarSection::Worktrees)
                        )
                    );
                })
            });
        }
        cx.update(|window, app| {
            window.focus(
                &pane.read(app).branch_filter_input.read(app).focus_handle(),
                app,
            )
        });
        cx.simulate_keystrokes("escape");
        test_support::redraw(cx);
        cx.update(|_, app| {
            let pane = pane.read(app);
            assert!(!pane.branch_search_open);
            assert!(pane.branch_filter_query.is_empty());
            assert!(pane.branch_search_options.regex);
            assert!(view.read(app).sidebar_collapsed_popover.is_some());
        });
        cx.simulate_keystrokes("escape");
        test_support::redraw(cx);
        cx.update(|_, app| assert!(view.read(app).sidebar_collapsed_popover.is_none()));
        cx.update(|_, app| view.update(app, |view, cx| view.set_sidebar_collapsed(false, cx)));
        test_support::redraw(cx);
        assert!(cx.debug_bounds("sidebar_branches_search").is_none());
    }

    #[gpui::test]
    fn tag_search_match_rows_include_tag_rows(cx: &mut gpui::TestAppContext) {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) =
            cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
        let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
        let mut state = (*super::super::long_list_tests::branch_fixture(3)).clone();
        state.repos[0].tags = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Tag {
            name: "release-needle".into(),
            target: CommitId("a".into()),
            created: None,
        }]));
        let state = Arc::new(state);
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.store.replace_snapshot_for_test(state.clone());
                test_support::push_test_state(view, state, cx);
                view.set_sidebar_collapsed(false, cx);
                view.sidebar_pane
                    .update(cx, |pane, _| pane.branch_filter_query = "needle".into());
            })
        });
        test_support::redraw(cx);
        cx.update(|_, app| {
            pane.update(app, |pane, _| {
                let rows = pane.branch_search_match_rows();
                let presentation = pane.branch_sidebar_presentation_cached().unwrap();
                let tag_ix = presentation
                    .rows
                    .iter()
                    .position(|row| matches!(row, BranchSidebarRow::TagItem { .. }))
                    .expect("tag row");
                assert_eq!(rows, vec![tag_ix]);
                // The counter beside the query counts the tag too.
                assert_eq!(presentation.match_count, 1);
            })
        });
    }

    #[gpui::test]
    fn sidebar_search_controls_fit_the_minimum_width_at_each_density_and_scale(
        cx: &mut gpui::TestAppContext,
    ) {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) =
            cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
        let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
        let state = super::super::long_list_tests::branch_fixture(10);
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.store.replace_snapshot_for_test(state.clone());
                test_support::push_test_state(view, state, cx);
                view.set_sidebar_collapsed(false, cx);
                view.sidebar_width_design = 200.0;
                view.sidebar_width = px(200.0);
                view.sidebar_render_width = px(200.0);
                view.sidebar_pane.update(cx, |pane, cx| {
                    pane.branch_search_open = true;
                    pane.file_search_open = true;
                    pane.branch_search_options.match_case = true;
                    cx.notify();
                });
            })
        });
        for density in [
            crate::appearance::UiDensity::Compact,
            crate::appearance::UiDensity::Comfortable,
            crate::appearance::UiDensity::Spacious,
        ] {
            for percent in [100, 150] {
                cx.update(|_, app| {
                    gitcomet_ui_kit::globals::set(
                        app,
                        crate::appearance::Appearance {
                            density,
                            ..Default::default()
                        },
                    );
                    ui_scale::set_default(app, percent);
                    view.update(app, |view, cx| {
                        view.notify_font_preferences_changed(cx);
                        test_support::set_sidebar_width_for_test(
                            view,
                            px(200.0 * percent as f32 / 100.0),
                            cx,
                        );
                    });
                });
                test_support::redraw(cx);
                let panel = cx.debug_bounds("sidebar_pane").unwrap();
                let mut previous_right = panel.left();
                for id in [
                    "sidebar_tab_branches",
                    "sidebar_tab_files",
                    "sidebar_locate_active_worktree",
                ] {
                    let bounds = cx.debug_bounds(id).unwrap();
                    assert!(
                        bounds.left() >= previous_right && bounds.right() <= panel.right(),
                        "{id} must fit the header at {density:?}/{percent}: {bounds:?}, {panel:?}"
                    );
                    previous_right = bounds.right();
                }
                // The bar settles on its width tier a frame after it is measured.
                test_support::redraw(cx);
                let bar = cx.debug_bounds("sidebar_branches_search").unwrap();
                let input = cx.debug_bounds("branch_filter_input_slot").unwrap();
                assert!(input.size.width > px(80.0));
                // At this width the toggles live in the "⋮" menu.
                assert!(cx.debug_bounds("branch_filter_match_case").is_none());
                let slot = cx.debug_bounds("branch_filter_more_slot").unwrap();
                assert_eq!(cx.debug_bounds("branch_filter_more"), Some(slot));
                assert!(slot.bottom() <= bar.bottom());
                assert!(
                    slot.left() >= bar.left() && slot.right() <= bar.right(),
                    "⋮ at {density:?}/{percent}: {slot:?}, {bar:?}"
                );
                // The close lives in the "⋮" menu too.
                assert!(cx.debug_bounds("branch_filter_close").is_none());
                let matcher = cx.update(|_, app| {
                    pane.update(app, |pane, _| {
                        pane.branch_sidebar_presentation_cached().unwrap().search
                    })
                });
                cx.update(|_, app| {
                    pane.update(app, |pane, cx| {
                        pane.branches_scroll
                            .scroll_to_item(5, gpui::ScrollStrategy::Top);
                        cx.notify();
                    })
                });
                test_support::redraw(cx);
                cx.update(|_, app| {
                    pane.update(app, |pane, _| {
                        assert!(Rc::ptr_eq(
                            &matcher,
                            &pane.branch_sidebar_presentation_cached().unwrap().search
                        ))
                    })
                });
            }
        }
    }

    #[gpui::test]
    fn section_locators_use_current_context_and_preserve_minimized_mode(
        cx: &mut gpui::TestAppContext,
    ) {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) =
            cx.add_window_view(|window, cx| GitCometView::new(store, events, None, window, cx));
        let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
        let mut state = super::super::long_list_tests::branch_fixture(100);
        let repo = &mut Arc::make_mut(&mut state).repos[0];
        repo.head_branch = Loadable::Ready("shared/topic-000050".into());
        if let Loadable::Ready(branches) = &mut repo.branches {
            Arc::make_mut(branches)[50].upstream = Some(gitcomet_core::domain::Upstream {
                remote: "origin".into(),
                branch: "shared/topic-000050".into(),
            });
        }
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.store.replace_snapshot_for_test(state.clone());
                test_support::push_test_state(view, state, cx);
                view.set_sidebar_collapsed(true, cx);
                view.open_sidebar_collapsed_popover(
                    CollapsedSidebarSection::Builtin(SidebarSection::Remote),
                    cx,
                );
                view.sidebar_pane.update(cx, |pane, cx| {
                    pane.branch_filter_query = "hidden".into();
                    pane.set_collapsed_keys_for_test(&[
                        "group:remote-header:origin",
                        "group:remote:origin:shared",
                    ]);
                    cx.notify();
                });
            })
        });
        test_support::redraw(cx);
        let locator = cx.debug_bounds("collapsed_popover_locator").unwrap();
        cx.simulate_click(locator.center(), gpui::Modifiers::default());
        test_support::redraw(cx);
        cx.update(|_, app| {
            pane.update(app, |pane, _| {
                assert_eq!(
                    pane.collapsed_popover_section,
                    Some(CollapsedSidebarSection::Builtin(SidebarSection::Remote))
                );
                assert!(pane.branch_filter_query.is_empty());
                assert!(
                    !pane
                        .collapsed_items_for_test()
                        .contains("group:remote-header:origin")
                );
                assert!(pane.branches_scroll.0.borrow().base_handle.offset().y < px(0.0));
                assert!(
                    pane.section_locator_target(CollapsedSidebarSection::Builtin(
                        SidebarSection::Stashes
                    ))
                    .is_none()
                );
                assert!(
                    pane.section_locator_target(CollapsedSidebarSection::Builtin(
                        SidebarSection::Submodules
                    ))
                    .is_none()
                );
            })
        });
    }

    fn mount_sidebar(
        cx: &mut gpui::TestAppContext,
        state: Arc<AppState>,
    ) -> (
        gpui::Entity<SidebarPaneView>,
        gpui::Entity<GitCometView>,
        &mut gpui::VisualTestContext,
    ) {
        let (store, events) = AppStore::new_test(Arc::new(TestBackend));
        let (view, cx) = cx.add_window_view(|window, cx| {
            window.activate();
            GitCometView::new(store, events, None, window, cx)
        });
        let pane = cx.update(|_, app| view.read(app).sidebar_pane.clone());
        cx.update(|_, app| {
            bind_keys(app);
            view.update(app, |view, cx| {
                view.store.replace_snapshot_for_test(state.clone());
                test_support::push_test_state(view, state, cx);
                view.set_sidebar_collapsed(false, cx);
                test_support::set_sidebar_width_for_test(view, px(520.0), cx);
            })
        });
        test_support::redraw(cx);
        (pane, view, cx)
    }

    fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("expected {selector}"));
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        test_support::redraw(cx);
    }

    /// Whether the input has focus, and its text.
    fn input_state(
        cx: &mut gpui::VisualTestContext,
        input: &Entity<components::TextInput>,
    ) -> (bool, String) {
        cx.update(|window, app| {
            let input = input.read(app);
            (
                input.focus_handle().is_focused(window),
                input.text().to_owned(),
            )
        })
    }

    #[gpui::test]
    fn slash_opens_sidebar_search_and_can_be_typed_in_a_branch_name(cx: &mut gpui::TestAppContext) {
        let (pane, _view, cx) = mount_sidebar(cx, super::super::long_list_tests::branch_fixture(2));
        cx.update(|window, app| {
            let focus = pane.read(app).sidebar_focus.clone();
            window.focus(&focus, app);
        });
        cx.simulate_keystrokes("/");
        test_support::redraw(cx);
        cx.update(|window, app| {
            let input = pane.read(app).branch_filter_input.read(app);
            assert!(input.focus_handle().is_focused(window));
            assert_eq!(input.text(), "");
        });
        cx.simulate_keystrokes("f e a t / t e s t");
        test_support::redraw(cx);
        cx.update(|_, app| {
            assert_eq!(
                pane.read(app).branch_filter_input.read(app).text(),
                "feat/test"
            )
        });
    }

    /// A narrow bar moves its ✕ into the "⋮" menu; a wide one keeps it in
    /// the row.
    #[gpui::test]
    fn a_narrow_sidebar_search_closes_from_its_menu(cx: &mut gpui::TestAppContext) {
        let (pane, view, cx) = mount_sidebar(cx, super::super::long_list_tests::branch_fixture(2));
        let set_width = |cx: &mut gpui::VisualTestContext, width: f32| {
            cx.update(|_, app| {
                view.update(app, |view, cx| {
                    test_support::set_sidebar_width_for_test(view, px(width), cx)
                })
            });
            test_support::redraw(cx);
            test_support::redraw(cx);
        };
        click(cx, "sidebar_search_toggle");
        set_width(cx, 500.0);
        assert!(cx.debug_bounds("branch_filter_more").is_none());
        assert!(cx.debug_bounds("branch_filter_close").is_some());

        set_width(cx, 260.0);
        assert!(cx.debug_bounds("branch_filter_close").is_none());
        click(cx, "branch_filter_more");
        click(cx, "context_menu_entry_icon_Close search");
        assert!(cx.debug_bounds("sidebar_branches_search").is_none());
        cx.update(|_, app| assert!(!pane.read(app).branch_search_open));
    }

    #[gpui::test]
    fn invalid_sidebar_regex_leaves_room_to_edit_the_query(cx: &mut gpui::TestAppContext) {
        gitcomet_ui_kit::test_support::use_real_text_backend(cx);
        let (pane, view, cx) = mount_sidebar(cx, super::super::long_list_tests::branch_fixture(2));
        click(cx, "sidebar_search_toggle");
        cx.update(|_, app| {
            pane.update(app, |pane, cx| {
                pane.branch_search_options.regex = true;
                cx.notify();
            })
        });
        cx.simulate_keystrokes("a b [");
        test_support::redraw(cx);
        for size in [14, 24] {
            for width in [200., 260., 319., 320., 360., 500.] {
                cx.update(|_, app| {
                    gitcomet_ui_kit::globals::set(
                        app,
                        crate::appearance::Appearance {
                            ui_font_size_px: size,
                            ..Default::default()
                        },
                    );
                    view.update(app, |view, cx| {
                        view.notify_font_preferences_changed(cx);
                        test_support::set_sidebar_width_for_test(view, px(width), cx);
                    });
                    pane.update(app, |pane, cx| {
                        assert_eq!(
                            pane.sidebar_search_status(false, cx).0,
                            QuickSearchStatus::InvalidRegex
                        )
                    });
                });
                test_support::redraw(cx);
                test_support::redraw(cx);
                let input = cx.debug_bounds("branch_filter_input_slot").unwrap();
                let label = cx.debug_bounds("branch_filter_match_label").unwrap();
                // The row ends in ✕, or in ⋮ where the close moved into it.
                let last = cx
                    .debug_bounds("branch_filter_close")
                    .or_else(|| cx.debug_bounds("branch_filter_more"))
                    .unwrap();
                let bar = cx.debug_bounds("branch_filter_slot").unwrap();
                assert!(
                    input.size.width >= px(size as f32 * 2.5),
                    "unreadable input {input:?} at {size}/{width}"
                );
                assert!(input.right() <= label.left() && label.right() <= last.left());
                assert!(last.right() <= bar.right());
            }
        }
        cx.simulate_keystrokes("backspace");
        test_support::redraw(cx);
        cx.update(|_, app| assert_eq!(pane.read(app).branch_filter_query, "ab"));
    }

    #[gpui::test]
    fn sidebar_search_keeps_the_input_surface_and_lines_up_with_the_tree(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::kit::test_support::painted_control_quads as paint;

        let (_, view, cx) = mount_sidebar(cx, super::super::long_list_tests::branch_fixture(2));
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.set_theme(AppTheme::gitcomet_dark(), cx);
                test_support::set_sidebar_width_for_test(view, px(501.0), cx);
            })
        });
        test_support::redraw(cx);
        click(cx, "sidebar_search_toggle");
        test_support::redraw(cx);
        let panel = cx.debug_bounds("sidebar_pane").unwrap();
        let header = cx.debug_bounds("sidebar_header").unwrap();
        let field = cx.debug_bounds("branch_filter_slot").unwrap();
        assert_eq!(field.left() - panel.left(), px(12.0));
        assert_eq!(panel.right() - field.right(), px(12.0));
        assert_eq!(field.top() - header.top(), px(43.0));
        assert_eq!(field.size.height, px(32.0));
        assert_eq!(
            cx.debug_bounds("branch_filter_input_slot").unwrap().left() - field.left(),
            px(30.0)
        );
        assert!(
            paint(cx, "branch_filter_slot")
                .iter()
                .any(|(fill, _)| *fill == gpui::rgb(0x2a2d37).into())
        );
        assert!(
            paint(cx, "sidebar_search_toggle")
                .iter()
                .any(|(fill, _)| { *fill == with_alpha(gpui::rgb(0xeff1f5), 0.08).into() })
        );
        // The toggles show before anything is typed, as in every other bar.
        let hint = cx.debug_bounds("branch_filter_key_hint").unwrap();
        let options = cx.debug_bounds("branch_filter_match_case").unwrap();
        assert!(hint.right() <= options.left());
        assert!(cx.debug_bounds("branch_filter_match_label").is_none());

        cx.simulate_keystrokes("t o p i c");
        test_support::redraw(cx);
        assert!(cx.debug_bounds("branch_filter_key_hint").is_none());
        let count = cx.debug_bounds("branch_filter_match_label").unwrap();
        assert_eq!(cx.debug_bounds("branch_filter_match_case"), Some(options));
        assert!(count.right() <= options.left());
        assert_eq!(cx.debug_bounds("branch_filter_slot"), Some(field));
    }

    #[gpui::test]
    fn the_filtered_group_menu_toggles_the_visible_folder_and_preserves_its_saved_fold(
        cx: &mut gpui::TestAppContext,
    ) {
        let (pane, view, cx) = mount_sidebar(cx, super::super::long_list_tests::branch_fixture(2));
        let key = branch_sidebar::local_group_storage_key("shared");
        cx.update(|_, app| pane.update(app, |pane, _| pane.set_collapsed_keys_for_test(&[&key])));
        click(cx, "sidebar_search_toggle");
        cx.simulate_keystrokes("t o p i c");
        test_support::redraw(cx);
        for (command, closed) in [
            ("context_menu_collapse", true),
            ("context_menu_expand", false),
        ] {
            let group = cx.update(|_, app| {
                pane.update(app, |pane, _| {
                    pane.branch_sidebar_presentation_cached()
                        .unwrap()
                        .structure
                        .headers[key.as_str()]
                })
            });
            assert!(
                test_support::right_click_menu(cx, &view, format!("branch_group_{group}").leak())
                    .is_some()
            );
            click(cx, command);
            cx.update(|_, app| {
                pane.update(app, |pane, _| {
                    let list = pane.branch_sidebar_presentation_cached().unwrap();
                    assert_eq!(
                        crate::view::sidebar_sticky::header_fold(&list.rows[group])
                            .unwrap()
                            .1,
                        closed
                    );
                    assert!(pane.collapsed_items_for_test().contains(&key));
                })
            });
        }
    }

    #[gpui::test]
    fn stepping_through_matches_reopens_folded_results_and_leaves_saved_groups_alone(
        cx: &mut gpui::TestAppContext,
    ) {
        let (pane, _view, cx) =
            mount_sidebar(cx, super::super::long_list_tests::branch_fixture(100));
        click(cx, "sidebar_search_toggle");
        cx.simulate_keystrokes("t o p i c");
        test_support::redraw(cx);
        let rows = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, app| {
                pane.update(app, |pane, _| {
                    pane.branch_sidebar_presentation_cached().unwrap()
                })
            })
        };
        let list = rows(cx);
        let key = branch_sidebar::local_group_storage_key("shared");
        let group = list.structure.headers[key.as_str()];
        assert_eq!(list.match_count, 200);
        cx.update(|_, app| {
            pane.update(app, |pane, cx| {
                pane.toggle_active_repo_collapse_key(key.clone().into(), cx);
                assert!(!pane.collapsed_items_for_test().contains(&key));
            })
        });
        let folded = rows(cx);
        assert_eq!(folded.match_count, list.match_count);
        assert_eq!(folded.rows.len() + 100, list.rows.len());

        let first: &'static str = format!("sidebar_branch_label_{}", group + 1).leak();
        let scroll = cx.update(|_, app| pane.read(app).list_scroll_for_test());
        test_support::redraw(cx);
        scroll.set_offset(point(px(0.), px(-1900.)));
        test_support::redraw(cx);
        assert!(scroll.offset().y < px(-1000.));
        assert!(cx.debug_bounds(first).is_none());
        cx.update(|window, app| {
            pane.update(app, |pane, cx| {
                assert!(pane.step_search(true, window, cx));
                assert_eq!(pane.stepped_search_row(window, cx), Some(group + 1));
            })
        });
        test_support::redraw(cx);
        assert_eq!(rows(cx).rows.len(), list.rows.len());
        let target = cx
            .debug_bounds(first)
            .expect("the next match must be visible after its folder opens");
        assert!(scroll.bounds().contains(&target.center()));
        cx.update(|window, app| {
            let pane = pane.read(app);
            assert!(
                pane.branch_filter_input
                    .read(app)
                    .focus_handle()
                    .is_focused(window)
            );
        });
    }

    #[gpui::test]
    fn stepping_marks_the_same_result_as_more_matching_rows_load(cx: &mut gpui::TestAppContext) {
        let with_tags = |branches| {
            let mut state = super::super::long_list_tests::branch_fixture(branches);
            let repo = &mut Arc::make_mut(&mut state).repos[0];
            repo.branches_rev = branches as u64;
            repo.remote_branches_rev = branches as u64;
            repo.tags = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Tag {
                name: "release-topic".into(),
                target: CommitId("b".into()),
                created: None,
            }]));
            state
        };
        let (pane, view, cx) = mount_sidebar(cx, with_tags(0));
        let input = cx.update(|_, app| pane.read(app).branch_filter_input.clone());
        click(cx, "sidebar_search_toggle");
        cx.simulate_keystrokes("t o p i c f3");
        test_support::redraw(cx);
        let assert_tag = |cx: &mut gpui::VisualTestContext, expected| {
            let index = cx.update(|_, app| {
                pane.update(app, |pane, cx| {
                    let list = pane.branch_sidebar_presentation_cached().unwrap();
                    assert_eq!(pane.sidebar_search_current(false, cx), Some(expected));
                    list.rows
                        .iter()
                        .position(|row| matches!(row, BranchSidebarRow::TagItem { .. }))
                        .unwrap()
                })
            });
            assert!(
                cx.debug_bounds(format!("sidebar_keyboard_focus_{index}").leak())
                    .is_some()
            );
            assert_eq!(input_state(cx, &input), (true, "topic".to_owned()));
            index
        };
        let original = assert_tag(cx, 0);
        let update = |cx: &mut gpui::VisualTestContext, n| {
            cx.update(|_, app| {
                view.update(app, |view, cx| {
                    let state = with_tags(n);
                    view.store.replace_snapshot_for_test(state.clone());
                    test_support::push_test_state(view, state, cx);
                })
            });
            test_support::redraw(cx);
        };
        update(cx, 100);
        let moved = assert_tag(cx, 200);
        assert!(moved > original);
        assert!(
            cx.debug_bounds(format!("sidebar_keyboard_focus_{original}").leak())
                .is_none()
        );
        let scroll = cx.update(|_, app| pane.read(app).list_scroll_for_test());
        let target = cx
            .debug_bounds(format!("sidebar_keyboard_focus_{moved}").leak())
            .unwrap();
        assert!(scroll.bounds().contains(&target.center()));
        scroll.set_offset(point(px(0.), px(0.)));
        test_support::redraw(cx);
        update(cx, 110);
        assert_eq!(scroll.offset().y, px(0.0), "keep the user's new position");
        cx.simulate_keystrokes("s");
        test_support::redraw(cx);
        assert!(
            cx.debug_bounds(format!("sidebar_keyboard_focus_{moved}").leak())
                .is_none()
        );
        assert_eq!(input_state(cx, &input), (true, "topics".to_owned()));
    }

    #[gpui::test]
    fn a_new_sticky_section_does_not_cover_the_last_search_result(cx: &mut gpui::TestAppContext) {
        let mut state = super::super::long_list_tests::branch_fixture(100);
        Arc::make_mut(&mut state).repos[0].stashes =
            Loadable::Ready(Arc::new(vec![gitcomet_core::domain::StashEntry {
                index: 0,
                id: CommitId("abc123".into()),
                message: "On main: topic".into(),
                created_at: None,
            }]));
        let (pane, view, cx) = mount_sidebar(cx, state.clone());
        click(cx, "sidebar_search_toggle");
        cx.simulate_keystrokes("t o p i c f2");
        test_support::redraw(cx);
        let ix = cx.update(|_, app| {
            pane.update(app, |pane, _| {
                pane.branch_sidebar_presentation_cached()
                    .unwrap()
                    .rows
                    .iter()
                    .position(|row| matches!(row, BranchSidebarRow::StashItem { .. }))
                    .unwrap()
            })
        });
        let marker: &'static str = format!("sidebar_keyboard_focus_{ix}").leak();
        assert!(cx.debug_bounds(marker).is_some());
        let repo = &mut Arc::make_mut(&mut state).repos[0];
        repo.tags = Loadable::Ready(Arc::new(vec![gitcomet_core::domain::Tag {
            name: "release-topic".into(),
            target: CommitId("b".into()),
            created: None,
        }]));
        repo.tags_rev += 1;
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.store.replace_snapshot_for_test(state.clone());
                test_support::push_test_state(view, state, cx);
            })
        });
        test_support::redraw(cx);
        let tags = cx.update(|_, app| {
            pane.update(app, |pane, _| {
                pane.branch_sidebar_presentation_cached()
                    .unwrap()
                    .structure
                    .headers[branch_sidebar::tags_section_storage_key()]
            })
        });
        let header = cx
            .debug_bounds(format!("tags_section_{tags}").leak())
            .unwrap();
        let outline = cx.debug_bounds(marker).unwrap();
        assert!(
            outline.bottom() <= header.top(),
            "{outline:?} under {header:?}"
        );
    }

    #[gpui::test]
    fn search_marks_one_stash_in_the_flyout_even_when_two_share_an_id(
        cx: &mut gpui::TestAppContext,
    ) {
        let mut state = super::super::long_list_tests::branch_fixture(1);
        let entries = |ids: &[&str]| {
            Loadable::Ready(Arc::new(
                ids.iter()
                    .enumerate()
                    .map(|(index, id)| gitcomet_core::domain::StashEntry {
                        index,
                        id: CommitId((*id).into()),
                        message: "shared stash".into(),
                        created_at: None,
                    })
                    .collect(),
            ))
        };
        Arc::make_mut(&mut state).repos[0].stashes = entries(&["abc123", "abc123"]);
        let (pane, view, cx) = mount_sidebar(cx, state.clone());
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.set_sidebar_collapsed(true, cx);
                view.open_sidebar_collapsed_popover(
                    CollapsedSidebarSection::Builtin(SidebarSection::Stashes),
                    cx,
                );
            })
        });
        test_support::redraw(cx);
        click(cx, "collapsed_popover_search_toggle");
        cx.simulate_keystrokes("s t a s h f3");
        test_support::redraw(cx);
        assert!(cx.debug_bounds("sidebar_keyboard_focus_0").is_some());
        assert!(cx.debug_bounds("sidebar_keyboard_focus_1").is_none());
        cx.simulate_keystrokes("f3");
        test_support::redraw(cx);
        assert!(cx.debug_bounds("sidebar_keyboard_focus_0").is_none());
        assert!(cx.debug_bounds("sidebar_keyboard_focus_1").is_some());
        let repo = &mut Arc::make_mut(&mut state).repos[0];
        repo.stashes = entries(&["def456", "abc123", "abc123"]);
        repo.stashes_rev += 1;
        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.store.replace_snapshot_for_test(state.clone());
                test_support::push_test_state(view, state, cx);
            })
        });
        test_support::redraw(cx);
        cx.update(|_, app| {
            pane.update(app, |pane, cx| {
                assert_eq!(pane.sidebar_search_current(false, cx), Some(2));
            })
        });
        assert!(cx.debug_bounds("sidebar_keyboard_focus_1").is_none());
        assert!(cx.debug_bounds("sidebar_keyboard_focus_2").is_some());
    }

    #[gpui::test]
    fn the_branches_search_icon_opens_the_search_and_closes_it_again(
        cx: &mut gpui::TestAppContext,
    ) {
        let state = super::super::long_list_tests::branch_fixture(100);
        let (pane, view, cx) = mount_sidebar(cx, state);
        let store = cx.update(|_, app| view.read(app).store.clone());
        cx.update(|_, app| {
            pane.update(app, |pane, cx| {
                let path = branch_sidebar::layout_path(pane.active_repo().unwrap()).to_owned();
                pane.sidebar_collapsed_items_by_repo
                    .entry(path)
                    .or_default()
                    .insert(branch_sidebar::section_fold_storage_key(
                        branch_sidebar::stash_section_storage_key(),
                    ));
                pane.dispatch_sidebar_data_request_if_needed(cx);
            })
        });
        test_support::drain_store_worker(&view, cx);
        assert!(!store.snapshot().repos[0].sidebar_data_request.stashes);
        let input = cx.update(|_, app| pane.read(app).branch_filter_input.clone());
        assert!(cx.debug_bounds("sidebar_branches_search").is_none());

        click(cx, "sidebar_search_toggle");
        assert!(cx.debug_bounds("sidebar_branches_search").is_some());
        assert_eq!(input_state(cx, &input), (true, String::new()));

        cx.simulate_keystrokes("t o p i c");
        test_support::redraw(cx);
        assert_eq!(input_state(cx, &input), (true, "topic".to_owned()));
        test_support::drain_store_worker(&view, cx);
        assert!(store.snapshot().repos[0].sidebar_data_request.stashes);

        click(cx, "sidebar_search_toggle");
        assert!(cx.debug_bounds("sidebar_branches_search").is_none());
        assert_eq!(input_state(cx, &input), (false, String::new()));
        test_support::drain_store_worker(&view, cx);
        assert!(!store.snapshot().repos[0].sidebar_data_request.stashes);
        cx.update(|window, app| {
            let pane = pane.read(app);
            assert!(pane.branch_filter_query.is_empty());
            assert!(pane.contains_focus(window, app));
        });
    }

    fn nested_files() -> Arc<AppState> {
        let mut state = super::super::long_list_tests::file_fixture(0);
        let seed = Arc::make_mut(&mut state);
        seed.sidebar_mode = SidebarMode::Files;
        let browser = &mut seed.repos[0].file_browser;
        browser.entries = Loadable::Ready(Arc::new(
            [
                ("src", 0, FileEntryKind::Directory),
                ("src/core", 1, FileEntryKind::Directory),
                ("src/core/lib.rs", 2, FileEntryKind::File),
                ("src2", 0, FileEntryKind::Directory),
                ("src2/main.rs", 1, FileEntryKind::File),
            ]
            .into_iter()
            .map(|(path, depth, kind)| FileEntry {
                name: path.rsplit('/').next().unwrap().into(),
                path: Arc::new(path.into()),
                depth,
                kind,
                ignored: false,
            })
            .collect(),
        ));
        browser.bump_rev();
        state
    }

    #[gpui::test]
    fn stepping_file_matches_visits_an_unsaved_path_once(cx: &mut gpui::TestAppContext) {
        use gitcomet_core::filesystem::DocumentIdentity;
        let mut state = nested_files();
        let repo = &mut Arc::make_mut(&mut state).repos[0];
        let id = repo.id;
        let document = DocumentIdentity(repo.spec.workdir.join("src/core/lib.rs"));
        repo.file_browser.search_query = "rs".into();
        repo.file_browser.bump_rev();
        let (pane, _view, cx) = mount_sidebar(cx, state);
        cx.update(|window, app| {
            pane.update(app, |pane, cx| {
                let buffer = pane.documents.create(document, Some(id));
                buffer.seat_text(1, None, cx);
                buffer.edit(2, None, cx);
                let rows = pane.file_rows_before_search_folds(cx);
                let first = std::path::Path::new("src/core/lib.rs");
                let second = std::path::Path::new("src2/main.rs");
                assert_eq!(
                    rows.iter()
                        .filter(|row| pane.file_browser_row_path(row) == Some(first))
                        .count(),
                    2,
                    "visible in both Unsaved and the tree"
                );
                for (forward, expected) in [
                    (true, first),
                    (true, second),
                    (true, first),
                    (false, second),
                ] {
                    pane.sidebar_search_step(true, forward, window, cx);
                    assert_eq!(pane.explorer_focused_path(), Some(expected));
                }
                let matches = pane.file_search_match_rows(cx);
                assert_eq!(matches.len(), 2);
                assert!(
                    rows[matches[0]].entry_index().is_some(),
                    "prefer the tree copy"
                );
                let extra =
                    DocumentIdentity(pane.active_repo().unwrap().spec.workdir.join("lost.rs"));
                let missing = pane.documents.create(extra, Some(id));
                missing.seat_text(1, None, cx);
                missing.edit(2, None, cx);
                let rows = pane.file_rows_before_search_folds(cx);
                let matches = pane.file_search_match_rows(cx);
                assert_eq!(matches.len(), 3);
                assert_eq!(
                    pane.file_browser_row_path(&rows[matches[0]]),
                    Some(std::path::Path::new("lost.rs"))
                );
            });
        });
    }

    #[gpui::test]
    fn slash_search_returns_keyboard_navigation_to_the_files_list(cx: &mut gpui::TestAppContext) {
        let (pane, view, cx) = mount_sidebar(cx, nested_files());
        click(cx, "file_browser_row_0");
        test_support::drain_store_worker(&view, cx);
        test_support::redraw_from_store(&view, cx);
        let visible = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, app| pane.read(app).file_browser_visible_rows(app).len())
        };
        assert_eq!(visible(cx), 3);
        cx.simulate_keystrokes("/");
        test_support::redraw(cx);
        assert!(cx.debug_bounds("sidebar_files_search").is_some());
        cx.simulate_keystrokes("escape");
        test_support::redraw(cx);
        assert!(cx.debug_bounds("sidebar_files_search").is_none());
        cx.simulate_keystrokes("space");
        test_support::drain_store_worker(&view, cx);
        test_support::redraw_from_store(&view, cx);
        assert_eq!(visible(cx), 2);
    }

    #[gpui::test]
    fn renaming_in_file_results_only_opens_the_ancestors_of_the_edited_item(
        cx: &mut gpui::TestAppContext,
    ) {
        let mut state = nested_files();
        let browser = &mut Arc::make_mut(&mut state).repos[0].file_browser;
        browser.search_query = "rs".into();
        browser.bump_rev();
        let (pane, _view, cx) = mount_sidebar(cx, state);
        click(cx, "explorer_chevron_0");
        for (path, expected) in [
            ("src2", &["src", "<edit>", "src2/main.rs"][..]),
            ("src", &["<edit>", "src2", "src2/main.rs"][..]),
            (
                "src/core/lib.rs",
                &["src", "src/core", "<edit>", "src2", "src2/main.rs"][..],
            ),
        ] {
            cx.update(|window, app| {
                pane.update(app, |pane, cx| {
                    pane.explorer_action(ExplorerAction::Rename, Some(path.into()), window, cx);
                })
            });
            test_support::redraw(cx);
            let visible = cx.update(|_, app| {
                let pane = pane.read(app);
                pane.file_browser_visible_rows(app)
                    .iter()
                    .map(|row| match row {
                        FileBrowserVisibleRow::NameEntry { .. } => "<edit>".to_owned(),
                        row => pane
                            .file_browser_row_path(row)
                            .unwrap()
                            .to_string_lossy()
                            .into_owned(),
                    })
                    .collect::<Vec<_>>()
            });
            assert_eq!(visible, expected, "{path}");
            assert!(cx.debug_bounds("explorer_inline_name").is_some());
            cx.simulate_keystrokes("escape");
            test_support::redraw(cx);
        }
    }

    #[gpui::test]
    fn folders_toggle_within_file_results_and_stepping_reaches_hidden_matches(
        cx: &mut gpui::TestAppContext,
    ) {
        let (pane, view, cx) = mount_sidebar(cx, nested_files());
        click(cx, "sidebar_search_toggle");
        let sync = |cx: &mut gpui::VisualTestContext| {
            test_support::drain_store_worker(&view, cx);
            test_support::redraw_from_store(&view, cx);
        };
        cx.simulate_keystrokes("r s");
        sync(cx);
        let paths = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, app| {
                let pane = pane.read(app);
                assert!(
                    pane.active_repo()
                        .unwrap()
                        .file_browser
                        .expanded_dirs
                        .is_empty()
                );
                assert_eq!(pane.file_search_match_rows(app).len(), 2);
                let rows = pane.file_browser_visible_rows(app);
                assert!(Rc::ptr_eq(&rows, &pane.file_browser_visible_rows(app)));
                rows.iter()
                    .filter_map(|row| {
                        pane.file_browser_row_path(row)
                            .map(std::path::Path::to_path_buf)
                    })
                    .collect::<Vec<_>>()
            })
        };
        let visible = paths(cx);
        assert_eq!(visible.len(), 5);
        click(cx, "explorer_chevron_0");
        assert_eq!(
            paths(cx),
            [
                PathBuf::from("src"),
                PathBuf::from("src2"),
                PathBuf::from("src2/main.rs")
            ]
        );
        for (key, n) in [("space", 5), ("enter", 3), ("right", 5), ("left", 3)] {
            cx.simulate_keystrokes(key);
            test_support::redraw(cx);
            assert_eq!(paths(cx).len(), n, "{key}");
        }
        assert!(test_support::right_click_menu(cx, &view, "file_browser_row_0").is_some());
        click(cx, "context_menu_expand");
        assert_eq!(paths(cx), visible);
        click(cx, "file_browser_row_1");
        assert_eq!(paths(cx).len(), 4);
        cx.update(|window, app| {
            pane.update(app, |pane, cx| assert!(pane.step_search(true, window, cx)));
        });
        test_support::redraw(cx);
        assert_eq!(paths(cx), visible);
        cx.update(|_, app| {
            let pane = pane.read(app);
            assert_eq!(
                pane.explorer_focused_path(),
                Some(std::path::Path::new("src/core/lib.rs"))
            );
        });
        click(cx, "file_browser_row_0");
        assert_eq!(paths(cx).len(), 3);
        click(cx, "sidebar_search_toggle");
        sync(cx);
        cx.update(|_, app| {
            let pane = pane.read(app);
            assert_eq!(pane.file_browser_visible_rows(app).len(), 2);
            assert!(
                pane.active_repo()
                    .unwrap()
                    .file_browser
                    .expanded_dirs
                    .is_empty()
            );
        });
    }

    /// The Files tab's icon and a collapsed section's flyout icon each toggle
    /// the list they sit over.
    #[gpui::test]
    fn the_files_and_flyout_search_icons_toggle_their_lists_search(cx: &mut gpui::TestAppContext) {
        let mut state = super::super::long_list_tests::file_fixture(100);
        Arc::make_mut(&mut state).sidebar_mode = SidebarMode::Files;
        let (pane, view, cx) = mount_sidebar(cx, state);
        let input = cx.update(|_, app| pane.read(app).file_browser_search_input.clone());

        click(cx, "sidebar_search_toggle");
        assert!(cx.debug_bounds("sidebar_files_search").is_some());
        assert_eq!(input_state(cx, &input), (true, String::new()));
        cx.simulate_keystrokes("f i l e");
        test_support::redraw(cx);
        click(cx, "sidebar_search_toggle");
        assert!(cx.debug_bounds("sidebar_files_search").is_none());
        assert_eq!(input_state(cx, &input), (false, String::new()));

        cx.update(|_, app| {
            view.update(app, |view, cx| {
                view.set_sidebar_collapsed(true, cx);
                view.open_sidebar_collapsed_popover(CollapsedSidebarSection::Files, cx);
            })
        });
        test_support::redraw(cx);
        click(cx, "collapsed_popover_search_toggle");
        assert!(cx.debug_bounds("sidebar_files_search").is_some());
        assert_eq!(input_state(cx, &input), (true, String::new()));
        click(cx, "collapsed_popover_search_toggle");
        assert!(cx.debug_bounds("sidebar_files_search").is_none());
        cx.update(|_, app| {
            assert!(!pane.read(app).file_search_open);
            assert!(view.read(app).sidebar_collapsed_popover.is_some());
        });
    }
}
