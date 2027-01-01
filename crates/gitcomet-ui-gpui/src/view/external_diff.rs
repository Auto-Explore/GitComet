use gitcomet_core::domain::{DiffTarget, ExternalDiffFiles, FileStatusKind};
use gitcomet_core::external_tool::{DifftoolCommand, diff_succeeded};
use gitcomet_core::services::{CancellationToken, DifftoolOutcome, GitRepository};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};

fn run_diff(
    tool: &DifftoolCommand,
    files: ExternalDiffFiles,
    cancellation: &CancellationToken,
) -> anyhow::Result<()> {
    let mut command = tool.command([&files.old, &files.new]);
    cancellation.check_cancelled()?;
    let kdiff3 = Path::new(command.get_program())
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name.eq_ignore_ascii_case("kdiff3") || name.eq_ignore_ascii_case("kdiff3.exe")
        });
    let status = command
        .stdin(Stdio::null())
        .status()
        .map_err(|error| anyhow::anyhow!("Could not start {}. {error}", tool.program()))?;
    anyhow::ensure!(
        diff_succeeded(status, kdiff3),
        "{} exited with {status}",
        tool.program()
    );
    Ok(())
}

#[derive(Default)]
pub(super) struct Snapshots {
    directory: Arc<Mutex<Option<tempfile::TempDir>>>,
    cancellation: CancellationToken,
}

impl Snapshots {
    pub(super) fn for_app(cx: &gpui::App) -> (Self, gpui::Subscription) {
        let snapshots = Self::default();
        let directory = Arc::downgrade(&snapshots.directory);
        let cancellation = snapshots.cancellation.clone();
        let subscription = cx.on_app_quit(move |_| {
            cancellation.cancel();
            if let Some(directory) = directory.upgrade() {
                directory.lock().unwrap_or_else(|e| e.into_inner()).take();
            }
            async {}
        });
        (snapshots, subscription)
    }

    pub(super) fn run(
        self,
        repo: &dyn GitRepository,
        target: &DiffTarget,
        kind: FileStatusKind,
        command: Option<DifftoolCommand>,
    ) -> anyhow::Result<DifftoolOutcome> {
        let Some(tool) = command else {
            return Ok(repo.launch_difftool(
                target,
                kind,
                &self.create_directory()?,
                &self.cancellation,
            )?);
        };
        let files = self.load(repo, target, kind)?;
        run_diff(&tool, files, &self.cancellation)?;
        Ok(DifftoolOutcome::Launched)
    }

    fn load(
        &self,
        repo: &dyn GitRepository,
        target: &DiffTarget,
        kind: FileStatusKind,
    ) -> anyhow::Result<ExternalDiffFiles> {
        Ok(repo.write_external_diff(target, kind, &self.create_directory()?, &self.cancellation)?)
    }

    fn create_directory(&self) -> anyhow::Result<PathBuf> {
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let mut slot = self.directory.lock().unwrap_or_else(|e| e.into_inner());
        self.cancellation.check_cancelled()?;
        Ok(slot
            .insert(builder.prefix("external-diff-").tempdir()?)
            .path()
            .to_owned())
    }
}

#[cfg(test)]
mod tests;
