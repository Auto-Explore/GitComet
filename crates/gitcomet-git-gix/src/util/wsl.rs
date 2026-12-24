//! Git for a repository inside a WSL distribution runs there, through
//! `wsl.exe`; see [`gitcomet_core::wsl`].

use super::{
    configure_background_command, configure_git_process_tree, git_command, run_git_metadata_output,
};
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::Result;
use gitcomet_core::wsl::{self as core_wsl, OtherDistroPath, WslLocation};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

/// `git` for a working folder: inside its distribution when it is on the
/// WSL share (Windows only), else the configured Git.
pub(crate) fn git_command_for_location(location: Option<&WslLocation>) -> Command {
    match location {
        // The working folder is still the share path here:
        // [`prepare_git_command`] translates it with every other path.
        Some(location) => core_wsl::wsl_git_command(location),
        None => git_command(),
    }
}

/// Readies a command for starting: a routed one gets its paths translated
/// and its variables forwarded (see [`core_wsl::prepare_routed_command`]),
/// then every command is set up as a background process in its own group.
pub(super) fn prepare_git_command(cmd: Command) -> Result<(Command, Option<WslRoute>)> {
    let mut cmd = core_wsl::prepare_routed_command(cmd).map_err(other_distro_error)?;
    let route = WslRoute::of(&cmd);
    configure_background_command(&mut cmd);
    configure_git_process_tree(&mut cmd);
    Ok((cmd, route))
}

/// [`prepare_git_command`] for the few commands started outside the runners.
pub(crate) fn prepare_wsl_command(cmd: Command) -> Result<Command> {
    core_wsl::prepare_routed_command(cmd).map_err(other_distro_error)
}

/// Lists variables set after [`prepare_git_command`] (askpass, trace) in
/// `WSLENV` too. Nothing for other commands.
pub(super) fn forward_wsl_environment(cmd: &mut Command) -> Result<()> {
    core_wsl::forward_environment(cmd).map_err(other_distro_error)
}

fn other_distro_error(error: OtherDistroPath) -> Error {
    Error::new(ErrorKind::Backend(error.to_string()))
}

/// Where a routed command runs, to explain a failure of `wsl.exe` itself.
pub(super) struct WslRoute {
    distro: String,
    program: String,
}

impl WslRoute {
    pub(super) fn of(cmd: &Command) -> Option<Self> {
        let distro = core_wsl::routed_distro(cmd)?;
        let program = core_wsl::git_program_of(cmd).to_string_lossy().into_owned();
        Some(Self { distro, program })
    }
}

/// A command's joined output as GitComet shows it. When `wsl.exe` failed
/// before Git started, it wrote a message to stdout or stderr: that message,
/// explained, becomes stderr (see [`core_wsl::wsl_own_failure`]). Any other
/// command keeps its output, which may be a UTF-16 file; a notice `wsl.exe`
/// printed on the way is only decoded so it reads as text.
pub(super) fn explain_wsl_output<E>(
    route: &Option<WslRoute>,
    status: ExitStatus,
    stdout: std::result::Result<Vec<u8>, E>,
    stderr: std::result::Result<Vec<u8>, E>,
) -> (Vec<u8>, Vec<u8>) {
    let (stdout, stderr) = (stdout.unwrap_or_default(), stderr.unwrap_or_default());
    let Some(route) = route else {
        return (stdout, stderr);
    };
    if !status.success()
        && let Some((message, from_stdout)) =
            core_wsl::wsl_own_failure(status.code(), &stdout, &stderr)
    {
        // Only a message wsl.exe wrote there is not Git's output.
        let stdout = if from_stdout { Vec::new() } else { stdout };
        return (stdout, route.explain(&message));
    }
    let stderr = core_wsl::decode_wsl_message(&stderr).map_or(stderr, String::into_bytes);
    (stdout, stderr)
}

/// [`explain_wsl_output`] for a command whose stdout was parsed as it came,
/// so a message `wsl.exe` wrote there is gone: its exit code still says so.
pub(super) fn explain_wsl_stderr<E>(
    route: &Option<WslRoute>,
    status: ExitStatus,
    stderr: std::result::Result<Vec<u8>, E>,
) -> Vec<u8> {
    let stderr = stderr.unwrap_or_default();
    let Some(route) = route else {
        return stderr;
    };
    if !status.success()
        && let Some((message, _)) = core_wsl::wsl_own_failure(status.code(), &[], &stderr)
    {
        return route.explain(&message);
    }
    core_wsl::decode_wsl_message(&stderr).map_or(stderr, String::into_bytes)
}

impl WslRoute {
    fn explain(&self, message: &str) -> Vec<u8> {
        let text = core_wsl::describe_wsl_failure(&self.distro, &self.program, message);
        text.trim_end().as_bytes().to_vec()
    }
}

/// Starts Git in the distribution of a repository on the WSL share, once per
/// distribution and program, so a missing Git or a missing distribution fails
/// that repository's open with a message saying so. Starting a stopped
/// distribution here can take seconds; this runs off the UI thread with the
/// rest of the open.
pub(crate) fn check_wsl_git(workdir: &Path) -> Result<()> {
    let Some(location) = core_wsl::routing_location(workdir) else {
        return Ok(());
    };
    if core_wsl::probed_git_version(&location).is_some() {
        return Ok(());
    }
    let mut command = core_wsl::wsl_git_command(&location);
    command.arg("--version");
    let output = run_git_metadata_output(command, "git --version")?;
    if !output.status.success() {
        let reason = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(Error::new(ErrorKind::Backend(if reason.is_empty() {
            format!(
                "Git could not start in the WSL distribution {}.",
                location.distro
            )
        } else {
            reason
        })));
    }
    let stdout = output.stdout;
    let text = String::from_utf8_lossy(&stdout);
    let version = gitcomet_core::process::GitVersion::parse(&text).ok_or_else(|| {
        Error::new(ErrorKind::Backend(format!(
            "Git in the WSL distribution {} printed an unexpected version: {}",
            location.distro,
            text.trim()
        )))
    })?;
    core_wsl::record_git_version(&location, version);
    Ok(())
}

/// `git rev-parse --path-format=absolute <flag>` for `workdir`, as Windows
/// opens the path even when Git ran inside a WSL distribution.
pub(crate) fn absolute_git_path(workdir: &Path, flag: &str) -> Result<PathBuf> {
    let mut cmd = super::git_workdir_cmd_for(workdir);
    cmd.args(["rev-parse", "--path-format=absolute", flag]);
    let printed = super::run_git_capture(cmd, "git rev-parse repository path")?;
    let location = core_wsl::routing_location(workdir);
    Ok(host_path(location.as_ref(), printed.trim().into()))
}

/// The path Windows opens for `relative`, a repository path, in the working
/// tree at `workdir`: on the WSL share it reaches Linux names Windows
/// forbids (see [`core_wsl::share_file_path`]); elsewhere a plain join.
pub(crate) fn worktree_file_path(workdir: &Path, relative: &Path) -> PathBuf {
    core_wsl::share_file_path(workdir, relative).unwrap_or_else(|| workdir.join(relative))
}

/// A path Git in a distribution printed, as Windows opens it; other paths
/// and every path outside a distribution stay as they are.
pub(crate) fn host_path(location: Option<&WslLocation>, path: PathBuf) -> PathBuf {
    match (location, path.to_str()) {
        (Some(location), Some(text)) => {
            core_wsl::from_wsl_output(text, &location.distro).map_or(path, PathBuf::from)
        }
        _ => path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::git_workdir_cmd_at;

    fn location() -> WslLocation {
        core_wsl::parse_wsl_path(r"\\wsl.localhost\Ubuntu\home\me\repo").unwrap()
    }

    fn args(cmd: &Command) -> Vec<String> {
        cmd.get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    fn env(cmd: &Command, name: &str) -> Option<String> {
        cmd.get_envs()
            .find(|(key, _)| *key == name)
            .and_then(|(_, value)| value)
            .map(|value| value.to_string_lossy().into_owned())
    }

    #[test]
    fn a_routed_command_runs_git_inside_the_distribution_at_the_linux_path() {
        let location = location();
        let mut cmd = git_workdir_cmd_at(&location.share_path(), Some(&location));
        cmd.args(["apply", "--cached"])
            .arg(r"C:\Users\me\AppData\Local\Temp\x\patch.diff");
        cmd.env(
            "GIT_INDEX_FILE",
            r"\\wsl$\Ubuntu\home\me\repo\.git\gitcomet\index",
        );
        let (mut cmd, route) = prepare_git_command(cmd).unwrap();
        assert!(route.is_some());
        assert_eq!(cmd.get_program(), core_wsl::WSL_EXE);
        let args = args(&cmd);
        assert_eq!(args[..6], ["-d", "Ubuntu", "--cd", "/", "--exec", "git"]);
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-c", "protocol.ext.allow=never"]),
            "{args:?}"
        );
        assert!(
            args.windows(2).any(|pair| pair == ["-C", "/home/me/repo"]),
            "{args:?}"
        );
        assert_eq!(
            args.last().unwrap(),
            "/mnt/c/Users/me/AppData/Local/Temp/x/patch.diff"
        );
        assert_eq!(
            env(&cmd, "GIT_INDEX_FILE").as_deref(),
            Some("/home/me/repo/.git/gitcomet/index")
        );
        // Variables set after preparing, as askpass and trace2 do, cross too.
        cmd.env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_TRACE2_EVENT", r"C:\Temp\trace.json");
        forward_wsl_environment(&mut cmd).unwrap();
        assert_eq!(
            env(&cmd, "GIT_TRACE2_EVENT").as_deref(),
            Some("/mnt/c/Temp/trace.json")
        );
        let wslenv = env(&cmd, "WSLENV").unwrap();
        for name in [
            "LANGUAGE/u",
            "GIT_INDEX_FILE/u",
            "GIT_TERMINAL_PROMPT/u",
            "GIT_TRACE2_EVENT/u",
        ] {
            assert!(wslenv.split(':').any(|entry| entry == name), "{wslenv}");
        }
    }

    #[test]
    fn routed_network_commands_are_recognised_for_prompts_and_lfs_progress() {
        let location = location();
        for subcommand in ["fetch", "push", "pull", "clone"] {
            let mut cmd = git_workdir_cmd_at(&location.share_path(), Some(&location));
            cmd.arg(subcommand);
            let (cmd, _) = prepare_git_command(cmd).unwrap();
            assert!(super::super::command_may_require_auth(&cmd), "{subcommand}");
        }
        let mut push = git_workdir_cmd_at(&location.share_path(), Some(&location));
        push.arg("push");
        let (push, _) = prepare_git_command(push).unwrap();
        assert!(super::super::trace2::may_transfer_lfs_content(&push));
        let mut status = git_workdir_cmd_at(&location.share_path(), Some(&location));
        status.arg("status");
        let (status, _) = prepare_git_command(status).unwrap();
        assert!(!super::super::command_may_require_auth(&status));
        let mut config = git_workdir_cmd_at(&location.share_path(), Some(&location));
        config.args(["config", "--get", "user.name"]);
        let (config, _) = prepare_git_command(config).unwrap();
        assert!(super::super::trace2::command_is_known_hook_free(&config));
    }

    #[test]
    fn a_routed_submodule_path_keeps_its_brackets_as_they_are() {
        let location = location();
        let routed = git_workdir_cmd_at(&location.share_path(), Some(&location));
        let path = Path::new("vendor/[z]");
        assert_eq!(
            super::super::submodule_script_path(path, &routed),
            path.as_os_str()
        );
        let ordinary = git_workdir_cmd_at(Path::new("/work/repo"), None);
        let expected = if cfg!(windows) {
            ".\\vendor/[z]"
        } else {
            "vendor/[z]"
        };
        assert_eq!(
            super::super::submodule_script_path(path, &ordinary),
            std::ffi::OsStr::new(expected)
        );
    }

    #[test]
    fn a_folder_outside_wsl_runs_git_as_usual() {
        let cmd = git_workdir_cmd_at(Path::new("/work/repo"), None);
        let (cmd, route) = prepare_git_command(cmd).unwrap();
        assert!(route.is_none());
        assert_ne!(cmd.get_program(), core_wsl::WSL_EXE);
        assert!(cmd.get_envs().all(|(name, _)| name != "WSLENV"));
    }

    #[test]
    fn the_chosen_linux_git_is_the_program_started() {
        // Its own repository: the chosen programs are shared by every test.
        let location = core_wsl::parse_wsl_path(r"\\wsl.localhost\Ubuntu\home\me\chosen").unwrap();
        core_wsl::set_git_program(&location.share_path(), Some("/opt/git/bin/git"));
        let cmd = git_workdir_cmd_at(&location.share_path(), Some(&location));
        core_wsl::set_git_program(&location.share_path(), None);
        assert_eq!(args(&cmd)[5], "/opt/git/bin/git");
        assert_eq!(WslRoute::of(&cmd).unwrap().program, "/opt/git/bin/git");
    }

    #[cfg(windows)]
    fn failed() -> ExitStatus {
        use std::os::windows::process::ExitStatusExt as _;
        ExitStatus::from_raw(0xFFFF_FFFF)
    }

    #[cfg(unix)]
    fn failed() -> ExitStatus {
        use std::os::unix::process::ExitStatusExt as _;
        ExitStatus::from_raw(255 << 8)
    }

    #[test]
    fn a_failure_of_wsl_itself_is_explained_and_a_utf16_file_is_not() {
        let location = location();
        let route = WslRoute::of(&core_wsl::wsl_git_command(&location));
        let utf16 =
            |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        let message = utf16(
            "There is no distribution with the supplied name.\r\nError code: Wsl/Service/WSL_E_DISTRO_NOT_FOUND\r\n",
        );
        let (stdout, stderr) =
            explain_wsl_output::<()>(&route, failed(), Ok(message.clone()), Ok(Vec::new()));
        assert!(stdout.is_empty());
        assert!(
            String::from_utf8(stderr)
                .unwrap()
                .contains("Ubuntu is not installed")
        );
        let ok = std::process::Command::new(if cfg!(windows) { "cmd" } else { "true" })
            .args(if cfg!(windows) {
                &["/C", "exit 0"][..]
            } else {
                &[][..]
            })
            .status()
            .unwrap();
        let file = utf16("a UTF-16 file Git printed");
        let (stdout, stderr) =
            explain_wsl_output::<()>(&route, ok, Ok(file.clone()), Ok(Vec::new()));
        assert_eq!((stdout, stderr), (file.clone(), Vec::new()));
        // A warning wsl.exe prints on a successful run keeps Git's output.
        let warning =
            utf16("wsl: A localhost proxy configuration was detected but not mirrored into WSL.");
        let (stdout, stderr) = explain_wsl_output::<()>(
            &route,
            ok,
            Ok(b"git version 2.53.0\n".to_vec()),
            Ok(warning.clone()),
        );
        assert_eq!(stdout, b"git version 2.53.0\n");
        assert!(
            String::from_utf8(stderr)
                .unwrap()
                .starts_with("wsl: A localhost proxy")
        );
        assert_eq!(
            explain_wsl_stderr::<()>(&route, ok, Ok(warning.clone())),
            "wsl: A localhost proxy configuration was detected but not mirrored into WSL."
                .as_bytes()
        );
        // Git failing on its own beside that warning keeps its output too.
        let conflict = std::process::Command::new(if cfg!(windows) { "cmd" } else { "false" })
            .args(if cfg!(windows) {
                &["/C", "exit 1"][..]
            } else {
                &[][..]
            })
            .status()
            .unwrap();
        let (stdout, stderr) = explain_wsl_output::<()>(
            &route,
            conflict,
            Ok(b"CONFLICT (content)\n".to_vec()),
            Ok(warning.clone()),
        );
        assert_eq!(stdout, b"CONFLICT (content)\n");
        assert!(
            String::from_utf8(stderr)
                .unwrap()
                .starts_with("wsl: A localhost proxy")
        );
        // A failure of wsl.exe whose message went to a parsed stdout still
        // says WSL failed, from its exit code.
        #[cfg(windows)]
        {
            let explained = explain_wsl_stderr::<()>(&route, failed(), Ok(Vec::new()));
            assert_eq!(
                String::from_utf8(explained).unwrap(),
                "WSL could not run Git in Ubuntu."
            );
            let (_, stderr) =
                explain_wsl_output::<()>(&route, failed(), Ok(Vec::new()), Ok(Vec::new()));
            assert_eq!(
                String::from_utf8(stderr).unwrap(),
                "WSL could not run Git in Ubuntu."
            );
        }
        let (stdout, _) =
            explain_wsl_output::<()>(&None, failed(), Ok(message.clone()), Ok(Vec::new()));
        assert_eq!(stdout, message);
    }
}
