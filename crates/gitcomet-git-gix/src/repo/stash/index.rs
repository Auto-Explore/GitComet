use super::{failure, path_bytes};
use crate::repo::GixRepo;
use crate::util::{
    git_command_timeout, run_git_capture, run_git_simple, run_git_with_stdin_capture,
};
use gitcomet_core::services::Result;
use gitcomet_core::stash::StashBlob;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(super) struct TemporaryIndex<'a> {
    repo: &'a GixRepo,
    path: PathBuf,
}

impl<'a> TemporaryIndex<'a> {
    pub(super) fn new(repo: &'a GixRepo, path: PathBuf) -> Self {
        Self { repo, path }
    }

    fn command(&self, name: &str) -> Command {
        let mut command = self.repo.git_workdir_cmd();
        command.env("GIT_INDEX_FILE", &self.path).args([
            "-c",
            "core.splitIndex=false",
            "-c",
            "core.fsmonitor=false",
            name,
        ]);
        command
    }

    pub(super) fn read_tree(&self, tree: Option<&str>) -> Result<()> {
        let mut cmd = self.command("read-tree");
        cmd.arg(tree.unwrap_or("--empty"));
        run_git_simple(cmd, "git read-tree")
    }

    pub(super) fn write_tree(&self) -> Result<String> {
        let output = run_git_capture(self.command("write-tree"), "git write-tree")?;
        Ok(output.trim().to_owned())
    }

    pub(super) fn update<'b>(
        &self,
        entries: impl Iterator<Item = (&'b Path, Option<&'b StashBlob>)>,
    ) -> Result<()> {
        let mut input = Vec::new();
        let zero = self.repo.repo().object_hash().null();
        for (path, entry) in entries {
            let header = match entry {
                Some(blob) => format!("{:o} {}\t", blob.mode, blob.id),
                None => format!("0 {zero}\t"),
            };
            input.extend_from_slice(header.as_bytes());
            input.extend_from_slice(&path_bytes(path)?);
            input.push(0);
        }
        let mut cmd = self.command("update-index");
        cmd.args(["-z", "--index-info"]);
        run_input(cmd, input, "git update-index --index-info")
    }

    pub(super) fn capture<'b>(&self, paths: impl Iterator<Item = &'b Path>) -> Result<()> {
        let mut cmd = self.command("update-index");
        cmd.args(["--add", "--remove", "-z", "--stdin"]);
        run_input(cmd, path_list(paths)?, "git update-index --stdin")
    }

    pub(super) fn checkout<'b>(
        &self,
        dir: &Path,
        paths: impl Iterator<Item = &'b Path>,
    ) -> Result<()> {
        let mut prefix = OsString::from("--prefix=");
        prefix.push(dir);
        prefix.push("/");
        let mut command = self.command("checkout-index");
        command.arg(prefix).args(["-z", "--stdin"]);
        run_input(command, path_list(paths)?, "git checkout-index")
    }

    pub(super) fn copy_current(&self) -> Result<()> {
        let path = self.repo.repo().index_path();
        match std::fs::copy(&path, &self.path) {
            Ok(_) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => self.read_tree(None),
            Err(error) => Err(failure(format!("Cannot read {}: {error}", path.display()))),
        }
    }

    pub(super) fn prepare_lock(&self, lock: &mut gix::lock::File) -> Result<()> {
        let mut file = std::fs::File::open(&self.path)?;
        std::io::copy(&mut file, lock)?;
        Ok(())
    }
}

fn path_list<'a>(paths: impl Iterator<Item = &'a Path>) -> Result<Vec<u8>> {
    let mut list = Vec::new();
    for path in paths {
        list.extend_from_slice(&path_bytes(path)?);
        list.push(0);
    }
    Ok(list)
}

fn run_input(cmd: Command, input: Vec<u8>, label: &str) -> Result<()> {
    if !input.is_empty() {
        run_git_with_stdin_capture(cmd, input, label, git_command_timeout(), None)?;
    }
    Ok(())
}
