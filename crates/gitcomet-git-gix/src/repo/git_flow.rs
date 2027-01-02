use super::GixRepo;
use super::bare_lifecycle::HeldFileLock;
use gitcomet_core::domain::CommitId;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::git_flow::inputs::{
    ConfigEntry, ConfigScope, FlowStateFiles, ForeignStateFile, GitFlowInputs, SHARED_FILE_NAME,
    SharedFlowFile,
};
use gitcomet_core::git_flow::record::PendingGit;
use gitcomet_core::git_flow::settings::{ConfigEdit, FlowKey};
use gitcomet_core::services::{CancellationToken, Result};
use gix::bstr::{BStr, ByteSlice as _};
use std::path::{Path, PathBuf};

const SECTION: &str = FlowKey::SECTION;
const OWN_OPERATION_FILE: &str = "flow-operation.json";
const NEXT_MERGE_STATE: &str = "gitflow/state/merge.json";
const AVH_MERGE_BASE: &str = ".gitflow/MERGE_BASE";

impl GixRepo {
    pub(super) fn git_flow_pending_impl(&self) -> Result<PendingGit> {
        use gix::state::InProgress;
        let repo = self.repo();
        let dir = repo.git_dir();
        let read = |file: &Path| -> Result<String> {
            std::fs::read_to_string(file)
                .map(|value| value.trim_end().to_owned())
                .map_err(|error| {
                    Error::from(error).with_context("read Git operation state", Some(file))
                })
        };
        Ok(match crate::refs::operation_state(&repo)? {
            Some(InProgress::Merge) => match crate::refs::single_merge_head(&repo)? {
                Some(id) => PendingGit::Merge(CommitId(super::oid_to_arc_str(&id))),
                None => PendingGit::Other,
            },
            Some(
                InProgress::Rebase | InProgress::RebaseInteractive | InProgress::ApplyMailboxRebase,
            ) => {
                let mut state = dir.join("rebase-merge");
                if !state.is_dir() {
                    state = dir.join("rebase-apply");
                }
                let name = read(&state.join("head-name"))?;
                let Some(branch) = name.strip_prefix("refs/heads/") else {
                    return Ok(PendingGit::Other);
                };
                PendingGit::Rebase {
                    branch: branch.to_owned(),
                    original: CommitId(read(&state.join("orig-head"))?.into()),
                    onto: CommitId(read(&state.join("onto"))?.into()),
                }
            }
            Some(_) => PendingGit::Other,
            None if dir.join("SQUASH_MSG").try_exists().map_err(Error::from)? => PendingGit::Squash,
            None => PendingGit::Idle,
        })
    }

    pub(super) fn git_flow_squash_tree_impl(&self, commit: Option<&CommitId>) -> Result<CommitId> {
        if let Some(commit) = commit {
            let id = gix::ObjectId::from_hex(commit.as_ref().as_bytes())
                .map_err(crate::refs::failure)?;
            let tree = super::status::tree_id_for_commit(&self.repo(), &id)?;
            return Ok(CommitId(super::oid_to_arc_str(&tree)));
        }
        let mut command = self.git_index_write_cmd();
        command.arg("write-tree");
        let tree = crate::util::run_git_capture(command, "git write-tree")?;
        Ok(CommitId(tree.trim().into()))
    }

    pub(super) fn lock_git_flow(&self) -> Result<HeldFileLock> {
        lock_operation(self.repo().git_dir())
    }

    pub(super) fn git_flow_inputs_impl(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<GitFlowInputs> {
        cancellation.check_cancelled()?;
        let repo = self.repo_with_current_config()?;
        let config = repo.config_snapshot();
        let core_hooks_path = config
            .string("core.hooksPath")
            .map(|value| value.to_str_lossy().into_owned());
        let config = gitflow_entries(config.plumbing());
        let shared_file = match repo.workdir() {
            Some(workdir) => read_shared_file(&workdir.join(SHARED_FILE_NAME)),
            None => SharedFlowFile::Absent,
        };
        cancellation.check_cancelled()?;
        // Each worktree pauses its own operation, so every record is per worktree.
        let git_dir = repo.git_dir();
        let state_files = FlowStateFiles {
            own_operation: read_optional(&own_operation_path(git_dir))?,
            next_merge: read_optional(&git_dir.join(NEXT_MERGE_STATE))?,
            avh_merge_base: read_optional(&git_dir.join(AVH_MERGE_BASE))?,
        };
        Ok(GitFlowInputs {
            config,
            core_hooks_path,
            shared_file,
            state_files,
        })
    }

    pub(super) fn store_git_flow_operation_impl(&self, record: Option<&str>) -> Result<()> {
        let path = own_operation_path(self.repo().git_dir());
        match record {
            Some(record) => {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir).map_err(|error| io_error(error, dir))?;
                }
                super::patch::write_replacing_destination(&path, record.as_bytes())
                    .map_err(|error| io_error(error, &path))
            }
            None => remove_optional(&path),
        }
    }

    pub(super) fn clear_foreign_git_flow_state_impl(
        &self,
        files: &[ForeignStateFile],
    ) -> Result<()> {
        let repo = self.repo();
        let git_dir = repo.git_dir();
        for file in files {
            let name = match file {
                ForeignStateFile::NextMerge => NEXT_MERGE_STATE,
                ForeignStateFile::AvhMergeBase => AVH_MERGE_BASE,
            };
            remove_optional(&git_dir.join(name))?;
        }
        Ok(())
    }

    pub(super) fn write_git_flow_shared_file_impl(&self, entries: &[ConfigEntry]) -> Result<()> {
        let repo = self.repo();
        let Some(workdir) = repo.workdir() else {
            return Err(Error::new(ErrorKind::Backend(
                "a bare repository has no .gitflow".to_owned(),
            )));
        };
        let path = workdir.join(SHARED_FILE_NAME);
        let mut file = gix::config::File::new(gix::config::file::Metadata::from(
            gix::config::Source::Local,
        ));
        for entry in entries {
            let Some(key) = FlowKey::parse(&entry.key) else {
                continue;
            };
            let mut section = file
                .section_mut_or_create_new(SECTION, subsection(&key))
                .map_err(|error| config_edit_error(&key, error))?;
            section
                .push(&key.name, entry.value.as_deref().map(BStr::new))
                .map_err(|error| config_edit_error(&key, error))?;
        }
        super::patch::write_replacing_destination(&path, &file.to_bstring())
            .map_err(|error| io_error(error, &path))
    }

    pub(super) fn apply_git_flow_config_impl(&self, edits: &[ConfigEdit]) -> Result<()> {
        let repo = self.repo_with_current_config()?;
        super::porcelain::edit_local_config_strict(&repo, |config| {
            for edit in edits {
                match edit {
                    ConfigEdit::Set { key, value } => {
                        remove_values(config, key);
                        let mut section = config
                            .section_mut_or_create_new(SECTION, subsection(key))
                            .map_err(|error| config_edit_error(key, error))?;
                        section
                            .set(&key.name, value.as_str())
                            .map_err(|error| config_edit_error(key, error))?;
                    }
                    ConfigEdit::Unset { key } => {
                        remove_values(config, key);
                    }
                }
            }
            Ok(!edits.is_empty())
        })
    }
}

fn subsection(key: &FlowKey) -> Option<&BStr> {
    key.subsection.as_deref().map(BStr::new)
}

pub(super) fn remove_values(config: &mut gix::config::File, key: &FlowKey) -> bool {
    let Ok(mut values) = config.raw_values_mut_by(SECTION, subsection(key), &key.name) else {
        return false;
    };
    values.delete_all();
    true
}

fn config_edit_error(key: &FlowKey, error: impl std::fmt::Display) -> Error {
    Error::new(ErrorKind::Backend(format!("set {key}: {error}")))
}

/// Every `gitflow.*` value in file order, one entry per name and section.
fn gitflow_entries(file: &gix::config::File) -> Vec<ConfigEntry> {
    let Some(sections) = file.sections_by_name(SECTION) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for section in sections {
        let scope = config_scope(section.meta().source);
        let prefix = match section.header().subsection_name() {
            Some(subsection) => format!("{SECTION}.{}.", subsection.to_str_lossy()),
            None => format!("{SECTION}."),
        };
        let mut names: Vec<String> = Vec::new();
        for name in section.value_names() {
            let name = name.to_ascii_lowercase();
            if !names.contains(&name) {
                names.push(name);
            }
        }
        for name in names {
            let Some(value) = section.value_implicit(&name) else {
                continue;
            };
            entries.push(ConfigEntry {
                key: format!("{prefix}{name}"),
                value: value.map(|value| value.to_str_lossy().into_owned()),
                scope,
            });
        }
    }
    entries
}

fn config_scope(source: gix::config::Source) -> ConfigScope {
    use gix::config::Source;
    match source {
        Source::GitInstallation | Source::System => ConfigScope::System,
        Source::Git | Source::User => ConfigScope::Global,
        Source::Local => ConfigScope::Local,
        Source::Worktree => ConfigScope::Worktree,
        Source::Env | Source::Cli | Source::Api | Source::EnvOverride => ConfigScope::Command,
    }
}

fn read_shared_file(path: &Path) -> SharedFlowFile {
    let bytes = match read_optional(path) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return SharedFlowFile::Absent,
        Err(error) => return SharedFlowFile::Unreadable(error.to_string()),
    };
    let metadata = gix::config::file::Metadata::from(gix::config::Source::Local);
    match gix::config::File::from_bytes_no_includes(&bytes, metadata, Default::default()) {
        Ok(file) => SharedFlowFile::Present(gitflow_entries(&file)),
        Err(error) => SharedFlowFile::Unreadable(error.to_string()),
    }
}

fn lock_operation(git_dir: &Path) -> Result<HeldFileLock> {
    use gitcomet_core::git_flow::run::FlowRefusal;
    let dir = git_dir.join(gitcomet_core::identity::current().directory_name());
    std::fs::create_dir_all(&dir).map_err(|error| io_error(error, &dir))?;
    let path = dir.join("flow-operation.lock");
    let guard = std::fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|error| io_error(error, &path))?;
    guard.try_lock().map_err(|error| match error {
        std::fs::TryLockError::WouldBlock => {
            Error::new(ErrorKind::GitFlow(FlowRefusal::OperationBusy))
        }
        std::fs::TryLockError::Error(error) => io_error(error, &path),
    })?;
    Ok(HeldFileLock(guard))
}

/// GitComet's record, beside `MERGE_HEAD` in the worktree's own git directory.
fn own_operation_path(git_dir: &Path) -> PathBuf {
    git_dir
        .join(gitcomet_core::identity::current().directory_name())
        .join(OWN_OPERATION_FILE)
}

fn io_error(error: std::io::Error, path: &Path) -> Error {
    Error::from(error).with_context("write Git Flow state", Some(path))
}

fn remove_optional(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(Error::from(error).with_context("remove Git Flow state", Some(path)))
        }
        _ => Ok(()),
    }
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Error::new(ErrorKind::Io(error.kind()))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A child process that is starting holds a copy of every open file for a
    /// moment. The next command must not take that for a running one.
    #[test]
    fn a_finished_command_releases_its_lock_while_a_child_still_holds_the_file() {
        let git_dir = tempfile::tempdir().unwrap();
        let held = lock_operation(git_dir.path()).unwrap();
        let inherited = held.0.try_clone().unwrap();
        assert!(lock_operation(git_dir.path()).is_err());

        drop(held);

        lock_operation(git_dir.path()).unwrap();
        drop(inherited);
    }
}
