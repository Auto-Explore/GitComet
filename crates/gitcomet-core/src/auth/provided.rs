use super::askpass::PromptAuth;
use super::{AuthChallenge, AuthOutcome, GitAuthKind};
use crate::error::{Error, ErrorKind};
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, RwLock};

#[cfg(test)]
#[path = "provided_tests.rs"]
mod tests;

const CONFIG_COUNT_ENV: &str = "GIT_CONFIG_COUNT";
const SETTINGS_PER_CREDENTIAL: usize = 3;
const LOG_ENV: &str = "GITCOMET_PROVIDED_CREDENTIAL_LOG";
const USERNAME_ENV_PREFIX: &str = "GITCOMET_PROVIDED_USERNAME_";
const HELPER_ENV_PREFIX: &str = "GITCOMET_PROVIDED_HELPER_";
const SECRET_ENV_PREFIX: &str = "GITCOMET_PROVIDED_SECRET_";

const WORKING_TREE_WRITERS: [&str; 8] = [
    "checkout",
    "switch",
    "merge",
    "rebase",
    "cherry-pick",
    "revert",
    "am",
    "checkout-index",
];
const STASH_WRITERS: [&str; 4] = ["push", "pop", "apply", "branch"];
const RESET_MODES_WRITING_FILES: [&str; 3] = ["--hard", "--merge", "--keep"];
const RESTORE_STAGED: [&str; 2] = ["--staged", "-S"];
const RESTORE_WORKTREE: [&str; 2] = ["--worktree", "-W"];

/// Whether this invocation can write files into the working tree, and so
/// can make a smudge filter download them. Decided from the options too,
/// which end at `--`: `git worktree list` and `git stash store` only read or
/// write refs, and `git reset HEAD -- file` changes the index alone.
pub fn writes_the_working_tree(subcommand: &str, arguments: std::process::CommandArgs<'_>) -> bool {
    if WORKING_TREE_WRITERS.contains(&subcommand) {
        return true;
    }
    let options: Vec<&str> = arguments
        .filter_map(OsStr::to_str)
        .take_while(|argument| *argument != "--")
        .collect();
    let has = |wanted: &[&str]| options.iter().any(|option| wanted.contains(option));
    let verb = options
        .iter()
        .copied()
        .find(|option| !option.starts_with('-'));
    match subcommand {
        "reset" => has(&RESET_MODES_WRITING_FILES),
        "restore" => !has(&RESTORE_STAGED) || has(&RESTORE_WORKTREE),
        "stash" => verb.is_none_or(|verb| STASH_WRITERS.contains(&verb)),
        "worktree" => verb == Some("add"),
        "apply" => !has(&["--cached"]),
        "read-tree" => has(&["-u"]),
        _ => false,
    }
}

#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum GitCredentialTarget<'a> {
    Repository(&'a Path),
    Clone(&'a str),
}

#[non_exhaustive]
pub struct GitCredentialRequest<'a> {
    pub target: GitCredentialTarget<'a>,
    pub cancelled: &'a dyn Fn() -> bool,
}

impl<'a> GitCredentialRequest<'a> {
    pub fn new(target: GitCredentialTarget<'a>, cancelled: &'a dyn Fn() -> bool) -> Self {
        Self { target, cancelled }
    }

    pub fn is_cancelled(&self) -> bool {
        (self.cancelled)()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct GitCredentialAnswer {
    pub credentials: Vec<ProvidedGitCredential>,
    pub unavailable: Vec<String>,
}

impl GitCredentialAnswer {
    pub fn new(credentials: Vec<ProvidedGitCredential>) -> Self {
        Self {
            credentials,
            unavailable: Vec::new(),
        }
    }

    /// One sentence for each credential the extension should have had.
    pub fn with_unavailable(mut self, unavailable: Vec<String>) -> Self {
        self.unavailable = unavailable;
        self
    }
}

pub type GitCredentialProvider =
    Arc<dyn Fn(&GitCredentialRequest<'_>) -> GitCredentialAnswer + Send + Sync>;

static PROVIDER: RwLock<Option<GitCredentialProvider>> = RwLock::new(None);

pub fn install_git_credential_provider(provider: Option<GitCredentialProvider>) {
    *PROVIDER.write().unwrap_or_else(|e| e.into_inner()) = provider;
}

pub struct GitCredentialSource(GitCredentialProvider);

pub fn git_credential_source(
    cmd: &Command,
    uses_lfs: impl FnOnce() -> bool,
) -> Option<GitCredentialSource> {
    let provider = PROVIDER.read().unwrap_or_else(|e| e.into_inner()).clone()?;
    let (subcommand, arguments) = crate::process::git_subcommand(cmd, false)?;
    (crate::process::subcommand_reaches_a_server(subcommand)
        || (writes_the_working_tree(subcommand, arguments) && uses_lfs()))
    .then_some(GitCredentialSource(provider))
}

impl GitCredentialSource {
    pub fn provide(
        &self,
        cmd: &mut Command,
        request: &GitCredentialRequest<'_>,
        auth: Option<&PromptAuth>,
    ) -> Result<Option<ProvidedGitCredentials>, Error> {
        let answer = (self.0)(request);
        if request.is_cancelled() {
            return Err(Error::new(ErrorKind::Cancelled));
        }
        ProvidedGitCredentials::configure(cmd, answer, auth).map_err(|error| {
            let repository = match request.target {
                GitCredentialTarget::Repository(workdir) => Some(workdir),
                GitCredentialTarget::Clone(_) => None,
            };
            Error::from(error).with_context("provide Git credentials", repository)
        })
    }
}

pub struct ProvidedGitCredentials {
    log: Option<tempfile::TempPath>,
    offered: Vec<Offered>,
    unavailable: Vec<String>,
}

/// An address whose login a helper of this command prints.
struct Offered {
    address: String,
    /// The sentence of the provided credential that answers there. `None`
    /// where the login the user typed answers.
    provided_by: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HelperCall {
    Get,
    Erase,
}

impl ProvidedGitCredentials {
    /// Each credential answers through a helper of its own address. A login
    /// typed for that address answers there instead, so neither Git's
    /// wording of a prompt nor a stored login decides. Where the credential
    /// it was asked in place of is no longer provided, it gets a helper of
    /// its own, since Git never worded a prompt it could answer.
    fn configure(
        cmd: &mut Command,
        answer: GitCredentialAnswer,
        auth: Option<&PromptAuth>,
    ) -> std::io::Result<Option<Self>> {
        let typed = auth.and_then(TypedLogin::of).transpose()?;
        let mut logins: Vec<Login<'_>> = answer
            .credentials
            .into_iter()
            .map(|credential| {
                match typed
                    .as_ref()
                    .filter(|typed| same_address(&credential.url, &typed.address))
                {
                    Some(typed) => typed.at(credential.url),
                    None => Login {
                        offered: Offered {
                            address: credential.url,
                            provided_by: Some(credential.description),
                        },
                        username: credential.username.into(),
                        secret: credential.secret.into(),
                    },
                }
            })
            .collect();
        if let Some(typed) = typed.as_ref().filter(|typed| {
            typed.replaces_a_credential
                && names_a_git_credential_context(&typed.address)
                && !logins
                    .iter()
                    .any(|login| same_address(&login.offered.address, &typed.address))
        }) {
            logins.push(typed.at(typed.address.clone()));
        }
        // Where two addresses overlap the helper set last answers, so an
        // address goes after every one above it.
        logins.sort_by_key(|login| login.offered.address.trim_end_matches('/').len());
        let first = existing_setting_count(cmd);
        let offered: Vec<Offered> = logins
            .into_iter()
            .enumerate()
            .map(|(index, login)| {
                offer(cmd, first, index, &login);
                login.offered
            })
            .collect();
        if offered.is_empty() && answer.unavailable.is_empty() {
            return Ok(None);
        }
        let log = if offered.is_empty() {
            None
        } else {
            let settings = first + offered.len() * SETTINGS_PER_CREDENTIAL;
            cmd.env(CONFIG_COUNT_ENV, settings.to_string());
            let log = tempfile::NamedTempFile::new()?.into_temp_path();
            cmd.env(LOG_ENV, &log);
            Some(log)
        };
        Ok(Some(Self {
            log,
            offered,
            unavailable: answer.unavailable,
        }))
    }

    pub fn finish(
        &self,
        outcome: AuthOutcome,
        stdout: &[u8],
        stderr: &mut Vec<u8>,
        success: bool,
    ) -> AuthOutcome {
        if !failed_remotely(stdout, stderr, success) {
            return outcome;
        }
        let calls = self.helper_calls();
        let erased = |index: usize| calls.contains(&(HelperCall::Erase, index));
        let outcome = match outcome {
            AuthOutcome::NeedsInput(_) | AuthOutcome::Rejected(_) => outcome,
            other => calls
                .iter()
                .rev()
                .find(|(call, _)| *call == HelperCall::Erase)
                .and_then(|(_, index)| self.offered.get(*index))
                .map_or(other, |offered| {
                    AuthOutcome::Rejected(AuthChallenge::for_refused_credential(&offered.address))
                }),
        };
        let asked_at = match &outcome {
            AuthOutcome::NeedsInput(challenge) | AuthOutcome::Rejected(challenge) => {
                asked_address(challenge)
            }
            _ => None,
        };
        self.append_notes(stderr, &calls, |index, offered| {
            !(erased(index)
                && asked_at
                    .as_deref()
                    .is_some_and(|address| same_address(&offered.address, address)))
        });
        outcome
    }

    pub fn note_failure(&self, stdout: &[u8], stderr: &mut Vec<u8>, success: bool) {
        if failed_remotely(stdout, stderr, success) {
            self.append_notes(stderr, &self.helper_calls(), |_, _| true);
        }
    }

    fn append_notes(
        &self,
        stderr: &mut Vec<u8>,
        calls: &[(HelperCall, usize)],
        mentioned: impl Fn(usize, &Offered) -> bool,
    ) {
        let used = self
            .offered
            .iter()
            .enumerate()
            .filter(|(index, offered)| {
                calls.contains(&(HelperCall::Get, *index)) && mentioned(*index, offered)
            })
            .filter_map(|(_, offered)| offered.provided_by.as_deref());
        for note in used.chain(self.unavailable.iter().map(String::as_str)) {
            append_line(stderr, note);
        }
    }

    fn helper_calls(&self) -> Vec<(HelperCall, usize)> {
        let Some(log) = &self.log else {
            return Vec::new();
        };
        std::fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| {
                let mut words = line.splitn(3, ' ');
                let call = match words.next()? {
                    "get" => HelperCall::Get,
                    "erase" => HelperCall::Erase,
                    _ => return None,
                };
                Some((call, words.next()?.parse().ok()?))
            })
            .collect()
    }
}

fn failed_remotely(stdout: &[u8], stderr: &[u8], success: bool) -> bool {
    !success
        && ![stdout, stderr].into_iter().any(|output| {
            crate::error::git_output_reports_local_refusal(&String::from_utf8_lossy(output))
        })
}

fn append_line(stderr: &mut Vec<u8>, line: &str) {
    if line.is_empty() {
        return;
    }
    if !stderr.is_empty() && !stderr.ends_with(b"\n") {
        stderr.push(b'\n');
    }
    stderr.extend_from_slice(line.as_bytes());
    stderr.push(b'\n');
}

/// Sets the three settings that make the helper at `index` answer for the
/// login's address alone, and hands that helper the login.
fn offer(cmd: &mut Command, first_setting: usize, index: usize, login: &Login<'_>) {
    let context = format!("credential.{}", login.offered.address);
    let settings: [(String, String); SETTINGS_PER_CREDENTIAL] = [
        (format!("{context}.helper"), String::new()),
        (
            format!("{context}.helper"),
            format!(r#"!eval "${HELPER_ENV_PREFIX}{index}""#),
        ),
        (format!("{context}.useHttpPath"), "true".to_owned()),
    ];
    for (offset, (key, value)) in settings.into_iter().enumerate() {
        let place = first_setting + index * SETTINGS_PER_CREDENTIAL + offset;
        cmd.env(format!("GIT_CONFIG_KEY_{place}"), key);
        cmd.env(format!("GIT_CONFIG_VALUE_{place}"), value);
    }
    cmd.env(format!("{HELPER_ENV_PREFIX}{index}"), helper_script(index));
    cmd.env(format!("{USERNAME_ENV_PREFIX}{index}"), &*login.username);
    cmd.env(format!("{SECRET_ENV_PREFIX}{index}"), &*login.secret);
}

/// Prints the login until the server refuses it for the path asked about.
/// From then on it tells Git to quit there, since Git LFS before 3.8 asks
/// again after every refusal and would never end. Git's error for that
/// names the whole setting, so the setting only points at this script.
fn helper_script(index: usize) -> String {
    let read_path = r#"path=; while IFS= read -r line; do case "$line" in path=*) path="${line#path=}";; esac; done"#;
    let quit_where_refused = format!(
        r#"while IFS= read -r call; do if test "$call" = "erase {index} $path"; then echo quit=1; return; fi; done < "${LOG_ENV}""#
    );
    let print_login = format!(
        r#"printf 'username=%s\npassword=%s\n' "${USERNAME_ENV_PREFIX}{index}" "${SECRET_ENV_PREFIX}{index}""#
    );
    format!(
        r#"f() {{ {read_path}; echo "$1 {index} $path" >> "${LOG_ENV}"; if test "$1" = get; then {quit_where_refused}; {print_login}; fi; }}; f"#
    )
}

/// Keeps every credential helper the user configured out of `cmd`. A
/// provided credential still answers, since its settings come after this
/// one. One given with `git -c` would come last and turn it off too.
pub fn ask_no_configured_helper(cmd: &mut Command) {
    let place = existing_setting_count(cmd);
    cmd.env(format!("GIT_CONFIG_KEY_{place}"), "credential.helper");
    cmd.env(format!("GIT_CONFIG_VALUE_{place}"), "");
    cmd.env(CONFIG_COUNT_ENV, (place + 1).to_string());
}

fn existing_setting_count(cmd: &Command) -> usize {
    setting_count(cmd, std::env::var_os(CONFIG_COUNT_ENV))
}

/// `inherited` is this process's own count, which Git inside WSL never sees.
fn setting_count(cmd: &Command, inherited: Option<OsString>) -> usize {
    let set_on_the_command = cmd
        .get_envs()
        .find(|(name, _)| *name == OsStr::new(CONFIG_COUNT_ENV))
        .map(|(_, value)| value.map(OsStr::to_owned));
    set_on_the_command
        .unwrap_or_else(|| inherited.filter(|_| !crate::wsl::is_routed(cmd)))
        .and_then(|count| count.to_str()?.trim().parse().ok())
        .unwrap_or(0)
}

/// An address and the login its helper prints.
struct Login<'a> {
    offered: Offered,
    username: std::borrow::Cow<'a, str>,
    secret: std::borrow::Cow<'a, str>,
}

/// A user name and password the user typed, and the address asked for.
struct TypedLogin<'a> {
    address: String,
    /// Asked for in place of a provided credential the server refused, so
    /// Git worded no prompt that the prompt's own answer would reach.
    replaces_a_credential: bool,
    username: &'a str,
    secret: &'a str,
}

impl<'a> TypedLogin<'a> {
    /// This login as the answer at `address`.
    fn at(&self, address: String) -> Login<'a> {
        Login {
            offered: Offered {
                address,
                provided_by: None,
            },
            username: self.username.into(),
            secret: self.secret.into(),
        }
    }

    /// `None` for any other answer. A login that a helper cannot print on
    /// two lines is refused, since Git would read the rest as its own.
    fn of(auth: &'a PromptAuth) -> Option<std::io::Result<Self>> {
        let PromptAuth::Explicit(typed) = auth else {
            return None;
        };
        if typed.kind != GitAuthKind::UsernamePassword {
            return None;
        }
        let challenge = typed.challenge.as_ref()?;
        let address = asked_address(challenge)?;
        let username = typed.username.as_deref().filter(|name| !name.is_empty())?;
        Some(if is_one_line(username) && is_one_line(&typed.secret) {
            Ok(Self {
                address,
                replaces_a_credential: challenge.refused_credential_at.is_some(),
                username,
                secret: &typed.secret,
            })
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "a typed user name and password each have to fit on one line",
            ))
        })
    }
}

/// The address a login is asked for: the refused credential's own, or the
/// one Git's user name or password prompt names, without its user.
fn asked_address(challenge: &AuthChallenge) -> Option<String> {
    if let Some(address) = &challenge.refused_credential_at {
        return Some(address.clone());
    }
    let (scheme, host_and_path) = super::askpass::prompted_address_and_path(&challenge.prompt)?;
    Some(format!("{scheme}://{host_and_path}"))
}

#[derive(Clone, PartialEq, Eq)]
pub struct ProvidedGitCredential {
    url: String,
    username: String,
    secret: String,
    description: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum InvalidGitCredential {
    #[error(
        "a provided Git credential needs an http or https address with no login, query or fragment"
    )]
    Address,
    #[error("a provided Git credential needs a username on one line")]
    Username,
    #[error("a provided Git credential needs a secret on one line")]
    Secret,
    #[error("a provided Git credential's description has to fit on one line")]
    Description,
}

impl ProvidedGitCredential {
    pub fn new(
        url: impl Into<String>,
        username: impl Into<String>,
        secret: impl Into<String>,
        description: impl Into<String>,
    ) -> Result<Self, InvalidGitCredential> {
        let credential = Self {
            url: url.into(),
            username: username.into(),
            secret: secret.into(),
            description: description.into(),
        };
        if !names_a_git_credential_context(&credential.url) {
            return Err(InvalidGitCredential::Address);
        }
        if credential.username.is_empty() || !is_one_line(&credential.username) {
            return Err(InvalidGitCredential::Username);
        }
        if credential.secret.is_empty() || !is_one_line(&credential.secret) {
            return Err(InvalidGitCredential::Secret);
        }
        if !is_one_line(&credential.description) {
            return Err(InvalidGitCredential::Description);
        }
        Ok(credential)
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn description(&self) -> &str {
        &self.description
    }
}

impl std::fmt::Debug for ProvidedGitCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        const REDACTED: &str = "<redacted>";

        f.debug_struct("ProvidedGitCredential")
            .field("url", &self.url)
            .field("username", &REDACTED)
            .field("secret", &REDACTED)
            .field("description", &self.description)
            .finish()
    }
}

/// Whether two addresses are one. An address above another, such as its
/// host, is asked about for a repository that has no credential.
fn same_address(one: &str, other: &str) -> bool {
    one.trim_end_matches('/') == other.trim_end_matches('/')
}

fn is_one_line(value: &str) -> bool {
    !value.chars().any(char::is_control)
}

fn names_a_git_credential_context(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or_default();
    matches!(scheme, "http" | "https")
        && !authority.is_empty()
        && !authority.contains('@')
        && !url.contains(['?', '#'])
        && !url.chars().any(|ch| ch.is_control() || ch.is_whitespace())
}
