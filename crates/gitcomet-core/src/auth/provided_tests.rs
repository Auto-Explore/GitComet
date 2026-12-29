use super::*;
use crate::auth::askpass::PromptAuth;
use crate::auth::{AuthChallenge, GitAuthKind, StagedGitAuth};
use std::process::Command;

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

    assert_eq!(set(&command, "GIT_CONFIG_COUNT").as_deref(), Some("6"));
    let settings: Vec<(String, String)> = (0..6)
        .map(|index| {
            (
                set(&command, &format!("GIT_CONFIG_KEY_{index}")).expect("a key"),
                set(&command, &format!("GIT_CONFIG_VALUE_{index}")).expect("a value"),
            )
        })
        .collect();
    assert_eq!(
        settings
            .iter()
            .map(|(key, _)| key.as_str())
            .collect::<Vec<_>>(),
        [
            "credential.https://forge.test/team/api.git.helper",
            "credential.https://forge.test/team/api.git.helper",
            "credential.https://forge.test/team/api.git.useHttpPath",
            "credential.https://other.test/team/web.helper",
            "credential.https://other.test/team/web.helper",
            "credential.https://other.test/team/web.useHttpPath",
        ]
    );
    assert_eq!(settings[0].1, "", "the user's own helpers are reset first");
    assert!(settings[1].1.starts_with('!'), "{}", settings[1].1);
    assert_eq!(settings[2].1, "true");
    assert!(
        !settings
            .iter()
            .any(|(_, value)| value.contains("test-token")),
        "no secret is written into a setting"
    );
    assert_eq!(
        set(&command, "GITCOMET_PROVIDED_USERNAME_0").as_deref(),
        Some("x-access-token")
    );
    assert_eq!(
        set(&command, "GITCOMET_PROVIDED_SECRET_0").as_deref(),
        Some("first-test-token")
    );
    assert_eq!(
        set(&command, "GITCOMET_PROVIDED_USERNAME_1").as_deref(),
        Some("oauth2")
    );
    assert_eq!(
        set(&command, "GITCOMET_PROVIDED_SECRET_1").as_deref(),
        Some("second-test-token")
    );
    assert_eq!(
        set(&command, "GITCOMET_PROVIDED_CREDENTIAL_LOG"),
        Some(provided.log.to_string_lossy().into_owned())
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
fn nothing_to_provide_and_nothing_to_report_leaves_the_command_alone() {
    let mut command = fetch();

    let provided =
        ProvidedGitCredentials::configure(&mut command, GitCredentialAnswer::default(), None)
            .expect("no file is needed");

    assert!(provided.is_none());
    assert_eq!(command.get_envs().count(), 0);
}

#[test]
fn a_typed_login_replaces_the_provided_credentials_of_its_own_host_only() {
    let credentials = || {
        answering(vec![
            credential_as(
                "https://forge.test/team/api.git",
                "x-access-token",
                "first-test-token",
            ),
            credential_as(
                "https://forge.test:8443/team/api.git",
                "x-access-token",
                "port-test-token",
            ),
            credential_as("https://other.test/team/web", "oauth2", "second-test-token"),
        ])
    };
    for prompt in [
        "Username for 'https://forge.test': ",
        "Password for 'https://alice@forge.test': ",
        "Username for 'https://forge.test/team/api.git': ",
    ] {
        let mut command = fetch();

        ProvidedGitCredentials::configure(&mut command, credentials(), Some(&typed_login(prompt)))
            .expect("the log file is created")
            .expect("the other hosts' credentials are configured");

        assert_eq!(
            set(&command, "GIT_CONFIG_COUNT").as_deref(),
            Some("6"),
            "{prompt}"
        );
        assert_eq!(
            set(&command, "GIT_CONFIG_KEY_0").as_deref(),
            Some("credential.https://forge.test:8443/team/api.git.helper"),
            "{prompt}"
        );
        assert_eq!(
            set(&command, "GIT_CONFIG_KEY_3").as_deref(),
            Some("credential.https://other.test/team/web.helper"),
            "{prompt}"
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
