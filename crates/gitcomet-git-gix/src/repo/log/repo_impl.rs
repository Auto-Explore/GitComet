use super::follow::{FollowedCommit, Name, Span};
use super::*;
use crate::util::push_literal_paths;
use std::time::Duration;

/// How long the first page of a file's history waits for Git to tell what the
/// file was renamed from. Most repositories answer within this time.
const FIRST_PAGE_RENAME_WAIT: Duration = Duration::from_millis(100);

/// Without the diff of a root commit, `git log --follow` drops the commit.
const SHOW_ROOT: [&str; 2] = ["-c", "log.showRoot=true"];

/// Rows of a file's history.
struct FollowedRows {
    commits: Vec<Commit>,
    /// Nothing older is left to find.
    complete: bool,
    /// What the commits did to the file, unless Git read the rows.
    followed: Vec<FollowedCommit>,
}

#[cfg(test)]
thread_local! {
    /// Runs once on the calling thread when the cache has no tips for the
    /// refs, before they are read.
    pub(super) static BEFORE_TIPS: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::Cell::new(None) };
}

impl GixRepo {
    pub(super) fn log_page_cache_key(
        &self,
        mode: HistoryMode,
        seed: super::LogPageSeed,
        shallow: &super::ShallowSnapshot,
        limit: usize,
        cursor: Option<&LogCursor>,
        author: Option<&AuthorFilter>,
    ) -> super::LogPageCacheKey {
        super::LogPageCacheKey {
            generation: self.store_generation(),
            mode,
            seed,
            shallow: shallow.clone(),
            limit,
            last_seen: cursor.map(|cursor| cursor.last_seen.clone()),
            resume_from: cursor.and_then(|cursor| cursor.resume_from.clone()),
            author: author.cloned(),
        }
    }

    /// Serves a cached page and refreshes its successor's LRU position.
    pub(super) fn cached_log_page(&self, key: &super::LogPageCacheKey) -> Option<Arc<LogPage>> {
        let mut cache = self.history_cache.pages.lock().expect("log page cache");
        let index = cache.iter().position(|entry| &entry.key == key)?;
        let entry = cache.remove(index);
        let page = Arc::clone(&entry.page);
        let successor_key = page
            .next_cursor
            .as_ref()
            .map(|cursor| super::LogPageCacheKey {
                generation: key.generation,
                mode: key.mode,
                seed: key.seed.clone(),
                shallow: key.shallow.clone(),
                limit: key.limit,
                last_seen: Some(cursor.last_seen.clone()),
                resume_from: cursor.resume_from.clone(),
                author: key.author.clone(),
            });
        cache.push(entry);

        if let Some(successor_key) = successor_key
            && let Some(successor) = cache.iter().position(|entry| entry.key == successor_key)
        {
            let successor = cache.remove(successor);
            cache.push(successor);
        }
        Some(page)
    }

    /// Shares the page with the cache instead of copying it in and out: the
    /// state keeps the same `Arc`, so a served page costs no commit clones.
    pub(super) fn finish_log_page(
        &self,
        key: super::LogPageCacheKey,
        page: LogPage,
        cancellation: Option<&CancellationToken>,
    ) -> Result<Arc<LogPage>> {
        let page = Arc::new(page);
        self.store_log_page(key, &page);
        if let Some(cancellation) = cancellation {
            cancellation.check_cancelled()?;
        }
        Ok(page)
    }

    pub(super) fn store_log_page(&self, key: super::LogPageCacheKey, page: &Arc<LogPage>) {
        let row_limit = super::LOG_PAGE_CACHE_ROW_LIMIT;
        if page.commits.len() > row_limit {
            return;
        }
        let mut cache = self.history_cache.pages.lock().expect("log page cache");
        if let Some(index) = cache.iter().position(|entry| entry.key == key) {
            cache.remove(index);
        }
        let mut rows = cache
            .iter()
            .map(|entry| entry.page.commits.len())
            .sum::<usize>();
        while !cache.is_empty()
            && (cache.len() >= super::LOG_PAGE_CACHE_LIMIT || rows + page.commits.len() > row_limit)
        {
            rows -= cache.remove(0).page.commits.len();
        }
        cache.push(super::LogPageCacheEntry {
            key,
            page: Arc::clone(page),
        });
    }

    /// The key of `subject`'s walk now, from a handle that sees packed refs
    /// rewritten without a newer mtime.
    pub(super) fn log_file_follow_cache_key(
        &self,
        subject: HistorySubject,
    ) -> Result<super::LogFileFollowCacheKey> {
        let (repo, _) = self.current_history_store()?;
        let repo = repo.to_thread_local();
        let shallow = repo
            .shallow_file()
            .ok()
            .and_then(|file| crate::repo::config::ConfigStamp::read(&file).ok());
        let start = match subject.start() {
            Some(commit) => Some(find_commit_by_id(&repo, commit)?.id),
            None => gix_head_id_or_none(&repo)?,
        };
        Ok(super::LogFileFollowCacheKey {
            start,
            subject,
            shallow,
        })
    }

    pub(super) fn cached_log_file_follow_commits(
        &self,
        key: &super::LogFileFollowCacheKey,
    ) -> Option<Arc<Vec<Commit>>> {
        let mut cache = self
            .history_cache
            .file_follow
            .lock()
            .expect("log file follow cache");
        let index = cache.iter().position(|entry| &entry.key == key)?;
        let entry = cache.remove(index);
        let commits = Arc::clone(&entry.commits);
        cache.push(entry);
        Some(commits)
    }

    pub(super) fn store_log_file_follow_commits(
        &self,
        key: super::LogFileFollowCacheKey,
        commits: Arc<Vec<Commit>>,
        cancellation: &CancellationToken,
    ) -> Result<()> {
        use super::cache::{LOG_FILE_FOLLOW_CACHE_BYTES, LOG_FILE_FOLLOW_CACHE_ROWS};
        cancellation.check_cancelled()?;
        if commits.len() > LOG_FILE_FOLLOW_CACHE_ROWS {
            return Ok(());
        }
        let estimated_bytes = LogFileFollowCacheEntry::estimate(&key, &commits, commits.capacity());
        if estimated_bytes > LOG_FILE_FOLLOW_CACHE_BYTES {
            return Ok(());
        }
        let mut cache = self
            .history_cache
            .file_follow
            .lock()
            .expect("log file follow cache");
        cancellation.check_cancelled()?;
        cache.retain(|entry| entry.key != key);
        let mut rows = commits.len() + cache.iter().map(|e| e.commits.len()).sum::<usize>();
        let mut bytes = estimated_bytes + cache.iter().map(|e| e.estimated_bytes).sum::<usize>();
        while cache.len() >= LOG_FILE_FOLLOW_CACHE_LIMIT
            || rows > LOG_FILE_FOLLOW_CACHE_ROWS
            || bytes > LOG_FILE_FOLLOW_CACHE_BYTES
        {
            let removed = cache.remove(0);
            rows -= removed.commits.len();
            bytes -= removed.estimated_bytes;
        }
        cache.push(LogFileFollowCacheEntry {
            key,
            commits,
            estimated_bytes,
        });
        Ok(())
    }

    pub(super) fn take_log_paged_walk(
        &self,
        token: &str,
        mode: HistoryMode,
        tips: &[gix::ObjectId],
        shallow: &super::ShallowSnapshot,
        author: Option<&AuthorFilter>,
        generation: u64,
    ) -> Option<super::LogPagedWalkState> {
        let mut cache = self
            .history_cache
            .walks
            .lock()
            .expect("log paged walk cache");
        // A walk from a replaced store would keep that store's packs mapped.
        let current = self.store_generation();
        cache.entries.retain(|entry| entry.generation == current);
        let index = cache.entries.iter().position(|entry| {
            entry.generation == generation
                && entry.token.as_ref() == token
                && entry.mode == mode
                && entry.tips.as_ref() == tips
                && &entry.shallow == shallow
                && entry.author.as_ref() == author
        })?;
        Some(cache.entries.remove(index).state)
    }

    pub(super) fn store_log_paged_walk(
        &self,
        mode: HistoryMode,
        tips: &Arc<[gix::ObjectId]>,
        shallow: &super::ShallowSnapshot,
        author: Option<&AuthorFilter>,
        state: super::LogPagedWalkState,
        generation: u64,
    ) -> Arc<str> {
        let mut cache = self
            .history_cache
            .walks
            .lock()
            .expect("log paged walk cache");
        let current = self.store_generation();
        cache.entries.retain(|entry| entry.generation == current);
        let token: Arc<str> = Arc::from(cache.next_id.to_string());
        cache.next_id = cache.next_id.wrapping_add(1);
        if generation != current {
            // Built on a store that was replaced mid-page; its token misses
            // and the next page rebuilds the walk.
            return token;
        }
        if cache.entries.len() >= super::LOG_PAGED_WALK_CACHE_LIMIT {
            cache.entries.remove(0);
        }
        // Date-order walks retain in-degree state proportional to history size.
        if state.walk.is_date_order() {
            while cache
                .entries
                .iter()
                .filter(|entry| entry.state.walk.is_date_order())
                .count()
                >= super::LOG_PAGED_TOPO_WALK_CACHE_LIMIT
            {
                let Some(oldest) = cache
                    .entries
                    .iter()
                    .position(|entry| entry.state.walk.is_date_order())
                else {
                    break;
                };
                cache.entries.remove(oldest);
            }
        }
        cache.entries.push(super::LogPagedWalkCacheEntry {
            token: Arc::clone(&token),
            mode,
            tips: Arc::clone(tips),
            shallow: shallow.clone(),
            author: author.cloned(),
            state,
            generation,
        });
        token
    }

    pub(in super::super) fn resolve_file_path_at_commit_impl(
        &self,
        path: &Path,
        commit: &CommitId,
    ) -> Result<Option<PathBuf>> {
        let path = &self.head_name_of(path);
        // Fast path: the file is named `path` in this commit already.
        if self.entry_mode_in_commit_tree(commit, path).is_some() {
            return Ok(Some(path.to_path_buf()));
        }
        // Otherwise the file is named differently in this commit; follow renames
        // to find the name it has in that commit's tree.
        self.resolve_renamed_path_at_commit(path, commit)
    }

    /// The name the file at `path` has in `HEAD`. A staged rename gives a file
    /// a name no commit has yet, so `git log --follow` finds no history under
    /// it: that history is the rename source's. Any other path, and any lookup
    /// that fails, keeps its own name.
    fn head_name_of(&self, path: &Path) -> PathBuf {
        self.staged_rename_source(path)
            .unwrap_or_else(|| path.to_path_buf())
    }

    pub(in super::super) fn staged_rename_source(&self, path: &Path) -> Option<PathBuf> {
        self.staged_rename_source_cancellable(path, &CancellationToken::new())
    }

    fn staged_rename_source_cancellable(
        &self,
        path: &Path,
        cancellation: &CancellationToken,
    ) -> Option<PathBuf> {
        let repo = self.repo();
        let head = gix_head_id_or_none(&repo).ok()??;
        if let Some(source) = self.with_cached_staged_status(
            Some(head),
            &crate::repo::status::repo_index_stamp(&repo),
            |cached| cached.rename_sources.get(path).cloned(),
        ) {
            return source;
        }
        let tree = repo.head_tree().ok()?;
        if tree
            .lookup_entry_by_path(path)
            .ok()?
            .is_some_and(|entry| !entry.mode().is_tree())
        {
            return None;
        }
        let mut cmd = self.git_workdir_cmd();
        crate::util::push_display_diff_flags(&mut cmd);
        cmd.args([
            "diff",
            "--cached",
            "--find-renames",
            "--name-status",
            "-z",
            "HEAD",
        ]);
        let output = crate::util::run_git_capture_bytes_cancellable(
            cmd,
            "git diff --cached --name-status",
            cancellation,
        )
        .ok()?;
        // `<status>\0<path>\0`, with a second path after a rename or copy.
        let mut fields = output.split(|byte| *byte == 0);
        while let Some(status) = fields.next() {
            match status.first() {
                Some(b'R') => {
                    let (source, destination) = (fields.next()?, fields.next()?);
                    if path_buf_from_git_bytes(destination, "git diff rename path").ok()? == path {
                        return path_buf_from_git_bytes(source, "git diff rename source").ok();
                    }
                }
                Some(b'C') => {
                    fields.next();
                    fields.next();
                }
                _ => {
                    fields.next();
                }
            }
        }
        None
    }

    /// The mode of `path` in the tree of `commit`. Best-effort: any lookup
    /// failure (bad rev, missing object) is treated as "not present".
    fn entry_mode_in_commit_tree(
        &self,
        commit: &CommitId,
        path: &Path,
    ) -> Option<gix::objs::tree::EntryMode> {
        let repo = self.repo();
        let tree = find_commit_by_id(&repo, commit).ok()?.tree().ok()?;
        Some(tree.lookup_entry_by_path(path).ok()??.mode())
    }

    /// Find the file's name in `commit`'s tree by following renames from `path`.
    /// Reads `commit`'s entry of `git log --follow --name-status`: a rename
    /// yields its destination; a plain change yields its path; a deletion (the
    /// followed name was renamed away at `commit`) is resolved to the rename's
    /// destination via `git diff-tree -M`. A commit that left the file alone
    /// has no entry and holds the name an ancestor gave the file.
    pub(super) fn resolve_renamed_path_at_commit(
        &self,
        path: &Path,
        commit: &CommitId,
    ) -> Result<Option<PathBuf>> {
        let names = self.followed_names(path)?;
        match names.status_line(commit.as_ref()) {
            Some(status_line) => self.interpret_name_status_for_commit(status_line, commit),
            None => self.name_from_followed_ancestor(&names, commit),
        }
    }

    /// The name the nearest ancestor of `commit` that changed the followed
    /// file left it with, when `commit`'s tree still holds that name. Newest
    /// first, so the walk ends at the last change before `commit`.
    fn name_from_followed_ancestor(
        &self,
        names: &super::FollowedNames,
        commit: &CommitId,
    ) -> Result<Option<PathBuf>> {
        // A commit from before the file existed would walk to the root.
        if !self.tree_may_hold_the_followed_file(names, commit)? {
            return Ok(None);
        }
        let repo = self.repo();
        let Ok(start) = find_commit_by_id(&repo, commit) else {
            return Ok(None);
        };
        let walk = repo
            .rev_walk([start.id])
            .sorting(gix::revision::walk::Sorting::ByCommitTime(
                gix::traverse::commit::simple::CommitTimeOrder::NewestFirst,
            ))
            .all()
            .map_err(|e| Error::new(ErrorKind::Backend(format!("gix rev_walk: {e}"))))?;
        for info in walk {
            let info = info
                .map_err(|e| Error::new(ErrorKind::Backend(format!("gix rev_walk item: {e}"))))?;
            let Some(status_line) = names.status_line_of(&info.id) else {
                continue;
            };
            let ancestor = CommitId(info.id.to_string().into());
            if let Some(name) = self.interpret_name_status_for_commit(status_line, &ancestor)?
                && self.entry_mode_in_commit_tree(commit, &name).is_some()
            {
                return Ok(Some(name));
            }
        }
        Ok(None)
    }

    /// Whether `commit`'s tree holds a name the walk printed. A deletion
    /// renamed the file to a name the walk did not print, so it rules
    /// nothing out.
    fn tree_may_hold_the_followed_file(
        &self,
        names: &super::FollowedNames,
        commit: &CommitId,
    ) -> Result<bool> {
        for status_line in names.status_lines() {
            if status_line.starts_with('D') {
                return Ok(true);
            }
            for field in status_line.split('\t').skip(1) {
                let name = name_status_path(field)?;
                if self.entry_mode_in_commit_tree(commit, &name).is_some() {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Every commit's name-status line for `path` followed from `HEAD`. One
    /// walk answers every commit, so it is kept until `HEAD` moves: selecting
    /// commits under older names would otherwise walk the history each time.
    fn followed_names(&self, path: &Path) -> Result<Arc<super::FollowedNames>> {
        let key = self.log_file_follow_cache_key(HistorySubject::File(path.to_path_buf()))?;
        let cache = &self.history_cache.followed_names;
        {
            let mut cache = cache.lock().expect("followed names cache");
            if let Some(index) = cache.iter().position(|(cached, _)| cached == &key) {
                // Most recently used last.
                let entry = cache.remove(index);
                let names = Arc::clone(&entry.1);
                cache.push(entry);
                return Ok(names);
            }
        }

        let walked = match key.start {
            Some(head) => {
                self.followed_commits(path, head, &Span::ALL, &CancellationToken::new())?
            }
            None => None,
        };
        let names = match walked
            .and_then(|followed| super::FollowedNames::from_commits(&followed.commits))
        {
            Some(names) => names,
            None => self.followed_names_from_git(path, key.start)?,
        };
        let names = Arc::new(names);

        let mut cache = cache.lock().expect("followed names cache");
        cache.retain(|(cached, _)| cached != &key);
        cache.push((key, Arc::clone(&names)));
        // Oldest first, down to the entry and commit bounds; an oversized walk
        // is not kept at all.
        let total = |cache: &[(_, Arc<super::FollowedNames>)]| {
            cache
                .iter()
                .map(|(_, names)| names.commits())
                .sum::<usize>()
        };
        while !cache.is_empty()
            && (cache.len() > super::FOLLOWED_NAMES_CACHE_LIMIT
                || total(&cache) > super::FOLLOWED_NAMES_CACHE_COMMIT_LIMIT)
        {
            cache.remove(0);
        }
        Ok(names)
    }

    fn followed_names_from_git(
        &self,
        path: &Path,
        head: Option<gix::ObjectId>,
    ) -> Result<super::FollowedNames> {
        let mut cmd = self.git_workdir_cmd();
        cmd.arg("-c")
            .arg("core.quotePath=false")
            .args(SHOW_ROOT)
            .arg("log")
            .arg("--follow")
            .arg("--no-show-signature")
            .arg("--name-status")
            .arg("-M")
            // Record separator (0x1e) before each commit hash so records can be
            // split unambiguously from the name-status lines that follow.
            .arg("--format=%x1e%H");
        // From the commit the key names, should `HEAD` move meanwhile.
        cmd.args(head.map(|id| id.to_string()));
        push_literal_paths(&mut cmd, [path]);
        let output = run_git_capture(cmd, "git log --follow --name-status")?;
        Ok(super::FollowedNames::parse(&output))
    }

    /// Interpret one `--name-status` line (`<status>\t<path>[\t<path2>]`) as the
    /// file's name in the commit's tree.
    pub(super) fn interpret_name_status_for_commit(
        &self,
        status_line: &str,
        commit: &CommitId,
    ) -> Result<Option<PathBuf>> {
        let mut fields = status_line.split('\t');
        let status = fields.next().unwrap_or_default();
        let first = fields.next();
        let second = fields.next();
        match status.chars().next() {
            // Rename/copy: the destination is the name in this commit's tree.
            Some('R') | Some('C') => second.map(name_status_path).transpose(),
            // Added/modified/type-change: the listed path is the name here.
            Some('A') | Some('M') | Some('T') => first.map(name_status_path).transpose(),
            // Deleted under the followed name: it was renamed away at this commit,
            // so the tree holds the rename destination — recover it.
            Some('D') => match first.map(name_status_path).transpose()? {
                Some(old) => self.rename_destination_at_commit(commit, &old),
                None => Ok(None),
            },
            _ => Ok(None),
        }
    }

    /// The hex object id of `commit`'s first parent, or `None` for a root commit
    /// (or any lookup failure).
    pub(super) fn first_parent_id(&self, commit: &CommitId) -> Option<String> {
        let repo = self.repo();
        let commit = find_commit_by_id(&repo, commit).ok()?;
        commit.parent_ids().next().map(|parent| parent.to_string())
    }

    /// The destination path of a rename of `old_path` introduced by `commit`,
    /// using rename detection against its parent.
    pub(super) fn rename_destination_at_commit(
        &self,
        commit: &CommitId,
        old_path: &Path,
    ) -> Result<Option<PathBuf>> {
        let Some(parent) = self.first_parent_id(commit) else {
            return Ok(None);
        };
        for (old, new) in self.renames_between(&parent, commit.as_ref())? {
            if path_buf_from_git_bytes(&old, "git diff-tree old path")
                .is_ok_and(|old| old == old_path)
            {
                return path_buf_from_git_bytes(&new, "git diff-tree new path").map(Some);
            }
        }
        Ok(None)
    }

    pub(in super::super) fn rename_source_at_commit_impl(
        &self,
        path: &Path,
        commit: &CommitId,
    ) -> Result<Option<PathBuf>> {
        let Some(parent) = self.first_parent_id(commit) else {
            return Ok(None);
        };
        let was_a_file_before = self
            .entry_mode_in_commit_tree(&CommitId(parent.as_str().into()), path)
            .is_some_and(|mode| !mode.is_tree());
        if was_a_file_before {
            return Ok(None);
        }
        for (old, new) in self.renames_between(&parent, commit.as_ref())? {
            if path_buf_from_git_bytes(&new, "git diff-tree new path").is_ok_and(|new| new == path)
            {
                return path_buf_from_git_bytes(&old, "git diff-tree old path").map(Some);
            }
        }
        Ok(None)
    }

    /// The raw `(source, destination)` names of every rename from `base` to
    /// `tip`. Both are named, so a merge commit diffs against the given parent
    /// (a bare `git diff-tree <merge>` prints no per-file rows).
    pub(in super::super) fn renames_between(
        &self,
        base: &str,
        tip: &str,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>> {
        let mut cmd = self.git_workdir_cmd();
        cmd.args(["diff-tree", "-M", "-r", "-z", "--name-status"])
            .arg(base)
            .arg(tip);
        let output = crate::util::run_git_capture_bytes(cmd, "git diff-tree -M --name-status")?;
        // `<status>\0<path>\0`, with a second path after a rename or copy. The
        // names are raw: none is quoted, whatever bytes it holds.
        let mut renames = Vec::new();
        let mut fields = output.split(|byte| *byte == 0);
        while let Some(status) = fields.next() {
            let Some(first) = fields.next() else {
                break;
            };
            if matches!(status.first(), Some(b'R' | b'C')) {
                let Some(second) = fields.next() else {
                    break;
                };
                if status.first() == Some(&b'R') {
                    renames.push((first.to_vec(), second.to_vec()));
                }
            }
        }
        Ok(renames)
    }

    /// `span` of the subject's history from `from`: a file's is followed through
    /// renames, which Git does for one file only. Where Git reads it, the rows
    /// start at the first and `from` may be missing for `HEAD`.
    fn log_subject_commits(
        &self,
        subject: &HistorySubject,
        from: Option<gix::ObjectId>,
        span: &Span,
        cancellation: &CancellationToken,
    ) -> Result<FollowedRows> {
        let (follow, pathspec) = match subject {
            HistorySubject::File(path) => {
                if let Some(from) = from
                    && let Some(followed) = self.followed_commits(path, from, span, cancellation)?
                    && let Some(commits) = self.followed_rows(&followed.commits, cancellation)?
                {
                    return Ok(FollowedRows {
                        commits,
                        complete: followed.complete,
                        followed: followed.commits,
                    });
                }
                ("--follow", path.as_os_str().to_owned())
            }
            HistorySubject::Folder { path, .. } => {
                // The slash leaves out a file that once had the folder's name,
                // and still matches a submodule there.
                let mut pathspec = path.as_os_str().to_owned();
                pathspec.push("/");
                // `log.follow=true` would follow this single path.
                ("--no-follow", pathspec)
            }
        };
        let mut cmd = self.git_log_rows_cmd();
        cmd.arg(follow);
        if span.max_count != usize::MAX {
            cmd.arg(format!("-n{}", span.max_count));
        }
        cmd.args(from.map(|id| id.to_string()));
        push_literal_paths(&mut cmd, [pathspec]);
        let commits = self.git_log_rows(cmd, &format!("git log {follow}"), cancellation)?;
        Ok(FollowedRows {
            complete: commits.len() < span.max_count,
            commits,
            followed: Vec::new(),
        })
    }

    pub(super) fn git_log_rows_cmd(&self) -> std::process::Command {
        let mut cmd = self.git_workdir_cmd();
        cmd.args(SHOW_ROOT)
            .args(["log", "--encoding=UTF-8"])
            // `log.showSignature=true` would print the signature check ahead
            // of each record, inside its hash field.
            .arg("--no-show-signature")
            .arg("--date=unix")
            .arg("--pretty=format:%H%x1f%P%x1f%an%x1f%ct%x1f%s%x1e");
        cmd
    }

    pub(super) fn git_log_rows(
        &self,
        cmd: std::process::Command,
        label: &str,
        cancellation: &CancellationToken,
    ) -> Result<Vec<Commit>> {
        run_git_parsed_stdout_cancellable(cmd, label, false, cancellation, |stdout| {
            parse_git_log_pretty_records_from_reader(stdout).map(|page| page.commits)
        })
    }

    pub(in super::super) fn log_head_page_cancellable_impl(
        &self,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: &CancellationToken,
    ) -> Result<Arc<LogPage>> {
        self.log_history_mode_page_cancellable_impl(
            HistoryMode::FirstParent,
            limit,
            cursor,
            cancellation,
        )
    }

    pub(in super::super) fn log_history_mode_page_impl(
        &self,
        mode: HistoryMode,
        limit: usize,
        cursor: Option<&LogCursor>,
    ) -> Result<Arc<LogPage>> {
        self.log_history_mode_page_impl_inner(mode, None, limit, cursor, None, None)
    }

    pub(in super::super) fn log_history_mode_page_cancellable_impl(
        &self,
        mode: HistoryMode,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: &CancellationToken,
    ) -> Result<Arc<LogPage>> {
        self.log_history_mode_page_impl_inner(mode, None, limit, cursor, Some(cancellation), None)
    }

    pub(in super::super) fn log_history_mode_page_filtered_cancellable_impl(
        &self,
        mode: HistoryMode,
        author: Option<&str>,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: &CancellationToken,
    ) -> Result<Arc<LogPage>> {
        self.log_history_mode_page_impl_inner(mode, author, limit, cursor, Some(cancellation), None)
    }

    /// Filtered, cancellable, streaming variant: `on_chunk` sees the page as it
    /// fills in. The one entry point the app uses — the plain variants above
    /// exist for callers with no filter and nothing to cancel. See
    /// [`gitcomet_core::services::GitRepository::log_history_mode_page_streaming`].
    pub(in super::super) fn log_history_mode_page_streaming_impl(
        &self,
        mode: HistoryMode,
        author: Option<&str>,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: &CancellationToken,
        on_chunk: &mut dyn FnMut(LogChunk),
    ) -> Result<Arc<LogPage>> {
        let mut chunks = ChunkEmitter::new(on_chunk);
        self.log_history_mode_page_impl_inner(
            mode,
            author,
            limit,
            cursor,
            Some(cancellation),
            Some(&mut chunks),
        )
    }

    /// One page from the resumable walk for `mode` over `tips`.
    ///
    /// The cursor's token resumes the walk that built the previous page, which
    /// is what keeps paging O(page) instead of O(history): a filtered walk that
    /// had to cross the whole repository to fill one page would otherwise cross
    /// it again, and again, for every page after it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn log_paged_page(
        &self,
        mode: HistoryMode,
        tips: Arc<[gix::ObjectId]>,
        shallow: &super::ShallowSnapshot,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: Option<&CancellationToken>,
        author: Option<&AuthorFilter>,
        chunks: Option<&mut ChunkEmitter<'_>>,
    ) -> Result<LogPage> {
        if tips.is_empty() {
            return Ok(empty_log_page());
        }

        let owned = self.store.read().expect("repo store");
        let store = owned.repo.clone();
        let shared = owned.shared.clone();
        drop(owned);
        self.log_paged_page_from_store(
            &store,
            &shared,
            mode,
            tips,
            shallow,
            limit,
            cursor,
            cancellation,
            author,
            chunks,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn log_paged_page_from_store(
        &self,
        store: &gix::ThreadSafeRepository,
        shared: &super::super::shared::SharedStore,
        mode: HistoryMode,
        tips: Arc<[gix::ObjectId]>,
        shallow: &super::ShallowSnapshot,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: Option<&CancellationToken>,
        author: Option<&AuthorFilter>,
        mut chunks: Option<&mut ChunkEmitter<'_>>,
    ) -> Result<LogPage> {
        if tips.is_empty() {
            return Ok(empty_log_page());
        }

        let generation = shared.mapping_id;
        let cached_walk_state = cursor
            .and_then(|cursor| cursor.resume_token.as_deref())
            .and_then(|token| {
                self.take_log_paged_walk(token, mode, &tips, shallow, author, generation)
            });

        // Tokens go stale on cache eviction or a change of tips, and then the
        // walk has to be rebuilt. A first-parent cursor carries `resume_from`,
        // which names the next commit outright, so that walk restarts there;
        // anything else restarts at the tips and skips forward to `last_seen`.
        // Only a single-tip first-parent walk may read it: anywhere else the
        // commit it names is one of several frontiers — another mode's sibling
        // at that depth, or another focused branch's chain — and starting there
        // would drop every one beside it.
        let single_chain = mode == HistoryMode::FirstParent && tips.len() == 1;
        let resume_tip = cursor
            .filter(|_| single_chain)
            .and_then(|cursor| cursor.resume_from.as_ref())
            .and_then(|id| object_id_from_commit_id(id, tips[0].kind()));
        let (mut walk_state, mut cursor_gate) = match (cached_walk_state, resume_tip) {
            (Some(walk_state), _) => (walk_state, None),
            (None, Some(resume_tip)) => (
                new_log_paged_walk(
                    store,
                    [resume_tip],
                    mode,
                    shallow,
                    cancellation,
                    chunks.as_deref_mut(),
                    Some((&shared.topology, shared.id)),
                )?,
                None,
            ),
            (None, None) => (
                new_log_paged_walk(
                    store,
                    tips.iter().copied(),
                    mode,
                    shallow,
                    cancellation,
                    chunks.as_deref_mut(),
                    Some((&shared.topology, shared.id)),
                )?,
                cursor.map(|cursor| CursorGate::new(Some(cursor))),
            ),
        };
        // A parked walk outlives the request that created it. Rebind the lookup
        // hook before resuming so an old token cannot poison this page, and so
        // this page's cancellation reaches work performed inside gix.
        walk_state.cancellation.replace(cancellation);

        let (commits, has_more) = log_page_from_paged_walk_state(
            store,
            &mut walk_state,
            limit,
            cursor_gate.as_mut(),
            cancellation,
            author,
            chunks,
            |info| mode_includes(mode, info.parent_ids.len()),
        )?;

        let next_cursor = has_more
            .then(|| commits.last())
            .flatten()
            .map(|commit| LogCursor {
                last_seen: commit.id.clone(),
                resume_from: None,
                resume_token: Some(
                    self.store_log_paged_walk(mode, &tips, shallow, author, walk_state, generation),
                ),
            });
        let mut page = LogPage {
            commits,
            next_cursor,
        };
        if single_chain {
            // A second way back into the history, for when the token is gone.
            apply_first_parent_resume_hint(&mut page);
        }
        Ok(page)
    }

    pub(super) fn log_history_mode_page_impl_inner(
        &self,
        mode: HistoryMode,
        author: Option<&str>,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: Option<&CancellationToken>,
        mut chunks: Option<&mut ChunkEmitter<'_>>,
    ) -> Result<Arc<LogPage>> {
        if let Some(cancellation) = cancellation {
            cancellation.check_cancelled()?;
        }
        if limit == 0 {
            return Ok(Arc::new(empty_log_page()));
        }

        // Normalized once, here, so the matcher and both caches downstream can
        // only ever see the same spelling of the filter.
        let author = AuthorFilter::new(author);
        let author = author.as_ref();

        if mode == HistoryMode::AllBranches {
            return self.log_all_branches_page_impl_inner(
                limit,
                cursor,
                cancellation,
                author,
                chunks.as_deref_mut(),
            );
        }

        let repo = self.repo();
        let shallow = shallow_snapshot(&repo)?;
        let head_id = gix_head_id_or_none(&repo)?;
        let cache_key = self.log_page_cache_key(
            mode,
            super::LogPageSeed::Head(head_id),
            &shallow,
            limit,
            cursor,
            author,
        );
        if let Some(page) = self.cached_log_page(&cache_key) {
            return Ok(page);
        }

        let page = match head_id {
            Some(head_id) => self.log_paged_page(
                mode,
                Arc::from(vec![head_id]),
                &shallow,
                limit,
                cursor,
                cancellation,
                author,
                chunks,
            )?,
            None => empty_log_page(),
        };

        self.finish_log_page(cache_key, page, cancellation)
    }

    pub(in super::super) fn log_all_branches_page_cancellable_impl(
        &self,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: &CancellationToken,
    ) -> Result<Arc<LogPage>> {
        self.log_all_branches_page_impl_inner(limit, cursor, Some(cancellation), None, None)
    }

    /// The commits a history walk starts from.
    ///
    /// Focus replaces the seed, not the mode: a focused first-parent walk still
    /// follows first parents, it just starts at the focused refs' tips instead of
    /// HEAD. That is what makes focus compose with every history mode.
    ///
    /// Hidden remotes only thin out the all-branches seed. A focus names its
    /// refs outright, so a focused ref is walked even when its remote is hidden.
    pub(super) fn history_tips(
        &self,
        repo: &gix::Repository,
        walk: &gitcomet_core::services::HistoryWalk,
        focus: &HistoryFocusSet,
        cancellation: Option<&CancellationToken>,
    ) -> Result<Arc<[gix::ObjectId]>> {
        if !focus.is_empty() {
            return focus_tips(repo, focus, cancellation);
        }
        if walk.mode() == HistoryMode::AllBranches {
            return self.all_branches_tips(repo, walk, cancellation);
        }
        Ok(Arc::from(
            gix_head_id_or_none(repo)?.into_iter().collect::<Vec<_>>(),
        ))
    }

    pub(super) fn all_branches_tips(
        &self,
        repo: &gix::Repository,
        walk: &gitcomet_core::services::HistoryWalk,
        cancellation: Option<&CancellationToken>,
    ) -> Result<Arc<[gix::ObjectId]>> {
        use rustc_hash::FxHasher;
        use std::hash::{Hash as _, Hasher as _};

        let uncancelled = CancellationToken::new();
        let cancellation_token = cancellation.unwrap_or(&uncancelled);
        let refs = crate::refs::view_cancellable(repo, cancellation_token)?;
        let hidden_remote_refs = crate::repo::remotes::hidden_remote_tracking_refs(
            repo,
            &refs,
            walk.hidden_remotes(),
            cancellation_token,
        )?;
        let hidden_refs = walk.hidden_refs();

        // Refs left out of History: the product's fixed filter and the walk's.
        // Every all-branches reader (pages, authors, the index, snapshots)
        // starts from these tips, so excluding here reaches all of them and
        // their caches. Excluded refs never reach the fingerprint, so a new
        // ref in a hidden namespace keeps the cached tips.
        let fixed = &self.history_ref_filter;
        let excluded_name = |name: &[u8]| fixed.excludes(name) || hidden_refs.excludes(name);
        let excluded = |reference: &crate::refs::Reference<'_>| {
            hidden_remote_refs.contains(reference.name())
                || excluded_name(reference.name().as_bstr())
        };

        let head_id = refs.head_oid()?;
        // Older stash entries are reflog-only and need explicit tips.
        let stash_tips = if excluded_name(b"refs/stash") {
            Vec::new()
        } else {
            stash_reflog_tips(repo, 50)?
        };
        // Hands each ref that seeds the walk to `seed`, and returns the
        // fingerprint of what it listed: names, raw targets and followed
        // symbolic chains.
        let list = |seed: &mut dyn FnMut(crate::refs::Reference<'_>) -> Result<()>| {
            let mut hasher = FxHasher::default();
            head_id.hash(&mut hasher);
            fixed.hash(&mut hasher);
            hidden_refs.hash(&mut hasher);
            for reference in refs.all()? {
                if let Some(cancellation) = cancellation {
                    cancellation.check_cancelled()?;
                }
                let mut reference = reference
                    .map_err(|e| crate::repo::object_store::gix_error("gix ref iter", e))?;
                if matches!(
                    reference.name().category(),
                    Some(gix::reference::Category::Tag)
                ) || excluded(&reference)
                {
                    continue;
                }
                super::super::git_ops::hash_reference_identity(&mut hasher, &mut reference);
                seed(reference)?;
            }
            stash_tips.hash(&mut hasher);
            Result::Ok(hasher.finish())
        };

        // Fingerprint pass: no object lookups.
        let mut ref_count = 0usize;
        let fingerprint = list(&mut |_| {
            ref_count += 1;
            Ok(())
        })?;
        if let Some(cached) = self
            .history_cache
            .tips
            .lock()
            .expect("all branches tips cache")
            .as_ref()
            .filter(|cached| cached.fingerprint == fingerprint)
        {
            return Ok(Arc::clone(&cached.tips));
        }
        #[cfg(test)]
        BEFORE_TIPS.take().into_iter().for_each(|hook| hook());

        // Include custom ref namespaces while leaving tags out of the graph.
        let capacity = ref_count + stash_tips.len() + 1;
        let mut tips = Vec::with_capacity(capacity);
        let mut seen = FxHashSet::with_capacity_and_hasher(capacity, Default::default());
        if let Some(head_id) = head_id {
            tips.push(head_id);
            seen.insert(head_id);
        }

        // Git can change the refs before this second listing, so the tips are
        // cached under its fingerprint.
        let fingerprint = list(&mut |reference| {
            if let Some(id) = reference_commit_id(reference)?
                && seen.insert(id)
            {
                tips.push(id);
            }
            Ok(())
        })?;
        for id in &stash_tips {
            if seen.insert(*id) {
                tips.push(*id);
            }
        }

        tips.sort_unstable();

        let mut cached = self
            .history_cache
            .tips
            .lock()
            .expect("all branches tips cache");
        // Keep the previous allocation when the tips are unchanged so page
        // cache keys seeded from it keep comparing equal cheaply.
        let tips: Arc<[gix::ObjectId]> = match cached.as_ref() {
            Some(previous) if previous.tips.as_ref() == tips.as_slice() => {
                Arc::clone(&previous.tips)
            }
            _ => Arc::from(tips),
        };
        *cached = Some(super::AllBranchesTipsCacheEntry {
            fingerprint,
            tips: Arc::clone(&tips),
        });
        Ok(tips)
    }

    pub(super) fn log_all_branches_page_impl_inner(
        &self,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: Option<&CancellationToken>,
        author: Option<&AuthorFilter>,
        chunks: Option<&mut ChunkEmitter<'_>>,
    ) -> Result<Arc<LogPage>> {
        if let Some(cancellation) = cancellation {
            cancellation.check_cancelled()?;
        }
        if limit == 0 {
            return Ok(Arc::new(empty_log_page()));
        }

        let repo = self.repo();
        let shallow = shallow_snapshot(&repo)?;
        let tips = self.all_branches_tips(&repo, &HistoryMode::AllBranches.into(), cancellation)?;

        let cache_key = self.log_page_cache_key(
            HistoryMode::AllBranches,
            super::LogPageSeed::Tips(Arc::clone(&tips)),
            &shallow,
            limit,
            cursor,
            author,
        );
        if let Some(page) = self.cached_log_page(&cache_key) {
            return Ok(page);
        }

        let page = self.log_paged_page(
            HistoryMode::AllBranches,
            tips,
            &shallow,
            limit,
            cursor,
            cancellation,
            author,
            chunks,
        )?;
        self.finish_log_page(cache_key, page, cancellation)
    }

    pub(in super::super) fn log_file_page_impl(
        &self,
        path: &Path,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: &CancellationToken,
    ) -> Result<Arc<LogPage>> {
        cancellation.check_cancelled()?;
        if limit == 0 {
            return Ok(Arc::new(empty_log_page()));
        }
        let source = self.staged_rename_source_cancellable(path, cancellation);
        let path = source.unwrap_or_else(|| path.to_path_buf());
        self.log_subject_page(HistorySubject::File(path), limit, cursor, cancellation)
    }

    pub(in super::super) fn log_folder_page_impl(
        &self,
        folder: &Path,
        from: Option<&CommitId>,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: &CancellationToken,
    ) -> Result<Arc<LogPage>> {
        if limit == 0 {
            return Ok(Arc::new(empty_log_page()));
        }
        let subject = HistorySubject::Folder {
            path: folder.to_path_buf(),
            from: from.cloned(),
        };
        self.log_subject_page(subject, limit, cursor, cancellation)
    }

    fn log_subject_page(
        &self,
        subject: HistorySubject,
        limit: usize,
        cursor: Option<&LogCursor>,
        cancellation: &CancellationToken,
    ) -> Result<Arc<LogPage>> {
        cancellation.check_cancelled()?;
        let check = |commit| {
            cancellation.check_cancelled()?;
            Ok(commit)
        };
        let Some(cursor) = cursor else {
            let start = match self.log_file_follow_cache_key(subject.clone()) {
                Ok(key) => key.start,
                Err(error) if subject.start().is_some() => return Err(error),
                // Without a `HEAD` to start from, Git reads the page or says why not.
                Err(_) => None,
            };
            // One past the limit tells the page whether more follow. A slow
            // answer about a rename must not hold back the rows before it, but
            // an unbounded page is every row.
            let span = Span {
                max_count: limit.saturating_add(1),
                rename_wait: (limit != usize::MAX).then_some(FIRST_PAGE_RENAME_WAIT),
                ..Span::ALL
            };
            let rows = self.log_subject_commits(&subject, start, &span, cancellation)?;
            let mut page = paginate_commits(rows.commits.into_iter().map(check), limit, None)?;
            let last = page.commits.last().filter(|_| !rows.complete);
            page.next_cursor = last.map(|last| LogCursor {
                last_seen: last.id.clone(),
                resume_from: None,
                // The file's name in that row, for a walk to start there.
                resume_token: rows
                    .followed
                    .get(page.commits.len() - 1)
                    .and_then(|row| std::str::from_utf8(row.change.name()).ok())
                    .map(Arc::from),
            });
            return Ok(Arc::new(page));
        };

        let key = self.log_file_follow_cache_key(subject)?;
        // A list read for one cursor starts at its row, so it may lack another's.
        let cached = self
            .cached_log_file_follow_commits(&key)
            .filter(|commits| commits.iter().any(|commit| commit.id == cursor.last_seen));
        let commits = if let Some(commits) = cached {
            commits
        } else {
            let first = cursor.resume_token.as_deref().and_then(|name| {
                let row = gix::ObjectId::from_hex(cursor.last_seen.as_ref().as_bytes()).ok()?;
                Some((row, Name::from(name.as_bytes())))
            });
            let limit = key.subject.commit_limit();
            let span = Span {
                first,
                max_count: limit.map_or(usize::MAX, |limit| limit + 1),
                ..Span::ALL
            };
            let rows = self.log_subject_commits(&key.subject, key.start, &span, cancellation)?;
            let commits = Arc::new(rows.commits);
            self.store_log_file_follow_commits(key, Arc::clone(&commits), cancellation)?;
            commits
        };
        cancellation.check_cancelled()?;
        // Oversized walks are not retained, so move their rows into the page.
        // On a cache hit clone only from the cursor onwards.
        let page = match Arc::try_unwrap(commits) {
            Ok(owned) => paginate_commits(owned.into_iter().map(check), limit, Some(cursor)),
            Err(shared) => {
                let start = shared
                    .iter()
                    .position(|commit| commit.id == cursor.last_seen)
                    .unwrap_or(shared.len());
                paginate_commits(
                    shared[start..].iter().cloned().map(check),
                    limit,
                    Some(cursor),
                )
            }
        }?;
        cancellation.check_cancelled()?;
        Ok(Arc::new(page))
    }

    pub(in super::super) fn stash_untracked_file_source(
        &self,
        id: &CommitId,
        path: &Path,
    ) -> Result<Option<CommitId>> {
        let repo = self.repo();
        let Ok(commit) = find_commit_by_id(&repo, id) else {
            return Ok(None);
        };
        let Some((parent, tree)) = stash_untracked_source(&repo, &commit)? else {
            return Ok(None);
        };
        let entry = tree.lookup_entry_by_path(path).map_err(|e| {
            Error::new(ErrorKind::Backend(format!("gix stash untracked path: {e}")))
        })?;
        Ok(entry
            .filter(|entry| !entry.mode().is_tree())
            .map(|_| CommitId(oid_to_arc_str(&parent))))
    }

    pub(in super::super) fn commit_details_impl(&self, id: &CommitId) -> Result<CommitDetails> {
        let repo = self.repo();
        let spec = id.as_ref();
        let commit = find_commit_by_id(&repo, id)?;

        let message = bytes_to_text_preserving_utf8(commit.message_raw_sloppy().as_ref())
            .trim_end()
            .to_string();
        let (author_name, author_email, authored_at_unix) = match commit.author() {
            Ok(signature) => (
                bytes_to_text_preserving_utf8(signature.name.as_ref()),
                bytes_to_text_preserving_utf8(signature.email.as_ref()),
                signature.time().ok().map(|time| time.seconds).unwrap_or(0),
            ),
            Err(_) => (String::new(), String::new(), 0),
        };
        let commit_time = commit
            .time()
            .map_err(|e| Error::new(ErrorKind::Backend(format!("gix commit time {spec}: {e}"))))?;
        let committed_at = commit_time.format_or_unix(gix::date::time::format::ISO8601_STRICT);
        let committed_at_unix = commit_time.seconds;
        let parent_oids = commit
            .parent_ids()
            .map(|parent| parent.detach())
            .collect::<Vec<_>>();
        let parent_ids = parent_oids
            .iter()
            .map(|parent| CommitId(oid_to_arc_str(parent)))
            .collect::<Vec<_>>();
        let files = commit_file_changes(self, &repo, &commit, &parent_oids)?;

        Ok(CommitDetails {
            // The commit's own id: `id` may be an abbreviation or a ref name.
            id: CommitId(oid_to_arc_str(&commit.id)),
            message,
            author_name,
            author_email,
            authored_at_unix,
            committed_at,
            committed_at_unix,
            parent_ids,
            files,
        })
    }

    /// Resolve a reference (abbreviated sha, branch, tag, `HEAD~3`, …) to its
    /// commit, without the parent diff `commit_details_impl` computes.
    ///
    /// `find_commit_by_id` sends anything that is not a full oid through
    /// `refs::resolve`, so an ambiguous prefix errors here rather than
    /// silently picking one candidate.
    pub(in super::super) fn resolve_commit_impl(&self, reference: &CommitId) -> Result<Commit> {
        let repo = self.repo();
        let spec = reference.as_ref();
        let commit = find_commit_by_id(&repo, reference)?;
        let id = commit.id;
        let parent_oids = commit
            .parent_ids()
            .map(|parent| parent.detach())
            .collect::<Vec<_>>();
        let mut decode_state = CommitDecodeState::default();
        // No author filter, so the decoder never returns `None`.
        commit_from_walk_parts(
            &repo.objects,
            &id,
            &parent_oids,
            None,
            &mut decode_state,
            None,
        )?
        .ok_or_else(|| Error::new(ErrorKind::Backend(format!("gix resolve commit {spec}"))))
    }

    pub(in super::super) fn commit_messages_impl(&self, ids: &[CommitId]) -> Result<Vec<String>> {
        let repo = self.repo();
        ids.iter()
            .map(|id| {
                let commit = find_commit_by_id(&repo, id)?;
                Ok(
                    bytes_to_text_preserving_utf8(commit.message_raw_sloppy().as_ref())
                        .trim_end()
                        .to_string(),
                )
            })
            .collect()
    }

    pub(in super::super) fn topologically_order_commits_impl(
        &self,
        ids: &[CommitId],
    ) -> Result<Vec<CommitId>> {
        let repo = self.repo();
        let shallow = shallow_snapshot(&repo)?;
        let mut order = ReplayOrder::new(&shallow);
        for id in ids {
            order.cancellation.check_cancelled()?;
            order.select(id.clone(), &find_commit_by_id(&repo, id)?)?;
        }
        order.finish(&repo)
    }

    pub(in super::super) fn recent_commit_messages_impl(
        &self,
        limit: usize,
    ) -> Result<Vec<RecentCommitMessage>> {
        let Some((limit, scan_limit)) = recent_commit_message_limits(limit) else {
            return Ok(Vec::new());
        };

        let page = self.log_history_mode_page_impl(HistoryMode::FirstParent, scan_limit, None)?;
        let repo = self.repo();
        let mut seen = FxHashSet::default();
        let mut messages = Vec::with_capacity(limit);

        for commit in page.commits.iter() {
            let commit_object = find_commit_by_id(&repo, &commit.id)?;
            let message =
                bytes_to_text_preserving_utf8(commit_object.message_raw_sloppy().as_ref())
                    .trim_end()
                    .to_string();
            if message.trim().is_empty() || !seen.insert(message.clone()) {
                continue;
            }

            messages.push(RecentCommitMessage {
                id: commit.id.clone(),
                summary: commit.summary.clone(),
                message,
            });
            if messages.len() >= limit {
                break;
            }
        }

        Ok(messages)
    }

    pub(in super::super) fn reflog_head_impl(&self, limit: usize) -> Result<Vec<ReflogEntry>> {
        if limit == 0 {
            return Ok(Vec::new());
        }

        let repo = self.repo();
        if gix_head_id_or_none(&repo)?.is_none() {
            return Err(reflog_unborn_head_error(&repo));
        }

        crate::refs::view(&repo)?
            .reflog("HEAD", Some(limit))?
            .into_iter()
            .enumerate()
            .map(|(index, line)| {
                Ok(ReflogEntry {
                    index,
                    new_id: CommitId(oid_to_arc_str(&line.new_oid)),
                    message: bstr_to_arc_str(line.message.as_ref()),
                    time: unix_seconds_to_system_time(line.signature.time.seconds),
                    selector: format!("HEAD@{{{index}}}").into(),
                    author: bstr_to_arc_str(line.signature.name.as_ref()),
                })
            })
            .collect()
    }
}

/// A path field of `--name-status` output. `core.quotePath=false` leaves bytes
/// outside ASCII as they are, but Git still C-quotes a name with a quote, a
/// backslash or a control character.
fn name_status_path(field: &str) -> Result<PathBuf> {
    let (bytes, _) = gix::quote::ansi_c::undo(field.as_bytes().into()).map_err(|e| {
        Error::new(ErrorKind::Backend(format!(
            "invalid git name-status path: {e}"
        )))
    })?;
    path_buf_from_git_bytes(&bytes, "git name-status path")
}

/// Resolves a `CommitId` to its commit. A full id in the repository's format is
/// looked up directly; anything else (a 40-digit id is an abbreviation in a
/// SHA-256 repository) goes through the kind-aware `refs::resolve`.
pub(in crate::repo) fn find_commit_by_id<'repo>(
    repo: &'repo gix::Repository,
    id: &CommitId,
) -> Result<gix::Commit<'repo>> {
    let spec = id.as_ref();
    let object = match object_id_from_commit_id(id, repo.object_hash()) {
        Some(oid) => repo.find_object(oid).map_err(|e| {
            Error::new(ErrorKind::Backend(format!("gix commit object {spec}: {e}")))
        })?,
        None => crate::refs::resolve_required(repo, spec)
            .map_err(|e| {
                Error::new(ErrorKind::Backend(format!("gix rev-parse {spec}: {e}"))).with_source(e)
            })?
            .object()
            .map_err(|e| {
                Error::new(ErrorKind::Backend(format!("gix commit object {spec}: {e}")))
            })?,
    };
    object
        .peel_to_commit()
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix peel commit {spec}: {e}"))))
}

/// Resolves a focus set to the union of the tips its walk is seeded from.
///
/// A target that no longer resolves contributes no tips rather than failing: a
/// focused branch can be deleted, renamed or pruned between the moment it is
/// picked and the moment the walk runs, and an empty history the user can clear
/// from the header is a better answer than a failed load.
pub(super) fn focus_tips(
    repo: &gix::Repository,
    focus: &HistoryFocusSet,
    cancellation: Option<&CancellationToken>,
) -> Result<Arc<[gix::ObjectId]>> {
    let uncancelled = CancellationToken::new();
    let cancellation_token = cancellation.unwrap_or(&uncancelled);
    let refs = crate::refs::view_cancellable(repo, cancellation_token)?;
    let mut tips = Vec::new();
    let mut seen = FxHashSet::default();
    for target in focus.iter() {
        cancellation_token.check_cancelled()?;
        append_focus_target_tips(
            repo,
            &refs,
            target,
            cancellation_token,
            &mut tips,
            &mut seen,
        )?;
    }
    tips.sort_unstable();
    Ok(Arc::from(tips))
}

/// Remote targets resolve through the remote's fetch refspecs, the way the
/// sidebar lists them: a remote that maps its branches somewhere other than
/// `refs/remotes/<remote>/` still has its focused branches found.
fn append_focus_target_tips(
    repo: &gix::Repository,
    refs: &crate::refs::RefsView<'_>,
    focus: &HistoryFocus,
    cancellation: &CancellationToken,
    tips: &mut Vec<gix::ObjectId>,
    seen: &mut FxHashSet<gix::ObjectId>,
) -> Result<()> {
    let ref_names: Vec<String> = match focus {
        HistoryFocus::LocalBranch { name } => vec![format!("refs/heads/{name}")],
        HistoryFocus::Tag { name } => vec![format!("refs/tags/{name}")],
        // A remote that is no longer configured has no refspecs to map
        // through, so its branch contributes no tips, like a deleted one.
        HistoryFocus::RemoteBranch { remote, branch } => {
            crate::repo::remotes::tracking_refs_for_remote_branch(
                repo,
                &gitcomet_core::domain::Upstream {
                    remote: remote.to_string(),
                    branch: branch.to_string(),
                },
            )
            .unwrap_or_default()
        }
        HistoryFocus::Remote { name } => {
            crate::repo::remotes::tracking_refs_of_remote(repo, refs, name, cancellation)?
                .into_iter()
                .map(|name| name.as_bstr().to_str_lossy().into_owned())
                .collect()
        }
    };
    for ref_name in ref_names {
        cancellation.check_cancelled()?;
        if let Some(reference) = refs.find(ref_name.as_bytes())?
            && let Some(id) = reference_commit_id(reference)?
            && seen.insert(id)
        {
            tips.push(id);
        }
    }
    Ok(())
}
