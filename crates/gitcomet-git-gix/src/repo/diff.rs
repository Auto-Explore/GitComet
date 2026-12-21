use super::{
    DiskFileStamp, GixRepo, TEMP_FILE_MEMO_LIMIT, VerifiedPreviewBlob, WorktreeSourceMemoEntry,
    conflict_stages::{
        ConflictStageData, gix_index_conflict_stage_data, gix_index_stage_object_id_optional,
    },
};
use crate::util::{push_display_diff_flags, push_literal_paths, run_git_parsed_stdout_cancellable};
use gitcomet_core::conflict_session::{
    ConflictPayload, ConflictResolverStrategy, ConflictSession, canonicalize_stage_parts,
};
use gitcomet_core::domain::{
    Diff, DiffArea, DiffPreviewTextFile, DiffPreviewTextSide, DiffSectionFormats, DiffTarget,
    FileDiffImage, FileDiffText, FileDiffTextSource,
};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::path_utils::strip_windows_verbatim_prefix;
use gitcomet_core::services::{CancellationToken, ConflictFileStages, Result};
use gitcomet_core::text_format::{TextConversion, TextEncoding};
use rustc_hash::FxHasher;
use std::borrow::Cow;
use std::hash::{Hash, Hasher};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

mod external;
pub(super) mod text_conversion;
mod unstaged;

#[cfg(not(test))]
const MAX_IMAGE_DIFF_SIDE_BYTES: u64 = 64 * 1024 * 1024;
#[cfg(test)]
const MAX_IMAGE_DIFF_SIDE_BYTES: u64 = 1024;

const IN_PROCESS_BLOB_READ_MAX_BYTES: u64 = super::large_files::LARGE_FILE_TEXT_DIFF_MAX_BYTES;

/// Keep the size check, cache identity and read on the same resolved object.
struct PreviewBlob {
    repo: gix::Repository,
    id: gix::ObjectId,
    header: gix::odb::find::Header,
}

impl GixRepo {
    #[cfg(test)]
    pub(super) fn diff_file_text_impl(&self, target: &DiffTarget) -> Result<Option<FileDiffText>> {
        self.diff_file_text_impl_cancellable(
            target,
            self.diff_source_path(target).as_deref(),
            [None, None],
            &CancellationToken::new(),
        )
    }

    #[cfg(test)]
    pub(super) fn cached_preview_blob_file_path(
        &self,
        blob_id: gix::ObjectId,
        path: &Path,
    ) -> Result<Option<PathBuf>> {
        Ok(self
            .file_diff_source_from_blob_id(blob_id, path, None, &CancellationToken::new())?
            .map(|source| source.path))
    }
    #[cfg(test)]
    pub(super) fn cached_git_normalized_worktree_file_source(
        &self,
        repo: &gix::Repository,
        path: &Path,
    ) -> Result<Option<FileDiffTextSource>> {
        self.cached_git_normalized_worktree_file_source_cancellable(
            repo,
            path,
            &CancellationToken::new(),
        )
    }

    pub(super) fn diff_source_path<'a>(&self, target: &'a DiffTarget) -> Option<Cow<'a, Path>> {
        let DiffTarget::WorkingTree {
            path,
            area: DiffArea::Staged,
            ..
        } = target
        else {
            return target.old_file_path().map(Cow::Borrowed);
        };
        let path = to_repo_path(path, &self.spec.workdir).ok()?;
        self.staged_rename_source(&path).map(Cow::Owned)
    }

    fn build_unified_diff_command(&self, target: &DiffTarget) -> Command {
        self.build_unified_diff_command_with_policy(
            target,
            self.diff_source_path(target).as_deref(),
            false,
        )
    }

    /// The unified diff command for `target`, and the index it reads when that
    /// is not the repository's own. Against the working tree an untracked file
    /// (the new copy of a file moved without `git mv`) is invisible to
    /// `git diff`, so it goes into a copy of the index as intent-to-add. The
    /// copy must outlive the command.
    fn unified_diff_command(&self, target: &DiffTarget) -> (Command, Option<tempfile::TempPath>) {
        let mut command = self.build_unified_diff_command(target);
        let index = match target {
            DiffTarget::CommitRange {
                to_commit_id: None,
                path: Some(path),
                ..
            } if self.is_untracked_worktree_file(path) => super::comparison::intent_to_add_index(
                &self.spec.workdir,
                &self.repo().index_path(),
                std::slice::from_ref(path),
            ),
            _ => None,
        };
        if let Some(index) = &index {
            command.env("GIT_INDEX_FILE", index);
        }
        (command, index)
    }

    /// Whether `path` is a file in the working tree that the index does not
    /// hold.
    fn is_untracked_worktree_file(&self, path: &Path) -> bool {
        if !std::fs::symlink_metadata(crate::util::worktree_file_path(&self.spec.workdir, path))
            .is_ok_and(|metadata| !metadata.is_dir())
        {
            return false;
        }
        let Ok(key) = gix::path::into_bstr(path) else {
            return false;
        };
        let key = if self.wsl_location().is_some() {
            key
        } else {
            gix::path::to_unix_separators_on_windows(key)
        };
        self.repo()
            .index_or_empty()
            .is_ok_and(|index| index.entry_by_path(key.as_ref()).is_none())
    }

    pub(super) fn build_unified_diff_command_with_policy(
        &self,
        target: &DiffTarget,
        source: Option<&Path>,
        exact: bool,
    ) -> Command {
        let mut cmd = self.git_workdir_cmd();
        // Without it a blank context line prints as an empty one, which neither
        // the row parser nor the exact patch check reads as context.
        cmd.arg("-c").arg("diff.suppressBlankEmpty=false");
        // Pin the header format: the UI resolves a file's path out of the
        // `diff --git` / `---` / `+++` lines, and these settings are the ones a
        // user's git config could otherwise use to reshape them.
        cmd.arg("-c")
            // Keeps non-ASCII names as literal UTF-8 instead of octal escapes.
            .arg("core.quotepath=false")
            .arg("-c")
            .arg("diff.mnemonicPrefix=false")
            .arg("-c")
            .arg("diff.noprefix=false")
            .arg("-c")
            .arg("diff.srcPrefix=a/")
            .arg("-c")
            .arg("diff.dstPrefix=b/");
        cmd.arg("--no-pager");
        push_display_diff_flags(&mut cmd);
        let subcommand = match target {
            DiffTarget::Commit { .. } => "show",
            DiffTarget::WorkingTree { .. } | DiffTarget::CommitRange { .. } => "diff",
        };
        // `--no-color`, as `-c color.ui=false` loses to a user's
        // `color.diff=always`.
        cmd.arg(subcommand).args([
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--submodule=short",
        ]);

        match target {
            DiffTarget::WorkingTree { path, area, .. } => {
                if exact {
                    cmd.arg("--unified=3");
                    if source.is_none() {
                        cmd.arg("--no-renames");
                    }
                }
                if matches!(area, DiffArea::Unstaged) && !exact {
                    // Match the staged view on Windows by suppressing CR-at-EOL-only
                    // worktree noise before content is normalized into the index.
                    cmd.arg("--ignore-cr-at-eol");
                }
                if matches!(area, DiffArea::Staged) {
                    cmd.arg("--cached");
                    if let Some(source) = source {
                        cmd.arg("--find-renames");
                        push_literal_paths(&mut cmd, [source, path.as_path()]);
                        return cmd;
                    }
                }
                push_literal_paths(&mut cmd, [path]);
            }
            DiffTarget::Commit {
                commit_id,
                path,
                old_path,
                ..
            } => {
                cmd.arg("-m")
                    .arg("--first-parent")
                    .arg("--pretty=format:")
                    // `log.showSignature=true` would print the signature check
                    // ahead of the patch, where it parses as diff rows.
                    .arg("--no-show-signature")
                    .arg(commit_id.as_ref());
                Self::pathspec_with_source(&mut cmd, Some(path), old_path.as_deref());
            }
            DiffTarget::CommitRange {
                from_commit_id,
                to_commit_id,
                path,
                old_path,
                ..
            } => {
                if to_commit_id.is_some() && path.is_none() {
                    cmd.arg("--ignore-submodules=none");
                }
                cmd.arg(from_commit_id.as_ref());
                // `None` tip: `git diff <from>` compares against the working tree.
                if let Some(to_commit_id) = to_commit_id {
                    cmd.arg(to_commit_id.as_ref());
                }
                Self::pathspec_with_source(&mut cmd, path.as_deref(), old_path.as_deref());
            }
        }

        cmd
    }

    /// The file text view diffs `path` against `old_path`, so the patch must
    /// pair them too. `--find-renames` pairs renames only and `-C` only
    /// copies from a source modified alongside; with a two-path pathspec the
    /// harder copy search inspects nothing else.
    fn pathspec_with_source(cmd: &mut Command, path: Option<&Path>, old_path: Option<&Path>) {
        let Some(path) = path else {
            return;
        };
        if old_path.is_some() {
            cmd.arg("--find-copies-harder");
        }
        push_literal_paths(cmd, old_path.into_iter().chain([path]));
    }

    pub(super) fn diff_unified_impl(&self, target: &DiffTarget) -> Result<String> {
        let (bytes, _) = self.read_unified_patch(target, &CancellationToken::new())?;
        String::from_utf8(bytes).map_err(|err| {
            Error::new(ErrorKind::Backend(format!(
                "unified diff is not valid UTF-8: {err}"
            )))
            .with_source(err)
            .with_context("read unified Git diff output", None)
        })
    }

    fn read_unified_patch(
        &self,
        target: &DiffTarget,
        cancellation: &CancellationToken,
    ) -> Result<(Vec<u8>, Option<String>)> {
        let (command, _index) = self.unified_diff_command(target);
        let (mut bytes, notice) =
            run_git_parsed_stdout_cancellable(command, "git diff", true, cancellation, |stdout| {
                Diff::read_unified_bytes(stdout).map_err(|err| {
                    Error::new(ErrorKind::Backend(format!(
                        "failed to read unified git diff output: {err}"
                    )))
                    .with_source(err)
                    .with_context("read unified Git diff output", None)
                })
            })?;
        cancellation.check_cancelled()?;
        if let Some(section) = self.rewrite_section(target, &bytes) {
            bytes = section.to_vec();
        }
        Ok((bytes, notice))
    }

    pub(super) fn rewrite_section<'a>(
        &self,
        target: &DiffTarget,
        bytes: &'a [u8],
    ) -> Option<&'a [u8]> {
        use gix::bstr::ByteSlice;
        if target.old_file_path().is_none()
            && !matches!(
                target,
                DiffTarget::WorkingTree {
                    area: DiffArea::Staged,
                    ..
                }
            )
        {
            return None;
        }
        let mut ends = bytes
            .find_iter(b"\ndiff --git ")
            .map(|ix| ix + 1)
            .peekable();
        ends.peek()?;
        let path = to_repo_path(target.file_path()?, &self.spec.workdir).ok()?;
        let mut start = 0;
        for end in ends.chain([bytes.len()]) {
            let section = &bytes[start..end];
            let destination = section
                .lines()
                .take_while(|line| !line.starts_with(b"@@"))
                .find_map(|line| {
                    line.strip_prefix(b"rename to ")
                        .or_else(|| line.strip_prefix(b"copy to "))
                });
            if let Some(raw) = destination
                && let Ok((name, _)) = gix::quote::ansi_c::undo(raw.into())
                && let Ok(file) =
                    crate::util::path_buf_from_git_bytes(name.as_ref(), "diff destination")
                && file == path
            {
                return Some(section);
            }
            start = end;
        }
        None
    }

    /// File text with both sides decoded to UTF-8 (see `text_decode`).
    pub(super) fn diff_file_text_decoded_impl(
        &self,
        target: &DiffTarget,
        encoding: Option<TextEncoding>,
        cancellation: &CancellationToken,
    ) -> Result<Option<FileDiffText>> {
        cancellation.check_cancelled()?;
        let Some(path) = target.file_path() else {
            return Ok(None);
        };
        // Unreadable attributes read as none, like an attribute Git rejects.
        let attributes = self.text_attributes_impl(path).unwrap_or_default();
        let source = self.diff_source_path(target);
        let old_attributes = source
            .as_deref()
            .filter(|old| *old != path)
            .map(|old| self.text_attributes_impl(old).unwrap_or_default());
        let sides = [old_attributes.as_ref().unwrap_or(&attributes), &attributes];
        let Some(text) = self.diff_file_text_impl_cancellable(
            target,
            source.as_deref(),
            sides.map(|side| side.textconv.as_ref()),
            cancellation,
        )?
        else {
            return Ok(None);
        };
        self.decode_file_diff_text(text, sides, encoding, cancellation)
            .map(Some)
    }

    pub(super) fn prefetch_file_text_impl(
        &self,
        target: &DiffTarget,
        max_blob_bytes: u64,
        cancellation: &CancellationToken,
    ) -> Result<Option<FileDiffText>> {
        cancellation.check_cancelled()?;
        let repo = self.large_file_read_repo();
        let Some((path, base, tip)) = commit_path_diff_revisions(target, &repo)? else {
            return Ok(None);
        };
        let old_path = target.old_file_path().unwrap_or(&path);
        let lookup = |revision: &str, path: &Path| match gix_revision_path_blob_object_id_optional(
            &repo, revision, path,
        )? {
            Some(id) => self.preview_blob(id, cancellation),
            None => Ok(None),
        };
        let old = match base {
            Some(base) => lookup(&base, old_path)?,
            None => None,
        };
        let new = lookup(&tip, &path)?;
        if old
            .iter()
            .chain(&new)
            .any(|blob| blob.header.size() > max_blob_bytes)
        {
            return Ok(None);
        }
        let attributes = self.text_attributes_impl(&path).unwrap_or_default();
        let old_attributes =
            (old_path != path).then(|| self.text_attributes_impl(old_path).unwrap_or_default());
        let sides = [old_attributes.as_ref().unwrap_or(&attributes), &attributes];
        let old = self.file_diff_source_from_blob(
            old,
            old_path,
            sides[0].textconv.as_ref(),
            cancellation,
        )?;
        let new =
            self.file_diff_source_from_blob(new, &path, sides[1].textconv.as_ref(), cancellation)?;
        // Prefetch converts only to learn whether a side changes. A converted
        // side is dropped, so no converted text outlives a commit nobody opened.
        if old.iter().chain(&new).any(|source| {
            source.is_converted()
                || super::large_files::read_pointer_candidate(&source.path).is_some()
        }) {
            return Ok(None);
        }
        self.decode_file_diff_text(
            FileDiffText::new_sources(path, old, new),
            sides,
            None,
            cancellation,
        )
        .map(Some)
    }

    /// The patch for `target`, decoded like the file view decodes the file.
    pub(super) fn diff_parsed_with_encoding_impl(
        &self,
        target: &DiffTarget,
        encoding: Option<TextEncoding>,
        cancellation: &CancellationToken,
    ) -> Result<Diff> {
        cancellation.check_cancelled()?;
        let attributes = target
            .file_path()
            .map(|path| self.text_attributes_impl(path).unwrap_or_default());
        // An `encoding` attribute applies even to bytes that are valid UTF-8.
        let attribute_encoding = attributes.as_ref().is_some_and(|attributes| {
            attributes
                .encoding
                .as_ref()
                .is_some_and(|attr| attr.encoding.is_some())
        });
        let default_reading = encoding.is_none() && !attribute_encoding;
        if default_reading
            && let Some(diff) = self.synthetic_simple_commit_path_diff(target, cancellation)?
        {
            cancellation.check_cancelled()?;
            return Ok(diff);
        }

        let (bytes, notice) = self.read_unified_patch(target, cancellation)?;
        // Plain UTF-8 output keeps the zero-copy parse; only other bytes, or an
        // explicit encoding, pay for decoding.
        let bytes = if default_reading {
            match String::from_utf8(bytes) {
                Ok(text) => Ok(text),
                Err(err) => Err(err.into_bytes()),
            }
        } else {
            Err(bytes)
        };
        let mut diff = match bytes {
            Ok(text) => Diff::from_unified_owned(target.clone(), text),
            Err(bytes) if let Some(attributes) = &attributes => {
                Diff::from_unified_bytes(target.clone(), bytes, |section| {
                    DiffSectionFormats::resolve(section, attributes, encoding)
                })
            }
            Err(bytes) => {
                Diff::from_unified_bytes(target.clone(), bytes, DiffSectionFormats::sniff)
            }
        };
        if let Some(notice) = notice {
            diff.lines.push(gitcomet_core::domain::DiffLine {
                kind: gitcomet_core::domain::DiffLineKind::Header,
                text: notice.into(),
            });
        }
        cancellation.check_cancelled()?;
        Ok(diff)
    }

    /// Attach Git LFS / git-annex descriptions to a text diff, swapping each
    /// side to its real content when that is here.
    fn with_large_file_sides(
        &self,
        repo: &gix::Repository,
        path: &Path,
        repo_path: &Path,
        mut old: Option<FileDiffTextSource>,
        mut new: Option<FileDiffTextSource>,
        new_is_worktree: bool,
    ) -> FileDiffText {
        let describe = |source: &mut Option<FileDiffTextSource>, worktree: bool| {
            if source.as_ref()?.is_converted() {
                return None;
            }
            let (side, replacement) =
                self.large_file_side(repo, source.as_ref()?, repo_path, worktree)?;
            if let Some(replacement) = replacement {
                *source = Some(replacement);
            }
            Some(side)
        };
        let old_large = describe(&mut old, false);
        let new_large = describe(&mut new, new_is_worktree);
        FileDiffText::new_sources(path.to_path_buf(), old, new)
            .with_large_sides(old_large, new_large)
    }

    fn preview_blob(
        &self,
        blob_id: gix::ObjectId,
        cancellation: &CancellationToken,
    ) -> Result<Option<PreviewBlob>> {
        cancellation.check_cancelled()?;
        let mut repo = self.large_file_read_repo();
        // On gix upgrades, recheck whether object reads follow replacement chains
        // and see ref edits made since the store opened. gix 0.91 does neither.
        let id = crate::refs::resolve_replacement(&repo, blob_id, cancellation)?;
        repo.objects.ignore_replacements = true;
        Ok(gix_blob_header_optional(&repo, id)?.map(|header| PreviewBlob { repo, id, header }))
    }

    fn file_diff_source_from_blob_id(
        &self,
        blob_id: gix::ObjectId,
        logical_path: &Path,
        conversion: Option<&TextConversion>,
        cancellation: &CancellationToken,
    ) -> Result<Option<FileDiffTextSource>> {
        let blob = self.preview_blob(blob_id, cancellation)?;
        self.file_diff_source_from_blob(blob, logical_path, conversion, cancellation)
    }

    fn file_diff_source_from_blob(
        &self,
        blob: Option<PreviewBlob>,
        logical_path: &Path,
        conversion: Option<&TextConversion>,
        cancellation: &CancellationToken,
    ) -> Result<Option<FileDiffTextSource>> {
        let Some(blob) = blob else {
            return Ok(None);
        };
        let blob_id = blob.id;
        let lease = match conversion {
            Some(conversion) => {
                let path = to_repo_path(logical_path, &self.spec.workdir)?;
                let lease = self.converted_blob_lease(blob_id, &path, conversion, cancellation)?;
                if let Some(converted) = lease.path() {
                    let identity = text_conversion::converted_blob_identity(blob_id, conversion);
                    return Ok(Some(
                        FileDiffTextSource::with_identity(converted.to_owned(), identity)
                            .with_lease(lease),
                    ));
                }
                Some(lease)
            }
            None => None,
        };
        let path =
            self.cached_preview_blob_file_path_cancellable(&blob, logical_path, cancellation)?;
        let source = FileDiffTextSource::with_identity(path, format!("blob:{blob_id}"));
        Ok(Some(match lease {
            Some(unchanged) => source.with_lease(unchanged),
            None => source,
        }))
    }

    fn file_diff_source_from_revision_path(
        &self,
        repo: &gix::Repository,
        revision: &str,
        path: &Path,
        conversion: Option<&TextConversion>,
        cancellation: &CancellationToken,
    ) -> Result<Option<FileDiffTextSource>> {
        cancellation.check_cancelled()?;
        let Some(blob_id) = gix_revision_path_blob_object_id_optional(repo, revision, path)? else {
            return Ok(None);
        };
        self.file_diff_source_from_blob_id(blob_id, path, conversion, cancellation)
    }

    fn file_diff_source_from_worktree_path_optional(
        &self,
        repo: &gix::Repository,
        path: &Path,
        cancellation: &CancellationToken,
    ) -> Result<Option<FileDiffTextSource>> {
        cancellation.check_cancelled()?;
        use super::large_files::AnnexWorktreeSide;
        match self.annex_worktree_side(repo, path) {
            Some(AnnexWorktreeSide::Indexed(id)) => {
                return self.file_diff_source_from_blob_id(id, path, None, cancellation);
            }
            Some(AnnexWorktreeSide::EditedTooLarge { id, identity }) => {
                return Ok(self
                    .file_diff_source_from_blob_id(id, path, None, cancellation)?
                    .map(|source| FileDiffTextSource::with_identity(source.path, identity)));
            }
            None => {}
        }
        self.cached_git_normalized_worktree_file_source_cancellable(repo, path, cancellation)
    }

    /// Symlinks skip the filter pipeline: git stores the link text verbatim.
    fn symlink_worktree_file_source(
        &self,
        path: &Path,
        target: &[u8],
    ) -> Result<FileDiffTextSource> {
        let mut tmp_file =
            tempfile::NamedTempFile::new_in(std::env::temp_dir()).map_err(Error::from)?;
        tmp_file.write_all(target).map_err(Error::from)?;
        tmp_file.flush().map_err(Error::from)?;
        let mut content_hasher = FxHasher::default();
        target.hash(&mut content_hasher);
        let identity = worktree_source_identity(&self.spec.workdir, path, content_hasher.finish());
        let cache_path = worktree_git_cache_path(path, &identity);
        persist_worktree_git_cache_file(tmp_file, &cache_path)?;
        Ok(FileDiffTextSource::with_identity(
            cache_path,
            format!("worktree-git:{identity}"),
        ))
    }

    /// The file handed to "open this side": the worktree file itself, or for
    /// a symlink the cached link text, which is what `git show` would print.
    /// A regular file reads through `conversion` when that changes its bytes.
    fn worktree_preview_source(
        &self,
        repo: &gix::Repository,
        path: &Path,
        conversion: Option<&TextConversion>,
        cancellation: &CancellationToken,
    ) -> Result<Option<FileDiffTextSource>> {
        match worktree_entry_optional(&self.spec.workdir, path) {
            Some(WorktreeEntry::Regular(full)) => {
                let converted = match conversion {
                    Some(conversion) => {
                        self.converted_worktree_source(path, conversion, Some(&full), cancellation)?
                    }
                    None => None,
                };
                Ok(Some(
                    converted.unwrap_or_else(|| FileDiffTextSource::new(full)),
                ))
            }
            Some(WorktreeEntry::Symlink { .. }) => self
                .cached_git_normalized_worktree_file_source_cancellable(repo, path, cancellation),
            None => Ok(None),
        }
    }

    /// The worktree side of a file diff. With a `conversion`, Git's form is
    /// kept unless textconv reads the file differently; a converted stored
    /// side already settles that it does.
    fn worktree_diff_source(
        &self,
        repo: &gix::Repository,
        path: &Path,
        conversion: Option<&TextConversion>,
        stored_converted: bool,
        cancellation: &CancellationToken,
    ) -> Result<Option<FileDiffTextSource>> {
        let regular = matches!(
            worktree_entry_optional(&self.spec.workdir, path),
            Some(WorktreeEntry::Regular(_))
        );
        let Some(conversion) = conversion.filter(|_| regular) else {
            return self.file_diff_source_from_worktree_path_optional(repo, path, cancellation);
        };
        if stored_converted {
            return self.converted_worktree_source(path, conversion, None, cancellation);
        }
        let Some(git_form) =
            self.file_diff_source_from_worktree_path_optional(repo, path, cancellation)?
        else {
            return Ok(None);
        };
        let converted =
            self.converted_worktree_source(path, conversion, Some(&git_form.path), cancellation)?;
        Ok(Some(converted.unwrap_or(git_form)))
    }

    pub(super) fn cached_git_normalized_worktree_file_source_cancellable(
        &self,
        repo: &gix::Repository,
        path: &Path,
        cancellation: &CancellationToken,
    ) -> Result<Option<FileDiffTextSource>> {
        cancellation.check_cancelled()?;
        let full = match worktree_entry_optional(&self.spec.workdir, path) {
            Some(WorktreeEntry::Regular(full)) => full,
            Some(WorktreeEntry::Symlink { target }) => {
                return self.symlink_worktree_file_source(path, &target).map(Some);
            }
            None => return Ok(None),
        };

        // Memo: the whole filter + copy + hash + compare pass below only ever
        // rediscovers the same cache file when nothing changed, and a diff
        // row re-opens on every status refresh. A file modified within the
        // last two seconds is never memoized (git's racy-file rule): a write
        // inside mtime granularity would otherwise be missed.
        // Recording requires the same identity again after the complete read.
        let file_stamp = DiskFileStamp::read_for_verification_memo(&full);
        let attributes_fingerprint = file_stamp
            .and_then(|_| worktree_attributes_fingerprint(&self.attribute_index, repo, path));
        if let (Some(file_stamp), Some(attributes_fingerprint)) =
            (file_stamp, attributes_fingerprint)
            && let Some(hit) = self
                .worktree_source_memo
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(path)
                .filter(|entry| {
                    entry.file == file_stamp
                        && entry.attributes_fingerprint == attributes_fingerprint
                        && DiskFileStamp::read(&entry.cache_path) == Some(entry.cache_file)
                })
                .cloned()
        {
            return Ok(Some(FileDiffTextSource::with_identity(
                hit.cache_path,
                hit.identity,
            )));
        }

        // Only a miss runs filters; the fingerprint above never hashes annex's.
        let mut read_repo = repo.clone();
        super::large_files::strip_annex_filter(&mut read_repo);
        let repo = &read_repo;

        // Record the identity before verification and check it again afterwards.
        let file_stamp =
            attributes_fingerprint.and_then(|_| DiskFileStamp::read_for_verification_memo(&full));
        #[cfg(test)]
        WORKTREE_FILTER_RUNS.with(|runs| runs.set(runs.get() + 1));
        let index = repo.index_or_empty().map_err(|error| {
            Error::new(ErrorKind::Backend(format!("read filter index: {error}")))
        })?;
        let mut stack = self.attribute_index.stack(repo, &index)?;
        let attributes = super::text_attributes::resolve_text_attributes_on(repo, &mut stack, path);
        let pipeline = gix::filter::Pipeline::new(repo, stack.detach()).map_err(|e| {
            Error::new(ErrorKind::Backend(format!(
                "gix worktree filter pipeline: {e}"
            )))
        })?;
        let mut pipeline = super::read_filters::ReadFilters::new(pipeline);
        let converted;
        let normalized = if super::text_attributes::decodes_working_tree_encoding(&attributes) {
            converted = worktree_encoding_to_git(repo, &index, path, &full, &attributes)?;
            gix::filter::plumbing::pipeline::convert::ToGitOutcome::Buffer(&converted)
        } else {
            worktree_file_to_git(&mut pipeline, path, &full, &index)?
        };

        let mut tmp_file =
            tempfile::NamedTempFile::new_in(std::env::temp_dir()).map_err(Error::from)?;
        let mut content_hasher = FxHasher::default();
        match normalized {
            gix::filter::plumbing::pipeline::convert::ToGitOutcome::Unchanged(mut file) => {
                copy_and_hash(&mut file, &mut tmp_file, &mut content_hasher, cancellation)?;
            }
            gix::filter::plumbing::pipeline::convert::ToGitOutcome::Process(mut file) => {
                copy_and_hash(&mut file, &mut tmp_file, &mut content_hasher, cancellation)?;
            }
            gix::filter::plumbing::pipeline::convert::ToGitOutcome::Buffer(bytes) => {
                bytes.hash(&mut content_hasher);
                write_buffer_cancellable(&mut tmp_file, bytes, cancellation)?;
            }
        }
        cancellation.check_cancelled()?;
        tmp_file.flush().map_err(Error::from)?;

        let identity = worktree_source_identity(&self.spec.workdir, path, content_hasher.finish());
        let cache_path = worktree_git_cache_path(path, &identity);
        // Capture the identity before comparing an existing output's contents.
        let cache_file_stamp =
            file_stamp.and_then(|_| DiskFileStamp::read_for_verification_memo(&cache_path));
        let created = persist_worktree_git_cache_file(tmp_file, &cache_path)?;
        // A file this call created is private to it (0600, content-addressed,
        // never rewritten), so fresh timestamps cannot hide a later write.
        #[cfg(unix)]
        let cache_file_stamp = cache_file_stamp.or_else(|| {
            (file_stamp.is_some() && created)
                .then(|| DiskFileStamp::read(&cache_path))
                .flatten()
        });
        #[cfg(not(unix))]
        let _ = created;
        let identity: Arc<str> = Arc::from(format!("worktree-git:{identity}"));

        if let (Some(file_stamp), Some(attributes_fingerprint), Some(cache_file)) = (
            file_stamp.filter(|stamp| DiskFileStamp::read(&full) == Some(*stamp)),
            attributes_fingerprint,
            cache_file_stamp.filter(|stamp| DiskFileStamp::read(&cache_path) == Some(*stamp)),
        ) {
            let mut memo = self
                .worktree_source_memo
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if memo.len() >= TEMP_FILE_MEMO_LIMIT {
                memo.clear();
            }
            memo.insert(
                path.to_path_buf(),
                WorktreeSourceMemoEntry {
                    file: file_stamp,
                    attributes_fingerprint,
                    cache_file,
                    cache_path: cache_path.clone(),
                    identity: Arc::clone(&identity),
                },
            );
        }
        Ok(Some(FileDiffTextSource::with_identity(
            cache_path, identity,
        )))
    }

    pub(super) fn diff_file_text_impl_cancellable(
        &self,
        target: &DiffTarget,
        old_path: Option<&Path>,
        [old_conversion, new_conversion]: [Option<&TextConversion>; 2],
        cancellation: &CancellationToken,
    ) -> Result<Option<FileDiffText>> {
        cancellation.check_cancelled()?;
        // Worktree normalization consults config as well as attributes.
        let repo = self.repo_with_current_config()?;
        let worktree_source = |path: &Path, old: &Option<FileDiffTextSource>| {
            let stored_converted = old.as_ref().is_some_and(FileDiffTextSource::is_converted);
            self.worktree_diff_source(&repo, path, new_conversion, stored_converted, cancellation)
        };
        match target {
            DiffTarget::WorkingTree { path, area, .. } => {
                if crate::util::worktree_file_path(&self.spec.workdir, path).is_dir() {
                    return Ok(None);
                }

                let repo_path = to_repo_path(path, &self.spec.workdir)?;
                let blob = |id, conversion| {
                    self.file_diff_source_from_blob_id(id, &repo_path, conversion, cancellation)
                };
                let stage = |number, conversion| match gix_index_stage_object_id_optional(
                    &repo, &repo_path, number,
                )? {
                    Some(id) => blob(id, conversion),
                    None => Ok(None),
                };
                let (old, new) = match area {
                    DiffArea::Unstaged => {
                        let old = match gix_index_unconflicted_blob_id_optional(&repo, &repo_path)?
                        {
                            IndexUnconflictedBlobId::Present(id) => blob(id, old_conversion)?,
                            IndexUnconflictedBlobId::Missing => None,
                            IndexUnconflictedBlobId::Unmerged => {
                                let ours = stage(2, old_conversion)?;
                                let theirs = stage(3, new_conversion)?;
                                return Ok(Some(self.with_large_file_sides(
                                    &repo, path, &repo_path, ours, theirs, false,
                                )));
                            }
                        };
                        let new = worktree_source(&repo_path, &old)?;
                        (old, new)
                    }
                    DiffArea::Staged => {
                        let old = self.file_diff_source_from_revision_path(
                            &repo,
                            "HEAD",
                            old_path.unwrap_or(&repo_path),
                            old_conversion,
                            cancellation,
                        )?;
                        let new = match gix_index_unconflicted_blob_id_optional(&repo, &repo_path)?
                        {
                            IndexUnconflictedBlobId::Present(id) => blob(id, new_conversion)?,
                            IndexUnconflictedBlobId::Missing => None,
                            IndexUnconflictedBlobId::Unmerged => match stage(2, new_conversion)? {
                                Some(ours) => Some(ours),
                                None => stage(3, new_conversion)?,
                            },
                        };
                        (old, new)
                    }
                };

                let new_is_worktree = matches!(area, DiffArea::Unstaged);
                Ok(Some(self.with_large_file_sides(
                    &repo,
                    path,
                    &repo_path,
                    old,
                    new,
                    new_is_worktree,
                )))
            }
            DiffTarget::Commit {
                commit_id, path, ..
            } => {
                let parent = gix_first_parent_optional(&repo, commit_id.as_ref())?;

                let old = match parent {
                    Some(parent) => self.file_diff_source_from_revision_path(
                        &repo,
                        &parent,
                        old_path.unwrap_or(path),
                        old_conversion,
                        cancellation,
                    )?,
                    None => None,
                };
                let new = self.file_diff_source_from_revision_path(
                    &repo,
                    commit_id.as_ref(),
                    path,
                    new_conversion,
                    cancellation,
                )?;

                Ok(Some(
                    self.with_large_file_sides(&repo, path, path, old, new, false),
                ))
            }
            DiffTarget::CommitRange {
                from_commit_id,
                to_commit_id,
                path,
                ..
            } => {
                let Some(path) = path else {
                    return Ok(None);
                };

                let old = self.file_diff_source_from_revision_path(
                    &repo,
                    from_commit_id.as_ref(),
                    old_path.unwrap_or(path),
                    old_conversion,
                    cancellation,
                )?;
                let new = match to_commit_id {
                    Some(to_commit_id) => self.file_diff_source_from_revision_path(
                        &repo,
                        to_commit_id.as_ref(),
                        path,
                        new_conversion,
                        cancellation,
                    )?,
                    // Working-tree tip: the new side is the live worktree file.
                    None => {
                        let repo_path = to_repo_path(path, &self.spec.workdir)?;
                        worktree_source(&repo_path, &old)?
                    }
                };

                Ok(Some(self.with_large_file_sides(
                    &repo,
                    path,
                    path,
                    old,
                    new,
                    to_commit_id.is_none(),
                )))
            }
        }
    }

    pub(super) fn diff_preview_text_file_impl_cancellable(
        &self,
        target: &DiffTarget,
        side: DiffPreviewTextSide,
        cancellation: &CancellationToken,
    ) -> Result<Option<DiffPreviewTextFile>> {
        cancellation.check_cancelled()?;
        let Some(logical_path) = target.file_path() else {
            return Ok(None);
        };
        let source = match side {
            DiffPreviewTextSide::Old => self.diff_source_path(target),
            DiffPreviewTextSide::New => None,
        };
        let path = to_repo_path(
            source.as_deref().unwrap_or(logical_path),
            &self.spec.workdir,
        )?;
        let repo = self.repo_with_current_config()?;
        let attrs = self.resolve_text_attributes(&repo, &path);
        let conversion = attrs.textconv.as_ref();
        let revision = |rev: &str| {
            self.file_diff_source_from_revision_path(&repo, rev, &path, conversion, cancellation)
        };
        let (source, worktree) = match (target, side) {
            (
                DiffTarget::WorkingTree {
                    area: DiffArea::Unstaged,
                    ..
                }
                | DiffTarget::CommitRange {
                    to_commit_id: None, ..
                },
                DiffPreviewTextSide::New,
            ) => {
                if self
                    .spec
                    .workdir
                    .join(&path)
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_dir())
                {
                    return Ok(None);
                }
                (
                    self.worktree_preview_source(&repo, &path, conversion, cancellation)?,
                    true,
                )
            }
            (
                DiffTarget::WorkingTree {
                    area: DiffArea::Staged,
                    ..
                },
                DiffPreviewTextSide::Old,
            ) => (revision("HEAD")?, false),
            (DiffTarget::WorkingTree { .. }, _) => {
                let IndexUnconflictedBlobId::Present(id) =
                    gix_index_unconflicted_blob_id_optional(&repo, &path)?
                else {
                    return Ok(None);
                };
                (
                    self.file_diff_source_from_blob_id(id, &path, conversion, cancellation)?,
                    false,
                )
            }
            (DiffTarget::Commit { commit_id, .. }, DiffPreviewTextSide::Old) => {
                let Some(parent) = gix_first_parent_optional(&repo, commit_id.as_ref())? else {
                    return Ok(None);
                };
                (revision(&parent)?, false)
            }
            (
                DiffTarget::Commit { commit_id, .. }
                | DiffTarget::CommitRange {
                    to_commit_id: Some(commit_id),
                    ..
                },
                DiffPreviewTextSide::New,
            )
            | (
                DiffTarget::CommitRange {
                    from_commit_id: commit_id,
                    ..
                },
                DiffPreviewTextSide::Old,
            ) => (revision(commit_id.as_ref())?, false),
        };
        let Some(source) = source else {
            return Ok(None);
        };
        if !source.is_converted()
            && let Some((large, replacement)) =
                self.large_file_side(&repo, &source, &path, worktree)
        {
            return Ok(Some(
                replacement
                    .unwrap_or(source)
                    .into_preview(side, Some(large)),
            ));
        }
        Ok(Some(source.into_preview(side, None)))
    }

    fn cached_preview_blob_file_path_cancellable(
        &self,
        blob: &PreviewBlob,
        logical_path: &Path,
        cancellation: &CancellationToken,
    ) -> Result<PathBuf> {
        cancellation.check_cancelled()?;
        let cache_path = preview_blob_cache_path(&self.spec.workdir, logical_path, &blob.id);
        if self.cached_preview_blob_matches(&blob.repo, &cache_path, blob.id, cancellation) {
            return Ok(cache_path);
        }

        cancellation.check_cancelled()?;
        let tmp_file =
            if let Some(bytes) = try_read_preview_bytes(&blob.repo, blob.id, blob.header)? {
                cancellation.check_cancelled()?;
                let mut file = tempfile::NamedTempFile::new_in(std::env::temp_dir())?;
                write_buffer_cancellable(&mut file, &bytes, cancellation)?;
                file.flush()?;
                file
            } else {
                let mut command = self.git_workdir_cmd();
                command
                    .args(["--no-replace-objects", "cat-file", "blob"])
                    .arg(blob.id.to_string());
                copy_git_stdout_to_temp_file(command, "git cat-file", cancellation)?
            };
        cancellation.check_cancelled()?;
        let _ = persist_worktree_git_cache_file(tmp_file, &cache_path)?;
        // Do not memoize newly materialized files. They must be hashed again
        // outside the timestamp race window before their stamp can be trusted.
        Ok(cache_path)
    }

    pub(super) fn diff_file_image_impl_cancellable(
        &self,
        target: &DiffTarget,
        cancellation: &CancellationToken,
    ) -> Result<Option<FileDiffImage>> {
        let Some(mut image) = self.diff_file_image_git_form(target, cancellation)? else {
            return Ok(None);
        };
        // Git LFS / git-annex sides hold pointer text; show the real image
        // when it is here, so both sides decode.
        let repo = self.large_file_read_repo();
        for (side, metadata) in [
            (&mut image.old, &mut image.old_large),
            (&mut image.new, &mut image.new_large),
        ] {
            cancellation.check_cancelled()?;
            if let Some((large, bytes)) = side.as_deref().and_then(|git_form| {
                self.large_file_image_side(&repo, git_form, MAX_IMAGE_DIFF_SIDE_BYTES)
            }) {
                *side = bytes;
                *metadata = Some(large);
            }
        }
        Ok(Some(image))
    }

    fn diff_file_image_git_form(
        &self,
        target: &DiffTarget,
        cancellation: &CancellationToken,
    ) -> Result<Option<FileDiffImage>> {
        cancellation.check_cancelled()?;
        match target {
            DiffTarget::WorkingTree { path, area, .. } => {
                let full_path = if path.is_absolute() {
                    path.clone()
                } else {
                    crate::util::worktree_file_path(&self.spec.workdir, path)
                };
                if std::fs::metadata(&full_path).is_ok_and(|m| m.is_dir()) {
                    return Ok(None);
                }

                let repo = self.large_file_read_repo();
                let repo_path = to_repo_path(path, &self.spec.workdir)?;
                let (old, new) = match area {
                    DiffArea::Unstaged => {
                        let old = match gix_index_unconflicted_image_blob_bytes_optional(
                            &repo, &repo_path,
                        )? {
                            IndexUnconflictedBlob::Present(bytes) => Some(bytes),
                            IndexUnconflictedBlob::Missing => None,
                            IndexUnconflictedBlob::Unmerged => {
                                let ours = gix_index_stage_image_blob_bytes_optional(
                                    &repo, &repo_path, 2,
                                )?;
                                let theirs = gix_index_stage_image_blob_bytes_optional(
                                    &repo, &repo_path, 3,
                                )?;
                                return Ok(Some(FileDiffImage {
                                    path: path.clone(),
                                    old: ours,
                                    new: theirs,
                                    ..Default::default()
                                }));
                            }
                        };
                        let new = read_worktree_image_file_bytes_cancellable(
                            &self.spec.workdir,
                            &repo_path,
                            cancellation,
                        )?;
                        (old, new)
                    }
                    DiffArea::Staged => {
                        let source = self.diff_source_path(target);
                        let old = gix_revision_path_image_blob_bytes_optional(
                            &repo,
                            "HEAD",
                            source.as_deref().unwrap_or(&repo_path),
                        )?;
                        let new = staged_image_bytes(&repo, &repo_path)?;
                        (old, new)
                    }
                };

                Ok(Some(FileDiffImage {
                    path: path.clone(),
                    old,
                    new,
                    ..Default::default()
                }))
            }
            DiffTarget::Commit {
                commit_id,
                path,
                old_path,
                ..
            } => {
                let repo = self.large_file_read_repo();
                let parent = gix_first_parent_optional(&repo, commit_id.as_ref())?;

                let old = match parent {
                    Some(parent) => gix_revision_path_image_blob_bytes_optional(
                        &repo,
                        &parent,
                        old_path.as_ref().unwrap_or(path),
                    )?,
                    None => None,
                };
                let new =
                    gix_revision_path_image_blob_bytes_optional(&repo, commit_id.as_ref(), path)?;

                Ok(Some(FileDiffImage {
                    path: path.clone(),
                    old,
                    new,
                    ..Default::default()
                }))
            }
            DiffTarget::CommitRange {
                from_commit_id,
                to_commit_id,
                path,
                old_path,
                ..
            } => {
                let Some(path) = path else {
                    return Ok(None);
                };

                let repo = self.large_file_read_repo();
                let old = gix_revision_path_image_blob_bytes_optional(
                    &repo,
                    from_commit_id.as_ref(),
                    old_path.as_ref().unwrap_or(path),
                )?;
                let new = match to_commit_id {
                    Some(to_commit_id) => gix_revision_path_image_blob_bytes_optional(
                        &repo,
                        to_commit_id.as_ref(),
                        path,
                    )?,
                    // Working-tree tip: read the live worktree image bytes.
                    None => {
                        let repo_path = to_repo_path(path, &self.spec.workdir)?;
                        read_worktree_image_file_bytes_cancellable(
                            &self.spec.workdir,
                            &repo_path,
                            cancellation,
                        )?
                    }
                };

                Ok(Some(FileDiffImage {
                    path: path.clone(),
                    old,
                    new,
                    ..Default::default()
                }))
            }
        }
    }

    pub(super) fn conflict_file_stages_impl(
        &self,
        path: &Path,
    ) -> Result<Option<ConflictFileStages>> {
        let full_path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            crate::util::worktree_file_path(&self.spec.workdir, path)
        };
        if std::fs::symlink_metadata(&full_path).is_ok_and(|m| m.is_dir()) {
            return Ok(None);
        }

        let repo = self.large_file_read_repo();
        let repo_path = to_repo_path(path, &self.spec.workdir)?;
        Ok(Some(conflict_file_stages_from_stage_data(
            &repo_path,
            gix_index_conflict_stage_data(&repo, &repo_path)?,
        )))
    }

    /// The conflict session with every side decoded: the stages as git stores
    /// them, the working-tree file as it sits on disk.
    pub(super) fn conflict_session_with_encoding_impl(
        &self,
        path: &Path,
        encoding: Option<TextEncoding>,
    ) -> Result<Option<ConflictSession>> {
        use gitcomet_core::text_format::SideKind;

        let repo_path = to_repo_path(path, &self.spec.workdir)?;
        let repo = self.repo_with_current_config()?;
        let stage_data = gix_index_conflict_stage_data(&repo, &repo_path)?;
        let Some(conflict_kind) = stage_data.conflict_kind else {
            return Ok(None);
        };
        let attributes = self.resolve_text_attributes(&repo, &repo_path);
        let [
            (base, base_format),
            (ours, ours_format),
            (theirs, theirs_format),
        ] = super::text_decode::decode_conflict_stages(
            [
                stage_data.base_bytes,
                stage_data.ours_bytes,
                stage_data.theirs_bytes,
            ],
            &attributes,
            encoding,
        );
        let (mut current, current_format) =
            match gitcomet_core::filesystem::read_worktree_file_if_present(
                &self.spec.workdir,
                &repo_path,
            ) {
                Ok(bytes) => {
                    let (payload, format) = ConflictPayload::decode(
                        bytes.map(Arc::from),
                        None,
                        SideKind::Worktree,
                        &attributes,
                        encoding,
                    );
                    (Some(payload), format)
                }
                Err(_) => (None, None),
            };

        let is_binary = base.is_binary() || ours.is_binary() || theirs.is_binary();
        let strategy = ConflictResolverStrategy::for_conflict(conflict_kind, is_binary);
        let stage_formats = [base_format, ours_format, theirs_format];
        let automatic_text = strategy == ConflictResolverStrategy::FullTextResolver
            && encoding.is_none()
            && attributes.working_tree_encoding().is_none()
            && stage_formats
                .into_iter()
                .flatten()
                .all(|format| format.is_writable());
        let stages = [
            (&base, base_format),
            (&ours, ours_format),
            (&theirs, theirs_format),
        ];
        // ASCII is shared by these encodings; detecting an ASCII base as UTF-8
        // does not itself imply a conversion between the branches.
        let non_ascii_encodings = || {
            stages.into_iter().filter_map(|(payload, format)| {
                payload.as_bytes().filter(|bytes| !bytes.is_ascii())?;
                format.map(|format| format.format.encoding)
            })
        };
        let mixed_encodings = non_ascii_encodings()
            .any(|encoding| non_ascii_encodings().any(|other| encoding != other));
        let decode_mixed = automatic_text
            && mixed_encodings
            && stage_formats
                .into_iter()
                .flatten()
                .all(|format| format.format.encoding.is_ascii_compatible());
        let mixed_current = if decode_mixed {
            current.as_ref().and_then(|payload| {
                super::text_decode::decode_mixed_conflict(
                    payload,
                    stage_formats,
                    stages.map(|(payload, _)| payload),
                    &attributes,
                )
            })
        } else {
            None
        };
        // A mixed marker document has no single source encoding. Its decoded
        // output uses UTF-8; original bytes remain available in `current`.
        let needs_utf8 = mixed_current.is_some()
            || automatic_text
                && current_format.is_some_and(|format| {
                    format.is_writable()
                        && stages.into_iter().any(|(payload, stage_format)| {
                            stage_format.is_some_and(|stage| {
                                stage.format.encoding != format.format.encoding
                            }) && payload.as_text().is_some_and(|text| {
                                !text.is_ascii()
                                    && gitcomet_core::text_format::encode(text, format.format)
                                        .is_err()
                            })
                        })
                });
        let ambiguous_mixed = decode_mixed && mixed_current.is_none()
            && current.as_ref().and_then(ConflictPayload::as_bytes).is_some_and(|bytes| {
                gitcomet_core::conflict_session::parse_conflict_marker_ranges_bytes(bytes).iter().any(|segment| {
                    matches!(segment, gitcomet_core::conflict_session::ParsedConflictSegmentRanges::Conflict(_))
                })
            });
        if let Some(decoded) = mixed_current {
            current = Some(decoded);
        }
        let output_format = (needs_utf8 || ambiguous_mixed).then(|| {
            let mut format = gitcomet_core::text_format::SideTextFormat::utf8(
                gitcomet_core::text_format::LineEndingStats::from_bytes(
                    current
                        .as_ref()
                        .and_then(ConflictPayload::as_text)
                        .unwrap_or_default()
                        .as_bytes(),
                ),
            );
            // Unknown context cannot be safely saved as guessed text.
            format.malformed = ambiguous_mixed;
            format
        });
        let current_payload = current.clone();
        let session = if strategy == ConflictResolverStrategy::FullTextResolver {
            // Full-text sessions use one stage-derived merge plan for aligned
            // rows, conflict regions, and the marker projection while retaining
            // the independently loaded worktree payload as the output seed.
            ConflictSession::from_stage_inputs_with_current(
                repo_path,
                conflict_kind,
                base,
                ours,
                theirs,
                current,
            )
        } else {
            // Binary and file-decision resolvers still need the current
            // worktree payload (including an absent payload) for their
            // specialized completion behavior.
            match current {
                Some(
                    ConflictPayload::Text(current)
                    | ConflictPayload::EncodedText { text: current, .. },
                ) => ConflictSession::from_merged_shared_text(
                    repo_path,
                    conflict_kind,
                    base,
                    ours,
                    theirs,
                    current,
                ),
                Some(current) => ConflictSession::new_with_current(
                    repo_path,
                    conflict_kind,
                    base,
                    ours,
                    theirs,
                    current,
                ),
                None => ConflictSession::new(repo_path, conflict_kind, base, ours, theirs),
            }
        };
        let mut session = session;
        session.current = current_payload;
        session.current_format = current_format;
        session.output_format = output_format;
        Ok(Some(session))
    }

    fn synthetic_simple_commit_path_diff(
        &self,
        target: &DiffTarget,
        cancellation: &CancellationToken,
    ) -> Result<Option<Diff>> {
        // The fast path reads one path on both sides; a rename is neither a
        // pure addition nor a deletion, so Git pairs it instead.
        if target.old_file_path().is_some() {
            return Ok(None);
        }
        let repo = self.large_file_read_repo();
        let Some((path, old_revision, new_revision)) = commit_path_diff_revisions(target, &repo)?
        else {
            return Ok(None);
        };
        let old = match old_revision.as_deref() {
            Some(revision) => gix_revision_path_blob_entry_optional(&repo, revision, &path)?,
            None => None,
        };
        let new = gix_revision_path_blob_entry_optional(&repo, &new_revision, &path)?;

        let (prefix, blob) = match (old, new) {
            (None, Some(new)) => (UnifiedBlobPrefix::Add, new),
            (Some(old), None) => (UnifiedBlobPrefix::Remove, old),
            _ => return Ok(None),
        };
        // Check the cheap header before asking gix to inflate the blob.
        if !Diff::fits_unified_limits(blob.header.size(), 0) {
            return Ok(None);
        }
        // Let Git produce the patch if either the store or live refs replace
        // this blob. They can disagree after a ref edit.
        if repo
            .objects
            .store_ref()
            .replacements()
            .any(|(id, _)| id == blob.object_id)
            || crate::refs::resolve_replacement(&repo, blob.object_id, cancellation)?
                != blob.object_id
        {
            return Ok(None);
        }
        let Some(body_bytes) = try_read_preview_bytes(&repo, blob.object_id, blob.header)? else {
            return Ok(None);
        };
        // Binary blob: `git diff` answers with "Binary files ... differ". Text
        // that is not UTF-8 is left to the decoding parse too.
        if memchr::memchr(0, &body_bytes[..body_bytes.len().min(8000)]).is_some() {
            return Ok(None);
        }
        let Ok(body_text) = String::from_utf8(body_bytes) else {
            return Ok(None);
        };

        Ok(build_simple_commit_path_diff(
            target.clone(),
            &path,
            body_text.as_str(),
            prefix,
            &blob,
        ))
    }
}

fn commit_path_diff_revisions(
    target: &DiffTarget,
    repo: &gix::Repository,
) -> Result<Option<(std::path::PathBuf, Option<String>, String)>> {
    match target {
        DiffTarget::Commit {
            commit_id, path, ..
        } => Ok(Some((
            path.clone(),
            gix_first_parent_optional(repo, commit_id.as_ref())?,
            commit_id.as_ref().to_string(),
        ))),
        DiffTarget::CommitRange {
            from_commit_id,
            to_commit_id: Some(to_commit_id),
            path: Some(path),
            ..
        } => Ok(Some((
            path.clone(),
            Some(from_commit_id.as_ref().to_string()),
            to_commit_id.as_ref().to_string(),
        ))),
        // Working-tree tip has no revision string for the new side; fall back to
        // the full unified-diff parse (which reads the worktree via the CLI).
        _ => Ok(None),
    }
}

fn conflict_file_stages_from_stage_data(
    path: &Path,
    stage_data: ConflictStageData,
) -> ConflictFileStages {
    let (base_bytes, base) =
        canonicalize_stage_parts(stage_data.base_bytes.map(Arc::<[u8]>::from), None);
    let (ours_bytes, ours) =
        canonicalize_stage_parts(stage_data.ours_bytes.map(Arc::<[u8]>::from), None);
    let (theirs_bytes, theirs) =
        canonicalize_stage_parts(stage_data.theirs_bytes.map(Arc::<[u8]>::from), None);

    ConflictFileStages {
        path: path.to_path_buf(),
        base_bytes,
        ours_bytes,
        theirs_bytes,
        base,
        ours,
        theirs,
    }
}

/// `convert_to_git` for a `working-tree-encoding` file: decode to UTF-8, then
/// apply the path's line-ending and ident normalization.
pub(super) fn worktree_encoding_to_git(
    repo: &gix::Repository,
    index: &gix::index::State,
    path: &Path,
    full: &Path,
    attributes: &gitcomet_core::text_format::TextAttributes,
) -> Result<Vec<u8>> {
    use gix::filter::plumbing::eol;

    let raw = std::fs::read(full).map_err(Error::from)?;
    // No override: resolving the attribute lets a UTF-16 label yield to the
    // file's BOM, as iconv does.
    let decoded = gitcomet_core::text_format::decode_bytes(
        &raw,
        gitcomet_core::text_format::SideKind::Worktree,
        attributes,
        None,
    );
    let text = decoded.text.as_bytes();
    let policy = attributes.eol_policy;
    let digest = match (policy.normalized, policy.auto) {
        (false, _) => eol::AttributesDigest::Binary,
        (true, false) => eol::AttributesDigest::TextInput,
        (true, true) => eol::AttributesDigest::TextAutoInput,
    };
    let index_path = gix::path::into_bstr(path)
        .map_err(|_| Error::new(ErrorKind::Unsupported("path is not valid UTF-8")))?;
    let index_path = gix::path::to_unix_separators_on_windows(index_path);
    let index_blob = index
        .entry_by_path(index_path.as_ref())
        .map(|entry| entry.id);
    let mut index_object = |buf: &mut Vec<u8>| -> gix::Result<Option<()>> {
        let Some(id) = index_blob else {
            return Ok(None);
        };
        let object = repo.find_object(id)?;
        buf.clear();
        buf.extend_from_slice(&object.data);
        Ok(Some(()))
    };
    let mut out = Vec::new();
    let changed = eol::convert_to_git(
        text,
        digest,
        &mut out,
        &mut index_object,
        eol::convert_to_git::Options::default(),
    )
    .map_err(|e| {
        Error::new(ErrorKind::Backend(format!(
            "worktree-to-git line ending conversion: {e}"
        )))
    })?;
    let normalized = if changed { out.as_slice() } else { text };
    if attributes.ident {
        let mut contracted = Vec::new();
        if gix::filter::plumbing::ident::undo(normalized, &mut contracted).map_err(|e| {
            Error::new(ErrorKind::Backend(format!(
                "worktree-to-git ident conversion: {e}"
            )))
        })? {
            return Ok(contracted);
        }
    }
    Ok(if changed { out } else { text.to_vec() })
}

pub(super) fn to_repo_path(path: &Path, workdir: &Path) -> Result<PathBuf> {
    if !path.is_absolute() {
        return Ok(path.to_path_buf());
    }

    if let Ok(relative) = path.strip_prefix(workdir) {
        return Ok(relative.to_path_buf());
    }

    if let Some(normalized_path) = canonicalize_existing_path_prefix(path)
        && let Ok(relative) = normalized_path.strip_prefix(workdir)
    {
        return Ok(relative.to_path_buf());
    }

    Err(Error::new(ErrorKind::Backend(format!(
        "path '{}' is outside repository workdir '{}'",
        path.display(),
        workdir.display()
    ))))
}

fn canonicalize_existing_path_prefix(path: &Path) -> Option<PathBuf> {
    let mut missing_components = Vec::new();
    let mut current = path;

    loop {
        match current.canonicalize() {
            Ok(canonical) => {
                let mut normalized = strip_windows_verbatim_prefix(canonical);
                for component in missing_components.iter().rev() {
                    normalized.push(component);
                }
                return Some(normalized);
            }
            Err(_) => {
                missing_components.push(current.file_name()?.to_owned());
                current = current.parent()?;
            }
        }
    }
}

/// Streams a command's stdout into a temp file. Uses the same owned-child
/// cancellation and stderr draining as diff; any non-zero exit is an error,
/// since a truncated stream must never be persisted as a content-addressed cache.
fn copy_git_stdout_to_temp_file(
    command: Command,
    label: &str,
    cancellation: &CancellationToken,
) -> Result<tempfile::NamedTempFile> {
    let mut tmp_file =
        tempfile::NamedTempFile::new_in(std::env::temp_dir()).map_err(Error::from)?;
    let mut tmp_file = run_git_parsed_stdout_cancellable(
        command,
        label,
        false,
        cancellation,
        move |mut stdout| {
            std::io::copy(&mut stdout, &mut tmp_file).map_err(Error::from)?;
            Ok(tmp_file)
        },
    )?;
    cancellation.check_cancelled()?;
    tmp_file.flush().map_err(Error::from)?;
    Ok(tmp_file)
}

fn ensure_image_diff_side_size(path: &Path, bytes: u64) -> Result<()> {
    if bytes > MAX_IMAGE_DIFF_SIDE_BYTES {
        return Err(Error::new(ErrorKind::Backend(format!(
            "image diff side '{}' is {bytes} bytes, above the {MAX_IMAGE_DIFF_SIDE_BYTES} byte limit",
            path.display()
        ))));
    }
    Ok(())
}

#[cfg(test)]
fn read_worktree_image_file_bytes_optional(workdir: &Path, path: &Path) -> Result<Option<Vec<u8>>> {
    read_worktree_image_file_bytes_cancellable(workdir, path, &CancellationToken::new())
}

fn read_worktree_image_file_bytes_cancellable(
    workdir: &Path,
    path: &Path,
    cancellation: &CancellationToken,
) -> Result<Option<Vec<u8>>> {
    cancellation.check_cancelled()?;
    let full = if path.is_absolute() {
        path.to_path_buf()
    } else {
        crate::util::worktree_file_path(workdir, path)
    };
    let metadata = match std::fs::symlink_metadata(&full) {
        Ok(metadata) if metadata.is_file() => metadata,
        // A git-annex locked file: its link text is the git form, which the
        // large-file side resolves to the content. Other links are not images.
        Ok(metadata) if metadata.file_type().is_symlink() => {
            let target = std::fs::read_link(&full).map_err(Error::from)?;
            let target = gix::path::into_bstr(target)
                .map_err(|_| {
                    Error::new(ErrorKind::Unsupported("symlink target is not valid UTF-8"))
                })?
                .into_owned();
            return Ok(
                gitcomet_core::annex::key_from_symlink_target(target.as_ref())
                    .is_some()
                    .then(|| target.into()),
            );
        }
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::from(e)),
    };
    ensure_image_diff_side_size(path, metadata.len())?;

    let mut file = match std::fs::File::open(&full) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::from(e)),
    };
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    let mut chunk = [0u8; 64 * 1024];
    loop {
        cancellation.check_cancelled()?;
        let read = read_chunk_cancellable(&mut file, &mut chunk, cancellation)?;
        cancellation.check_cancelled()?;
        if read == 0 {
            return Ok(Some(bytes));
        }
        ensure_image_diff_side_size(path, (bytes.len() + read) as u64)?;
        bytes.extend_from_slice(&chunk[..read]);
    }
}

enum IndexUnconflictedBlob {
    Present(Vec<u8>),
    Missing,
    Unmerged,
}

enum IndexUnconflictedBlobId {
    Present(gix::ObjectId),
    Missing,
    Unmerged,
}

struct RevisionPathBlobEntry {
    tree_id: gix::ObjectId,
    object_id: gix::ObjectId,
    header: gix::odb::find::Header,
    mode: gix::objs::tree::EntryMode,
    short_id: String,
}

#[derive(Clone, Copy)]
enum UnifiedBlobPrefix {
    Add,
    Remove,
}

/// Return `None` to let Git stream the blob or produce the patch.
fn try_read_preview_bytes(
    repo: &gix::Repository,
    id: gix::ObjectId,
    header: gix::odb::find::Header,
) -> Result<Option<Vec<u8>>> {
    use gix::error::{Class, ResourceExhaustionKind};

    // Recheck this on gix upgrades. In 0.91, decoding a delta needs two
    // buffers sized for the largest base or result plus the instructions.
    let is_delta = header.num_deltas().is_some_and(|count| count > 0);
    if is_delta || header.size() > IN_PROCESS_BLOB_READ_MAX_BYTES {
        return Ok(None);
    }
    let alloc_limit = Class::ResourceExhaustion(ResourceExhaustionKind::AllocationLimit);
    match gix_blob_bytes_from_object_id_optional(repo, id) {
        Err(error) if error.dominant_class() == Some(alloc_limit) => Ok(None),
        result => result.map_err(blob_read_error),
    }
}

fn gix_blob_bytes_from_object_id_optional(
    repo: &gix::Repository,
    object_id: gix::ObjectId,
) -> gix::Result<Option<Vec<u8>>> {
    let Some(object) = repo.try_find_object(object_id)? else {
        return Ok(None);
    };

    Ok(match object.try_into_blob() {
        Ok(mut blob) => Some(blob.take_data()),
        Err(_) => None,
    })
}

fn blob_read_error(error: gix::Error) -> Error {
    super::object_store::gix_error("gix try_find_object", error)
}

fn gix_blob_header_optional(
    repo: &gix::Repository,
    object_id: gix::ObjectId,
) -> Result<Option<gix::odb::find::Header>> {
    let header = repo
        .try_find_header(object_id)
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix try_find_header: {e}"))))?;
    Ok(header.filter(|header| header.kind() == gix::objs::Kind::Blob))
}

fn gix_image_blob_bytes_from_object_id_optional(
    repo: &gix::Repository,
    object_id: gix::ObjectId,
    path: &Path,
) -> Result<Option<Vec<u8>>> {
    let Some(header) = gix_blob_header_optional(repo, object_id)? else {
        return Ok(None);
    };
    ensure_image_diff_side_size(path, header.size())?;
    gix_blob_bytes_from_object_id_optional(repo, object_id).map_err(blob_read_error)
}

fn gix_revision_id_optional(
    repo: &gix::Repository,
    revision: &str,
) -> Result<Option<gix::ObjectId>> {
    crate::refs::resolve(repo, revision)
}

fn gix_revision_path_entry_optional<'repo>(
    repo: &'repo gix::Repository,
    revision: &str,
    path: &Path,
) -> Result<Option<(gix::ObjectId, gix::object::tree::Entry<'repo>)>> {
    let Some(object_id) = gix_revision_id_optional(repo, revision)? else {
        return Ok(None);
    };

    let object = match repo.find_object(object_id) {
        Ok(object) => object,
        Err(_) => return Ok(None),
    };
    let tree = match object.peel_to_tree() {
        Ok(tree) => tree,
        Err(_) => return Ok(None),
    };

    // Windows Path::components would split a literal backslash in a Git
    // name and select an unrelated nested file from the old tree.
    let lookup = if cfg!(windows)
        && let Some(raw) = path.to_str().filter(|s| s.contains('\\'))
        && repo
            .workdir()
            .and_then(gitcomet_core::wsl::routing_location)
            .is_some()
    {
        tree.lookup_entry(raw.split('/').map(str::as_bytes))
    } else {
        tree.lookup_entry_by_path(path)
    };
    let Some(entry) = lookup
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix lookup_entry_by_path: {e}"))))?
    else {
        return Ok(None);
    };

    Ok(Some((tree.id, entry)))
}

fn gix_revision_path_blob_object_id_optional(
    repo: &gix::Repository,
    revision: &str,
    path: &Path,
) -> Result<Option<gix::ObjectId>> {
    Ok(gix_revision_path_entry_optional(repo, revision, path)?.map(|(_, entry)| entry.object_id()))
}

fn gix_revision_path_image_blob_bytes_optional(
    repo: &gix::Repository,
    revision: &str,
    path: &Path,
) -> Result<Option<Vec<u8>>> {
    let Some(object_id) = gix_revision_path_blob_object_id_optional(repo, revision, path)? else {
        return Ok(None);
    };
    gix_image_blob_bytes_from_object_id_optional(repo, object_id, path)
}

fn gix_revision_path_blob_entry_optional(
    repo: &gix::Repository,
    revision: &str,
    path: &Path,
) -> Result<Option<RevisionPathBlobEntry>> {
    let Some((tree_id, entry)) = gix_revision_path_entry_optional(repo, revision, path)? else {
        return Ok(None);
    };
    let object_id = entry.object_id();
    let Some(header) = gix_blob_header_optional(repo, object_id)? else {
        return Ok(None);
    };

    Ok(Some(RevisionPathBlobEntry {
        tree_id,
        object_id,
        header,
        mode: entry.mode(),
        short_id: entry.id().shorten_or_id().to_string(),
    }))
}

fn staged_image_bytes(repo: &gix::Repository, path: &Path) -> Result<Option<Vec<u8>>> {
    match gix_index_unconflicted_image_blob_bytes_optional(repo, path)? {
        IndexUnconflictedBlob::Present(bytes) => Ok(Some(bytes)),
        IndexUnconflictedBlob::Missing => Ok(None),
        IndexUnconflictedBlob::Unmerged => {
            match gix_index_stage_image_blob_bytes_optional(repo, path, 2)? {
                Some(ours) => Ok(Some(ours)),
                None => gix_index_stage_image_blob_bytes_optional(repo, path, 3),
            }
        }
    }
}

fn gix_index_unconflicted_image_blob_bytes_optional(
    repo: &gix::Repository,
    path: &Path,
) -> Result<IndexUnconflictedBlob> {
    let index = crate::refs::index_or_load_from_head_or_empty(repo)
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix index: {e}"))).with_source(e))?;

    let path_key = gix::path::os_str_into_bstr(path.as_os_str())
        .map_err(|_| Error::new(ErrorKind::Unsupported("path is not valid UTF-8")))?;

    if let Some(entry) =
        index.entry_by_path_and_stage(path_key, gix::index::entry::Stage::Unconflicted)
    {
        return Ok(
            match gix_image_blob_bytes_from_object_id_optional(repo, entry.id, path)? {
                Some(bytes) => IndexUnconflictedBlob::Present(bytes),
                None => IndexUnconflictedBlob::Missing,
            },
        );
    }

    if index.entry_range(path_key).is_some() {
        return Ok(IndexUnconflictedBlob::Unmerged);
    }

    Ok(IndexUnconflictedBlob::Missing)
}

fn gix_index_unconflicted_blob_id_optional(
    repo: &gix::Repository,
    path: &Path,
) -> Result<IndexUnconflictedBlobId> {
    let index = crate::refs::index_or_load_from_head_or_empty(repo)
        .map_err(|e| Error::new(ErrorKind::Backend(format!("gix index: {e}"))).with_source(e))?;

    let path = gix::path::os_str_into_bstr(path.as_os_str())
        .map_err(|_| Error::new(ErrorKind::Unsupported("path is not valid UTF-8")))?;

    if let Some(entry) = index.entry_by_path_and_stage(path, gix::index::entry::Stage::Unconflicted)
    {
        return Ok(IndexUnconflictedBlobId::Present(entry.id));
    }

    if index.entry_range(path).is_some() {
        return Ok(IndexUnconflictedBlobId::Unmerged);
    }

    Ok(IndexUnconflictedBlobId::Missing)
}

fn gix_index_stage_image_blob_bytes_optional(
    repo: &gix::Repository,
    path: &Path,
    stage: u8,
) -> Result<Option<Vec<u8>>> {
    let Some(object_id) = gix_index_stage_object_id_optional(repo, path, stage)? else {
        return Ok(None);
    };
    gix_image_blob_bytes_from_object_id_optional(repo, object_id, path)
}

/// A worktree path as git stores it: a regular file, or a symlink whose link
/// text is the content. Following the link would show the target's bytes,
/// which is wrong for plain symlinks and for git-annex locked files.
enum WorktreeEntry {
    Regular(std::path::PathBuf),
    Symlink { target: Vec<u8> },
}

#[cfg(all(test, windows))]
#[test]
fn only_a_single_letter_before_a_colon_reads_as_a_drive() {
    assert!(reads_as_drive_relative(Path::new("a:b.txt")));
    assert!(!reads_as_drive_relative(Path::new("foo:bar.txt")));
    assert!(!reads_as_drive_relative(Path::new("dir/a:b.txt")));
}

/// The working-tree file at `full` in its Git form, through `pipeline`.
fn worktree_file_to_git<'a>(
    pipeline: &'a mut super::read_filters::ReadFilters<'_>,
    path: &Path,
    full: &Path,
    index: &gix::index::State,
) -> Result<gix::filter::plumbing::pipeline::convert::ToGitOutcome<'a, std::fs::File>> {
    let file = std::fs::File::open(full).map_err(Error::from)?;
    match pipeline.convert_to_git(file, path, index) {
        Ok(outcome) => Ok(outcome),
        // A Linux name such as `a:b.txt` (WSL) reads on Windows as a
        // drive-relative path, which gix's attribute lookup refuses: the
        // file is shown as it is on disk.
        Err(_) if reads_as_drive_relative(path) => Ok(
            gix::filter::plumbing::pipeline::convert::ToGitOutcome::Unchanged(
                std::fs::File::open(full).map_err(Error::from)?,
            ),
        ),
        Err(e) => Err(Error::new(ErrorKind::Backend(format!(
            "gix worktree-to-git conversion: {e}"
        )))),
    }
}

/// A repository path whose first name, such as `a:b.txt`, Windows parses as
/// a drive prefix. Only a Linux checkout (WSL) can hold such a name.
fn reads_as_drive_relative(path: &Path) -> bool {
    matches!(
        path.components().next(),
        Some(std::path::Component::Prefix(_))
    )
}

fn worktree_entry_optional(workdir: &Path, path: &Path) -> Option<WorktreeEntry> {
    let full = if path.is_absolute() {
        path.to_path_buf()
    } else {
        crate::util::worktree_file_path(workdir, path)
    };
    let metadata = std::fs::symlink_metadata(&full).ok()?;
    if metadata.file_type().is_symlink() {
        let mut target = Vec::new();
        target.extend_from_slice(
            gix::path::into_bstr(std::fs::read_link(&full).ok()?)
                .ok()?
                .as_ref(),
        );
        return Some(WorktreeEntry::Symlink { target });
    }
    metadata.is_file().then_some(WorktreeEntry::Regular(full))
}

#[cfg(test)]
thread_local! {
    static WORKTREE_FILTER_RUNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(all(test, unix))]
pub(crate) fn worktree_filter_runs_for_test() -> usize {
    WORKTREE_FILTER_RUNS.with(std::cell::Cell::get)
}

fn read_chunk_cancellable(
    reader: &mut impl Read,
    buffer: &mut [u8],
    cancellation: &CancellationToken,
) -> Result<usize> {
    loop {
        cancellation.check_cancelled()?;
        match reader.read(buffer) {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            result => return result.map_err(Error::from),
        }
    }
}

fn write_buffer_cancellable(
    writer: &mut impl Write,
    bytes: &[u8],
    cancellation: &CancellationToken,
) -> Result<()> {
    for chunk in bytes.chunks(64 * 1024) {
        cancellation.check_cancelled()?;
        writer.write_all(chunk)?;
    }
    cancellation.check_cancelled()
}

fn copy_and_hash(
    reader: &mut impl Read,
    writer: &mut impl Write,
    hasher: &mut FxHasher,
    cancellation: &CancellationToken,
) -> Result<()> {
    let mut buffer = [0u8; 64 * 1024];
    loop {
        cancellation.check_cancelled()?;
        let read = read_chunk_cancellable(reader, &mut buffer, cancellation)?;
        cancellation.check_cancelled()?;
        if read == 0 {
            return Ok(());
        }
        buffer[..read].hash(hasher);
        writer.write_all(&buffer[..read]).map_err(Error::from)?;
    }
}

/// Whether `cache_path` is a regular file whose bytes hash to `blob_id` as a
/// git blob.
///
/// The cache lives in the shared temp directory under a name anyone can
/// compute, so a pre-existing file only proves that *something* wrote it.
/// Hashing is the check git itself would apply and needs no subprocess. A
/// symlink is never trusted: the bytes it reaches are not ours to vouch for
/// and can change after this check.
fn cached_preview_blob_matches(
    repo: &gix::Repository,
    cache_path: &Path,
    blob_id: gix::ObjectId,
    cancellation: &CancellationToken,
) -> bool {
    let Ok(metadata) = std::fs::symlink_metadata(cache_path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    let Ok(mut file) = std::fs::File::open(cache_path) else {
        return false;
    };
    let mut hasher = gix::hash::hasher(repo.object_hash());
    hasher.update(format!("blob {}\0", metadata.len()).as_bytes());
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        if cancellation.is_cancelled() {
            return false;
        }
        let Ok(count) = read_chunk_cancellable(&mut file, &mut buffer, cancellation) else {
            return false;
        };
        if count == 0 {
            break;
        }
        total += count as u64;
        hasher.update(&buffer[..count]);
    }
    total == metadata.len() && hasher.try_finalize().is_ok_and(|id| id == blob_id)
}

impl GixRepo {
    /// [`cached_preview_blob_matches`] with a memo of files this process already
    /// verified: reading and hashing a large blob on every preview open is the
    /// whole cost of a cache hit. Only stamps verified outside the timestamp
    /// race window are reusable, so a later edit changes the stamp and forces
    /// the full check again.
    fn cached_preview_blob_matches(
        &self,
        repo: &gix::Repository,
        cache_path: &Path,
        blob_id: gix::ObjectId,
        cancellation: &CancellationToken,
    ) -> bool {
        let stamp = DiskFileStamp::read_for_verification_memo(cache_path);
        if let Some(stamp) = stamp
            && self
                .preview_blob_verified
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(cache_path)
                .is_some_and(|verified| verified.file == stamp && verified.blob_id == blob_id)
        {
            return true;
        }
        let matches = cached_preview_blob_matches(repo, cache_path, blob_id, cancellation);
        // Require a non-racy stamp from BEFORE hashing as well as an unchanged
        // stamp afterwards. A fresh snapshot must not become trusted merely
        // because hashing took long enough to leave the race window.
        if matches && let Some(file) = DiskFileStamp::read(cache_path).filter(|s| Some(*s) == stamp)
        {
            let mut verified = self
                .preview_blob_verified
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if verified.len() >= TEMP_FILE_MEMO_LIMIT {
                verified.clear();
            }
            verified.insert(
                cache_path.to_path_buf(),
                VerifiedPreviewBlob { file, blob_id },
            );
        }
        matches
    }
}

/// The config the worktree->git conversion reads.
pub(super) const WORKTREE_CONVERSION_CONFIG: [&str; 4] = [
    "core.autocrlf",
    "core.eol",
    "core.safecrlf",
    "core.checkRoundtripEncoding",
];

/// Resolve attributes with the same source precedence as the filter pipeline.
/// This includes system/user attributes, info/attributes, and index-backed
/// .gitattributes when worktree copies are absent. Re-resolving these small
/// inputs still avoids filtering and copying the potentially large file.
/// If dependencies cannot be read, bypass the memo and let the pipeline report
/// any error through its normal path. A `filter=<driver>` attribute also
/// bypasses it: the driver is an external program whose output can change
/// without any input we can stamp changing. `filter=lfs` is the exception: its
/// clean output is the sha256 of the bytes, so the file stamp already covers it.
/// Annex is also safe here: background readers strip its filter entirely.
fn worktree_attributes_fingerprint(
    cache: &super::text_attributes::AttributeIndex,
    repo: &gix::Repository,
    path: &Path,
) -> Option<u64> {
    let index = repo.index_or_empty().ok()?;
    let mut attributes = cache.stack(repo, &index).ok()?;
    let mut outcome = gix::attrs::search::Outcome::default();
    attributes
        .at_path(path, None)
        .ok()?
        .matching_attributes(&mut outcome);
    let mut hasher = FxHasher::default();
    let config = repo.config_snapshot();
    for key in WORKTREE_CONVERSION_CONFIG {
        config.string(key).hash(&mut hasher);
    }
    for matched in outcome.iter() {
        let assignment = matched.assignment;
        if assignment.name.as_str() == "filter" {
            match assignment.state {
                gix::attrs::StateRef::Value(value)
                    if value.as_bstr() == super::large_files::ANNEX_FILTER_DRIVER => {}
                gix::attrs::StateRef::Value(value)
                    if value.as_bstr() == super::large_files::LFS_FILTER_DRIVER =>
                {
                    for key in ["clean", "process", "required"] {
                        config
                            .string_by("filter", super::large_files::LFS_FILTER_DRIVER, key)
                            .hash(&mut hasher);
                    }
                }
                gix::attrs::StateRef::Set | gix::attrs::StateRef::Value(_) => return None,
                _ => {}
            }
        }
        assignment.hash(&mut hasher);
    }
    // CRLF conversion can also consult the indexed version of the file itself.
    let index_path = gix::path::to_unix_separators_on_windows(gix::path::into_bstr(path).ok()?);
    index
        .entry_by_path(index_path.as_ref())
        .map(|entry| entry.id)
        .hash(&mut hasher);
    Some(hasher.finish())
}

/// Move `tmp_file` to the content-addressed `cache_path`, keeping an existing
/// regular file only when its bytes are identical. Shared by the worktree and
/// preview caches, both of which live in the shared temp directory.
/// Returns whether this call created the file at `cache_path`.
pub(super) fn persist_worktree_git_cache_file(
    tmp_file: tempfile::NamedTempFile,
    cache_path: &Path,
) -> Result<bool> {
    if let Some(parent) = cache_path.parent() {
        std::fs::create_dir_all(parent).map_err(Error::from)?;
    }
    match tmp_file.persist_noclobber(cache_path) {
        Ok(_) => Ok(true),
        Err(err) if err.error.kind() == std::io::ErrorKind::AlreadyExists => {
            let tmp_file = err.file;
            // A symlink is replaced even when the bytes it reaches match: its
            // target is outside our control and can change after the compare.
            let existing_is_symlink = std::fs::symlink_metadata(cache_path)
                .is_ok_and(|metadata| metadata.file_type().is_symlink());
            if !existing_is_symlink && worktree_git_cache_files_match(&tmp_file, cache_path)? {
                // The path is content-addressed. Keeping an identical winner is
                // both cheaper and semantically important: replacing it changes
                // filesystem metadata that open diff rows use as a freshness
                // guard, despite the normalized bytes being unchanged.
                return Ok(false);
            }

            // A corrupt file or the exceptionally unlikely hash collision must
            // not make the cache return bytes that do not match its identity.
            std::fs::remove_file(cache_path).map_err(Error::from)?;
            tmp_file
                .persist_noclobber(cache_path)
                .map(|_| true)
                .map_err(|err| Error::from(err.error))
        }
        Err(err) => Err(Error::from(err.error)),
    }
}

fn worktree_git_cache_files_match(
    tmp_file: &tempfile::NamedTempFile,
    cache_path: &Path,
) -> Result<bool> {
    let expected_len = tmp_file.as_file().metadata().map_err(Error::from)?.len();
    let cached_file = std::fs::File::open(cache_path).map_err(Error::from)?;
    if cached_file.metadata().map_err(Error::from)?.len() != expected_len {
        return Ok(false);
    }

    let mut expected = BufReader::new(tmp_file.reopen().map_err(Error::from)?);
    let mut cached = BufReader::new(cached_file);
    let mut expected_chunk = [0u8; 64 * 1024];
    let mut cached_chunk = [0u8; 64 * 1024];
    let mut remaining = expected_len;
    while remaining > 0 {
        let chunk_len = remaining.min(expected_chunk.len() as u64) as usize;
        expected
            .read_exact(&mut expected_chunk[..chunk_len])
            .map_err(Error::from)?;
        cached
            .read_exact(&mut cached_chunk[..chunk_len])
            .map_err(Error::from)?;
        if expected_chunk[..chunk_len] != cached_chunk[..chunk_len] {
            return Ok(false);
        }
        remaining -= chunk_len as u64;
    }
    Ok(true)
}

fn hash_worktree_source_identity(
    hasher: &mut FxHasher,
    workdir: &Path,
    logical_path: &Path,
    normalized_content_hash: u64,
) {
    workdir.hash(hasher);
    logical_path.hash(hasher);
    normalized_content_hash.hash(hasher);
}

fn worktree_source_identity(
    workdir: &Path,
    logical_path: &Path,
    normalized_content_hash: u64,
) -> String {
    let mut hasher = FxHasher::default();
    hash_worktree_source_identity(&mut hasher, workdir, logical_path, normalized_content_hash);
    format!("{:016x}", hasher.finish())
}

fn worktree_git_cache_path(logical_path: &Path, identity: &str) -> std::path::PathBuf {
    let suffix = logical_path
        .extension()
        .and_then(|ext| ext.to_str())
        .filter(|ext| !ext.is_empty())
        .map(|ext| format!(".{ext}"))
        .unwrap_or_default();
    std::env::temp_dir().join(format!("gitcomet-diff-worktree-{identity}{suffix}"))
}

fn preview_blob_cache_path(
    workdir: &Path,
    logical_path: &Path,
    blob_id: &gix::ObjectId,
) -> std::path::PathBuf {
    let mut hasher = FxHasher::default();
    workdir.hash(&mut hasher);
    logical_path.hash(&mut hasher);
    blob_id.as_bytes().hash(&mut hasher);
    let hash = hasher.finish();
    let suffix = logical_path
        .extension()
        .and_then(|ext| ext.to_str())
        .filter(|ext| !ext.is_empty())
        .map(|ext| format!(".{ext}"))
        .unwrap_or_default();
    std::env::temp_dir().join(format!("gitcomet-diff-preview-{hash:016x}{suffix}"))
}

pub(super) fn gix_first_parent_optional(
    repo: &gix::Repository,
    commit: &str,
) -> Result<Option<String>> {
    let Some(commit_id) = gix_revision_id_optional(repo, commit)? else {
        return Ok(None);
    };

    let commit = match repo.find_commit(commit_id) {
        Ok(commit) => commit,
        Err(_) => return Ok(None),
    };
    Ok(commit.parent_ids().next().map(|id| id.detach().to_string()))
}

fn build_simple_commit_path_diff(
    target: DiffTarget,
    path: &Path,
    body_text: &str,
    prefix: UnifiedBlobPrefix,
    blob: &RevisionPathBlobEntry,
) -> Option<Diff> {
    let path_text = path.to_string_lossy();
    let line_count = unified_body_line_count(body_text);
    let mut mode_buf = [0u8; 6];
    let mode_text =
        std::str::from_utf8(blob.mode.as_bytes(&mut mode_buf).as_ref()).unwrap_or("100644");
    let header_capacity = path_text.len().saturating_mul(4).saturating_add(96);
    let mut text = String::with_capacity(header_capacity);

    // A file name is commit content. One with a newline would read as more
    // header or hunk lines, so quote such a name as Git does. Names Git's
    // default quoting would only octal-escape for non-ASCII stay readable.
    let needs_quoting = path_text
        .bytes()
        .any(|byte| byte < b' ' || byte == 0x7f || byte == b'"' || byte == b'\\');
    let side = |side: &str| -> String {
        let name = format!("{side}/{path_text}");
        if needs_quoting {
            gix::quote::ansi_c::quote(name.as_bytes().into()).to_string()
        } else {
            name
        }
    };
    let (old_name, new_name) = (side("a"), side("b"));

    text.push_str("diff --git ");
    text.push_str(&old_name);
    text.push(' ');
    text.push_str(&new_name);
    text.push('\n');

    match prefix {
        UnifiedBlobPrefix::Add => {
            text.push_str("new file mode ");
            text.push_str(mode_text);
            text.push('\n');
            text.push_str("index 0000000..");
            text.push_str(blob.short_id.as_str());
            text.push('\n');
            text.push_str("--- /dev/null\n");
            text.push_str("+++ ");
            text.push_str(&new_name);
            text.push('\n');
            text.push_str("@@ -0,0 +");
            push_unified_hunk_range(&mut text, 1, line_count);
            text.push_str(" @@\n");
        }
        UnifiedBlobPrefix::Remove => {
            text.push_str("deleted file mode ");
            text.push_str(mode_text);
            text.push('\n');
            text.push_str("index ");
            text.push_str(blob.short_id.as_str());
            text.push_str("..0000000\n");
            text.push_str("--- ");
            text.push_str(&old_name);
            text.push('\n');
            text.push_str("+++ /dev/null\n");
            text.push_str("@@ -");
            push_unified_hunk_range(&mut text, 1, line_count);
            text.push_str(" +0,0 @@\n");
        }
    }

    let missing_newline = !body_text.is_empty() && !body_text.ends_with('\n');
    let body_byte_count = (body_text.len() as u64)
        .saturating_add(line_count as u64)
        .saturating_add(if missing_newline {
            1 + "\\ No newline at end of file\n".len() as u64
        } else {
            0
        });
    let unified_byte_count = (text.len() as u64).saturating_add(body_byte_count);
    let unified_line_count = text
        .as_bytes()
        .iter()
        .filter(|&&byte| byte == b'\n')
        .count()
        .saturating_add(line_count)
        .saturating_add(usize::from(missing_newline));
    // Too large to build here; `git diff` renders it truncated instead.
    if !Diff::fits_unified_limits(unified_byte_count, unified_line_count) {
        return None;
    }
    text.reserve(body_byte_count as usize);

    append_prefixed_unified_body(&mut text, prefix, body_text);
    Some(Diff::from_unified_owned(target, text))
}

fn append_prefixed_unified_body(target: &mut String, prefix: UnifiedBlobPrefix, text: &str) {
    if text.is_empty() {
        return;
    }

    let prefix_char = match prefix {
        UnifiedBlobPrefix::Add => '+',
        UnifiedBlobPrefix::Remove => '-',
    };

    let mut emitted_trailing_newline = false;
    for line in text.split_inclusive('\n') {
        target.push(prefix_char);
        target.push_str(line);
        emitted_trailing_newline = line.ends_with('\n');
    }

    if !emitted_trailing_newline {
        target.push('\n');
        target.push_str("\\ No newline at end of file\n");
    }
}

fn push_unified_hunk_range(target: &mut String, start: usize, count: usize) {
    use std::fmt::Write as _;
    // `write!` into a String cannot fail.
    let _ = match count {
        0 => write!(target, "{start},0"),
        1 => write!(target, "{start}"),
        _ => write!(target, "{start},{count}"),
    };
}

fn unified_body_line_count(text: &str) -> usize {
    if text.is_empty() {
        0
    } else {
        text.as_bytes()
            .iter()
            .filter(|&&byte| byte == b'\n')
            .count()
            + usize::from(!text.ends_with('\n'))
    }
}

#[cfg(test)]
mod tests;
