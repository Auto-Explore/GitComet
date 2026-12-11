use super::GixRepo;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::git_flow::inputs::{
    ConfigEntry, FlowStateFiles, GitFlowInputs, SHARED_FILE_NAME, SharedFlowFile,
};
use gitcomet_core::git_flow::settings::{ConfigEdit, FlowKey};
use gitcomet_core::services::{CancellationToken, Result};
use gix::bstr::{BStr, ByteSlice as _};
use std::path::Path;

const SECTION: &str = FlowKey::SECTION;
const OWN_OPERATION_FILE: &str = "flow-operation.json";
const NEXT_MERGE_STATE: &str = "gitflow/state/merge.json";
const AVH_MERGE_BASE: &str = ".gitflow/MERGE_BASE";

impl GixRepo {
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
            Some(workdir) => read_shared_file(&workdir.join(SHARED_FILE_NAME))?,
            None => SharedFlowFile::Absent,
        };
        cancellation.check_cancelled()?;
        // Each worktree pauses its own operation, so every record is per worktree.
        let git_dir = repo.git_dir();
        let product_dir = gitcomet_core::identity::current().directory_name();
        let state_files = FlowStateFiles {
            own_operation: read_optional(&git_dir.join(product_dir).join(OWN_OPERATION_FILE))?,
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
                    ConfigEdit::Unset { key } => remove_values(config, key),
                }
            }
            Ok(!edits.is_empty())
        })
    }
}

fn subsection(key: &FlowKey) -> Option<&BStr> {
    key.subsection.as_deref().map(BStr::new)
}

fn remove_values(config: &mut gix::config::File, key: &FlowKey) {
    if let Ok(mut values) = config.raw_values_mut_by(SECTION, subsection(key), &key.name) {
        values.delete_all();
    }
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
            });
        }
    }
    entries
}

fn read_shared_file(path: &Path) -> Result<SharedFlowFile> {
    let Some(bytes) = read_optional(path)? else {
        return Ok(SharedFlowFile::Absent);
    };
    let metadata = gix::config::file::Metadata::from(gix::config::Source::Local);
    Ok(
        match gix::config::File::from_bytes_no_includes(&bytes, metadata, Default::default()) {
            Ok(file) => SharedFlowFile::Present(gitflow_entries(&file)),
            Err(error) => SharedFlowFile::Unreadable(error.to_string()),
        },
    )
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Error::new(ErrorKind::Io(error.kind()))),
    }
}
