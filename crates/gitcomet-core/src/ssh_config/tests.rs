use super::*;

fn parsed(text: &str) -> SshConfig {
    SshConfig::from_text(text)
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn host_blocks_give_their_host_name_to_matching_aliases() {
    let config = parsed(
        "Host github-work github-personal\n\
         \x20   HostName github.com\n\
         Host gitlab-*\n\
         \x20   HostName gitlab.com\n\
         Host ?ea\n\
         \x20   HostName tea.example.org\n",
    );
    for (alias, expected) in [
        ("github-work", Some("github.com")),
        ("github-personal", Some("github.com")),
        ("GitHub-Work", Some("github.com")),
        ("gitlab-team", Some("gitlab.com")),
        ("gitlab-", Some("gitlab.com")),
        ("tea", Some("tea.example.org")),
        ("ttea", None),
        ("github", None),
        ("elsewhere", None),
    ] {
        assert_eq!(config.host_name(alias).as_deref(), expected, "{alias}");
    }
}

#[test]
fn a_negated_pattern_excludes_a_host_the_line_would_match() {
    let config = parsed(
        "Host !github-private github-*\n\
         \x20   HostName github.com\n\
         Host github-private\n\
         \x20   HostName git.example.org\n",
    );
    assert_eq!(
        config.host_name("github-work").as_deref(),
        Some("github.com")
    );
    assert_eq!(
        config.host_name("github-private").as_deref(),
        Some("git.example.org")
    );
    assert_eq!(
        parsed("Host !only-negated\n HostName x.org").host_name("other"),
        None
    );
}

#[test]
fn the_first_host_name_that_applies_wins() {
    let config = parsed(
        "HostName everyone.example.org\n\
         Host work\n\
         \x20   HostName work.example.org\n",
    );
    assert_eq!(
        config.host_name("work").as_deref(),
        Some("everyone.example.org"),
        "settings before the first Host line apply to every host"
    );

    let config = parsed(
        "Host work\n\
         \x20   HostName first.example.org\n\
         Host *\n\
         \x20   HostName fallback.example.org\n",
    );
    assert_eq!(
        config.host_name("work").as_deref(),
        Some("first.example.org")
    );
    assert_eq!(
        config.host_name("other").as_deref(),
        Some("fallback.example.org")
    );
}

#[test]
fn host_name_expands_the_alias_and_percent_tokens_only() {
    assert_eq!(
        parsed("Host *\n HostName %h.corp.example.org")
            .host_name("git")
            .as_deref(),
        Some("git.corp.example.org")
    );
    assert_eq!(
        parsed("Host *\n HostName 100%%.example.org")
            .host_name("git")
            .as_deref(),
        Some("100%.example.org")
    );
    for value in ["%r.example.org", "%", "%h%"] {
        assert_eq!(
            parsed(&format!("Host *\n HostName {value}")).host_name("git"),
            None,
            "{value}"
        );
    }
}

#[test]
fn match_blocks_are_never_evaluated() {
    let config = parsed(
        "Match host work\n\
         \x20   HostName match.example.org\n\
         Host work\n\
         \x20   HostName host.example.org\n",
    );
    assert_eq!(
        config.host_name("work").as_deref(),
        Some("host.example.org")
    );
}

#[test]
fn lines_take_equals_signs_quotes_comments_and_any_keyword_case() {
    let config = parsed(
        "# a comment line\n\
         \n\
         HOST=\"work\" # trailing comment\n\
         \thostname = \"github.com\"\n\
         Host personal\n\
         HostName=gitlab.com\n",
    );
    assert_eq!(config.host_name("work").as_deref(), Some("github.com"));
    assert_eq!(config.host_name("personal").as_deref(), Some("gitlab.com"));
}

#[test]
fn wildcard_patterns_match_like_openssh() {
    for (pattern, text, expected) in [
        ("*", "", true),
        ("*", "anything", true),
        ("a*c", "abbbc", true),
        ("a*c", "abbbd", false),
        ("*.example.org", "git.example.org", true),
        ("*.example.org", "example.org", false),
        ("a?c", "abc", true),
        ("a?c", "ac", false),
        ("*a*b", "xaxxab", true),
        ("work", "work2", false),
    ] {
        assert_eq!(wildcard_match(pattern, text), expected, "{pattern} {text}");
    }
}

#[test]
fn includes_read_in_place_relative_to_the_ssh_directory() {
    let home = tempfile::tempdir().unwrap();
    let ssh = home.path().join(".ssh");
    write(
        &ssh.join("config"),
        "Include config.d/*.conf ~/elsewhere/extra\n\
         Host work\n\
         \x20   HostName late.example.org\n",
    );
    write(
        &ssh.join("config.d/b.conf"),
        "Host work\n HostName b.example.org\n",
    );
    write(
        &ssh.join("config.d/a.conf"),
        "Host work\n HostName a.example.org\n",
    );
    write(
        &ssh.join("config.d/skipped.txt"),
        "Host txt\n HostName txt.example.org\n",
    );
    write(
        &home.path().join("elsewhere/extra"),
        "Host extra\n HostName extra.example.org\n",
    );

    let config = read_config_in_home(home.path());
    let host_name = |alias| config.host_name(alias);
    assert_eq!(
        host_name("work").as_deref(),
        Some("a.example.org"),
        "included files are read in name order, before later lines"
    );
    assert_eq!(host_name("extra").as_deref(), Some("extra.example.org"));
    assert_eq!(host_name("txt"), None);
}

#[test]
fn an_include_applies_only_where_its_line_does() {
    let home = tempfile::tempdir().unwrap();
    let ssh = home.path().join(".ssh");
    write(
        &ssh.join("config"),
        "Host personal\n\
         \x20   Include personal.conf\n\
         Host work\n\
         \x20   Include work.conf\n\
         \x20   HostName after-include.example.org\n",
    );
    write(
        &ssh.join("personal.conf"),
        "HostName personal.example.org\n",
    );
    write(
        &ssh.join("work.conf"),
        "Host other\n HostName other.example.org\n",
    );

    let config = read_config_in_home(home.path());
    assert_eq!(
        config.host_name("personal").as_deref(),
        Some("personal.example.org")
    );
    assert_eq!(
        config.host_name("work").as_deref(),
        Some("after-include.example.org"),
        "a Host line inside an included file ends at that file"
    );
    assert_eq!(
        config.host_name("other").as_deref(),
        None,
        "an include under a Host line that does not match is skipped"
    );
}

#[test]
fn an_include_cycle_stops_at_the_depth_limit() {
    let home = tempfile::tempdir().unwrap();
    let ssh = home.path().join(".ssh");
    write(
        &ssh.join("config"),
        "Include config\nHost work\n HostName w.example.org\n",
    );

    let config = read_config_in_home(home.path());
    assert_eq!(config.host_name("work").as_deref(), Some("w.example.org"));
}

#[test]
fn a_home_without_a_config_sets_nothing() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(read_config_in_home(home.path()), SshConfig::EMPTY);
    write(&home.path().join(".ssh/config"), "Include missing.conf\n");
    assert_eq!(
        read_config_in_home(home.path()).host_name("work"),
        None,
        "an include that names no file is skipped"
    );
}
