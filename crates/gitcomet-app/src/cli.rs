//! CLI argument parsing for gitcomet.
//!
//! Supports six modes:
//! - Default (no subcommand): open the full repository browser
//! - `difftool`: focused diff view, compatible with `git difftool`
//! - `mergetool`: focused merge view, compatible with `git mergetool`
//! - `setup`: configure git difftool/mergetool integration
//! - `uninstall`: remove gitcomet difftool/mergetool integration
//! - `extract-merge-fixtures`: generate real-world merge fixtures

use clap::builder::TypedValueParser as _;
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use gitcomet_core::merge::{ConfigValueSource, ConflictStyle, DEFAULT_MARKER_SIZE, DiffAlgorithm};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

mod compat;
mod git_config;

/// Exit codes aligned with Git expectations (see external_usage.md).
pub mod exit_code {
    /// User completed action and result persisted to output target.
    pub const SUCCESS: i32 = 0;
    /// User canceled or closed with unresolved result.
    pub const CANCELED: i32 = 1;
    /// Input/IO/internal error.
    pub const ERROR: i32 = 2;
}

// ── Raw CLI argument structs (clap) ──────────────────────────────────

// Name, version, and about text come from the product identity at runtime;
// see `cli_command`.
#[derive(Parser, Debug)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,

    /// Path to a git repository to open (default mode only).
    #[arg(global = false)]
    pub path: Option<PathBuf>,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Open a focused diff view (for use as git difftool).
    Difftool(DifftoolArgs),
    /// Open a focused merge view (for use as git mergetool).
    Mergetool(MergetoolArgs),
    /// Configure git to use this application as the global diff/merge tool.
    Setup(SetupArgs),
    /// Remove this application's diff/merge tool config entries.
    Uninstall(UninstallArgs),
    /// Extract non-trivial merge cases from git history as fixture files.
    ExtractMergeFixtures(ExtractMergeFixturesArgs),
}

#[derive(clap::Args, Debug, Default)]
pub struct DifftoolArgs {
    /// The two files or folders, instead of --local and --remote.
    #[arg(
        value_names = ["LOCAL", "REMOTE"],
        num_args = 2,
        conflicts_with_all = ["local", "remote"]
    )]
    pub paths: Vec<PathBuf>,
    /// Path to the local (left) file.
    #[arg(long)]
    pub local: Option<PathBuf>,
    /// Path to the remote (right) file.
    #[arg(long)]
    pub remote: Option<PathBuf>,
    /// Display name for the path being diffed.
    #[arg(long)]
    pub path: Option<String>,
    /// Label for the left pane.
    #[arg(long)]
    pub label_left: Option<String>,
    /// Label for the right pane.
    #[arg(long)]
    pub label_right: Option<String>,
    /// Open an interactive GPUI diff window instead of printing to stdout.
    #[arg(long)]
    pub gui: bool,
}

#[derive(clap::Args, Debug, Default)]
pub struct MergetoolArgs {
    /// The four files in the order that Perforce passes them, instead of
    /// --base, --remote, --local and --merged. An empty BASE stands for none.
    #[arg(
        value_names = ["BASE", "REMOTE", "LOCAL", "MERGED"],
        num_args = 4,
        value_parser = clap::builder::OsStringValueParser::new().map(PathBuf::from),
        conflicts_with_all = ["base", "remote", "local", "merged"]
    )]
    pub paths: Vec<PathBuf>,
    /// Path to the merged output file (required).
    ///
    /// Compatibility aliases:
    /// - `-o`
    /// - `--output`
    /// - `--out`
    #[arg(long, short = 'o', visible_aliases = ["output", "out"])]
    pub merged: Option<PathBuf>,
    /// Path to the local (ours) file (required).
    #[arg(long)]
    pub local: Option<PathBuf>,
    /// Path to the remote (theirs) file (required).
    #[arg(long)]
    pub remote: Option<PathBuf>,
    /// Path to the base (common ancestor) file; optional for add/add conflicts.
    #[arg(long)]
    pub base: Option<PathBuf>,
    /// Label for the base pane.
    ///
    /// Compatibility alias: `--L1` (KDiff3-style).
    #[arg(long, visible_alias = "L1")]
    pub label_base: Option<String>,
    /// Label for the local pane.
    ///
    /// Compatibility alias: `--L2` (KDiff3-style).
    #[arg(long, visible_alias = "L2")]
    pub label_local: Option<String>,
    /// Label for the remote pane.
    ///
    /// Compatibility alias: `--L3` (KDiff3-style).
    #[arg(long, visible_alias = "L3")]
    pub label_remote: Option<String>,
    /// Conflict marker style: merge (default), diff3, or zdiff3.
    #[arg(long, value_name = "STYLE")]
    pub conflict_style: Option<String>,
    /// Diff algorithm: myers (default) or histogram.
    #[arg(long, value_name = "ALGORITHM")]
    pub diff_algorithm: Option<String>,
    /// Conflict marker width (must be > 0). Default: 7.
    #[arg(long, value_name = "N")]
    pub marker_size: Option<usize>,
    /// Auto-resolve mode: attempt to resolve all conflicts automatically.
    ///
    /// When enabled, the mergetool applies heuristic passes after the initial
    /// 3-way merge: identical-side detection, single-side-change detection,
    /// whitespace-only normalization, and subchunk splitting. If ALL conflicts
    /// are resolved, exits 0 with clean output. If any remain, writes conflict
    /// markers and exits 1 as usual.
    ///
    /// For best results, combine with `--conflict-style diff3` or `zdiff3`
    /// to provide base content for heuristic resolution.
    ///
    /// With `--gui` the file is only written when nothing is left to decide.
    /// Otherwise the window opens.
    ///
    /// Compatibility alias: `--auto-merge` (Meld-style).
    #[arg(long, visible_alias = "auto-merge")]
    pub auto: bool,
    #[arg(
        long,
        help = "Resolve the worktree conflict at --merged interactively. With --auto only if it cannot be resolved without a choice. Omit the headless options --marker-size, --conflict-style and --diff-algorithm."
    )]
    pub gui: bool,
}

impl DifftoolArgs {
    /// The same arguments, with every path under its name.
    fn named(mut self) -> Self {
        if let Ok([local, remote]) = <[PathBuf; 2]>::try_from(std::mem::take(&mut self.paths)) {
            (self.local, self.remote) = (Some(local), Some(remote));
        }
        self
    }
}

impl MergetoolArgs {
    /// The same arguments, with every path under its name.
    fn named(mut self) -> Self {
        if let Ok(paths) = <[PathBuf; 4]>::try_from(std::mem::take(&mut self.paths)) {
            [self.base, self.remote, self.local, self.merged] = paths.map(Some);
        }
        self
    }
}

// ── Validated configuration types ────────────────────────────────────

/// Validated difftool configuration ready for the UI layer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DifftoolConfig {
    pub local: PathBuf,
    pub remote: PathBuf,
    pub display_path: Option<String>,
    pub label_left: Option<String>,
    pub label_right: Option<String>,
    pub gui: bool,
}

/// Validated mergetool configuration ready for the UI layer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MergetoolConfig {
    pub merged: PathBuf,
    pub local: PathBuf,
    pub remote: PathBuf,
    pub base: Option<PathBuf>,
    pub label_base: Option<String>,
    pub label_local: Option<String>,
    pub label_remote: Option<String>,
    pub conflict_style: ConflictStyle,
    pub diff_algorithm: DiffAlgorithm,
    pub marker_size: usize,
    pub auto: bool,
    pub gui: bool,
}

#[derive(clap::Args, Debug)]
pub struct SetupArgs {
    /// Only print the git config commands without running them.
    #[arg(long)]
    pub dry_run: bool,
    /// Apply config to the local repository instead of global.
    #[arg(long)]
    pub local: bool,
}

#[derive(clap::Args, Debug)]
pub struct UninstallArgs {
    /// Only print the git config commands that would be run.
    #[arg(long)]
    pub dry_run: bool,
    /// Remove config from the local repository instead of global.
    #[arg(long)]
    pub local: bool,
}

#[derive(clap::Args, Debug)]
pub struct ExtractMergeFixturesArgs {
    /// Repository to scan for merge commits (default: current directory).
    #[arg(long, default_value = ".")]
    pub repo: PathBuf,
    /// Destination directory for generated fixture files.
    #[arg(long)]
    pub out: PathBuf,
    /// Maximum number of merge commits to scan.
    #[arg(long, default_value_t = 20)]
    pub max_merges: usize,
    /// Maximum number of files extracted per merge commit.
    #[arg(long, default_value_t = 5)]
    pub max_files_per_merge: usize,
}

/// Validated extraction configuration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExtractMergeFixturesConfig {
    pub repo: PathBuf,
    pub output_dir: PathBuf,
    pub max_merges: usize,
    pub max_files_per_merge: usize,
}

/// Which mode the application was launched in.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum AppMode {
    /// Full repository browser (default).
    Browser { path: Option<PathBuf> },
    /// Focused diff view.
    Difftool(DifftoolConfig),
    /// Focused merge view.
    Mergetool(MergetoolConfig),
    /// Write git config for difftool/mergetool integration.
    Setup { dry_run: bool, local: bool },
    /// Remove this application's difftool/mergetool integration.
    Uninstall { dry_run: bool, local: bool },
    /// Generate merge fixtures from repository history.
    ExtractMergeFixtures(ExtractMergeFixturesConfig),
}

/// What the command line asked for.
// Built once at startup, so boxing the mode would buy nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum CliOutcome {
    /// Run a mode.
    Run(AppMode),
    /// `--help`, `--version`, or `help`: print and exit without running a mode.
    Inform(Informational),
}

pub(crate) struct ParsedLaunch {
    pub(crate) outcome: CliOutcome,
    pub(crate) foreground: bool,
    pub(crate) startup_socket: Option<PathBuf>,
}

pub(crate) fn foreground_requested(flag: bool, value: Option<OsString>) -> Result<bool, String> {
    if flag {
        return Ok(true);
    }
    let Some(value) = value else {
        return Ok(cfg!(debug_assertions));
    };
    match value
        .to_str()
        .map(|value| value.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("") => Ok(cfg!(debug_assertions)),
        Some("0" | "false") => Ok(false),
        Some("1" | "true") => Ok(true),
        _ => Err("Invalid GITCOMET_FOREGROUND value: expected 1/true or 0/false.".into()),
    }
}

/// Help or version text, printed the way clap would print it.
#[derive(Debug)]
pub struct Informational(clap::Error);

impl Informational {
    pub fn text(&self) -> String {
        self.0.render().to_string()
    }

    /// Prints to stdout, styled when stdout is a terminal.
    pub fn print(&self) -> std::io::Result<()> {
        self.0.print()
    }

    pub fn exit_code(&self) -> i32 {
        self.0.exit_code()
    }
}

/// The hidden option, without its leading `--`, that hands a detached
/// browser its launcher's startup socket.
pub(crate) const STARTUP_SOCKET_OPTION: &str = "__gitcomet-startup-socket";

/// The clap command, named and versioned after the running product.
pub(crate) fn cli_command(about: &str) -> clap::Command {
    let identity = gitcomet_core::identity::current();
    let name = identity.executable_name().to_owned();
    Cli::command()
        .arg(
            clap::Arg::new("startup_socket")
                .long(STARTUP_SOCKET_OPTION)
                .value_parser(clap::value_parser!(PathBuf))
                .hide(true),
        )
        .arg(
            clap::Arg::new("foreground")
                .long("foreground")
                .action(clap::ArgAction::SetTrue)
                .help("Keep the browser attached to this terminal (default mode only)"),
        )
        .name(name.clone())
        .version(identity.version().to_owned())
        .about(about.to_owned())
        .mut_subcommand("setup", |command| {
            command.about(format!(
                "Configure git to use {name} as the global diff/merge tool."
            ))
        })
        .mut_subcommand("uninstall", |command| {
            command.about(format!("Remove {name} diff/merge tool config entries."))
        })
}

/// About text for GitComet's command line.
pub const DEFAULT_ABOUT: &str = "Git GUI built with GPUI";

// ── Environment lookup trait for testability ─────────────────────────

/// Abstraction over environment variable lookup. Production code uses
/// `ProcessEnv`; tests supply a closure-based implementation to avoid
/// calling the unsafe `set_var`/`remove_var` in edition 2024.
trait EnvLookup {
    fn var_os(&self, key: &str) -> Option<OsString>;
    fn var(&self, key: &str) -> Option<String> {
        self.var_os(key).and_then(|v| v.into_string().ok())
    }
}

/// Reads environment variables from the actual process environment.
struct ProcessEnv;

impl EnvLookup for ProcessEnv {
    fn var_os(&self, key: &str) -> Option<OsString> {
        std::env::var_os(key)
    }
}

// ── Resolution + validation ──────────────────────────────────────────

/// Resolve a path from an explicit flag, falling back to an environment
/// variable. Returns `None` if neither is set.
fn resolve_path(flag: Option<PathBuf>, env_key: &str, env: &dyn EnvLookup) -> Option<PathBuf> {
    flag.or_else(|| env.var_os(env_key).map(PathBuf::from))
}

fn is_empty_path(path: &Path) -> bool {
    path.as_os_str().is_empty()
}

fn require_non_empty_path(path: PathBuf, label: &str) -> Result<PathBuf, String> {
    if is_empty_path(&path) {
        return Err(format!(
            "Invalid {label} path: value is empty. Use a non-empty path."
        ));
    }
    Ok(path)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DifftoolInputKind {
    Directory,
    FileLike,
}

impl DifftoolInputKind {
    pub(crate) fn display_name(self) -> &'static str {
        match self {
            DifftoolInputKind::Directory => "directory",
            DifftoolInputKind::FileLike => "file",
        }
    }
}

/// Result of probing a filesystem path, distinguishing regular files, directories,
/// symlinks, and absent paths without repeating metadata lookup logic.
enum ResolvedPathKind {
    File,
    Directory,
    /// Exists but is neither file nor directory (e.g. socket, FIFO).
    /// `is_symlink` is true when the path itself is a symlink to such an entry.
    Special {
        is_symlink: bool,
    },
    /// Symlink whose target does not exist.
    BrokenSymlink,
    /// Path does not exist (not even as a symlink).
    NotFound,
    /// Failed to read metadata.
    Error(std::io::Error),
}

/// Probe a filesystem path once, returning a high-level classification.
/// Follows symlinks via `fs::metadata` first, then falls back to
/// `fs::symlink_metadata` when the target is missing or special.
fn classify_path(path: &Path) -> ResolvedPathKind {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => ResolvedPathKind::File,
        Ok(meta) if meta.is_dir() => ResolvedPathKind::Directory,
        Ok(_) => {
            let is_symlink = std::fs::symlink_metadata(path)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false);
            ResolvedPathKind::Special { is_symlink }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            match std::fs::symlink_metadata(path) {
                Ok(m) if m.file_type().is_symlink() => ResolvedPathKind::BrokenSymlink,
                Ok(m) if m.is_dir() => ResolvedPathKind::Directory,
                Ok(m) if m.is_file() => ResolvedPathKind::File,
                Ok(_) => ResolvedPathKind::Special { is_symlink: false },
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => ResolvedPathKind::NotFound,
                Err(e) => ResolvedPathKind::Error(e),
            }
        }
        Err(e) => ResolvedPathKind::Error(e),
    }
}

/// Classify a difftool path as directory or file-like.
///
/// Symlink handling rules:
/// - symlink to directory => directory
/// - symlink to file => file-like
/// - broken symlink => file-like (for symlink conflict diffs)
pub(crate) fn classify_difftool_input(
    path: &Path,
    role_name: &str,
) -> Result<DifftoolInputKind, String> {
    match classify_path(path) {
        ResolvedPathKind::File | ResolvedPathKind::BrokenSymlink => Ok(DifftoolInputKind::FileLike),
        ResolvedPathKind::Directory => Ok(DifftoolInputKind::Directory),
        ResolvedPathKind::Special { is_symlink: true } => Err(format!(
            "{role_name} path symlink target must resolve to a regular file or directory: {}",
            path.display()
        )),
        ResolvedPathKind::Special { is_symlink: false } => Err(format!(
            "{role_name} path must be a regular file or directory: {}",
            path.display()
        )),
        ResolvedPathKind::NotFound => Err(format!(
            "{role_name} path does not exist: {}",
            path.display()
        )),
        ResolvedPathKind::Error(e) => Err(format!(
            "Failed to read metadata for {role_name} path {}: {e}",
            path.display()
        )),
    }
}

fn validate_regular_file_path(path: &Path, role_name: &str) -> Result<(), String> {
    let metadata = std::fs::metadata(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!("{role_name} path does not exist: {}", path.display())
        } else {
            format!(
                "Failed to read metadata for {role_name} path {}: {e}",
                path.display()
            )
        }
    })?;

    if metadata.is_file() {
        Ok(())
    } else if metadata.is_dir() {
        Err(format!(
            "{role_name} path must be a file, not a directory: {}",
            path.display()
        ))
    } else {
        Err(format!(
            "{role_name} path must be a regular file: {}",
            path.display()
        ))
    }
}

struct MergetoolPathArgs {
    merged: Option<PathBuf>,
    local: Option<PathBuf>,
    remote: Option<PathBuf>,
    base: Option<PathBuf>,
}

struct ResolvedMergetoolPaths {
    merged: PathBuf,
    local: PathBuf,
    remote: PathBuf,
    base: Option<PathBuf>,
}

fn resolve_required_mergetool_path(
    flag: Option<PathBuf>,
    flag_name: &'static str,
    env_key: &'static str,
    env: &dyn EnvLookup,
) -> Result<PathBuf, String> {
    let path = resolve_path(flag, env_key, env).ok_or_else(|| {
        format!("Missing required input: --{flag_name} flag or {env_key} environment variable")
    })?;
    require_non_empty_path(path, flag_name)
}

fn resolve_optional_base_path(base: Option<PathBuf>, env: &dyn EnvLookup) -> Option<PathBuf> {
    // Treat an empty BASE value as "no base" for compatibility with
    // shell-expanded custom tool commands like `--base "$BASE"`.
    match resolve_path(base, "BASE", env) {
        Some(path) if is_empty_path(&path) => None,
        other => other,
    }
}

fn resolve_and_validate_mergetool_paths(
    args: MergetoolPathArgs,
    env: &dyn EnvLookup,
) -> Result<ResolvedMergetoolPaths, String> {
    let paths = ResolvedMergetoolPaths {
        merged: resolve_required_mergetool_path(args.merged, "merged", "MERGED", env)?,
        local: resolve_required_mergetool_path(args.local, "local", "LOCAL", env)?,
        remote: resolve_required_mergetool_path(args.remote, "remote", "REMOTE", env)?,
        base: resolve_optional_base_path(args.base, env),
    };

    // MERGED is an output target and may not exist yet (e.g. standalone
    // --output/--out usage). If it already exists, it must resolve to a
    // regular file target.
    validate_existing_merged_output_path(&paths.merged)?;
    validate_regular_file_path(&paths.local, "Local")?;
    validate_regular_file_path(&paths.remote, "Remote")?;

    // Base is allowed to be missing (add/add conflicts have no base).
    // But if explicitly provided, it must resolve to a regular file.
    if let Some(base_path) = paths.base.as_deref() {
        validate_regular_file_path(base_path, "Base")?;
    }

    Ok(paths)
}

pub(crate) fn validate_existing_merged_output_path(path: &Path) -> Result<(), String> {
    let last = path
        .as_os_str()
        .as_encoded_bytes()
        .rsplit(|byte| std::path::is_separator(char::from(*byte)))
        .next();
    if matches!(last, None | Some(b"" | b"." | b"..")) {
        return Err(format!(
            "Merged path must be a file path: {}",
            path.display()
        ));
    }
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(()),
        Ok(meta) if meta.is_symlink() => Err(format!(
            "Merged path cannot be a symbolic link: {}",
            path.display()
        )),
        Ok(meta) if meta.is_dir() => Err(format!(
            "Merged path must be a file path, not a directory: {}",
            path.display()
        )),
        Ok(_) => Err(format!(
            "Merged path must be a regular file path: {}",
            path.display()
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "Failed to read metadata for merged path {}: {error}",
            path.display()
        )),
    }
}

/// Resolve and validate difftool arguments.
///
/// Priority: explicit `--local`/`--remote` flags, then `LOCAL`/`REMOTE` env vars.
/// Both local and remote must resolve to existing files or directories.
fn resolve_difftool_with_env(
    args: DifftoolArgs,
    env: &dyn EnvLookup,
) -> Result<DifftoolConfig, String> {
    let local = require_non_empty_path(
        resolve_path(args.local, "LOCAL", env)
            .ok_or("Missing required input: --local flag or LOCAL environment variable")?,
        "local",
    )?;

    let remote = require_non_empty_path(
        resolve_path(args.remote, "REMOTE", env)
            .ok_or("Missing required input: --remote flag or REMOTE environment variable")?,
        "remote",
    )?;

    let local_kind = classify_difftool_input(&local, "Local")?;
    let remote_kind = classify_difftool_input(&remote, "Remote")?;
    if local_kind != remote_kind {
        return Err(format!(
            "Difftool input kind mismatch: local is a {} and remote is a {}. Use two files or two directories.",
            local_kind.display_name(),
            remote_kind.display_name(),
        ));
    }

    // Display path: flag > MERGED env > BASE env (git difftool compat) > None.
    // Git custom difftool contracts historically pass MERGED and/or BASE as
    // optional compatibility variables; prefer MERGED when both are present.
    let display_path = args.path.filter(|value| !value.is_empty()).or_else(|| {
        env.var("MERGED")
            .filter(|value| !value.is_empty())
            .or_else(|| env.var("BASE").filter(|value| !value.is_empty()))
    });

    Ok(DifftoolConfig {
        local,
        remote,
        display_path,
        label_left: args.label_left,
        label_right: args.label_right,
        gui: args.gui,
    })
}

fn parse_marker_size(marker_size: Option<usize>) -> Result<usize, String> {
    match marker_size {
        None => Ok(DEFAULT_MARKER_SIZE),
        Some(0) => Err("Invalid marker size '0': expected a positive integer.".to_string()),
        Some(value) => Ok(value),
    }
}

fn parse_conflict_style(value: Option<&str>) -> Result<ConflictStyle, String> {
    match value {
        None => Ok(ConflictStyle::Merge),
        Some(raw) => gitcomet_core::merge::parse_conflict_style(ConfigValueSource::Cli, raw)
            .ok_or_else(|| {
                format!("Unknown conflict style '{raw}': expected merge, diff3, or zdiff3")
            }),
    }
}

fn parse_diff_algorithm(value: Option<&str>) -> Result<DiffAlgorithm, String> {
    match value {
        None => Ok(DiffAlgorithm::Myers),
        Some(raw) => gitcomet_core::merge::parse_diff_algorithm(ConfigValueSource::Cli, raw)
            .ok_or_else(|| format!("Unknown diff algorithm '{raw}': expected myers or histogram")),
    }
}

/// Resolve and validate mergetool arguments.
///
/// Priority: explicit flags, then env vars (MERGED, LOCAL, REMOTE, BASE).
/// merged, local, and remote are required. base is optional.
fn resolve_mergetool_with_env(
    args: MergetoolArgs,
    env: &dyn EnvLookup,
) -> Result<MergetoolConfig, String> {
    let MergetoolArgs {
        paths: _,
        merged,
        local,
        remote,
        base,
        label_base,
        label_local,
        label_remote,
        conflict_style,
        diff_algorithm,
        marker_size,
        auto,
        gui,
    } = args;
    if gui {
        let headless = [
            (marker_size.is_some(), "--marker-size"),
            (conflict_style.is_some(), "--conflict-style"),
            (diff_algorithm.is_some(), "--diff-algorithm"),
        ];
        if let Some((_, option)) = headless.into_iter().find(|(explicit, _)| *explicit) {
            return Err(format!(
                "{option} is a headless mergetool option and cannot be used with --gui"
            ));
        }
    }
    let marker_size = parse_marker_size(marker_size)?;
    let ResolvedMergetoolPaths {
        merged,
        local,
        remote,
        base,
    } = resolve_and_validate_mergetool_paths(
        MergetoolPathArgs {
            merged,
            local,
            remote,
            base,
        },
        env,
    )?;
    let conflict_style = parse_conflict_style(conflict_style.as_deref())?;
    let diff_algorithm = parse_diff_algorithm(diff_algorithm.as_deref())?;

    Ok(MergetoolConfig {
        merged,
        local,
        remote,
        base,
        label_base,
        label_local,
        label_remote,
        conflict_style,
        diff_algorithm,
        marker_size,
        auto,
        gui,
    })
}

// ── Git config fallback ──────────────────────────────────────────────

/// Internal: resolve mergetool args with both env and git config fallback.
fn resolve_mergetool_with_config(
    args: MergetoolArgs,
    env: &dyn EnvLookup,
    git_config: &dyn Fn(&str) -> Option<String>,
) -> Result<MergetoolConfig, String> {
    git_config::resolve_mergetool_with_config(args, env, git_config)
}

fn resolve_extract_merge_fixtures(
    args: ExtractMergeFixturesArgs,
) -> Result<ExtractMergeFixturesConfig, String> {
    let repo = require_non_empty_path(args.repo, "repository")?;
    let output_dir = require_non_empty_path(args.out, "output directory")?;

    if args.max_merges == 0 {
        return Err("Invalid --max-merges value '0': expected a positive integer.".to_string());
    }
    if args.max_files_per_merge == 0 {
        return Err(
            "Invalid --max-files-per-merge value '0': expected a positive integer.".to_string(),
        );
    }

    Ok(ExtractMergeFixturesConfig {
        repo,
        output_dir,
        max_merges: args.max_merges,
        max_files_per_merge: args.max_files_per_merge,
    })
}

fn parse_compat_external_mode_with_config(
    raw_args: &[OsString],
    env: &dyn EnvLookup,
    git_config: &dyn Fn(&str) -> Option<String>,
) -> Result<Option<AppMode>, String> {
    compat::parse_compat_external_mode_with_config(raw_args, env, git_config)
}

fn normalize_empty_mergetool_base_arg(args: &[OsString]) -> Vec<OsString> {
    compat::normalize_empty_mergetool_base_arg(args)
}

fn parse_app_mode_from_args_env_and_config(
    args: Vec<OsString>,
    env: &dyn EnvLookup,
    git_config: &dyn Fn(&str) -> Option<String>,
    about: &str,
) -> Result<CliOutcome, String> {
    parse_launch_from_args_env_and_config(args, env, git_config, about).map(|parsed| parsed.outcome)
}

fn parse_launch_from_args_env_and_config(
    args: Vec<OsString>,
    env: &dyn EnvLookup,
    git_config: &dyn Fn(&str) -> Option<String>,
    about: &str,
) -> Result<ParsedLaunch, String> {
    let normalized_args = normalize_empty_mergetool_base_arg(&args);

    let parsed = cli_command(about)
        .try_get_matches_from(normalized_args.iter())
        .and_then(|matches| {
            Cli::from_arg_matches(&matches).map(|cli| {
                (
                    cli,
                    matches.get_flag("foreground"),
                    matches.get_one::<PathBuf>("startup_socket").cloned(),
                )
            })
        });
    match parsed {
        Ok((cli, foreground, startup_socket)) => match cli.command {
            None => Ok(AppMode::Browser { path: cli.path }),
            Some(Command::Difftool(args)) => {
                resolve_difftool_with_env(args.named(), env).map(AppMode::Difftool)
            }
            Some(Command::Mergetool(args)) => {
                resolve_mergetool_with_config(args.named(), env, git_config).map(AppMode::Mergetool)
            }
            Some(Command::Setup(args)) => Ok(AppMode::Setup {
                dry_run: args.dry_run,
                local: args.local,
            }),
            Some(Command::Uninstall(args)) => Ok(AppMode::Uninstall {
                dry_run: args.dry_run,
                local: args.local,
            }),
            Some(Command::ExtractMergeFixtures(args)) => {
                resolve_extract_merge_fixtures(args).map(AppMode::ExtractMergeFixtures)
            }
        }
        .map(|mode| ParsedLaunch {
            outcome: CliOutcome::Run(mode),
            foreground,
            startup_socket,
        }),
        Err(clap_err) => {
            // --help and --version are informational, not errors: they must
            // not fall through to the compat parser and exit 2.
            use clap::error::ErrorKind;
            if matches!(
                clap_err.kind(),
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
            ) {
                return Ok(ParsedLaunch {
                    outcome: CliOutcome::Inform(Informational(clap_err)),
                    foreground: false,
                    startup_socket: None,
                });
            }

            let compat_args = normalized_args.get(1..).unwrap_or_default();
            // After the name of a command clap knows best what is wrong.
            let names_command = compat_args.first().is_some_and(|first| {
                let command = cli_command(about);
                command.get_subcommands().any(|own| first == own.get_name())
            });
            if !names_command
                && let Some(mode) =
                    parse_compat_external_mode_with_config(compat_args, env, git_config)?
            {
                return Ok(ParsedLaunch {
                    outcome: CliOutcome::Run(mode),
                    foreground: false,
                    startup_socket: None,
                });
            }
            Err(clap_err.to_string())
        }
    }
}

pub(crate) fn parse_launch(args: Vec<OsString>, about: &str) -> Result<ParsedLaunch, String> {
    parse_launch_from_args_env_and_config(args, &ProcessEnv, &|_| None, about)
}

fn parse_app_mode_from_args_and_env(
    args: Vec<OsString>,
    env: &dyn EnvLookup,
    about: &str,
) -> Result<CliOutcome, String> {
    // Use only repo-scoped lookups resolved from mergetool file paths.
    parse_app_mode_from_args_env_and_config(args, env, &|_| None, about)
}

/// Parses `args` (including the program name) into a mode or help/version text.
pub fn parse_cli(args: Vec<OsString>, about: &str) -> Result<CliOutcome, String> {
    parse_app_mode_from_args_and_env(args, &ProcessEnv, about)
}

#[cfg(test)]
mod tests;
