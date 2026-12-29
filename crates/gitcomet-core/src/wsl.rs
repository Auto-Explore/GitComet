//! Repositories inside a WSL2 distribution, opened from the Windows build
//! through the `\\wsl.localhost\<distro>\` share.
//!
//! Windows Git over that share is slow, refuses to run on files another user
//! owns, and disagrees with Linux Git about executable bits, so Git for such
//! a repository runs inside the distribution through `wsl.exe`. Everything
//! here is string handling that compiles and is tested on every platform;
//! only the Windows build routes (see [`routing_location`]).

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{OnceLock, RwLock};

/// The program that starts a Linux program in a distribution.
pub const WSL_EXE: &str = "wsl.exe";

/// The share host Windows 11 uses; `wsl$` is the older name of the same share.
const SHARE_HOST: &str = "wsl.localhost";

/// A path inside a distribution: its name and the Linux path there.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WslLocation {
    pub distro: String,
    /// Absolute, with `/` separators and no trailing `/` except for the root.
    pub linux_path: String,
}

impl WslLocation {
    /// The path Windows opens it at, on the current share name.
    pub fn share_path(&self) -> PathBuf {
        PathBuf::from(share_path_text(&self.distro, &self.linux_path))
    }
}

/// A path that names another distribution than the repository's.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OtherDistroPath {
    pub path: String,
    pub expected: String,
}

impl std::fmt::Display for OtherDistroPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} is in another WSL distribution than {}. Git in one distribution cannot use files from another.",
            self.path, self.expected
        )
    }
}

impl std::error::Error for OtherDistroPath {}

/// The distribution and Linux path of a share path, by its text alone: no
/// disk access and no process. Accepts `\\wsl.localhost\D\…`, `\\wsl$\D\…`,
/// their `\\?\UNC\` forms and forward-slash spellings; the host name is
/// case-insensitive.
pub fn parse_wsl_path(path: &str) -> Option<WslLocation> {
    let normalized = path.replace('/', "\\");
    let rest = if let Some(rest) = strip_prefix_ignore_case(&normalized, r"\\?\UNC\") {
        rest
    } else {
        normalized.strip_prefix(r"\\")?
    };
    let (host, rest) = rest.split_once('\\').unwrap_or((rest, ""));
    if !host.eq_ignore_ascii_case(SHARE_HOST) && !host.eq_ignore_ascii_case("wsl$") {
        return None;
    }
    let mut parts = rest.split('\\').filter(|part| !part.is_empty());
    let distro = parts.next()?;
    // The share shows the characters Windows forbids moved to U+F000 and up.
    let linux_path = linux_join(parts).chars().map(linux_char).collect();
    Some(WslLocation {
        distro: distro.to_owned(),
        linux_path,
    })
}

/// [`parse_wsl_path`] for a filesystem path.
pub fn wsl_location(path: &Path) -> Option<WslLocation> {
    path.to_str().and_then(parse_wsl_path)
}

/// The location to route Git for, or `None` when Git runs as usual. Only
/// the Windows build routes; elsewhere a `\\wsl$` path is just a name.
pub fn routing_location(path: &Path) -> Option<WslLocation> {
    if cfg!(windows) {
        wsl_location(path)
    } else {
        None
    }
}

/// `C:\x\y` → `/mnt/c/x/y`, as WSL mounts Windows drives by default. `None`
/// for anything but an absolute drive path (`C:` alone is relative).
pub fn windows_drive_to_mnt(path: &str) -> Option<String> {
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    let bytes = path.as_bytes();
    if bytes.len() < 3
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || !matches!(bytes[2], b'\\' | b'/')
    {
        return None;
    }
    let drive = char::from(bytes[0].to_ascii_lowercase());
    let rest = linux_join(path[3..].split(['\\', '/']).filter(|part| !part.is_empty()));
    Some(if rest == "/" {
        format!("/mnt/{drive}")
    } else {
        format!("/mnt/{drive}{rest}")
    })
}

/// The Linux path Git in `distro` should be given for an absolute Windows
/// path, `None` for anything else (relative paths, refspecs, URLs).
pub fn to_linux_path(path: &str, distro: &str) -> Result<Option<String>, OtherDistroPath> {
    if let Some(location) = parse_wsl_path(path) {
        if !location.distro.eq_ignore_ascii_case(distro) {
            return Err(OtherDistroPath {
                path: path.to_owned(),
                expected: distro.to_owned(),
            });
        }
        return Ok(Some(location.linux_path));
    }
    Ok(windows_drive_to_mnt(path))
}

/// The options whose value is a file or folder on the computer. Others hold a
/// path in the repository (`--path=`), a search term or a message.
const HOST_PATH_OPTIONS: [&str; 6] = [
    "--git-dir",
    "--pathspec-from-file",
    "--prefix",
    "--separate-git-dir",
    "--template",
    "--work-tree",
];

/// An argument for Git in `distro`, which follows `previous` and comes before
/// any `--`: an absolute Windows path, or the one in an option or a `-c`
/// setting that holds one, translated; `None` when it stays as it is. Only
/// absolute paths change, never relative paths, refspecs or URLs.
pub fn to_wsl_arg(
    previous: Option<&str>,
    arg: &str,
    distro: &str,
) -> Result<Option<String>, OtherDistroPath> {
    if let Some(path) = to_linux_path(arg, distro)? {
        return Ok(Some(path));
    }
    let Some((key, value)) = arg
        .split_once('=')
        .filter(|(key, _)| previous == Some("-c") || HOST_PATH_OPTIONS.contains(key))
    else {
        return Ok(None);
    };
    Ok(to_linux_path(value, distro)?.map(|mut path| {
        // Git joins `--prefix` and a name as they are.
        if value.ends_with(['/', '\\']) && !path.ends_with('/') {
            path.push('/');
        }
        format!("{key}={path}")
    }))
}

/// An environment value for Git in `distro`: an absolute Windows path, or one
/// in POSIX single quotes as a shell command such as `GIT_EDITOR` holds it.
pub fn to_wsl_env_value(value: &str, distro: &str) -> Result<Option<String>, OtherDistroPath> {
    if let Some(path) = to_linux_path(value, distro)? {
        return Ok(Some(path));
    }
    // `sh '<script>'` runs a script that has no executable bit.
    let (prefix, quoted) = match value.strip_prefix("sh ") {
        Some(quoted) => ("sh ", quoted),
        None => ("", value),
    };
    let Some(inner) = quoted
        .strip_prefix('\'')
        .and_then(|value| value.strip_suffix('\''))
    else {
        return Ok(None);
    };
    // Undo exactly shell_single_quote's encoding of an apostrophe in a
    // path. Never try to parse a multi-word shell command as a filename.
    let decoded;
    let inner = if inner.contains('\'') {
        decoded = inner.replace("'\"'\"'", "'");
        if crate::text_utils::shell_single_quote(&decoded) != quoted {
            return Ok(None);
        }
        &decoded
    } else {
        inner
    };
    Ok(to_linux_path(inner, distro)?
        .map(|path| format!("{prefix}{}", crate::text_utils::shell_single_quote(&path))))
}

/// A path Git in `distro` printed, as Windows opens it: `/mnt/c/x` → `C:\x`,
/// `/home/x` → `\\wsl.localhost\<distro>\home\x`. `None` for relative output,
/// which stays as it is.
pub fn from_wsl_output(path: &str, distro: &str) -> Option<String> {
    if !path.starts_with('/') {
        return None;
    }
    if let Some(rest) = path.strip_prefix("/mnt/") {
        let (drive, tail) = rest.split_once('/').unwrap_or((rest, ""));
        if drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic() {
            let drive = drive.to_ascii_uppercase();
            return Some(format!("{drive}:\\{}", tail.replace('/', "\\")));
        }
    }
    Some(share_path_text(distro, path))
}

fn share_path_text(distro: &str, linux_path: &str) -> String {
    let tail: String = linux_path
        .trim_start_matches('/')
        .chars()
        .map(|ch| if ch == '/' { '\\' } else { share_char(ch) })
        .collect();
    if tail.is_empty() {
        format!(r"\\{SHARE_HOST}\{distro}")
    } else {
        format!(r"\\{SHARE_HOST}\{distro}\{tail}")
    }
}

fn linux_join<'a>(parts: impl Iterator<Item = &'a str>) -> String {
    let mut path = String::new();
    for part in parts {
        path.push('/');
        path.push_str(part);
    }
    if path.is_empty() {
        path.push('/');
    }
    path
}

fn strip_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

/// `WSLENV` for a command that sets `names`: each forwarded Windows-to-Linux
/// only (`/u`), after the entries of `inherited` that remain. Inherited
/// `GIT_*`, `PATH` and `LC_ALL` entries are dropped, so a `GIT_DIR` left in
/// the user's `WSLENV` cannot point Git at another repository, and so are the
/// names the command sets or removes itself.
pub fn wslenv<'a>(
    names: impl IntoIterator<Item = &'a str>,
    removed: &[&str],
    inherited: Option<&str>,
) -> String {
    let names: Vec<&str> = names
        .into_iter()
        .filter(|name| !forwarding_excluded(name))
        .collect();
    let mut entries: Vec<String> = inherited
        .unwrap_or_default()
        .split(':')
        .filter(|entry| !entry.is_empty())
        .filter(|entry| {
            let name = entry.split('/').next().unwrap_or_default();
            !name.starts_with("GIT_")
                && !forwarding_excluded(name)
                && name != "LC_ALL"
                && !names.contains(&name)
                && !removed.contains(&name)
        })
        .map(str::to_owned)
        .collect();
    entries.extend(names.iter().map(|name| format!("{name}/u")));
    entries.join(":")
}

/// Never forwarded: a Windows `PATH` would hide Linux programs, and
/// `WSL_UTF8` is for `wsl.exe` itself.
fn forwarding_excluded(name: &str) -> bool {
    name.eq_ignore_ascii_case("PATH")
        || name.eq_ignore_ascii_case("WSLENV")
        || name.eq_ignore_ascii_case("WSL_UTF8")
}

/// `wsl.exe` writes its own messages in UTF-16LE. Their text, or `None` for
/// output that is not (Git's own messages are UTF-8).
pub fn decode_wsl_message(stderr: &[u8]) -> Option<String> {
    let bytes = stderr.strip_prefix(&[0xFF, 0xFE]).unwrap_or(stderr);
    if bytes.len() < 4 {
        return None;
    }
    let zeros = bytes
        .iter()
        .skip(1)
        .step_by(2)
        .filter(|&&byte| byte == 0)
        .count();
    if zeros * 2 < bytes.len() / 2 {
        return None;
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let text = String::from_utf16_lossy(&units);
    let text = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    (!text.is_empty()).then_some(text)
}

/// What a `wsl.exe` message says went wrong.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WslFailure {
    /// No distribution has that name.
    DistroNotFound,
    /// The program, usually Git, is not installed in the distribution.
    ProgramNotFound,
    /// WSL itself failed: the service is not running, or another error.
    Other,
}

pub fn classify_wsl_message(message: &str) -> WslFailure {
    let lower = message.to_ascii_lowercase();
    if lower.contains("wsl_e_distro_not_found") || lower.contains("no distribution with") {
        WslFailure::DistroNotFound
    } else if lower.contains("no such file or directory") || lower.contains("execvpe") {
        WslFailure::ProgramNotFound
    } else {
        WslFailure::Other
    }
}

/// `wsl.exe`'s own exit code when it could not start the program; Linux
/// programs cannot exit with it.
pub const WSL_FAILED: i32 = -1;

/// What `wsl.exe` itself said when a routed command failed before its
/// program ran, and whether it said so on stdout. `None` when the program
/// ran and failed on its own, whatever notice `wsl.exe` printed beside it:
/// only its exit code or an error it names says `wsl.exe` failed.
pub fn wsl_own_failure(
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
) -> Option<(String, bool)> {
    let own_exit = exit_code == Some(WSL_FAILED);
    let mut fallback = None;
    for (bytes, from_stdout) in [(stderr, false), (stdout, true)] {
        let text = decode_wsl_message(bytes)
            .unwrap_or_else(|| String::from_utf8_lossy(bytes).trim().to_owned());
        // Git may print filenames such as execvpe.txt and WSL_E_*. Look
        // for the diagnostic itself, in either encoding, even if a notice
        // on the other stream was the first text we saw.
        if text.lines().any(|line| {
            let line = line.trim_start();
            line.contains("Wsl/") && line.contains("/WSL_E_")
                || (line.starts_with('<') || line.starts_with("WSL ("))
                    && line.contains("WSL (")
                    && line.contains("ERROR:")
                    && line.contains("execvpe(")
        }) {
            return Some((text, from_stdout));
        }
        if own_exit && !text.is_empty() {
            fallback.get_or_insert((text, from_stdout));
        }
    }
    own_exit.then(|| fallback.unwrap_or_default())
}

/// The message GitComet shows for a failed `wsl.exe`, naming the distribution.
pub fn describe_wsl_failure(distro: &str, program: &str, message: &str) -> String {
    match classify_wsl_message(message) {
        WslFailure::DistroNotFound => format!(
            "The WSL distribution {distro} is not installed. Install it, or open the repository from a distribution that is."
        ),
        WslFailure::ProgramNotFound => format!(
            "{program} was not found in the WSL distribution {distro}. Install Git there, or choose the Linux Git in Repository Settings."
        ),
        WslFailure::Other => format!("WSL could not run Git in {distro}. {message}"),
    }
}

/// The tab label for a repository in a distribution.
pub fn display_label(location: &WslLocation) -> String {
    format!("WSL2 ({})", location.distro)
}

/// Linux Git programs chosen per repository, by the repository's share path.
fn git_programs() -> &'static RwLock<BTreeMap<String, String>> {
    static PROGRAMS: OnceLock<RwLock<BTreeMap<String, String>>> = OnceLock::new();
    PROGRAMS.get_or_init(Default::default)
}

/// Replaces the chosen Linux Git programs, as the session stores them: the
/// repository's share path to the program inside its distribution.
pub fn install_git_programs(programs: BTreeMap<String, String>) {
    let programs = programs
        .into_iter()
        .filter_map(|(path, program)| {
            let program = program.trim().to_owned();
            Some((program_key(&parse_wsl_path(&path)?), program)).filter(|(_, p)| !p.is_empty())
        })
        .collect();
    *git_programs()
        .write()
        .unwrap_or_else(|err| err.into_inner()) = programs;
}

/// Chooses (or with `None`, forgets) the Linux Git for one repository.
pub fn set_git_program(repository: &Path, program: Option<&str>) {
    let Some(location) = wsl_location(repository) else {
        return;
    };
    let mut programs = git_programs()
        .write()
        .unwrap_or_else(|err| err.into_inner());
    match program.map(str::trim).filter(|program| !program.is_empty()) {
        Some(program) => programs.insert(program_key(&location), program.to_owned()),
        None => programs.remove(&program_key(&location)),
    };
}

/// The Linux Git for a folder: the one chosen for the closest repository at
/// or above it, else `git` from the distribution's `PATH`.
pub fn git_program(location: &WslLocation) -> String {
    let programs = git_programs().read().unwrap_or_else(|err| err.into_inner());
    let key = program_key(location);
    programs
        .iter()
        .filter(|(root, _)| {
            key == **root
                || key
                    .strip_prefix(root.as_str())
                    .is_some_and(|rest| rest.starts_with('/') || root.ends_with('/'))
        })
        .max_by_key(|(root, _)| root.len())
        .map_or_else(|| "git".to_owned(), |(_, program)| program.clone())
}

/// The Linux Git chosen for exactly this repository folder, not inherited.
pub fn chosen_git_program(location: &WslLocation) -> Option<String> {
    let programs = git_programs().read().unwrap_or_else(|err| err.into_inner());
    programs.get(&program_key(location)).cloned()
}

fn program_key(location: &WslLocation) -> String {
    format!(
        "{}:{}",
        location.distro.to_ascii_lowercase(),
        location.linux_path
    )
}

/// The Git version found in each distribution, by distribution and program.
fn probed_versions() -> &'static RwLock<BTreeMap<(String, String), crate::process::GitVersion>> {
    static VERSIONS: OnceLock<RwLock<BTreeMap<(String, String), crate::process::GitVersion>>> =
        OnceLock::new();
    VERSIONS.get_or_init(Default::default)
}

/// The version an earlier probe found for `location`'s Git, if any. Only
/// successful probes are kept, so a Git installed after a failure is found.
pub fn probed_git_version(location: &WslLocation) -> Option<crate::process::GitVersion> {
    let key = (location.distro.to_ascii_lowercase(), git_program(location));
    probed_versions()
        .read()
        .unwrap_or_else(|err| err.into_inner())
        .get(&key)
        .copied()
}

pub fn record_git_version(location: &WslLocation, version: crate::process::GitVersion) {
    let key = (location.distro.to_ascii_lowercase(), git_program(location));
    probed_versions()
        .write()
        .unwrap_or_else(|err| err.into_inner())
        .insert(key, version);
}

/// The distributions whose Git is older than GitComet supports, with that
/// version, for the same notice an old Windows Git gets.
pub fn outdated_git_versions(
    locations: &[WslLocation],
) -> Vec<(String, crate::process::GitVersion)> {
    let mut outdated: Vec<_> = locations
        .iter()
        .filter_map(|location| {
            let version = probed_git_version(location)?;
            (!version.is_supported()).then(|| (location.distro.clone(), version))
        })
        .collect();
    outdated.sort();
    outdated.dedup();
    outdated
}

/// The distribution a command built by [`wsl_command`] runs in.
pub fn routed_distro(cmd: &Command) -> Option<String> {
    if !is_wsl_program(cmd.get_program()) {
        return None;
    }
    let mut args = cmd.get_args();
    (args.next()? == "-d")
        .then(|| args.next())
        .flatten()
        .and_then(OsStr::to_str)
        .map(str::to_owned)
}

pub fn is_routed(cmd: &Command) -> bool {
    routed_distro(cmd).is_some()
}

/// The arguments Git itself receives: a routed command's after its
/// `wsl.exe` prefix, so code that reads a Git command line (its subcommand,
/// a label) sees the same thing for routed and ordinary commands.
pub fn git_args(cmd: &Command) -> std::process::CommandArgs<'_> {
    let mut args = cmd.get_args();
    if is_routed(cmd) {
        for _ in 0..ROUTING_ARGS {
            args.next();
        }
    }
    args
}

/// Whether the command takes files on the computer or repository addresses
/// after `--`. Every other one takes names inside the repository there, and
/// Linux allows a file called `C:/notes.txt` or `key=C:/notes.txt`.
fn takes_host_paths_after_separator(cmd: &Command) -> bool {
    let Some((subcommand, mut args)) = crate::process::git_subcommand(cmd, false) else {
        return false;
    };
    match subcommand {
        "am" | "apply" | "clone" | "fetch" | "init" | "ls-remote" | "pull" | "push" | "remote"
        | "worktree" => true,
        "diff" => args.any(|arg| arg == "--no-index"),
        "submodule" => args.next().is_some_and(|arg| arg == "add"),
        _ => false,
    }
}

/// The Git program a command starts: the program inside the distribution
/// for a routed command.
pub fn git_program_of(cmd: &Command) -> &OsStr {
    if is_routed(cmd) {
        cmd.get_args()
            .nth(ROUTING_ARGS - 1)
            .unwrap_or(OsStr::new("git"))
    } else {
        cmd.get_program()
    }
}

/// Git run in `workdir` with `args`, ready to start: inside its distribution
/// when `workdir` is on the WSL share, with every path translated.
pub fn git_command_in<I, S>(workdir: &Path, args: I) -> Result<Command, OtherDistroPath>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut command = match routing_location(workdir) {
        Some(location) => {
            let mut command = wsl_git_command(&location);
            command.arg("-C").arg(workdir);
            command
        }
        None => {
            let mut command = crate::process::git_command();
            command.current_dir(workdir);
            command
        }
    };
    command.args(args);
    prepare_routed_command(command)
}

/// The path Windows opens for a slash-separated Git path in the working
/// tree at `workdir` on the WSL share; `None` elsewhere. The share shows a
/// Linux name with a character Windows forbids (`: * ? " < > |`) with that
/// character moved to U+F000 and up, so the path names it that way. The path
/// is verbatim (`\\?\UNC\…`), so a name ending in a dot or a space keeps it.
pub fn share_file_path(workdir: &Path, relative: &Path) -> Option<PathBuf> {
    wsl_location(workdir)?;
    let root = workdir.to_str()?.replace('/', "\\");
    let root = root
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| root.strip_prefix(r"\\"))?
        .trim_end_matches('\\');
    let mut full = format!(r"\\?\UNC\{root}");
    // A literal backslash in a Git path names U+F05C on the share.
    for component in relative.to_str()?.split('/') {
        match component {
            "" => continue,
            "." | ".." => return None,
            name => {
                full.push('\\');
                full.extend(name.chars().map(share_char));
            }
        }
    }
    Some(PathBuf::from(full))
}

/// How the WSL share shows a character Windows forbids in a file name.
fn share_char(ch: char) -> char {
    match ch {
        '\u{1}'..='\u{1f}' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => {
            char::from_u32(0xF000 + u32::from(ch)).unwrap_or(ch)
        }
        other => other,
    }
}

/// The Linux character the WSL share shows as `ch`: [`share_char`] undone.
fn linux_char(ch: char) -> char {
    match u32::from(ch).checked_sub(0xF000).and_then(char::from_u32) {
        Some(original) if share_char(original) == ch => original,
        _ => ch,
    }
}

/// Windows may open a WSL directory by its substitute name but fail to
/// query its final path. Resolve the prefix normally, then verify every
/// remaining directory without following a link.
pub fn canonicalize_directory(path: &Path) -> std::io::Result<PathBuf> {
    let result = path.canonicalize();
    #[cfg(windows)]
    if result
        .as_ref()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        && routing_location(path).is_some()
    {
        use std::os::windows::fs::MetadataExt;
        use std::path::Component;
        let mut components = path.components().peekable();
        let mut prefix = PathBuf::new();
        while let Some(part) = components.peek() {
            if part
                .as_os_str()
                .to_str()
                .is_some_and(|s| s.chars().any(|c| linux_char(c) != c))
            {
                break;
            }
            prefix.push(part.as_os_str());
            components.next();
        }
        if components.peek().is_none() {
            return result;
        }
        let mut resolved = prefix.canonicalize()?;
        for component in components {
            let Component::Normal(name) = component else {
                return result;
            };
            resolved.push(name);
            let meta = resolved.symlink_metadata()?;
            const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
            if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return result;
            }
        }
        return Ok(resolved);
    }
    result
}

/// Whether `path`, a file on the WSL share, is executable in its
/// distribution. Windows sees no Linux permissions over the share, so this
/// asks the distribution; `None` for a path that is not on the share. A
/// distribution that does not answer in time counts as executable: the
/// command that then uses the file reports the failure.
pub fn is_executable_in_distro(path: &Path) -> Option<bool> {
    let location = routing_location(path)?;
    let mut command = wsl_command(&location.distro, "test");
    command
        .arg("-x")
        .arg(&location.linux_path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let Ok(mut child) = command.spawn() else {
        return Some(false);
    };
    let deadline = crate::process::Deadline::after(crate::auth::askpass::git_command_timeout());
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.success()),
            Ok(None) => {
                let Some(remaining) = deadline.remaining() else {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Some(true);
                };
                std::thread::sleep(remaining.min(std::time::Duration::from_millis(10)));
            }
            Err(_) => return Some(false),
        }
    }
}

fn is_wsl_program(program: &OsStr) -> bool {
    Path::new(program)
        .file_name()
        .and_then(OsStr::to_str)
        .is_some_and(|name| name.eq_ignore_ascii_case(WSL_EXE))
}

/// The arguments [`wsl_command`] puts before the program's own.
const ROUTING_ARGS: usize = 6;

/// `wsl.exe -d <distro> --cd / --exec <program>`. `--cd /` keeps `wsl.exe`
/// from translating the current Windows folder, which is slow and warns;
/// `--exec` runs the program without a shell.
pub fn wsl_command(distro: &str, program: &str) -> Command {
    let mut command = crate::process::background_command(WSL_EXE);
    command.args(["-d", distro, "--cd", "/", "--exec", program]);
    // wsl.exe then writes its own messages in UTF-8, as Git does, so a
    // notice it prints beside Git's output stays readable.
    command.env("WSL_UTF8", "1");
    command
}

/// Git in `location`'s distribution, with the flags and messages language
/// every Git command gets.
pub fn wsl_git_command(location: &WslLocation) -> Command {
    let mut command = wsl_command(&location.distro, &git_program(location));
    crate::process::push_git_safety_flags(&mut command);
    command
}

/// Readies a routed command for starting: a copy with the absolute paths of
/// files on the computer translated, but no commit message and no name inside
/// the repository, then [`forward_environment`]. Other commands come back
/// unchanged. Done in the one place commands start, so no caller can pass a
/// Windows path to Git in a distribution; it runs before anything sets the
/// command's standard streams, which a copy cannot carry over.
pub fn prepare_routed_command(cmd: Command) -> Result<Command, OtherDistroPath> {
    let Some(distro) = routed_distro(&cmd) else {
        return Ok(cmd);
    };
    let mut routed = crate::process::background_command(cmd.get_program());
    let host_paths_last = takes_host_paths_after_separator(&cmd);
    let mut separated = false;
    let mut previous = None;
    for (ix, arg) in cmd.get_args().enumerate() {
        let text = arg.to_str().filter(|_| ix >= ROUTING_ARGS);
        let is_message = !separated && matches!(previous, Some("-m" | "--message"));
        let translated = match text {
            Some(text) if separated && host_paths_last => to_linux_path(text, &distro)?,
            Some(text) if !separated && !is_message => to_wsl_arg(previous, text, &distro)?,
            _ => None,
        };
        separated |= !is_message && text == Some("--");
        previous = text.filter(|_| !is_message);
        match translated {
            Some(text) => routed.arg(text),
            None => routed.arg(arg),
        };
    }
    for (name, value) in cmd.get_envs() {
        match value {
            Some(value) => routed.env(name, value),
            None => routed.env_remove(name),
        };
    }
    if let Some(dir) = cmd.get_current_dir() {
        routed.current_dir(dir);
    }
    forward_environment(&mut routed)?;
    Ok(routed)
}

/// Translates the path values a routed command sets and lists every variable
/// it sets in `WSLENV`, so they cross into the distribution. Call again after
/// setting more variables; each call recomputes `WSLENV` from them all.
pub fn forward_environment(cmd: &mut Command) -> Result<(), OtherDistroPath> {
    let Some(distro) = routed_distro(cmd) else {
        return Ok(());
    };
    let mut set: Vec<(OsString, OsString)> = Vec::new();
    let mut removed: Vec<OsString> = Vec::new();
    for (name, value) in cmd.get_envs() {
        if name == "WSLENV" {
            continue;
        }
        match value {
            Some(value) => set.push((name.to_owned(), value.to_owned())),
            None => removed.push(name.to_owned()),
        }
    }
    for (name, value) in &set {
        if let Some(text) = value.to_str()
            && let Some(translated) = to_wsl_env_value(text, &distro)?
        {
            cmd.env(name, translated);
        }
    }
    let names: Vec<&str> = set.iter().filter_map(|(name, _)| name.to_str()).collect();
    let removed: Vec<&str> = removed.iter().filter_map(|name| name.to_str()).collect();
    let inherited = std::env::var("WSLENV").ok();
    cmd.env("WSLENV", wslenv(names, &removed, inherited.as_deref()));
    Ok(())
}

#[cfg(test)]
mod tests;
