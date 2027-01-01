use super::askpass::PromptAuth;
use super::{AuthChallenge, AuthOutcome, GitAuthKind};
use crate::error::{Error, ErrorKind};
use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, RwLock};

#[cfg(test)]
#[path = "provided_tests.rs"]
mod tests;

const CONFIG_COUNT_ENV: &str = "GIT_CONFIG_COUNT";
const LOG_ENV: &str = "GITCOMET_PROVIDED_CREDENTIAL_LOG";
const USERNAME_ENV_PREFIX: &str = "GITCOMET_PROVIDED_USERNAME_";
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
pub enum GitCredentialTarget<'a> {
    Repository(&'a Path),
    Clone(&'a str),
}

pub struct GitCredentialRequest<'a> {
    pub target: GitCredentialTarget<'a>,
    pub cancelled: &'a dyn Fn() -> bool,
}

impl GitCredentialRequest<'_> {
    pub fn is_cancelled(&self) -> bool {
        (self.cancelled)()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitCredentialAnswer {
    pub credentials: Vec<ProvidedGitCredential>,
    pub unavailable: Vec<String>,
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
    credentials: Vec<ProvidedGitCredential>,
    unavailable: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HelperCall {
    Get,
    Erase,
}

impl ProvidedGitCredentials {
    fn configure(
        cmd: &mut Command,
        answer: GitCredentialAnswer,
        auth: Option<&PromptAuth>,
    ) -> std::io::Result<Option<Self>> {
        let typed = auth.and_then(typed_login_address);
        let mut settings = Vec::new();
        let mut credentials = Vec::new();
        for credential in answer.credentials {
            let context = format!("credential.{}", credential.url);
            settings.push((format!("{context}.helper"), String::new()));
            let replaced_by = typed
                .as_ref()
                .filter(|typed| typed.host == credential.host());
            let prompts_with_path = match replaced_by {
                Some(typed) => typed.names_a_path,
                None => {
                    let index = credentials.len();
                    settings.push((format!("{context}.helper"), helper(index)));
                    cmd.env(
                        format!("{USERNAME_ENV_PREFIX}{index}"),
                        &credential.username,
                    );
                    cmd.env(format!("{SECRET_ENV_PREFIX}{index}"), &credential.secret);
                    credentials.push(credential);
                    true
                }
            };
            settings.push((
                format!("{context}.useHttpPath"),
                prompts_with_path.to_string(),
            ));
        }
        if !settings.is_empty() {
            let first = existing_setting_count(cmd);
            cmd.env(CONFIG_COUNT_ENV, (first + settings.len()).to_string());
            for (offset, (key, value)) in settings.into_iter().enumerate() {
                let place = first + offset;
                cmd.env(format!("GIT_CONFIG_KEY_{place}"), key);
                cmd.env(format!("GIT_CONFIG_VALUE_{place}"), value);
            }
        }
        if credentials.is_empty() && answer.unavailable.is_empty() {
            return Ok(None);
        }
        let log = if credentials.is_empty() {
            None
        } else {
            let log = tempfile::NamedTempFile::new()?.into_temp_path();
            cmd.env(LOG_ENV, &log);
            Some(log)
        };
        Ok(Some(Self {
            log,
            credentials,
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
                .and_then(|(_, index)| self.credentials.get(*index))
                .map_or(other, |credential| {
                    AuthOutcome::Rejected(credential.login_challenge())
                }),
        };
        let asked_about = match &outcome {
            AuthOutcome::NeedsInput(challenge) | AuthOutcome::Rejected(challenge) => {
                login_address(challenge).map(|address| address.host)
            }
            _ => None,
        };
        self.append_notes(stderr, &calls, |index, credential| {
            !(erased(index) && asked_about.as_deref() == Some(credential.host()))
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
        mentioned: impl Fn(usize, &ProvidedGitCredential) -> bool,
    ) {
        let used = self
            .credentials
            .iter()
            .enumerate()
            .filter(|(index, credential)| {
                calls.contains(&(HelperCall::Get, *index)) && mentioned(*index, credential)
            })
            .map(|(_, credential)| credential.description.as_str());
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
                let (operation, index) = line.split_once(' ')?;
                let call = match operation {
                    "get" => HelperCall::Get,
                    "erase" => HelperCall::Erase,
                    _ => return None,
                };
                Some((call, index.trim().parse().ok()?))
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

fn helper(index: usize) -> String {
    format!(
        "!f() {{ echo \"$1 {index}\" >> \"${LOG_ENV}\"; if test \"$1\" = get; then printf 'username=%s\\npassword=%s\\n' \"${USERNAME_ENV_PREFIX}{index}\" \"${SECRET_ENV_PREFIX}{index}\"; fi; }}; f"
    )
}

fn existing_setting_count(cmd: &Command) -> usize {
    let set_on_the_command = cmd
        .get_envs()
        .find(|(name, _)| *name == OsStr::new(CONFIG_COUNT_ENV))
        .map(|(_, value)| value.map(OsStr::to_owned));
    set_on_the_command
        .unwrap_or_else(|| std::env::var_os(CONFIG_COUNT_ENV))
        .and_then(|count| count.to_str()?.trim().parse().ok())
        .unwrap_or(0)
}

struct LoginAddress {
    host: String,
    names_a_path: bool,
}

fn typed_login_address(auth: &PromptAuth) -> Option<LoginAddress> {
    let PromptAuth::Explicit(typed) = auth else {
        return None;
    };
    if typed.kind != GitAuthKind::UsernamePassword {
        return None;
    }
    login_address(typed.challenge.as_ref()?)
}

fn login_address(challenge: &AuthChallenge) -> Option<LoginAddress> {
    let (scheme, host_and_path) = super::askpass::prompted_address_and_path(&challenge.prompt)?;
    let path_start = host_and_path.find('/');
    let authority = &host_and_path[..path_start.unwrap_or(host_and_path.len())];
    Some(LoginAddress {
        host: format!("{scheme}://{authority}"),
        names_a_path: path_start.is_some(),
    })
}

#[derive(Clone, PartialEq, Eq)]
pub struct ProvidedGitCredential {
    url: String,
    username: String,
    secret: String,
    description: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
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

    fn host(&self) -> &str {
        let after_scheme = self.url.find("://").map_or(0, |at| at + 3);
        let end = self.url[after_scheme..]
            .find('/')
            .map_or(self.url.len(), |at| after_scheme + at);
        &self.url[..end]
    }

    fn login_challenge(&self) -> AuthChallenge {
        AuthChallenge::from_prompt(
            GitAuthKind::UsernamePassword,
            format!("Username for '{}': ", self.host()),
        )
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
