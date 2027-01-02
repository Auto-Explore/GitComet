use super::*;

fn env(command: &Command) -> BTreeMap<String, Option<String>> {
    command
        .get_envs()
        .map(|(name, value)| {
            (
                name.to_string_lossy().into_owned(),
                value.map(|value| value.to_string_lossy().into_owned()),
            )
        })
        .collect()
}

fn env_name_eq(name: &str, expected: &str) -> bool {
    if cfg!(windows) {
        name.eq_ignore_ascii_case(expected)
    } else {
        name == expected
    }
}

fn value<'a>(env: &'a BTreeMap<String, Option<String>>, name: &str) -> Option<&'a str> {
    env.iter()
        .find(|(key, _)| env_name_eq(key, name))
        .and_then(|(_, value)| value.as_deref())
}

fn removed(env: &BTreeMap<String, Option<String>>, name: &str) -> bool {
    env.iter()
        .any(|(key, value)| env_name_eq(key, name) && value.is_none())
}

#[test]
fn proxy_urls_need_a_known_scheme_a_host_and_a_port_and_no_password() {
    let endpoint = validate_proxy_url("socks5h://me@proxy.local:1080/").unwrap();
    assert_eq!(
        endpoint,
        ProxyEndpoint {
            scheme: "socks5h".into(),
            user: Some("me".into()),
            host: "proxy.local".into(),
            port: 1080,
        }
    );
    assert_eq!(
        validate_proxy_url("HTTP://127.0.0.1:7890").unwrap().scheme,
        "http"
    );
    assert_eq!(
        validate_proxy_url("https://[::1]:8443").unwrap().host,
        "::1"
    );
    for (url, error) in [
        ("", ProxyUrlError::Empty),
        ("http://proxy :8080", ProxyUrlError::Whitespace),
        ("http://proxy:80\n80", ProxyUrlError::Whitespace),
        ("proxy:8080", ProxyUrlError::Scheme),
        ("ftp://proxy:21", ProxyUrlError::Scheme),
        ("socks4://proxy:1080", ProxyUrlError::Scheme),
        ("http://me:secret@proxy:8080", ProxyUrlError::Password),
        ("http://:8080", ProxyUrlError::Host),
        ("http://pro!xy:8080", ProxyUrlError::Host),
        ("http://::1:8080", ProxyUrlError::Ipv6Brackets),
        ("http://[::1]", ProxyUrlError::Port),
        ("http://[zz]:80", ProxyUrlError::Host),
        ("http://proxy", ProxyUrlError::Port),
        ("http://proxy:0", ProxyUrlError::Port),
        ("http://proxy:65536", ProxyUrlError::Port),
        ("http://proxy:port", ProxyUrlError::Port),
        ("http://proxy:8080/path", ProxyUrlError::Path),
    ] {
        assert_eq!(validate_proxy_url(url), Err(error), "{url:?}");
    }
}

#[test]
fn a_custom_policy_trims_the_url_and_splits_the_bypass_list() {
    let policy = ProxyPolicy::custom(
        " http://proxy:8080 ",
        "localhost, .corp.example\n10.0.0.0/8,,LOCALHOST",
    )
    .unwrap();
    assert_eq!(
        policy,
        ProxyPolicy::Custom {
            url: "http://proxy:8080".into(),
            bypass: vec![
                "localhost".into(),
                ".corp.example".into(),
                "10.0.0.0/8".into()
            ],
        }
    );
    assert_eq!(policy.bypass_text(), "localhost, .corp.example, 10.0.0.0/8");
    assert_eq!(
        ProxyPolicy::custom("http://proxy:8080", "bad host!"),
        Err(ProxyUrlError::BypassHost)
    );
    let stored = ProxyPolicy::Custom {
        url: "http://me:secret@proxy:8080".into(),
        bypass: Vec::new(),
    };
    assert_eq!(stored.validate(), Err(ProxyUrlError::Password));
    assert_eq!(stored.label(), "Custom: http://me:***@proxy:8080");
}

#[test]
fn policies_round_trip_through_json_by_mode() {
    for (policy, json) in [
        (ProxyPolicy::System, r#"{"mode":"system"}"#),
        (ProxyPolicy::Direct, r#"{"mode":"direct"}"#),
        (
            ProxyPolicy::Custom {
                url: "http://p:1".into(),
                bypass: vec!["localhost".into()],
            },
            r#"{"mode":"custom","url":"http://p:1","bypass":["localhost"]}"#,
        ),
    ] {
        assert_eq!(serde_json::to_string(&policy).unwrap(), json);
        assert_eq!(serde_json::from_str::<ProxyPolicy>(json).unwrap(), policy);
    }
    assert_eq!(
        serde_json::from_str::<ProxyPolicy>(r#"{"mode":"custom","url":"http://p:1"}"#).unwrap(),
        ProxyPolicy::Custom {
            url: "http://p:1".into(),
            bypass: Vec::new()
        }
    );
}

#[test]
fn passwords_are_masked_wherever_a_url_appears_in_text() {
    assert_eq!(
        mask_proxy_url(
            "fatal: unable to access 'https://x.test/r.git/': Failed to connect to proxy http://me:s3cret@10.0.0.1:3128 (socks5h://a:b@[::1]:1)"
        ),
        "fatal: unable to access 'https://x.test/r.git/': Failed to connect to proxy http://me:***@10.0.0.1:3128 (socks5h://a:***@[::1]:1)"
    );
    assert_eq!(mask_proxy_url("http://me@proxy:1"), "http://me@proxy:1");
    assert_eq!(mask_proxy_url("no url here"), "no url here");
    assert_eq!(mask_proxy_url("trailing ://"), "trailing ://");
}

#[test]
fn the_deepest_repository_folder_wins_and_siblings_do_not_match() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    let sibling = root.path().join("repo-2");
    let nested = repo.join("vendor").join("lib");
    for dir in [&repo, &sibling, &nested] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let custom = ProxyPolicy::custom("http://proxy:8080", "").unwrap();
    let mut routing = ProxyRouting {
        global: ProxyPolicy::Direct,
        ..Default::default()
    };
    routing.set_repository(&repo, Some(custom.clone()));
    routing.set_repository(&nested, Some(ProxyPolicy::System));
    assert_eq!(routing.policy_for(Some(&repo)), &custom);
    assert_eq!(routing.policy_for(Some(&repo.join("vendor"))), &custom);
    assert_eq!(routing.policy_for(Some(&nested)), &ProxyPolicy::System);
    assert_eq!(routing.policy_for(Some(&sibling)), &ProxyPolicy::Direct);
    assert_eq!(routing.policy_for(None), &ProxyPolicy::Direct);
    assert_eq!(routing.repository_rule(&repo), Some(&custom));
    routing.set_repository(&repo, None);
    assert_eq!(routing.policy_for(Some(&repo)), &ProxyPolicy::Direct);
    assert_eq!(routing.repository_rule(&repo), None);
}

#[test]
fn system_mode_leaves_the_command_alone() {
    let mut command = Command::new("git");
    apply_proxy_policy(&mut command, &ProxyPolicy::System);
    assert!(env(&command).is_empty());
}

#[test]
fn direct_mode_clears_proxies_and_overrides_the_git_configuration() {
    let mut command = Command::new("git");
    command.env("HTTPS_PROXY", "http://inherited:1");
    apply_proxy_policy(&mut command, &ProxyPolicy::Direct);
    let env = env(&command);
    for name in PROXY_VARIABLES {
        assert!(removed(&env, name), "{name}");
    }
    assert_eq!(value(&env, "NO_PROXY"), Some("*"));
    assert_eq!(value(&env, "no_proxy"), Some("*"));
    let count: usize = value(&env, "GIT_CONFIG_COUNT").unwrap().parse().unwrap();
    let index = count - 1;
    assert_eq!(
        value(&env, &format!("GIT_CONFIG_KEY_{index}")),
        Some("http.proxy")
    );
    assert_eq!(value(&env, &format!("GIT_CONFIG_VALUE_{index}")), Some(""));
    assert!(command.get_args().all(|arg| arg != "http.proxy"));
}

#[test]
fn custom_mode_sets_every_variable_and_appends_to_an_existing_config_count() {
    let mut command = Command::new("git");
    command
        .env("GIT_CONFIG_COUNT", "2")
        .env("GIT_CONFIG_KEY_0", "user.name")
        .env("GIT_CONFIG_VALUE_0", "Me")
        .env("GIT_CONFIG_KEY_1", "core.autocrlf")
        .env("GIT_CONFIG_VALUE_1", "false");
    let policy = ProxyPolicy::custom("socks5h://127.0.0.1:1080", "localhost .lan").unwrap();
    apply_proxy_policy(&mut command, &policy);
    let env = env(&command);
    for name in PROXY_VARIABLES {
        assert_eq!(
            value(&env, name),
            Some("socks5h://127.0.0.1:1080"),
            "{name}"
        );
    }
    assert_eq!(value(&env, "NO_PROXY"), Some("localhost,.lan"));
    assert_eq!(value(&env, "GIT_CONFIG_COUNT"), Some("3"));
    assert_eq!(value(&env, "GIT_CONFIG_KEY_0"), Some("user.name"));
    assert_eq!(value(&env, "GIT_CONFIG_KEY_2"), Some("http.proxy"));
    assert_eq!(
        value(&env, "GIT_CONFIG_VALUE_2"),
        Some("socks5h://127.0.0.1:1080")
    );
    assert!(
        command
            .get_args()
            .all(|arg| !arg.to_string_lossy().contains("127.0.0.1")),
        "the URL stays off the command line"
    );

    let mut without_bypass = Command::new("git");
    without_bypass.env("NO_PROXY", "inherited");
    apply_proxy_policy(
        &mut without_bypass,
        &ProxyPolicy::custom("http://proxy:8080", "").unwrap(),
    );
    assert!(removed(&env_of(&without_bypass), "NO_PROXY"));
}

fn env_of(command: &Command) -> BTreeMap<String, Option<String>> {
    env(command)
}

#[test]
fn a_listening_proxy_is_reached_and_a_closed_port_is_reported() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let endpoint = validate_proxy_url(&format!("http://127.0.0.1:{port}")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    assert!(probe_proxy(&endpoint, deadline, &|| false).is_ok());
    assert_eq!(
        probe_proxy(&endpoint, deadline, &|| true),
        Err(ProxyProbeError::Cancelled)
    );
    drop(listener);
    // A program that another test is starting can hold a copy of the listener
    // until it runs, so the port may close a moment later.
    let error = loop {
        match probe_proxy(&endpoint, deadline, &|| false) {
            Ok(_) => std::thread::sleep(Duration::from_millis(5)),
            Err(error) => break error,
        }
    };
    assert!(
        matches!(
            error,
            ProxyProbeError::Connect { .. } | ProxyProbeError::TimedOut { .. }
        ),
        "{error:?}"
    );
    assert!(
        error
            .to_string()
            .starts_with("Cannot connect to the proxy at 127.0.0.1:")
    );
}

#[test]
fn the_bypass_list_decides_the_route_like_curl_does() {
    let route = |url: &str, bypass: &str| {
        let policy = ProxyPolicy::custom("http://proxy:8080", bypass).unwrap();
        ConnectionRoute::for_remote(url, &policy)
    };
    for (host, bypass) in [
        ("localhost", "localhost"),
        ("me:pw@LocalHost:3000", "10.0.0.0/8, localhost"),
        ("git.example.com", "example.com"),
        ("git.example.com.", ".example.com"),
        ("example.com", ".example.com."),
        ("10.1.2.3:8080", "10.0.0.0/8"),
        ("10.1.2.3", "10.1.2.3"),
        ("[::1]:3000", "::1"),
        ("[fe80::1]", "fe80::/10"),
        ("anything.test", "*"),
    ] {
        let url = format!("https://{host}/r.git");
        assert_eq!(route(&url, bypass), ConnectionRoute::Bypass, "{url}");
    }
    for (host, bypass) in [
        ("example.com", ""),
        ("notexample.com", "example.com"),
        ("example.com", "git.example.com"),
        ("example.com.evil.test", "example.com"),
        ("11.1.2.3", "10.0.0.0/8"),
        ("10.1.2.3", "0.0.0.0/0, 10.1.2.4, 10.1.2.3/64"),
        ("[::1]", "0.0.0.1, ::2"),
        ("anything.test", "*, localhost"),
        ("localhost@example.com", "localhost"),
    ] {
        let url = format!("https://{host}/r.git");
        assert_eq!(route(&url, bypass), ConnectionRoute::Proxy, "{url}");
    }
    let url = "https://localhost/r.git";
    assert_eq!(
        ConnectionRoute::for_remote(url, &ProxyPolicy::Direct),
        ConnectionRoute::Direct
    );
    assert_eq!(
        ConnectionRoute::for_remote(url, &ProxyPolicy::System),
        ConnectionRoute::System
    );
}

#[test]
fn the_test_prefers_an_http_origin_and_skips_ssh_remotes() {
    let remote = |name: &str, url: &str| crate::domain::Remote {
        name: name.into(),
        url: Some(url.into()),
        default_branch: None,
    };
    let remotes = [
        remote("fork", "git@github.com:me/r.git"),
        remote("mirror", "HTTPS://mirror.test/r.git"),
        remote("origin", "https://origin.test/r.git"),
    ];
    assert_eq!(http_remote_for_test(&remotes).unwrap().name, "origin");
    assert_eq!(http_remote_for_test(&remotes[..2]).unwrap().name, "mirror");
    assert!(http_remote_for_test(&remotes[..1]).is_none());
    let reached = RemoteConnectionTest::Reached {
        remote: "origin".into(),
        route: ConnectionRoute::Proxy,
        elapsed: Duration::from_millis(182),
    };
    assert_eq!(
        reached.message(),
        "Reached origin through the proxy (182 ms)"
    );
    assert_eq!(
        RemoteConnectionTest::NoHttpRemote.message(),
        "No HTTP or HTTPS remote to test"
    );
    assert_eq!(
        RemoteConnectionTest::RemoteFailed {
            remote: "origin".into(),
            detail: "proxy http://me:pw@p:1 refused".into(),
        }
        .message(),
        "Cannot reach origin: proxy http://me:***@p:1 refused"
    );
}
