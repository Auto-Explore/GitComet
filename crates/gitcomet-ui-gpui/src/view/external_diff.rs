#![expect(
    clippy::disallowed_methods,
    reason = "copies both sides into private temporary files on a blocking worker"
)]
use gitcomet_core::domain::{DiffArea, DiffPreviewTextSide, DiffTarget, FileStatusKind};
use gitcomet_core::process::background_command;
use gitcomet_core::services::{CancellationToken, GitRepository};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

pub(super) struct CommandSetting(pub(super) Option<String>);

impl gpui::Global for CommandSetting {}

impl CommandSetting {
    pub(super) fn initialize(session: &gitcomet_state::session::UiSession, cx: &mut gpui::App) {
        if !cx.has_global::<Self>() {
            cx.set_global(Self(session.external_diff_command.clone()));
        }
    }

    pub(super) fn current(cx: &gpui::App) -> Option<&str> {
        cx.try_global::<Self>()?.0.as_deref()
    }
}

pub(super) struct Tool {
    program: String,
    arguments: Vec<String>,
}

static PLACEHOLDER: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\$[0-9]+").unwrap());

impl Tool {
    pub(super) fn parse(text: &str) -> Result<Self, &'static str> {
        let mut words = shlex::split(text)
            .ok_or("Check the quotes in the diff command.")?
            .into_iter();
        let program = words
            .next()
            .filter(|word| !word.trim().is_empty() && !PLACEHOLDER.is_match(word))
            .ok_or("Start the command with the diff tool's executable.")?;
        let arguments: Vec<_> = words.collect();
        let mut old = false;
        let mut new = false;
        for placeholder in arguments.iter().flat_map(|arg| PLACEHOLDER.find_iter(arg)) {
            match placeholder.as_str() {
                "$1" => old = true,
                "$2" => new = true,
                _ => return Err("Only $1 and $2 are valid file placeholders."),
            }
        }
        if !old || !new {
            return Err("Include $1 for the old file and $2 for the new file.");
        }
        Ok(Self { program, arguments })
    }

    fn command(&self, old: &Path, new: &Path) -> Command {
        let mut command = background_command(&self.program);
        for argument in &self.arguments {
            let mut expanded = OsString::new();
            let mut start = 0;
            for placeholder in PLACEHOLDER.find_iter(argument) {
                expanded.push(&argument[start..placeholder.start()]);
                expanded.push(if placeholder.as_str() == "$1" {
                    old
                } else {
                    new
                });
                start = placeholder.end();
            }
            expanded.push(&argument[start..]);
            command.arg(expanded);
        }
        command
    }

    pub(super) fn run(
        &self,
        repo: &dyn GitRepository,
        target: &DiffTarget,
        status: Option<FileStatusKind>,
    ) -> anyhow::Result<()> {
        let files = Snapshots::load(repo, target, status)?;
        let status = self
            .command(&files.old, &files.new)
            .stdin(Stdio::null())
            .status()
            .map_err(|error| anyhow::anyhow!("Could not start {}. {error}", self.program))?;
        anyhow::ensure!(status.success(), "{} exited with {status}", self.program);
        Ok(())
    }
}

struct Snapshots {
    _directory: tempfile::TempDir,
    old: PathBuf,
    new: PathBuf,
}

impl Snapshots {
    fn load(
        repo: &dyn GitRepository,
        target: &DiffTarget,
        status: Option<FileStatusKind>,
    ) -> anyhow::Result<Self> {
        let path = target
            .file_path()
            .ok_or_else(|| anyhow::anyhow!("Select one file to compare."))?;
        let token = CancellationToken::new();
        let staged_source = if matches!(
            target,
            DiffTarget::WorkingTree {
                area: DiffArea::Staged,
                ..
            }
        ) && status == Some(FileStatusKind::Renamed)
        {
            let head = repo
                .head_commit_id()?
                .ok_or_else(|| anyhow::anyhow!("No HEAD for staged rename."))?;
            let original = repo
                .resolve_file_path_at_commit(path, &head)?
                .ok_or_else(|| {
                    anyhow::anyhow!("Could not find the original name of {}.", path.display())
                })?;
            Some(DiffTarget::working_tree(original, DiffArea::Staged))
        } else {
            None
        };
        let old_target = staged_source.as_ref().unwrap_or(target);
        let old_path = old_target
            .old_file_path()
            .or_else(|| old_target.file_path())
            .unwrap_or(path);
        let old = repo.diff_preview_text_file(old_target, DiffPreviewTextSide::Old, &token)?;
        let new = repo.diff_preview_text_file(target, DiffPreviewTextSide::New, &token)?;
        anyhow::ensure!(
            old.is_some() || new.is_some(),
            "Neither version of {} is available.",
            path.display()
        );
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let directory = builder.prefix("external-diff-").tempdir()?;
        let copy = |side: &str, name: &Path, source: Option<&Path>| -> anyhow::Result<PathBuf> {
            let name = name
                .file_name()
                .ok_or_else(|| anyhow::anyhow!("Invalid file name."))?;
            let folder = directory.path().join(side);
            fs::create_dir(&folder)?;
            let destination = folder.join(name);
            let mut file = fs::File::create_new(&destination)?;
            if let Some(source) = source {
                std::io::copy(&mut fs::File::open(source)?, &mut file)?;
            }
            Ok(destination)
        };
        Ok(Self {
            old: copy(
                "old",
                old_path,
                old.as_ref().map(|file| file.path.as_path()),
            )?,
            new: copy("new", path, new.as_ref().map(|file| file.path.as_path()))?,
            _directory: directory,
        })
    }
}

#[cfg(test)]
mod tests;
