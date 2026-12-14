use gitcomet_core::domain::{DiffTarget, ExternalDiffFiles, FileStatusKind};
use gitcomet_core::process::background_command;
use gitcomet_core::services::{CancellationToken, GitRepository};
use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};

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
        let mut words = crate::command_words::split(text)
            .map_err(|_| "Check the quotes in the diff command.")?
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
        #[cfg(windows)]
        let program = crate::external_editor::resolve_tool_program(
            &self.program,
            &std::env::var_os("PATH").unwrap_or_default(),
        );
        #[cfg(not(windows))]
        let program = &self.program;
        let mut command = background_command(program);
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
        kind: FileStatusKind,
        snapshots: Snapshots,
    ) -> anyhow::Result<()> {
        let files = snapshots.load(repo, target, kind)?;
        let mut command = self.command(&files.old, &files.new);
        snapshots.cancellation.check_cancelled()?;
        let status = command
            .stdin(Stdio::null())
            .status()
            .map_err(|error| anyhow::anyhow!("Could not start {}. {error}", self.program))?;
        anyhow::ensure!(status.success(), "{} exited with {status}", self.program);
        Ok(())
    }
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

    fn load(
        &self,
        repo: &dyn GitRepository,
        target: &DiffTarget,
        kind: FileStatusKind,
    ) -> anyhow::Result<ExternalDiffFiles> {
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let path = {
            let mut slot = self.directory.lock().unwrap_or_else(|e| e.into_inner());
            self.cancellation.check_cancelled()?;
            slot.insert(builder.prefix("external-diff-").tempdir()?)
                .path()
                .to_owned()
        };
        Ok(repo.write_external_diff(target, kind, &path, &self.cancellation)?)
    }
}

#[cfg(test)]
mod tests;
