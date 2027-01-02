use super::*;
use crate::auth::askpass::{
    AskPassScript, PromptAuth, configure_git_auth_prompt, create_askpass_script,
};
use crate::auth::{AuthChallenge, AuthOutcome, GitAuthKind, StagedGitAuth};
use crate::test_support::git_fixture;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

fn credential_for(url: &str) -> Result<ProvidedGitCredential, InvalidGitCredential> {
    ProvidedGitCredential::new(
        url,
        "x-access-token",
        "test-token",
        "Git signed in as alice through a test connection.",
    )
}

#[test]
fn a_credential_names_the_https_address_it_answers_for() {
    let credential = credential_for("https://forge.test/team/api.git").expect("valid credential");

    assert_eq!(credential.url(), "https://forge.test/team/api.git");
    assert_eq!(
        credential.description(),
        "Git signed in as alice through a test connection."
    );
}

#[test]
fn a_credential_is_refused_for_an_address_git_could_not_match_or_that_carries_its_own_login() {
    for url in [
        "ssh://git@forge.test/team/api.git",
        "git@forge.test:team/api.git",
        "forge.test/team/api.git",
        "https:///team/api.git",
        "https://alice@forge.test/team/api.git",
        "https://alice:secret@forge.test/team/api.git",
        "https://forge.test/team/api.git?ref=main",
        "https://forge.test/team/api.git#readme",
        "https://forge.test/team api.git",
        "https://forge.test/team/api.git\nhttps://other.test",
    ] {
        assert_eq!(
            credential_for(url),
            Err(InvalidGitCredential::Address),
            "{url:?}"
        );
    }
}

#[test]
fn a_credential_is_refused_when_a_field_would_add_a_line_to_what_the_helper_prints() {
    let url = "https://forge.test/team/api.git";

    assert_eq!(
        ProvidedGitCredential::new(url, "alice\npassword=other", "test-token", "From a test."),
        Err(InvalidGitCredential::Username)
    );
    assert_eq!(
        ProvidedGitCredential::new(url, "", "test-token", "From a test."),
        Err(InvalidGitCredential::Username)
    );
    assert_eq!(
        ProvidedGitCredential::new(url, "alice", "test-token\nquit=1", "From a test."),
        Err(InvalidGitCredential::Secret)
    );
    assert_eq!(
        ProvidedGitCredential::new(url, "alice", "", "From a test."),
        Err(InvalidGitCredential::Secret)
    );
    assert_eq!(
        ProvidedGitCredential::new(url, "alice", "test-token", "First line.\nSecond line."),
        Err(InvalidGitCredential::Description)
    );
}

#[test]
fn a_credential_never_prints_its_secret_or_username() {
    let credential = credential_for("https://forge.test/team/api.git").expect("valid credential");

    let printed = format!("{credential:?}");

    assert!(
        printed.contains("https://forge.test/team/api.git"),
        "{printed}"
    );
    assert!(!printed.contains("test-token"), "{printed}");
    assert!(!printed.contains("x-access-token"), "{printed}");
}

fn credential_as(url: &str, username: &str, secret: &str) -> ProvidedGitCredential {
    ProvidedGitCredential::new(
        url,
        username,
        secret,
        format!("Git signed in as {username} through a test connection."),
    )
    .expect("valid credential")
}

fn answering(credentials: Vec<ProvidedGitCredential>) -> GitCredentialAnswer {
    GitCredentialAnswer {
        credentials,
        unavailable: Vec::new(),
    }
}

fn fetch() -> Command {
    let mut command = Command::new("git");
    command.args(["-C", "/work/api", "fetch", "origin"]);
    command
}

fn set(command: &Command, name: &str) -> Option<String> {
    command
        .get_envs()
        .find(|(key, _)| *key == name)
        .and_then(|(_, value)| value)
        .map(|value| value.to_string_lossy().into_owned())
}

fn typed_login(prompt: &str) -> PromptAuth {
    PromptAuth::Explicit(StagedGitAuth {
        kind: GitAuthKind::UsernamePassword,
        username: Some("alice".into()),
        secret: "typed-test-secret".into(),
        challenge: Some(AuthChallenge::from_prompt(
            GitAuthKind::UsernamePassword,
            prompt,
        )),
    })
}

#[test]
fn each_credential_becomes_three_settings_for_its_own_address_in_this_command_only() {
    let mut command = fetch();

    let provided = ProvidedGitCredentials::configure(
        &mut command,
        answering(vec![
            credential_as(
                "https://forge.test/team/api.git",
                "x-access-token",
                "first-test-token",
            ),
            credential_as("https://other.test/team/web", "oauth2", "second-test-token"),
        ]),
        None,
    )
    .expect("the log file is created")
    .expect("two credentials are configured");

    let settings = settings(&command);
    assert_eq!(
        settings
            .iter()
            .map(|(key, _)| key.as_str())
            .collect::<Vec<_>>(),
        [
            "credential.https://other.test/team/web.helper",
            "credential.https://other.test/team/web.helper",
            "credential.https://other.test/team/web.useHttpPath",
            "credential.https://forge.test/team/api.git.helper",
            "credential.https://forge.test/team/api.git.helper",
            "credential.https://forge.test/team/api.git.useHttpPath",
        ],
        "the shorter address first, so that an address follows every one above it"
    );
    assert_eq!(settings[0].1, "", "the user's own helpers are reset first");
    assert_eq!(
        settings[1].1, r#"!eval "$GITCOMET_PROVIDED_HELPER_0""#,
        "short, since Git's errors name it to the user"
    );
    assert_eq!(settings[2].1, "true");
    assert!(
        !settings
            .iter()
            .any(|(_, value)| value.contains("test-token")),
        "no secret is written into a setting"
    );
    assert_eq!(
        set(&command, "GITCOMET_PROVIDED_USERNAME_0").as_deref(),
        Some("oauth2")
    );
    assert_eq!(
        set(&command, "GITCOMET_PROVIDED_SECRET_0").as_deref(),
        Some("second-test-token")
    );
    assert_eq!(
        set(&command, "GITCOMET_PROVIDED_USERNAME_1").as_deref(),
        Some("x-access-token")
    );
    assert_eq!(
        set(&command, "GITCOMET_PROVIDED_SECRET_1").as_deref(),
        Some("first-test-token")
    );
    assert_eq!(
        set(&command, "GITCOMET_PROVIDED_CREDENTIAL_LOG"),
        provided
            .log
            .as_ref()
            .map(|log| log.to_string_lossy().into_owned())
    );
}

#[test]
fn settings_the_command_already_carries_keep_their_places() {
    let mut command = fetch();
    command
        .env("GIT_CONFIG_COUNT", "2")
        .env("GIT_CONFIG_KEY_0", "color.ui")
        .env("GIT_CONFIG_VALUE_0", "false")
        .env("GIT_CONFIG_KEY_1", "gc.auto")
        .env("GIT_CONFIG_VALUE_1", "0");

    ProvidedGitCredentials::configure(
        &mut command,
        answering(vec![credential_as(
            "https://forge.test/team/api.git",
            "x-access-token",
            "test-token",
        )]),
        None,
    )
    .expect("the log file is created")
    .expect("one credential is configured");

    assert_eq!(set(&command, "GIT_CONFIG_COUNT").as_deref(), Some("5"));
    assert_eq!(
        set(&command, "GIT_CONFIG_KEY_0").as_deref(),
        Some("color.ui")
    );
    assert_eq!(
        set(&command, "GIT_CONFIG_KEY_1").as_deref(),
        Some("gc.auto")
    );
    assert_eq!(
        set(&command, "GIT_CONFIG_KEY_2").as_deref(),
        Some("credential.https://forge.test/team/api.git.helper")
    );
}

#[test]
fn git_inside_wsl_is_handed_every_setting_it_is_told_to_count() {
    let mut command = crate::wsl::wsl_command("Ubuntu", "git");
    command.args(["-C", "/home/me/api", "fetch", "origin"]);
    let windows_settings = Some(OsString::from("2"));
    assert_eq!(setting_count(&fetch(), windows_settings.clone()), 2);
    assert_eq!(setting_count(&command, windows_settings.clone()), 0);

    let _provided = ProvidedGitCredentials::configure(
        &mut command,
        answering(vec![credential_as(
            "https://forge.test/team/api.git",
            "x-access-token",
            "test-token",
        )]),
        None,
    )
    .expect("the log file is created")
    .expect("one credential is configured");
    crate::wsl::forward_environment(&mut command).expect("no path of another distribution");

    assert_eq!(setting_count(&command, windows_settings), 3);
    let forwarded = set(&command, "WSLENV").expect("the variables that cross");
    let missing: Vec<String> = command
        .get_envs()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .filter(|name| name.starts_with("GIT_CONFIG_") || name.starts_with("GITCOMET_PROVIDED_"))
        .filter(|name| {
            !forwarded
                .split(':')
                .any(|entry| entry == format!("{name}/u"))
        })
        .collect();
    assert_eq!(missing, Vec::<String>::new(), "{forwarded}");
}

#[test]
fn nothing_to_provide_and_nothing_to_report_leaves_the_command_alone() {
    let mut command = fetch();

    let provided =
        ProvidedGitCredentials::configure(&mut command, GitCredentialAnswer::default(), None)
            .expect("no file is needed");

    assert!(provided.is_none());
    assert_eq!(command.get_envs().count(), 0);
}

/// The login typed once the server has refused the credential at `address`.
fn typed_in_place_of(address: &str) -> PromptAuth {
    PromptAuth::Explicit(StagedGitAuth {
        kind: GitAuthKind::UsernamePassword,
        username: Some("alice".into()),
        secret: "typed-test-secret".into(),
        challenge: Some(AuthChallenge::for_refused_credential(address)),
    })
}

fn settings(command: &Command) -> Vec<(String, String)> {
    let count: usize = set(command, "GIT_CONFIG_COUNT")
        .expect("a setting count")
        .parse()
        .expect("a number of settings");
    (0..count)
        .map(|index| {
            (
                set(command, &format!("GIT_CONFIG_KEY_{index}")).expect("a key"),
                set(command, &format!("GIT_CONFIG_VALUE_{index}")).expect("a value"),
            )
        })
        .collect()
}

/// Each address the command has a helper for, with the login it prints.
fn logins(command: &Command) -> Vec<(String, String, String)> {
    settings(command)
        .chunks(3)
        .enumerate()
        .map(|(index, of_one_address)| {
            let address = of_one_address[2]
                .0
                .strip_prefix("credential.")
                .and_then(|key| key.strip_suffix(".useHttpPath"))
                .expect("the third setting of an address")
                .to_owned();
            let printed =
                |prefix: &str| set(command, &format!("{prefix}{index}")).expect("a login");
            (
                address,
                printed("GITCOMET_PROVIDED_USERNAME_"),
                printed("GITCOMET_PROVIDED_SECRET_"),
            )
        })
        .collect()
}

#[test]
fn a_typed_login_answers_for_the_credential_at_the_address_it_was_asked_for_only() {
    const PROVIDED: [(&str, &str); 4] = [
        ("https://forge.test/team/api.git", "api-test-token"),
        ("https://forge.test/team/lib.git", "lib-test-token"),
        ("https://forge.test:8443/team/api.git", "port-test-token"),
        ("https://other.test/team/web", "other-test-token"),
    ];
    let credentials = || {
        answering(
            PROVIDED
                .into_iter()
                .map(|(address, secret)| credential_as(address, "x-access-token", secret))
                .collect(),
        )
    };
    for (typed, typed_at, alone) in [
        (
            typed_login("Username for 'https://forge.test/team/api.git': "),
            Some("https://forge.test/team/api.git"),
            false,
        ),
        (
            typed_login("Username for 'https://forge.test:8443/team/api.git/': "),
            Some("https://forge.test:8443/team/api.git"),
            false,
        ),
        (
            typed_in_place_of("https://forge.test/team/lib.git"),
            Some("https://forge.test/team/lib.git"),
            false,
        ),
        (
            typed_login("Username for 'https://forge.test': "),
            None,
            false,
        ),
        (
            typed_login("Password for 'https://alice@forge.test': "),
            None,
            false,
        ),
        (
            typed_login("Username for 'https://forge.test/team/api': "),
            None,
            false,
        ),
        (
            typed_in_place_of("https://forge.test/team/api"),
            Some("https://forge.test/team/api"),
            true,
        ),
        (
            typed_in_place_of("https://forge.test"),
            Some("https://forge.test"),
            true,
        ),
    ] {
        let mut command = fetch();

        let PromptAuth::Explicit(StagedGitAuth { challenge, .. }) = &typed else {
            panic!("a typed login");
        };
        let prompt = format!("{challenge:?}");
        ProvidedGitCredentials::configure(&mut command, credentials(), Some(&typed))
            .expect("the log file is created")
            .expect("every credential stays configured");

        let mut expected: Vec<(String, String, String)> = PROVIDED
            .into_iter()
            .map(|(address, secret)| {
                if typed_at == Some(address) {
                    (
                        address.to_owned(),
                        "alice".to_owned(),
                        "typed-test-secret".to_owned(),
                    )
                } else {
                    (
                        address.to_owned(),
                        "x-access-token".to_owned(),
                        secret.to_owned(),
                    )
                }
            })
            .collect();
        if alone {
            let address = typed_at.expect("the typed login's own address");
            expected.push((
                address.to_owned(),
                "alice".to_owned(),
                "typed-test-secret".to_owned(),
            ));
        }
        let mut configured = logins(&command);
        configured.sort();
        expected.sort();
        assert_eq!(configured, expected, "{prompt}");
        for (address, secret) in PROVIDED {
            assert_eq!(
                command.get_envs().any(|(_, value)| value
                    .is_some_and(|value| value.to_string_lossy().contains(secret))),
                typed_at != Some(address),
                "{prompt} {address}: a replaced credential's secret stays out of the command"
            );
        }
    }
}

#[test]
fn where_two_addresses_overlap_the_one_further_down_answers_for_its_own() {
    const HOST: &str = "https://forge.test";
    let whole_host = || credential_as(HOST, "host-user", "host-test-token");
    let one_repository = || credential_as(TEAM_API, "x-access-token", "test-token");
    for answer in [
        answering(vec![whole_host(), one_repository()]),
        answering(vec![one_repository(), whole_host()]),
    ] {
        let helper = Helper::answering(answer);

        let (filled, api) = helper.fill("forge.test", Some(Path::new("team/api.git")));
        assert!(filled, "{api}");
        assert!(answered_with(&api, "x-access-token", "test-token"), "{api}");
        let (filled, other) = helper.fill("forge.test", Some(Path::new("team/other.git")));
        assert!(filled, "{other}");
        assert!(
            answered_with(&other, "host-user", "host-test-token"),
            "{other}"
        );
    }
}

#[test]
fn a_login_typed_in_place_of_a_credential_gone_since_leaves_the_credentials_around_it() {
    let typed = typed_in_place_of("https://forge.test/team");
    let retry = Helper::retrying(
        answering(vec![
            credential_as(TEAM_API, "x-access-token", "api-test-token"),
            credential_as("https://forge.test", "host-user", "host-test-token"),
        ]),
        &typed,
    );

    for (path, username, secret) in [
        ("team/api.git", "x-access-token", "api-test-token"),
        ("team/other.git", "alice", "typed-test-secret"),
        ("elsewhere/web.git", "host-user", "host-test-token"),
    ] {
        let (filled, output) = retry.fill("forge.test", Some(Path::new(path)));
        assert!(filled, "{path}: {output}");
        assert!(answered_with(&output, username, secret), "{path}: {output}");
    }
}

#[test]
fn a_typed_login_that_would_add_a_line_to_what_the_helper_prints_is_refused() {
    for (username, secret) in [
        ("alice\npassword=other", "typed-test-secret"),
        ("alice", "typed-test-secret\nusername=other"),
    ] {
        let typed = PromptAuth::Explicit(StagedGitAuth {
            kind: GitAuthKind::UsernamePassword,
            username: Some(username.into()),
            secret: secret.into(),
            challenge: Some(AuthChallenge::from_prompt(
                GitAuthKind::UsernamePassword,
                "Username for 'https://forge.test': ",
            )),
        });

        let refused = ProvidedGitCredentials::configure(&mut fetch(), team_api(), Some(&typed))
            .err()
            .expect("the login is refused");

        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput);
        assert_eq!(
            refused.to_string(),
            "a typed user name and password each have to fit on one line"
        );
    }
}

#[test]
fn a_passphrase_or_host_key_answer_leaves_every_provided_credential_in() {
    for kind in [GitAuthKind::Passphrase, GitAuthKind::HostVerification] {
        let answer = PromptAuth::Explicit(StagedGitAuth {
            kind,
            username: None,
            secret: "typed-test-secret".into(),
            challenge: Some(AuthChallenge::from_prompt(
                kind,
                "Username for 'https://forge.test': ",
            )),
        });
        let mut command = fetch();

        ProvidedGitCredentials::configure(
            &mut command,
            answering(vec![credential_as(
                "https://forge.test/team/api.git",
                "x-access-token",
                "test-token",
            )]),
            Some(&answer),
        )
        .expect("the log file is created")
        .expect("the credential is configured");

        assert_eq!(
            set(&command, "GIT_CONFIG_COUNT").as_deref(),
            Some("3"),
            "{kind:?}"
        );
    }
}

#[test]
fn a_reason_alone_changes_nothing_about_the_command() {
    let mut command = fetch();

    let provided = ProvidedGitCredentials::configure(
        &mut command,
        GitCredentialAnswer {
            credentials: Vec::new(),
            unavailable: vec!["The test connection needs reconnecting.".into()],
        },
        None,
    )
    .expect("no file is needed")
    .expect("the reason is kept for a failure");

    assert_eq!(command.get_envs().count(), 0);
    assert!(provided.log.is_none());
}

const TEAM_API: &str = "https://forge.test/team/api.git";

fn team_api() -> GitCredentialAnswer {
    answering(vec![credential_as(
        TEAM_API,
        "x-access-token",
        "test-token",
    )])
}

struct Helper {
    configured: Command,
    provided: Option<ProvidedGitCredentials>,
    home: tempfile::TempDir,
    _askpass: Option<AskPassScript>,
}

impl Helper {
    fn for_team_api() -> Self {
        Self::answering(team_api())
    }

    fn answering(answer: GitCredentialAnswer) -> Self {
        Self::configured(fetch(), answer, None, None)
    }

    fn retrying_team_api_with(typed: &PromptAuth) -> Self {
        Self::retrying(team_api(), typed)
    }

    fn retrying(answer: GitCredentialAnswer, typed: &PromptAuth) -> Self {
        let mut command = fetch();
        let askpass = create_askpass_script().expect("an askpass script");
        configure_git_auth_prompt(&mut command, Some(typed), &askpass);
        Self::configured(command, answer, Some(typed), Some(askpass))
    }

    fn configured(
        mut configured: Command,
        answer: GitCredentialAnswer,
        typed: Option<&PromptAuth>,
        askpass: Option<AskPassScript>,
    ) -> Self {
        let provided = ProvidedGitCredentials::configure(&mut configured, answer, typed)
            .expect("the log file is created");
        let home = tempfile::tempdir().expect("a Git home");
        std::fs::write(home.path().join("gitconfig"), "").expect("an empty Git configuration");
        Self {
            configured,
            provided,
            home,
            _askpass: askpass,
        }
    }

    fn provided(&self) -> &ProvidedGitCredentials {
        self.provided
            .as_ref()
            .expect("something to provide or report")
    }

    fn with_the_users_setting(self, key: &str, value: &str) -> Self {
        let configured = git_fixture::git_command()
            .args(["config", "--file"])
            .arg(self.home.path().join("gitconfig"))
            .args([key, value])
            .status()
            .expect("write the user's own Git configuration");
        assert!(configured.success());
        self
    }

    fn with_the_users_own_helper(self) -> Self {
        let called = shell_path(&self.users_helper_log());
        self.with_the_users_setting(
            "credential.helper",
            &format!(
                "!f() {{ echo \"$1\" >> '{called}'; if test \"$1\" = get; then echo username=own-user; echo password=own-test-secret; fi; }}; f"
            ),
        )
    }

    fn with_the_users_own_helper_holding_nothing(self) -> Self {
        let called = shell_path(&self.users_helper_log());
        self.with_the_users_setting(
            "credential.helper",
            &format!("!f() {{ echo \"$1\" >> '{called}'; }}; f"),
        )
    }

    fn users_helper_log(&self) -> std::path::PathBuf {
        self.home.path().join("own-helper-calls")
    }

    fn users_helper_calls(&self) -> String {
        std::fs::read_to_string(self.users_helper_log()).unwrap_or_default()
    }

    fn git_credential(&self, operation: &str, description: &str) -> (bool, String) {
        let mut git = git_fixture::git_command();
        git.args(["credential", operation])
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.home.path().join("gitconfig"))
            .env("HOME", self.home.path())
            .env("GIT_TERMINAL_PROMPT", "0")
            .env_remove("GIT_ASKPASS")
            .env_remove("SSH_ASKPASS")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (name, value) in self.configured.get_envs() {
            match value {
                Some(value) => git.env(name, value),
                None => git.env_remove(name),
            };
        }
        let mut child = git.spawn().expect("run git credential");
        child
            .stdin
            .take()
            .expect("git's input")
            .write_all(description.as_bytes())
            .expect("describe the credential");
        let output = child.wait_with_output().expect("git credential finishes");
        (
            output.status.success(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
        )
    }

    fn fill(&self, host: &str, path: Option<&Path>) -> (bool, String) {
        self.git_credential("fill", &request(host, path, None))
    }
}

fn shell_path(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

fn request(host: &str, path: Option<&Path>, login: Option<(&str, &str)>) -> String {
    let mut description = format!("protocol=https\nhost={host}\n");
    if let Some(path) = path {
        description.push_str(&format!("path={}\n", path.display()));
    }
    if let Some((username, password)) = login {
        description.push_str(&format!("username={username}\npassword={password}\n"));
    }
    description.push('\n');
    description
}

fn answered_with(output: &str, username: &str, password: &str) -> bool {
    output
        .lines()
        .any(|line| line == format!("username={username}"))
        && output
            .lines()
            .any(|line| line == format!("password={password}"))
}

#[test]
fn git_gets_the_credential_for_its_repository_and_what_lies_under_it_only() {
    let helper = Helper::for_team_api();

    for path in ["team/api.git", "team/api.git/info/lfs"] {
        let (filled, output) = helper.fill("forge.test", Some(Path::new(path)));
        assert!(filled, "{path}: {output}");
        assert!(
            answered_with(&output, "x-access-token", "test-token"),
            "{path}: {output}"
        );
    }
    for (host, path) in [
        ("forge.test", Some("team/other.git")),
        ("forge.test", Some("team/api.gitx")),
        ("forge.test", None),
        ("other.test", Some("team/api.git")),
    ] {
        let (filled, output) = helper.fill(host, path.map(Path::new));
        assert!(!filled, "{host} {path:?}: {output}");
        assert!(!output.contains("test-token"), "{host} {path:?}: {output}");
    }
}

#[test]
fn the_users_own_helper_is_neither_asked_nor_told_about_a_provided_credential() {
    let helper = Helper::for_team_api().with_the_users_own_helper();

    let (filled, output) = helper.fill("forge.test", Some(Path::new("team/api.git")));
    assert!(filled, "{output}");
    assert!(
        answered_with(&output, "x-access-token", "test-token"),
        "{output}"
    );
    for operation in ["approve", "reject"] {
        helper.git_credential(
            operation,
            &request(
                "forge.test",
                Some(Path::new("team/api.git")),
                Some(("x-access-token", "test-token")),
            ),
        );
    }
    assert_eq!(helper.users_helper_calls(), "");

    let (filled, output) = helper.fill("forge.test", Some(Path::new("team/other.git")));
    assert!(filled, "{output}");
    assert!(
        answered_with(&output, "own-user", "own-test-secret"),
        "{output}"
    );
    assert_eq!(helper.users_helper_calls(), "get\n");
}

fn rejected(helper: &Helper, host: &str, path: &str) {
    helper.fill(host, Some(Path::new(path)));
    helper.git_credential(
        "reject",
        &request(
            host,
            Some(Path::new(path)),
            Some(("x-access-token", "test-token")),
        ),
    );
}

#[test]
fn a_login_the_server_refused_is_not_offered_there_again_by_the_same_command() {
    let helper = Helper::answering(answering(vec![
        credential_as("https://forge.test", "x-access-token", "test-token"),
        credential_as("https://other.test", "other-user", "other-test-token"),
    ]))
    .with_the_users_own_helper();
    rejected(&helper, "forge.test", "team/api.git");

    let (filled, output) = helper.fill("forge.test", Some(Path::new("team/api.git")));
    assert!(!filled, "{output}");
    assert!(!output.contains("password="), "{output}");
    assert_eq!(helper.users_helper_calls(), "");

    for (host, path, username, secret) in [
        ("forge.test", "team/web.git", "x-access-token", "test-token"),
        (
            "other.test",
            "team/api.git",
            "other-user",
            "other-test-token",
        ),
    ] {
        let (filled, output) = helper.fill(host, Some(Path::new(path)));
        assert!(filled, "{host} {path}: {output}");
        assert!(
            answered_with(&output, username, secret),
            "{host} {path}: {output}"
        );
    }
}

const FAILED: &[u8] = b"fatal: Authentication failed for 'https://forge.test/team/api.git/'\n";

#[test]
fn a_credential_the_forge_rejected_asks_for_a_login_at_its_own_address() {
    let helper = Helper::answering(answering(vec![credential_as(
        "https://forge.test:8443/team/api.git",
        "x-access-token",
        "test-token",
    )]));
    rejected(&helper, "forge.test:8443", "team/api.git");
    let mut stderr = FAILED.to_vec();

    let outcome = helper
        .provided()
        .finish(AuthOutcome::NotRequested, b"", &mut stderr, false);

    assert_eq!(
        outcome,
        AuthOutcome::Rejected(AuthChallenge::for_refused_credential(
            "https://forge.test:8443/team/api.git"
        ))
    );
    assert_eq!(stderr, FAILED, "a rejected credential adds no note");
}

#[test]
fn a_login_typed_for_that_challenge_answers_in_the_rejected_credentials_place() {
    let typed = typed_after_the_forge_refused(team_api(), "team/api.git");
    let mut replay = fetch();

    ProvidedGitCredentials::configure(&mut replay, team_api(), Some(&typed))
        .expect("the log file is created")
        .expect("the credential's address stays configured");

    assert_eq!(
        settings(&replay)
            .iter()
            .map(|(key, _)| key.as_str())
            .collect::<Vec<_>>(),
        [
            format!("credential.{TEAM_API}.helper"),
            format!("credential.{TEAM_API}.helper"),
            format!("credential.{TEAM_API}.useHttpPath"),
        ]
    );
    assert_eq!(
        set(&replay, "GITCOMET_PROVIDED_USERNAME_0").as_deref(),
        Some("alice")
    );
    assert_eq!(
        set(&replay, "GITCOMET_PROVIDED_SECRET_0").as_deref(),
        Some("typed-test-secret")
    );
    assert!(
        !replay
            .get_envs()
            .any(|(_, value)| value
                .is_some_and(|value| value.to_string_lossy().contains("test-token"))),
        "the rejected credential's secret stays out of the command"
    );
}

#[test]
fn a_typed_login_the_forge_refuses_too_asks_again_and_names_no_provided_credential() {
    let typed = typed_after_the_forge_refused(team_api(), "team/api.git");
    let PromptAuth::Explicit(StagedGitAuth { challenge, .. }) = &typed else {
        panic!("a typed login");
    };
    let retry = Helper::retrying_team_api_with(&typed);
    rejected(&retry, "forge.test", "team/api.git");
    let mut stderr = FAILED.to_vec();

    let outcome = retry
        .provided()
        .finish(AuthOutcome::NotRequested, b"", &mut stderr, false);

    assert_eq!(Some(outcome), challenge.clone().map(AuthOutcome::Rejected));
    assert_eq!(stderr, FAILED);
}

#[test]
fn a_failure_after_a_typed_login_was_used_names_no_provided_credential() {
    let typed = typed_after_the_forge_refused(team_api(), "team/api.git");
    let retry = Helper::retrying_team_api_with(&typed);
    retry.fill("forge.test", Some(Path::new("team/api.git")));
    let mut stderr = b"remote: Permission to team/api.git denied to alice.\n".to_vec();
    let before = stderr.clone();

    let outcome = retry
        .provided()
        .finish(AuthOutcome::NotRequested, b"", &mut stderr, false);

    assert_eq!(outcome, AuthOutcome::NotRequested);
    assert_eq!(stderr, before);
}

#[test]
fn a_typed_login_answers_before_a_login_the_users_own_helper_holds() {
    let typed = typed_after_the_forge_refused(team_api(), "team/api.git");
    let helper = Helper::retrying_team_api_with(&typed).with_the_users_own_helper();

    let (filled, output) = helper.fill("forge.test", Some(Path::new("team/api.git")));

    assert!(filled, "{output}");
    assert!(
        answered_with(&output, "alice", "typed-test-secret"),
        "{output}"
    );
    assert_eq!(helper.users_helper_calls(), "");
}

#[test]
fn a_typed_login_answers_however_the_users_git_words_its_prompts() {
    let typed = typed_after_the_forge_refused(team_api(), "team/api.git");
    for asks_by_path in [None, Some("true"), Some("false")] {
        let mut helper = Helper::retrying_team_api_with(&typed);
        if let Some(asks_by_path) = asks_by_path {
            helper = helper.with_the_users_setting("credential.useHttpPath", asks_by_path);
        }

        let (filled, output) = helper.fill("forge.test", Some(Path::new("team/api.git")));

        assert!(filled, "{asks_by_path:?}: {output}");
        assert!(
            answered_with(&output, "alice", "typed-test-secret"),
            "{asks_by_path:?}: {output}"
        );
    }
}

#[test]
fn a_login_typed_for_a_whole_host_answers_where_no_credential_is_provided_only() {
    let typed = typed_login("Username for 'https://forge.test': ");
    let retry = Helper::retrying_team_api_with(&typed);

    let (filled, provided) = retry.fill("forge.test", Some(Path::new("team/api.git")));
    assert!(filled, "{provided}");
    assert!(
        answered_with(&provided, "x-access-token", "test-token"),
        "{provided}"
    );
    let (filled, asked) = retry.fill("forge.test", Some(Path::new("team/other.git")));
    assert!(filled, "{asked}");
    assert!(
        answered_with(&asked, "alice", "typed-test-secret"),
        "{asked}"
    );
}

#[test]
fn a_typed_login_still_answers_where_its_credential_is_no_longer_provided() {
    let typed = typed_after_the_forge_refused(team_api(), "team/api.git");
    for (answer, its_own_helper) in [
        (GitCredentialAnswer::default(), false),
        (
            GitCredentialAnswer {
                credentials: Vec::new(),
                unavailable: vec!["The connection needs reconnecting.".into()],
            },
            false,
        ),
        (GitCredentialAnswer::default(), true),
    ] {
        let mut retry = Helper::retrying(answer.clone(), &typed);
        if its_own_helper {
            retry = retry.with_the_users_own_helper();
        }

        let (filled, output) = retry.fill("forge.test", Some(Path::new("team/api.git")));

        assert!(filled, "{answer:?} {its_own_helper}: {output}");
        assert!(
            answered_with(&output, "alice", "typed-test-secret"),
            "{answer:?} {its_own_helper}: {output}"
        );
        assert_eq!(retry.users_helper_calls(), "", "{answer:?}");
    }
}

#[test]
fn a_typed_login_the_forge_refuses_alone_asks_again_at_the_same_address() {
    let typed = typed_after_the_forge_refused(team_api(), "team/api.git");
    let PromptAuth::Explicit(StagedGitAuth { challenge, .. }) = &typed else {
        panic!("a typed login");
    };
    let retry = Helper::retrying(GitCredentialAnswer::default(), &typed);
    rejected(&retry, "forge.test", "team/api.git");
    let mut stderr = FAILED.to_vec();

    let outcome = retry
        .provided()
        .finish(AuthOutcome::NotRequested, b"", &mut stderr, false);

    assert_eq!(Some(outcome), challenge.clone().map(AuthOutcome::Rejected));
    assert_eq!(stderr, FAILED);
}

#[test]
fn a_login_typed_in_place_of_a_whole_hosts_credential_answers_however_git_would_ask() {
    const HOST: &str = "https://forge.test";
    let whole_host = || answering(vec![credential_as(HOST, "host-user", "host-test-token")]);
    let typed = typed_after_the_forge_refused(whole_host(), "team/api.git");
    let retry = Helper::retrying(GitCredentialAnswer::default(), &typed)
        .with_the_users_setting("credential.useHttpPath", "true");

    let (filled, output) = retry.fill("forge.test", Some(Path::new("team/api.git")));

    assert!(filled, "{output}");
    assert!(
        answered_with(&output, "alice", "typed-test-secret"),
        "{output}"
    );
}

#[test]
fn a_login_typed_for_gits_own_prompt_is_still_kept_by_the_users_own_helper() {
    let typed = typed_login("Username for 'https://forge.test/team/api.git': ");
    let retry = Helper::retrying(GitCredentialAnswer::default(), &typed)
        .with_the_users_setting("credential.useHttpPath", "true")
        .with_the_users_own_helper_holding_nothing();
    let path = Path::new("team/api.git");

    let (filled, output) = retry.fill("forge.test", Some(path));
    assert!(filled, "{output}");
    assert!(
        answered_with(&output, "alice", "typed-test-secret"),
        "{output}"
    );
    retry.git_credential(
        "approve",
        &request(
            "forge.test",
            Some(path),
            Some(("alice", "typed-test-secret")),
        ),
    );

    assert_eq!(retry.users_helper_calls(), "get\nstore\n");
}

#[test]
fn a_login_typed_for_a_whole_host_is_left_to_the_prompt_where_nothing_is_provided() {
    let typed = typed_login("Username for 'https://forge.test': ");
    let mut command = fetch();

    let provided = ProvidedGitCredentials::configure(
        &mut command,
        GitCredentialAnswer::default(),
        Some(&typed),
    )
    .expect("nothing is written");

    assert!(provided.is_none());
    assert_eq!(command.get_envs().count(), 0);
}

const TEAM_LIB: &str = "https://forge.test/team/lib.git";

/// The login a user types once the forge has refused the credential
/// `answer` provides for `path`.
fn typed_after_the_forge_refused(answer: GitCredentialAnswer, path: &str) -> PromptAuth {
    let first = Helper::answering(answer);
    rejected(&first, "forge.test", path);
    let AuthOutcome::Rejected(challenge) =
        first
            .provided()
            .finish(AuthOutcome::NotRequested, b"", &mut FAILED.to_vec(), false)
    else {
        panic!("the rejected credential asks for a login");
    };
    PromptAuth::Explicit(StagedGitAuth {
        kind: GitAuthKind::UsernamePassword,
        username: Some("alice".into()),
        secret: "typed-test-secret".into(),
        challenge: Some(challenge),
    })
}

#[test]
fn a_login_typed_for_a_rejected_credential_leaves_its_neighbour_on_the_host_answering() {
    let both = || {
        answering(vec![
            credential_as(TEAM_API, "x-access-token", "api-test-token"),
            credential_as(TEAM_LIB, "x-access-token", "lib-test-token"),
        ])
    };
    let typed = typed_after_the_forge_refused(both(), "team/api.git");
    let retry = Helper::retrying(both(), &typed);

    let (filled, api) = retry.fill("forge.test", Some(Path::new("team/api.git")));
    assert!(filled, "{api}");
    assert!(answered_with(&api, "alice", "typed-test-secret"), "{api}");
    let (filled, lib) = retry.fill("forge.test", Some(Path::new("team/lib.git")));
    assert!(filled, "{lib}");
    assert!(
        answered_with(&lib, "x-access-token", "lib-test-token"),
        "{lib}"
    );
}

#[test]
fn a_typed_login_answers_for_a_remote_address_that_names_another_user() {
    let typed = typed_after_the_forge_refused(team_api(), "team/api.git");
    let retry = Helper::retrying_team_api_with(&typed);

    let (filled, output) = retry.git_credential(
        "fill",
        "protocol=https\nhost=forge.test\npath=team/api.git\nusername=deploy\n\n",
    );

    assert!(filled, "{output}");
    assert!(
        answered_with(&output, "alice", "typed-test-secret"),
        "{output}"
    );
}

#[test]
fn a_failure_after_a_credential_was_used_says_whose_it_was() {
    let helper = Helper::for_team_api();
    helper.fill("forge.test", Some(Path::new("team/api.git")));
    let mut stderr = b"remote: Permission to team/api.git denied to alice.".to_vec();

    let outcome = helper
        .provided()
        .finish(AuthOutcome::NotRequested, b"", &mut stderr, false);

    assert_eq!(outcome, AuthOutcome::NotRequested);
    assert_eq!(
        String::from_utf8_lossy(&stderr),
        "remote: Permission to team/api.git denied to alice.\n\
         Git signed in as x-access-token through a test connection.\n"
    );
}

#[test]
fn a_credential_git_never_asked_for_is_not_mentioned() {
    let helper = Helper::for_team_api();
    let mut stderr = b"fatal: unable to access 'https://other.test/': timed out\n".to_vec();
    let before = stderr.clone();

    let outcome = helper
        .provided()
        .finish(AuthOutcome::NotRequested, b"", &mut stderr, false);

    assert_eq!(outcome, AuthOutcome::NotRequested);
    assert_eq!(stderr, before);
}

#[test]
fn a_command_that_succeeded_or_stopped_for_a_local_reason_is_left_as_it_was() {
    let helper = Helper::answering(GitCredentialAnswer {
        credentials: vec![credential_as(TEAM_API, "x-access-token", "test-token")],
        unavailable: vec!["The other connection needs reconnecting.".into()],
    });
    rejected(&helper, "forge.test", "team/api.git");

    let mut succeeded = Vec::new();
    assert_eq!(
        helper
            .provided()
            .finish(AuthOutcome::NotRequested, b"", &mut succeeded, true),
        AuthOutcome::NotRequested
    );
    assert_eq!(succeeded, b"");

    let refusal =
        b"error: Your local changes to the following files would be overwritten by merge:";
    let mut stopped = refusal.to_vec();
    assert_eq!(
        helper
            .provided()
            .finish(AuthOutcome::Supplied, b"", &mut stopped, false),
        AuthOutcome::Supplied
    );
    assert_eq!(stopped, refusal);
}

#[test]
fn a_prompt_already_open_stays_and_a_connection_that_could_not_answer_is_named() {
    let helper = Helper::answering(GitCredentialAnswer {
        credentials: vec![credential_as(TEAM_API, "x-access-token", "test-token")],
        unavailable: vec!["The other connection needs reconnecting.".into()],
    });
    rejected(&helper, "forge.test", "team/api.git");
    let asked = AuthChallenge::for_refused_credential(TEAM_API);
    let mut stderr = Vec::new();

    let outcome = helper.provided().finish(
        AuthOutcome::NeedsInput(asked.clone()),
        b"",
        &mut stderr,
        false,
    );

    assert_eq!(outcome, AuthOutcome::NeedsInput(asked));
    assert_eq!(
        String::from_utf8_lossy(&stderr),
        "The other connection needs reconnecting.\n"
    );
}

#[test]
fn a_rejected_credential_is_named_when_the_login_asked_for_is_not_for_its_address() {
    let helper = Helper::for_team_api();
    rejected(&helper, "forge.test", "team/api.git");
    let asked = AuthChallenge::from_prompt(
        GitAuthKind::UsernamePassword,
        "Username for 'https://forge.test': ",
    );
    let mut stderr = Vec::new();

    let outcome = helper.provided().finish(
        AuthOutcome::NeedsInput(asked.clone()),
        b"",
        &mut stderr,
        false,
    );

    assert_eq!(outcome, AuthOutcome::NeedsInput(asked));
    assert_eq!(
        String::from_utf8_lossy(&stderr),
        "Git signed in as x-access-token through a test connection.\n"
    );
}

#[test]
fn of_two_rejected_credentials_the_last_asks_for_a_login_and_the_other_is_named() {
    let helper = Helper::answering(answering(vec![
        credential_as(TEAM_API, "x-access-token", "test-token"),
        credential_as(
            "https://other.test/team/web.git",
            "x-access-token",
            "test-token",
        ),
    ]));
    rejected(&helper, "forge.test", "team/api.git");
    rejected(&helper, "other.test", "team/web.git");
    let mut stderr = Vec::new();

    let outcome = helper
        .provided()
        .finish(AuthOutcome::NotRequested, b"", &mut stderr, false);

    assert_eq!(
        outcome,
        AuthOutcome::Rejected(AuthChallenge::for_refused_credential(
            "https://other.test/team/web.git"
        ))
    );
    assert_eq!(
        String::from_utf8_lossy(&stderr),
        "Git signed in as x-access-token through a test connection.\n"
    );
}

#[test]
fn a_command_git_refused_before_it_reached_a_server_names_no_missing_connection() {
    let helper = Helper::answering(GitCredentialAnswer {
        credentials: vec![credential_as(TEAM_API, "x-access-token", "test-token")],
        unavailable: vec!["The other connection needs reconnecting.".into()],
    });

    let unknown_path = "error: pathspec 'missing.txt' did not match any file(s) known to git\n";
    let mut checkout = unknown_path.as_bytes().to_vec();
    helper.provided().note_failure(b"", &mut checkout, false);
    assert_eq!(String::from_utf8_lossy(&checkout), unknown_path);

    let occupied = "fatal: destination path 'api' already exists and is not an empty directory.\n";
    let mut clone = occupied.as_bytes().to_vec();
    assert_eq!(
        helper
            .provided()
            .finish(AuthOutcome::NotRequested, b"", &mut clone, false),
        AuthOutcome::NotRequested
    );
    assert_eq!(String::from_utf8_lossy(&clone), occupied);
}

#[test]
fn a_local_refusal_git_prints_on_its_output_leaves_the_command_as_it_was() {
    let helper = Helper::for_team_api();
    helper.fill("forge.test", Some(Path::new("team/api.git")));
    let conflicts = b"Automatic merge failed; fix conflicts and then commit the result.\n";

    let mut after_a_prompt = Vec::new();
    assert_eq!(
        helper
            .provided()
            .finish(AuthOutcome::Supplied, conflicts, &mut after_a_prompt, false),
        AuthOutcome::Supplied
    );
    assert_eq!(after_a_prompt, b"");

    let mut without_a_prompt = Vec::new();
    helper
        .provided()
        .note_failure(conflicts, &mut without_a_prompt, false);
    assert_eq!(without_a_prompt, b"");
}

#[test]
fn a_command_that_cannot_prompt_names_every_credential_git_asked_for() {
    let helper = Helper::answering(GitCredentialAnswer {
        credentials: vec![
            credential_as(TEAM_API, "x-access-token", "test-token"),
            credential_as(
                "https://forge.test/team/web.git",
                "oauth2",
                "other-test-token",
            ),
            credential_as(
                "https://unused.test/team/api.git",
                "unused",
                "unused-test-token",
            ),
        ],
        unavailable: vec!["The other connection needs reconnecting.".into()],
    });
    rejected(&helper, "forge.test", "team/api.git");
    helper.fill("forge.test", Some(Path::new("team/web.git")));
    let mut stderr = b"error: external filter 'git-lfs filter-process' failed".to_vec();

    helper.provided().note_failure(b"", &mut stderr, false);

    assert_eq!(
        String::from_utf8_lossy(&stderr),
        "error: external filter 'git-lfs filter-process' failed\n\
         Git signed in as x-access-token through a test connection.\n\
         Git signed in as oauth2 through a test connection.\n\
         The other connection needs reconnecting.\n"
    );

    let mut succeeded = Vec::new();
    helper.provided().note_failure(b"", &mut succeeded, true);
    assert_eq!(succeeded, b"");
    let refusal =
        b"error: Your local changes to the following files would be overwritten by checkout:";
    let mut stopped = refusal.to_vec();
    helper.provided().note_failure(b"", &mut stopped, false);
    assert_eq!(stopped, refusal);
}

fn git(arguments: &[&str]) -> Command {
    let mut command = Command::new("git");
    command.args(arguments);
    command
}

#[test]
fn network_commands_ask_the_provider_and_working_tree_writers_only_with_lfs() {
    let installed = crate::test_support::git_credentials::install(None);
    assert!(
        git_credential_source(&git(&["fetch"]), || true).is_none(),
        "no provider, nothing to ask"
    );
    drop(installed);
    let _installed = crate::test_support::git_credentials::install(Some(Arc::new(|_| {
        GitCredentialAnswer::default()
    })));

    for subcommand in [
        "clone",
        "fetch",
        "pull",
        "push",
        "ls-remote",
        "submodule",
        "lfs",
        "annex",
    ] {
        let command = git(&["-C", "/work/api", subcommand]);
        assert!(
            git_credential_source(&command, || panic!("{subcommand} needs no LFS check")).is_some(),
            "{subcommand}"
        );
    }
    let writers: [&[&str]; 25] = [
        &["checkout"],
        &["switch"],
        &["restore", "file.txt"],
        &[
            "restore",
            "--source=HEAD",
            "--staged",
            "--worktree",
            "file.txt",
        ],
        &["restore", "-S", "-W", "file.txt"],
        &["restore", "-SW", "file.txt"],
        &["restore", "--", "--staged"],
        &["reset", "--hard", "HEAD~1"],
        &["reset", "--merge", "HEAD"],
        &["reset", "--keep", "HEAD~1"],
        &["merge"],
        &["rebase"],
        &["cherry-pick"],
        &["revert"],
        &["am", "--3way", "--", "change.patch"],
        &["checkout-index"],
        &["stash"],
        &["stash", "push"],
        &["stash", "pop", "-q", "--index"],
        &["stash", "apply"],
        &["stash", "branch", "topic"],
        &["worktree", "add", "--", "../other"],
        &["apply", "--3way", "--", "change.patch"],
        &["read-tree", "-u", "-m", "HEAD"],
        &["read-tree", "-m", "-u", "HEAD"],
    ];
    for invocation in writers {
        let command = git(&[&["-C", "/work/api"], invocation].concat());
        assert!(
            git_credential_source(&command, || true).is_some(),
            "{invocation:?}"
        );
        assert!(
            git_credential_source(&command, || false).is_none(),
            "{invocation:?}"
        );
    }
    let never_ask: [&[&str]; 21] = [
        &["status"],
        &["commit"],
        &["log"],
        &["add"],
        &["reset"],
        &["reset", "HEAD", "--", "file.txt"],
        &["reset", "-q", "--"],
        &["reset", "--soft", "HEAD~1"],
        &["reset", "--mixed", "HEAD~1"],
        &["reset", "HEAD", "--", "--hard"],
        &["restore", "--staged", "file.txt"],
        &["restore", "-S", "file.txt"],
        &["worktree", "list", "--porcelain", "-z"],
        &["worktree", "prune"],
        &["worktree", "repair", "--"],
        &["worktree", "remove", "../other"],
        &["stash", "store", "-m", "kept", "0123abc"],
        &["stash", "drop", "stash@{0}"],
        &["stash", "list"],
        &["apply", "--cached", "--", "change.patch"],
        &["read-tree", "HEAD"],
    ];
    for invocation in never_ask {
        let command = git(&[&["-C", "/work/api"], invocation].concat());
        assert!(
            git_credential_source(&command, || panic!("{invocation:?} never asks")).is_none(),
            "{invocation:?}"
        );
    }
}

#[test]
fn a_lookup_that_ends_cancelled_configures_nothing_of_what_the_provider_answered() {
    let source = GitCredentialSource(Arc::new(|_| {
        answering(vec![credential_as(
            TEAM_API,
            "x-access-token",
            "test-token",
        )])
    }));
    let mut command = fetch();

    let cancelled = source
        .provide(
            &mut command,
            &GitCredentialRequest {
                target: GitCredentialTarget::Clone(TEAM_API),
                cancelled: &|| true,
            },
            None,
        )
        .err()
        .expect("the lookup was cancelled");

    assert!(matches!(
        cancelled.kind(),
        crate::error::ErrorKind::Cancelled
    ));
    assert_eq!(command.get_envs().count(), 0);
}

#[test]
fn the_provider_is_told_what_runs_and_can_see_it_cancelled() {
    static SEEN: std::sync::Mutex<Vec<(String, bool)>> = std::sync::Mutex::new(Vec::new());
    let source = GitCredentialSource(Arc::new(|request| {
        let target = match request.target {
            GitCredentialTarget::Repository(workdir) => format!("repository {}", workdir.display()),
            GitCredentialTarget::Clone(url) => format!("clone {url}"),
        };
        SEEN.lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((target, request.is_cancelled()));
        GitCredentialAnswer::default()
    }));
    let mut command = fetch();

    for (target, cancelled) in [
        (
            GitCredentialTarget::Repository(Path::new("/work/api")),
            false,
        ),
        (GitCredentialTarget::Clone(TEAM_API), true),
    ] {
        let provided = source.provide(
            &mut command,
            &GitCredentialRequest {
                target,
                cancelled: &|| cancelled,
            },
            None,
        );
        assert_eq!(
            provided
                .err()
                .is_some_and(|error| matches!(error.kind(), crate::error::ErrorKind::Cancelled)),
            cancelled,
            "{target:?}"
        );
    }

    assert_eq!(
        *SEEN.lock().unwrap_or_else(|e| e.into_inner()),
        [
            ("repository /work/api".to_owned(), false),
            (format!("clone {TEAM_API}"), true)
        ]
    );
}
