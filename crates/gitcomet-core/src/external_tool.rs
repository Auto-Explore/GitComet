use crate::process::background_command;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::LazyLock;

pub type DifftoolCommand = ToolCommand<2>;
pub type MergetoolCommand = ToolCommand<4>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolCommand<const N: usize> {
    program: String,
    arguments: Vec<String>,
}

static PLACEHOLDER: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\$[0-9]+").unwrap());

impl DifftoolCommand {
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        Self::parse_command(text, "Include $1 for the old file and $2 for the new file.")
    }
}

impl MergetoolCommand {
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        Self::parse_command(
            text,
            "Include $1 for base, $2 for ours, $3 for theirs and $4 for the merged file.",
        )
    }
}

impl<const N: usize> ToolCommand<N> {
    fn parse_command(text: &str, usage: &'static str) -> Result<Self, &'static str> {
        if text.contains('\0') {
            return Err("The command contains a null character.");
        }
        let mut words = crate::command_words::split(text)
            .map_err(|_| "Check the quotes in the command.")?
            .into_iter();
        let program = words
            .next()
            .filter(|word| !word.trim().is_empty() && !PLACEHOLDER.is_match(word))
            .ok_or("Start the command with the tool's executable.")?;
        let arguments: Vec<_> = words.collect();
        let mut seen = [false; N];
        for placeholder in arguments.iter().flat_map(|arg| PLACEHOLDER.find_iter(arg)) {
            let [b'$', digit @ b'1'..=b'9'] = placeholder.as_str().as_bytes() else {
                return Err(usage);
            };
            *seen.get_mut(usize::from(digit - b'1')).ok_or(usage)? = true;
        }
        if seen.contains(&false) {
            return Err(usage);
        }
        Ok(Self { program, arguments })
    }

    pub fn program(&self) -> &str {
        &self.program
    }

    pub fn command(&self, files: [&Path; N]) -> Command {
        #[cfg(windows)]
        let program =
            resolve_tool_program(&self.program, &std::env::var_os("PATH").unwrap_or_default());
        #[cfg(not(windows))]
        let program = &self.program;
        let mut command = background_command(program);
        for argument in &self.arguments {
            let mut expanded = OsString::new();
            let mut start = 0;
            for placeholder in PLACEHOLDER.find_iter(argument) {
                expanded.push(&argument[start..placeholder.start()]);
                expanded.push(files[usize::from(placeholder.as_str().as_bytes()[1] - b'1')]);
                start = placeholder.end();
            }
            expanded.push(&argument[start..]);
            command.arg(expanded);
        }
        command
    }
}

pub fn diff_succeeded(status: ExitStatus, kdiff3: bool) -> bool {
    status.success() || (kdiff3 && status.code() == Some(1))
}

pub fn find_programs(path_dirs: &[PathBuf], names: &[&str]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for dir in path_dirs {
        for name in names {
            for candidate in program_candidates(dir, name) {
                if is_executable_program(&candidate) && !found.iter().any(|p| p == &candidate) {
                    found.push(candidate);
                }
            }
        }
    }
    found
}

pub fn is_executable_program(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        std::fs::metadata(path)
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
    }

    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

pub fn find_first_program(path_dirs: &[PathBuf], names: &[&str]) -> Option<PathBuf> {
    find_programs(path_dirs, names).into_iter().next()
}

pub fn resolve_tool_program(program: &str, path: &std::ffi::OsStr) -> PathBuf {
    let executable = Path::new(program);
    if executable.file_name() == Some(executable.as_os_str()) && executable.extension().is_none() {
        let directories = std::env::split_paths(path).collect::<Vec<_>>();
        if let Some(found) = find_first_program(&directories, &[program]) {
            return found;
        }
    }
    executable.to_path_buf()
}

fn program_candidates(dir: &Path, name: &str) -> Vec<PathBuf> {
    if Path::new(name).extension().is_some() {
        return vec![dir.join(name)];
    }

    // Windows cannot execute extensionless files, so the bare launcher (e.g. a
    // unix shell script shipped alongside the real `.exe`) must be ignored,
    // otherwise the same editor is detected twice.
    #[cfg(windows)]
    {
        vec![
            dir.join(format!("{name}.exe")),
            dir.join(format!("{name}.cmd")),
            dir.join(format!("{name}.bat")),
        ]
    }

    #[cfg(not(windows))]
    {
        vec![
            dir.join(name),
            dir.join(format!("{name}.exe")),
            dir.join(format!("{name}.cmd")),
            dir.join(format!("{name}.bat")),
        ]
    }
}

#[cfg(test)]
mod tests;
