use super::*;

#[test]
fn path_encoding_preserves_separators_and_normalizes_windows_paths() {
    assert_eq!(
        encode_path(r"src\ä file+#%.rs"),
        "src/%C3%A4%20file%2B%23%25.rs"
    );
    assert_eq!(encode_path("src/az-_.~09.rs"), "src/az-_.~09.rs");
}

/// Full-length ids of both object formats, so width-sensitive tests share
/// one recognizable pattern.
const SHA1_ID: &str = "0123456789abcdef0123456789abcdef01234567";
const SHA256_ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn remote(name: &str, url: &str) -> Remote {
    Remote {
        name: name.to_string(),
        url: Some(url.to_string()),
        default_branch: None,
    }
}

#[test]
fn origin_is_preferred_over_other_remotes() {
    let remotes = [
        remote("upstream", "https://github.com/other/repo.git"),
        remote("origin", "git@github.com:Auto-Explore/GitComet.git"),
    ];
    assert_eq!(
        origin_remote(&remotes).map(|r| r.name.as_str()),
        Some("origin")
    );
}

#[test]
fn falls_back_to_first_remote_with_url_when_origin_is_missing() {
    let remotes = [
        remote("upstream", "git@github.com:other/repo.git"),
        remote("mirror", "https://example.com/mirror.git"),
    ];
    assert_eq!(
        origin_remote(&remotes).map(|r| r.name.as_str()),
        Some("upstream")
    );
    assert_eq!(origin_remote(&[]), None);
}

fn remote_branch(remote: &str, name: &str) -> RemoteBranch {
    RemoteBranch {
        remote: remote.to_string(),
        name: name.to_string(),
        target: crate::domain::CommitId("abc123".into()),
    }
}

#[test]
fn branch_exists_on_permalink_remote_when_pushed_to_origin() {
    let remotes = [remote("origin", "git@github.com:org/repo.git")];
    let remote_branches = [
        remote_branch("origin", "main"),
        remote_branch("origin", "feature/x"),
    ];
    assert!(branch_exists_on_permalink_remote(
        &remotes,
        &remote_branches,
        "feature/x"
    ));
}

#[test]
fn local_only_branch_is_not_on_permalink_remote() {
    let remotes = [remote("origin", "git@github.com:org/repo.git")];
    let remote_branches = [remote_branch("origin", "main")];
    assert!(!branch_exists_on_permalink_remote(
        &remotes,
        &remote_branches,
        "permalink-copy"
    ));
    assert!(!branch_exists_on_permalink_remote(&remotes, &[], "main"));
    assert!(!branch_exists_on_permalink_remote(
        &[],
        &remote_branches,
        "main"
    ));
}

#[test]
fn branch_pushed_to_another_remote_does_not_count_for_the_permalink_remote() {
    let remotes = [remote("origin", "git@github.com:org/repo.git")];
    let remote_branches = [remote_branch("backup", "feature")];
    // The permalink is based on `origin`, where the branch has no
    // counterpart, so the link would not resolve.
    assert!(!branch_exists_on_permalink_remote(
        &remotes,
        &remote_branches,
        "feature"
    ));
}

#[test]
fn branch_is_checked_against_the_fallback_remote_when_origin_is_missing() {
    let remotes = [remote("upstream", "git@github.com:org/repo.git")];
    let remote_branches = [remote_branch("upstream", "feature")];
    assert!(branch_exists_on_permalink_remote(
        &remotes,
        &remote_branches,
        "feature"
    ));
    assert!(!branch_exists_on_permalink_remote(
        &remotes,
        &remote_branches,
        "other"
    ));
}

#[test]
fn commit_permalink_for_ssh_github_remote() {
    let remotes = [remote("origin", "git@github.com:Auto-Explore/GitComet.git")];
    assert_eq!(
        commit_permalink(&remotes, &SshConfig::EMPTY, "abc123").as_deref(),
        Some("https://github.com/Auto-Explore/GitComet/commit/abc123")
    );
}

#[test]
fn commit_permalink_for_https_github_remote_without_git_suffix() {
    let remotes = [remote("origin", "https://github.com/Auto-Explore/GitComet")];
    assert_eq!(
        commit_permalink(&remotes, &SshConfig::EMPTY, "abc123").as_deref(),
        Some("https://github.com/Auto-Explore/GitComet/commit/abc123")
    );
}

#[test]
fn commit_permalink_for_gitlab_uses_dash_dash_paths() {
    let remotes = [remote("origin", "git@gitlab.com:group/subgroup/repo.git")];
    assert_eq!(
        commit_permalink(&remotes, &SshConfig::EMPTY, "abc123").as_deref(),
        Some("https://gitlab.com/group/subgroup/repo/-/commit/abc123")
    );
}

#[test]
fn commit_permalink_for_bitbucket_uses_commits_path() {
    let remotes = [remote("origin", "https://bitbucket.org/team/repo.git")];
    assert_eq!(
        commit_permalink(&remotes, &SshConfig::EMPTY, "abc123").as_deref(),
        Some("https://bitbucket.org/team/repo/commits/abc123")
    );
}

#[test]
fn commit_permalink_for_self_hosted_forge_uses_github_paths() {
    let remotes = [remote(
        "origin",
        "ssh://git@git.example.com:2222/org/repo.git",
    )];
    assert_eq!(
        commit_permalink(&remotes, &SshConfig::EMPTY, "abc123").as_deref(),
        Some("https://git.example.com/org/repo/commit/abc123")
    );
}

#[test]
fn commit_permalink_keeps_http_scheme() {
    let remotes = [remote("origin", "http://github.com/org/repo.git")];
    assert_eq!(
        commit_permalink(&remotes, &SshConfig::EMPTY, "abc123").as_deref(),
        Some("http://github.com/org/repo/commit/abc123")
    );
}

#[test]
fn web_urls_keep_an_http_port_but_drop_an_ssh_port() {
    // Gitea's default port; the web UI is served on it too.
    let gitea = [remote("origin", "http://localhost:3000/org/repo.git")];
    assert_eq!(
        commit_permalink(&gitea, &SshConfig::EMPTY, "abc123").as_deref(),
        Some("http://localhost:3000/org/repo/commit/abc123")
    );
    let https = [remote(
        "origin",
        "https://git.example.com:8443/org/repo.git",
    )];
    assert_eq!(
        commit_permalink(&https, &SshConfig::EMPTY, "abc123").as_deref(),
        Some("https://git.example.com:8443/org/repo/commit/abc123")
    );
    let default_port = [remote("origin", "https://github.com:443/org/repo.git")];
    assert_eq!(
        commit_permalink(&default_port, &SshConfig::EMPTY, "abc123").as_deref(),
        Some("https://github.com/org/repo/commit/abc123")
    );
}

#[test]
fn userinfo_is_stripped_from_the_host_only() {
    let token = [remote(
        "origin",
        "https://user:token@github.com/org/repo.git",
    )];
    assert_eq!(
        commit_permalink(&token, &SshConfig::EMPTY, "abc123").as_deref(),
        Some("https://github.com/org/repo/commit/abc123")
    );
    let at_in_path = [remote("origin", "https://git.example.com/org/repo@v2.git")];
    assert_eq!(
        commit_permalink(&at_in_path, &SshConfig::EMPTY, "abc123").as_deref(),
        Some("https://git.example.com/org/repo@v2/commit/abc123")
    );
}

#[test]
fn file_permalink_encodes_path_and_uses_blob_path() {
    let remotes = [remote("origin", "git@github.com:Auto-Explore/GitComet.git")];
    assert_eq!(
        file_permalink(&remotes, &SshConfig::EMPTY, "main", "src/my file#1.rs").as_deref(),
        Some("https://github.com/Auto-Explore/GitComet/blob/main/src/my%20file%231.rs")
    );
}

/// A raw `#` starts the URL fragment, so the link opened the branch's parent
/// path, and a raw `%` is a malformed escape.
#[test]
fn file_permalink_encodes_the_branch_name_on_every_forge() {
    for (url, expected) in [
        (
            "git@github.com:org/repo.git",
            "https://github.com/org/repo/blob/fix/%23123%25/src/main.rs",
        ),
        (
            "git@gitlab.com:group/repo.git",
            "https://gitlab.com/group/repo/-/blob/fix/%23123%25/src/main.rs",
        ),
        (
            "git@bitbucket.org:team/repo.git",
            "https://bitbucket.org/team/repo/src/fix/%23123%25/src/main.rs",
        ),
        (
            "git@codeberg.org:org/repo.git",
            "https://codeberg.org/org/repo/src/branch/fix/%23123%25/src/main.rs",
        ),
        (
            "ssh://git-codecommit.us-east-1.amazonaws.com/v1/repos/my-repo",
            "https://us-east-1.console.aws.amazon.com/codesuite/codecommit/repositories/my-repo/browse/refs/heads/fix/%23123%25/--/src/main.rs",
        ),
        (
            "https://dev.azure.com/org/project/_git/repo",
            "https://dev.azure.com/org/project/_git/repo?path=/src/main.rs&version=GBfix/%23123%25&_a=contents",
        ),
    ] {
        let remotes = [remote("origin", url)];
        assert_eq!(
            file_permalink(&remotes, &SshConfig::EMPTY, "fix/#123%", "src/main.rs").as_deref(),
            Some(expected),
            "{url}"
        );
    }
}

#[test]
fn file_permalink_normalizes_backslashes_to_forward_slashes() {
    let remotes = [remote("origin", "git@github.com:org/repo.git")];
    assert_eq!(
        file_permalink(
            &remotes,
            &SshConfig::EMPTY,
            "abc123",
            r"crates\gitcomet\src\lib.rs"
        )
        .as_deref(),
        Some("https://github.com/org/repo/blob/abc123/crates/gitcomet/src/lib.rs")
    );
}

#[test]
fn file_permalink_for_gitlab_and_bitbucket() {
    let gitlab = [remote("origin", "git@gitlab.com:group/repo.git")];
    assert_eq!(
        file_permalink(&gitlab, &SshConfig::EMPTY, "main", "a/b.txt").as_deref(),
        Some("https://gitlab.com/group/repo/-/blob/main/a/b.txt")
    );
    let bitbucket = [remote("origin", "git@bitbucket.org:team/repo.git")];
    assert_eq!(
        file_permalink(&bitbucket, &SshConfig::EMPTY, "main", "a/b.txt").as_deref(),
        Some("https://bitbucket.org/team/repo/src/main/a/b.txt")
    );
}

#[test]
fn commit_permalink_for_azure_devops_https_remote() {
    let remotes = [remote(
        "origin",
        "https://org@dev.azure.com/org/project/_git/repo",
    )];
    assert_eq!(
        commit_permalink(&remotes, &SshConfig::EMPTY, "abc123").as_deref(),
        Some("https://dev.azure.com/org/project/_git/repo/commit/abc123")
    );
}

#[test]
fn commit_permalink_for_azure_devops_ssh_remote() {
    let remotes = [remote(
        "origin",
        "git@ssh.dev.azure.com:v3/org/project/repo",
    )];
    assert_eq!(
        commit_permalink(&remotes, &SshConfig::EMPTY, "abc123").as_deref(),
        Some("https://dev.azure.com/org/project/_git/repo/commit/abc123")
    );
}

#[test]
fn commit_permalink_for_legacy_visualstudio_remotes() {
    let https = [remote(
        "origin",
        "https://org.visualstudio.com/project/_git/repo",
    )];
    assert_eq!(
        commit_permalink(&https, &SshConfig::EMPTY, "abc123").as_deref(),
        Some("https://org.visualstudio.com/project/_git/repo/commit/abc123")
    );
    let ssh = [remote(
        "origin",
        "git@vs-ssh.visualstudio.com:v3/org/project/repo",
    )];
    assert_eq!(
        commit_permalink(&ssh, &SshConfig::EMPTY, "abc123").as_deref(),
        Some("https://org.visualstudio.com/project/_git/repo/commit/abc123")
    );
}

#[test]
fn file_permalink_for_azure_devops_branch_reference() {
    let remotes = [remote(
        "origin",
        "git@ssh.dev.azure.com:v3/org/project/repo",
    )];
    assert_eq!(
        file_permalink(&remotes, &SshConfig::EMPTY, "main", "src/main.rs").as_deref(),
        Some(
            "https://dev.azure.com/org/project/_git/repo?path=/src/main.rs&version=GBmain&_a=contents"
        )
    );
}

#[test]
fn file_permalink_for_azure_devops_commit_reference() {
    let remotes = [remote(
        "origin",
        "https://dev.azure.com/org/project/_git/repo",
    )];
    // Both object formats are commits (`GC…`), not branches (`GB…`).
    for sha in [SHA1_ID, SHA256_ID] {
        assert_eq!(
            file_permalink(&remotes, &SshConfig::EMPTY, sha, "src/main.rs"),
            Some(format!(
                "https://dev.azure.com/org/project/_git/repo?path=/src/main.rs&version=GC{sha}&_a=contents"
            )),
            "{sha}"
        );
    }
}

#[test]
fn is_full_sha_accepts_40_and_64_hex_digits() {
    for (reference, expected) in [
        (SHA1_ID.to_string(), true),
        (SHA256_ID.to_string(), true),
        (SHA256_ID.to_uppercase(), true),
        (SHA1_ID[..39].to_string(), false),
        (SHA256_ID[..41].to_string(), false),
        (SHA256_ID[..63].to_string(), false),
        (format!("{SHA256_ID}a"), false),
        ("g".repeat(64), false),
    ] {
        assert_eq!(is_full_sha(&reference), expected, "{reference}");
    }
}

#[test]
fn file_permalink_for_azure_devops_encodes_path() {
    let remotes = [remote(
        "origin",
        "https://org.visualstudio.com/project/_git/repo",
    )];
    assert_eq!(
        file_permalink(&remotes, &SshConfig::EMPTY, "feature/x", "src/my file#1.rs").as_deref(),
        Some(
            "https://org.visualstudio.com/project/_git/repo?path=/src/my%20file%231.rs&version=GBfeature/x&_a=contents"
        )
    );
}

#[test]
fn azure_devops_remotes_with_unexpected_shapes_are_rejected() {
    // Missing the `_git` segment means the remote is not an Azure DevOps
    // repo, so no permalink should be produced instead of a broken one.
    let remotes = [remote("origin", "https://dev.azure.com/org/project/repo")];
    assert_eq!(
        commit_permalink(&remotes, &SshConfig::EMPTY, "abc123"),
        None
    );
    let ssh = [remote("origin", "git@ssh.dev.azure.com:v3/org/repo")];
    assert_eq!(commit_permalink(&ssh, &SshConfig::EMPTY, "abc123"), None);
}

#[test]
fn commit_permalink_for_gitea_and_codeberg() {
    let gitea = [remote("origin", "git@gitea.com:org/repo.git")];
    assert_eq!(
        commit_permalink(&gitea, &SshConfig::EMPTY, "abc123").as_deref(),
        Some("https://gitea.com/org/repo/commit/abc123")
    );
    let codeberg = [remote("origin", "https://codeberg.org/org/repo.git")];
    assert_eq!(
        commit_permalink(&codeberg, &SshConfig::EMPTY, "abc123").as_deref(),
        Some("https://codeberg.org/org/repo/commit/abc123")
    );
}

#[test]
fn file_permalink_for_gitea_uses_src_branch_and_src_commit() {
    let remotes = [remote("origin", "git@codeberg.org:org/repo.git")];
    assert_eq!(
        file_permalink(&remotes, &SshConfig::EMPTY, "main", "src/lib.rs").as_deref(),
        Some("https://codeberg.org/org/repo/src/branch/main/src/lib.rs")
    );
    // Both object formats are commits (`src/commit`), not branches.
    for sha in [SHA1_ID, SHA256_ID] {
        assert_eq!(
            file_permalink(&remotes, &SshConfig::EMPTY, sha, "src/lib.rs"),
            Some(format!(
                "https://codeberg.org/org/repo/src/commit/{sha}/src/lib.rs"
            )),
            "{sha}"
        );
    }
}

#[test]
fn commit_permalink_for_code_commit() {
    let remotes = [remote(
        "origin",
        "https://git-codecommit.eu-west-1.amazonaws.com/v1/repos/my-repo",
    )];
    assert_eq!(
        commit_permalink(&remotes, &SshConfig::EMPTY, "abc123").as_deref(),
        Some(
            "https://eu-west-1.console.aws.amazon.com/codesuite/codecommit/repositories/my-repo/commit/abc123"
        )
    );
}

#[test]
fn file_permalink_for_code_commit() {
    let remotes = [remote(
        "origin",
        "ssh://git-codecommit.us-east-1.amazonaws.com/v1/repos/my-repo",
    )];
    assert_eq!(
        file_permalink(&remotes, &SshConfig::EMPTY, "main", "src/lib.rs").as_deref(),
        Some(
            "https://us-east-1.console.aws.amazon.com/codesuite/codecommit/repositories/my-repo/browse/refs/heads/main/--/src/lib.rs"
        )
    );
    let sha = SHA1_ID;
    assert_eq!(
        file_permalink(&remotes, &SshConfig::EMPTY, sha, "src/lib.rs").as_deref(),
        Some(
            "https://us-east-1.console.aws.amazon.com/codesuite/codecommit/repositories/my-repo/browse/0123456789abcdef0123456789abcdef01234567/--/src/lib.rs"
        )
    );
}

#[test]
fn code_commit_remotes_with_unexpected_shapes_are_rejected() {
    // Missing region in the git host or a repo id containing slashes.
    let no_region = [remote(
        "origin",
        "https://git-codecommit.amazonaws.com/v1/repos/repo",
    )];
    assert_eq!(
        commit_permalink(&no_region, &SshConfig::EMPTY, "abc123"),
        None
    );
    let nested_repo = [remote(
        "origin",
        "https://git-codecommit.us-east-1.amazonaws.com/v1/repos/a/b",
    )];
    assert_eq!(
        commit_permalink(&nested_repo, &SshConfig::EMPTY, "abc123"),
        None
    );
}

#[test]
fn permalinks_reject_local_paths_and_unsupported_remotes() {
    assert_eq!(commit_permalink(&[], &SshConfig::EMPTY, "abc123"), None);
    let local = [remote("origin", "/srv/git/repo.git")];
    assert_eq!(commit_permalink(&local, &SshConfig::EMPTY, "abc123"), None);
    let windows_drive = [remote("origin", "C:/git/repo.git")];
    assert_eq!(
        commit_permalink(&windows_drive, &SshConfig::EMPTY, "abc123"),
        None
    );
    let no_path = [remote("origin", "https://github.com/owner")];
    assert_eq!(
        commit_permalink(&no_path, &SshConfig::EMPTY, "abc123"),
        None
    );
    let no_url = [Remote {
        name: "origin".to_string(),
        url: None,
        default_branch: None,
    }];
    assert_eq!(commit_permalink(&no_url, &SshConfig::EMPTY, "abc123"), None);
}

#[test]
fn remote_web_url_is_the_repository_page() {
    for (url, expected) in [
        (
            "git@github.com:Auto-Explore/GitComet.git",
            "https://github.com/Auto-Explore/GitComet",
        ),
        (
            "https://github.com/Auto-Explore/GitComet",
            "https://github.com/Auto-Explore/GitComet",
        ),
        (
            "https://user:token@github.com/org/repo.git",
            "https://github.com/org/repo",
        ),
        (
            "ssh://git@git.example.com:2222/org/repo.git",
            "https://git.example.com/org/repo",
        ),
        (
            "https://git.example.com:8443/org/repo.git",
            "https://git.example.com:8443/org/repo",
        ),
        (
            "http://localhost:3000/org/repo.git",
            "http://localhost:3000/org/repo",
        ),
        (
            "git@gitlab.com:group/subgroup/repo.git",
            "https://gitlab.com/group/subgroup/repo",
        ),
        (
            "git@ssh.dev.azure.com:v3/org/project/repo",
            "https://dev.azure.com/org/project/_git/repo",
        ),
        (
            "https://git-codecommit.eu-west-1.amazonaws.com/v1/repos/my-repo",
            "https://eu-west-1.console.aws.amazon.com/codesuite/codecommit/repositories/my-repo",
        ),
    ] {
        assert_eq!(
            remote_web_url(url, &SshConfig::EMPTY).as_deref(),
            Some(expected),
            "{url}"
        );
    }
}

#[test]
fn remote_web_url_rejects_local_and_unsupported_urls() {
    for url in [
        "",
        "/srv/git/repo.git",
        "C:/git/repo.git",
        "file:///srv/git/repo.git",
        "https://github.com/owner",
    ] {
        assert_eq!(remote_web_url(url, &SshConfig::EMPTY), None, "{url}");
    }
}

#[test]
fn remote_web_pages_put_origin_first_then_keep_order() {
    let remotes = [
        remote("backup", "https://gitlab.com/org/backup.git"),
        remote("origin", "git@github.com:org/repo.git"),
        remote("upstream", "git@github.com:other/repo.git"),
    ];
    let pages = remote_web_pages(&remotes, &SshConfig::EMPTY);
    let names: Vec<&str> = pages.iter().map(|page| page.remote.as_str()).collect();
    assert_eq!(names, ["origin", "backup", "upstream"]);
    assert_eq!(pages[0].url, "https://github.com/org/repo");
}

#[test]
fn remote_web_pages_skip_remotes_without_a_web_page() {
    let remotes = [
        Remote {
            name: "no-url".to_string(),
            url: None,
            default_branch: None,
        },
        remote("local", "/srv/git/repo.git"),
        remote("upstream", "https://github.com/org/repo.git"),
    ];
    let pages = remote_web_pages(&remotes, &SshConfig::EMPTY);
    assert_eq!(
        pages,
        [RemoteWebPage {
            remote: "upstream".to_string(),
            url: "https://github.com/org/repo".to_string(),
        }]
    );
    assert!(remote_web_pages(&[], &SshConfig::EMPTY).is_empty());
}

#[test]
fn remote_web_pages_list_a_shared_page_once() {
    let remotes = [
        remote("https", "https://github.com/org/repo.git"),
        remote("origin", "git@github.com:org/repo.git"),
    ];
    let pages = remote_web_pages(&remotes, &SshConfig::EMPTY);
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].remote, "origin");
}

#[test]
fn repo_path_strips_slashes_and_one_git_suffix() {
    for (path, expected) in [
        ("org/repo", "org/repo"),
        ("org/repo.git", "org/repo"),
        ("/org/repo.git/", "org/repo"),
        ("org/repo/", "org/repo"),
        ("org/repo.git.git", "org/repo.git"),
        ("org/repo.GIT", "org/repo"),
        ("org/repo.Git/", "org/repo"),
        ("org/.github", "org/.github"),
        (".git", ""),
        ("git", "git"),
        ("/", ""),
    ] {
        assert_eq!(repo_path(path), expected, "{path}");
    }
}

#[test]
fn web_port_keeps_only_a_non_default_http_port() {
    for (scheme, port, expected) in [
        ("https", Some("8443"), Some("8443")),
        ("http", Some("3000"), Some("3000")),
        ("http", Some("443"), Some("443")),
        ("https", Some("443"), None),
        ("http", Some("80"), None),
        ("ssh", Some("2222"), None),
        ("git", Some("9418"), None),
        ("git+ssh", Some("22"), None),
        ("https", Some(""), None),
        ("https", Some("80a"), None),
        ("https", None, None),
    ] {
        assert_eq!(web_port(scheme, port), expected, "{scheme} {port:?}");
    }
}

#[test]
fn remote_web_url_lowercases_scheme_and_host_but_keeps_the_path() {
    assert_eq!(
        remote_web_url("HTTPS://GitHub.COM/Org/Repo.git", &SshConfig::EMPTY).as_deref(),
        Some("https://github.com/Org/Repo")
    );
    assert_eq!(
        remote_web_url("git@GitLab.com:Group/Repo.git", &SshConfig::EMPTY).as_deref(),
        Some("https://gitlab.com/Group/Repo")
    );
}

#[test]
fn remote_web_url_trims_surrounding_whitespace() {
    assert_eq!(
        remote_web_url("  git@github.com:org/repo.git\n", &SshConfig::EMPTY).as_deref(),
        Some("https://github.com/org/repo")
    );
}

#[test]
fn remote_web_url_serves_git_and_ssh_schemes_over_https() {
    for url in [
        "git://github.com/org/repo.git",
        "ssh://github.com/org/repo.git",
        "git+ssh://git@github.com/org/repo.git",
        "ssh+git://git@github.com/org/repo.git",
    ] {
        assert_eq!(
            remote_web_url(url, &SshConfig::EMPTY).as_deref(),
            Some("https://github.com/org/repo"),
            "{url}"
        );
    }
}

/// GitHub, GitLab and Bitbucket also take SSH on a host that serves no web
/// pages, and Bitbucket Cloud moves all SSH to `ssh.bitbucket.org`. A link
/// built on that host, `https://ssh.bitbucket.org/team/repo`, leads nowhere.
/// Port 443 is what most of those hosts are for; the scp-like form carries a
/// port in brackets, around the host or around the user and the host.
#[test]
fn ssh_only_hosts_link_to_their_forge() {
    let github = (
        "https://github.com/org/repo/commit/abc123",
        "https://github.com/org/repo/blob/main/a/b.txt",
    );
    let gitlab = (
        "https://gitlab.com/org/repo/-/commit/abc123",
        "https://gitlab.com/org/repo/-/blob/main/a/b.txt",
    );
    let bitbucket = (
        "https://bitbucket.org/org/repo/commits/abc123",
        "https://bitbucket.org/org/repo/src/main/a/b.txt",
    );
    for (url, (commit, file)) in [
        ("git@ssh.bitbucket.org:org/repo.git", bitbucket),
        ("git@SSH.Bitbucket.org:org/repo.git", bitbucket),
        ("ssh://git@ssh.bitbucket.org/org/repo.git", bitbucket),
        ("ssh://git@altssh.bitbucket.org:443/org/repo.git", bitbucket),
        ("[git@altssh.bitbucket.org:443]:org/repo.git", bitbucket),
        ("git@ssh.github.com:org/repo.git", github),
        ("ssh://git@ssh.github.com:443/org/repo.git", github),
        ("[git@ssh.github.com:443]:org/repo.git", github),
        ("git@[ssh.github.com:443]:org/repo.git", github),
        ("[ssh.github.com:443]:org/repo.git", github),
        ("git@altssh.gitlab.com:org/repo.git", gitlab),
        ("ssh://git@altssh.gitlab.com:443/org/repo.git", gitlab),
        ("git@[altssh.gitlab.com:443]:org/repo.git", gitlab),
    ] {
        let remotes = [remote("origin", url)];
        assert_eq!(
            commit_permalink(&remotes, &SshConfig::EMPTY, "abc123").as_deref(),
            Some(commit),
            "{url}"
        );
        assert_eq!(
            file_permalink(&remotes, &SshConfig::EMPTY, "main", "a/b.txt").as_deref(),
            Some(file),
            "{url}"
        );
    }
}

/// Only those hosts are mapped: a host that merely looks like one keeps its
/// own name and the generic paths, and a bracketed port does not change the
/// host of any other remote.
#[test]
fn other_hosts_keep_their_own_name() {
    for (url, page) in [
        (
            "git@ssh.github.com.example.org:org/repo.git",
            "https://ssh.github.com.example.org/org/repo",
        ),
        (
            "git@ssh.example.com:org/repo.git",
            "https://ssh.example.com/org/repo",
        ),
        (
            "git@notssh.bitbucket.org:org/repo.git",
            "https://notssh.bitbucket.org/org/repo",
        ),
        (
            "[git@git.example.com:2222]:org/repo.git",
            "https://git.example.com/org/repo",
        ),
    ] {
        assert_eq!(
            remote_web_url(url, &SshConfig::EMPTY).as_deref(),
            Some(page),
            "{url}"
        );
    }
    // An address in brackets is not a host with a web page, even one with
    // dots that cutting only a numeric port would leave looking like a host.
    for url in [
        "[::1]:org/repo.git",
        "git@[2001:db8::1]:org/repo.git",
        "git@[::ffff:192.0.2.1]:org/repo.git",
    ] {
        assert_eq!(remote_web_url(url, &SshConfig::EMPTY), None, "{url}");
    }
}

#[test]
fn remote_web_pages_list_an_ssh_only_host_with_its_web_host_once() {
    let remotes = [
        remote("origin", "git@ssh.bitbucket.org:team/repo.git"),
        remote("https", "https://bitbucket.org/team/repo.git"),
    ];
    let pages = remote_web_pages(&remotes, &SshConfig::EMPTY);
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].url, "https://bitbucket.org/team/repo");
}

#[test]
fn remote_web_url_accepts_scp_syntax_without_a_user() {
    assert_eq!(
        remote_web_url("github.com:org/repo.git", &SshConfig::EMPTY).as_deref(),
        Some("https://github.com/org/repo")
    );
}

#[test]
fn remote_web_url_ignores_trailing_slashes() {
    for url in [
        "https://github.com/org/repo/",
        "https://github.com/org/repo.git/",
        "ssh://git@github.com/org/repo.git/",
    ] {
        assert_eq!(
            remote_web_url(url, &SshConfig::EMPTY).as_deref(),
            Some("https://github.com/org/repo"),
            "{url}"
        );
    }
}

#[test]
fn remote_web_url_never_carries_credentials() {
    for url in [
        "https://user:token@github.com/org/repo.git",
        "https://user:p@ss@github.com/org/repo.git",
        "https://user:p%40ss@github.com/org/repo.git",
        "http://token@git.example.com:8080/org/repo.git",
        "ssh://user:token@github.com/org/repo.git",
        "https://token@dev.azure.com/org/project/_git/repo",
    ] {
        let web =
            remote_web_url(url, &SshConfig::EMPTY).unwrap_or_else(|| panic!("{url} has a page"));
        assert!(
            !web.contains("token") && !web.contains("ss@") && !web.contains("user"),
            "{url} leaked into {web}"
        );
    }
}

#[test]
fn remote_web_url_rejects_hosts_without_a_domain() {
    for url in [
        "git@gitserver:org/repo.git",
        "ssh://git@gitserver/org/repo.git",
        "https://intranet/org/repo",
    ] {
        assert_eq!(remote_web_url(url, &SshConfig::EMPTY), None, "{url}");
    }
    assert_eq!(
        remote_web_url("ssh://git@localhost:2222/org/repo.git", &SshConfig::EMPTY).as_deref(),
        Some("https://localhost/org/repo"),
        "localhost is the one dotless host allowed"
    );
}

#[test]
fn remote_web_url_rejects_unsupported_schemes() {
    for url in [
        "ftp://github.com/org/repo.git",
        "rsync://github.com/org/repo.git",
        "file:///srv/git/org/repo.git",
        "codecommit::us-east-1://my-repo",
    ] {
        assert_eq!(remote_web_url(url, &SshConfig::EMPTY), None, "{url}");
    }
}

#[test]
fn remote_web_url_needs_an_owner_and_a_repository() {
    for url in [
        "git@github.example.com:repo.git",
        "https://github.example.com/repo.git",
        "https://github.example.com/",
        "https://github.example.com",
    ] {
        assert_eq!(remote_web_url(url, &SshConfig::EMPTY), None, "{url}");
    }
}

#[test]
fn remote_web_url_keeps_deep_gitlab_subgroups() {
    assert_eq!(
        remote_web_url("https://gitlab.com/a/b/c/d.git", &SshConfig::EMPTY).as_deref(),
        Some("https://gitlab.com/a/b/c/d")
    );
}

#[test]
fn remote_web_url_maps_every_azure_devops_shape() {
    for (url, expected) in [
        (
            "https://org@dev.azure.com/org/project/_git/repo",
            "https://dev.azure.com/org/project/_git/repo",
        ),
        (
            "git@ssh.dev.azure.com:v3/org/project/repo",
            "https://dev.azure.com/org/project/_git/repo",
        ),
        (
            "git@vs-ssh.visualstudio.com:v3/org/project/repo",
            "https://org.visualstudio.com/project/_git/repo",
        ),
        (
            "https://org.visualstudio.com/project/_git/repo",
            "https://org.visualstudio.com/project/_git/repo",
        ),
    ] {
        assert_eq!(
            remote_web_url(url, &SshConfig::EMPTY).as_deref(),
            Some(expected),
            "{url}"
        );
    }
    assert_eq!(
        remote_web_url("https://dev.azure.com/org/project/repo", &SshConfig::EMPTY),
        None
    );
}

#[test]
fn remote_web_url_maps_code_commit_over_https_and_ssh() {
    let console =
        "https://eu-west-1.console.aws.amazon.com/codesuite/codecommit/repositories/my-repo";
    for url in [
        "https://git-codecommit.eu-west-1.amazonaws.com/v1/repos/my-repo",
        "ssh://git-codecommit.eu-west-1.amazonaws.com/v1/repos/my-repo",
    ] {
        assert_eq!(
            remote_web_url(url, &SshConfig::EMPTY).as_deref(),
            Some(console),
            "{url}"
        );
    }
}

#[test]
fn remote_web_pages_skip_an_origin_without_a_web_page() {
    let remotes = [
        remote("origin", "/srv/git/repo.git"),
        remote("upstream", "https://github.com/org/repo.git"),
    ];
    let names: Vec<String> = remote_web_pages(&remotes, &SshConfig::EMPTY)
        .into_iter()
        .map(|page| page.remote)
        .collect();
    assert_eq!(names, ["upstream"]);
}

#[test]
fn remote_web_pages_treat_host_case_as_the_same_page() {
    let remotes = [
        remote("origin", "git@GitHub.com:org/repo.git"),
        remote("https", "https://github.com/org/repo"),
    ];
    assert_eq!(remote_web_pages(&remotes, &SshConfig::EMPTY).len(), 1);
}

#[test]
fn remote_web_pages_keep_the_first_of_two_remotes_sharing_a_page() {
    let remotes = [
        remote("alpha", "https://github.com/org/repo.git"),
        remote("beta", "git@github.com:org/repo.git"),
    ];
    let pages = remote_web_pages(&remotes, &SshConfig::EMPTY);
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].remote, "alpha");
}

#[test]
fn display_address_keeps_the_port() {
    let page = RemoteWebPage {
        remote: "gitea".to_string(),
        url: "http://localhost:3000/org/repo".to_string(),
    };
    assert_eq!(page.display_address(), "localhost:3000/org/repo");
}

#[test]
fn file_permalink_keeps_an_https_port() {
    let remotes = [remote(
        "origin",
        "https://git.example.com:8443/org/repo.git",
    )];
    assert_eq!(
        file_permalink(&remotes, &SshConfig::EMPTY, "main", "a.txt").as_deref(),
        Some("https://git.example.com:8443/org/repo/blob/main/a.txt")
    );
}

#[test]
fn display_address_drops_the_scheme() {
    let page = RemoteWebPage {
        remote: "origin".to_string(),
        url: "https://github.com/org/repo".to_string(),
    };
    assert_eq!(page.display_address(), "github.com/org/repo");
}

#[test]
fn permalinks_reject_empty_arguments() {
    let remotes = [remote("origin", "git@github.com:org/repo.git")];
    assert_eq!(commit_permalink(&remotes, &SshConfig::EMPTY, "  "), None);
    assert_eq!(
        file_permalink(&remotes, &SshConfig::EMPTY, "", "a.txt"),
        None
    );
    assert_eq!(
        file_permalink(&remotes, &SshConfig::EMPTY, "main", " "),
        None
    );
}

#[test]
fn remote_web_url_drops_a_query_and_a_fragment() {
    for url in [
        "https://github.com/org/repo.git?ref=main",
        "git+ssh://git@github.com/org/repo.GiT?query#fragment",
        "git@github.com:org/repo.GIT#fragment",
    ] {
        assert_eq!(
            remote_web_url(url, &SshConfig::EMPTY).as_deref(),
            Some("https://github.com/org/repo"),
            "{url}"
        );
    }
    assert_eq!(
        commit_permalink(
            &[remote("origin", "https://github.com/org/repo#x")],
            &SshConfig::EMPTY,
            "abc123"
        )
        .as_deref(),
        Some("https://github.com/org/repo/commit/abc123")
    );
}

#[test]
fn remote_web_url_rejects_paths_a_browser_would_resolve_elsewhere() {
    for url in [
        "https://github.com/org/../repo",
        "https://github.com/org/./repo",
        "https://github.com/org/%2E%2e",
        "git@github.com:org/..",
        "https://github.com/org/repo\\other",
        "https://github.com/org/re\u{7}po",
        "https://github.com/org/repo\u{0}",
        "https://dev.azure.com/org/../_git/repo",
        "https://git-codecommit.us-east-1.amazonaws.com/v1/repos/..",
    ] {
        assert_eq!(remote_web_url(url, &SshConfig::EMPTY), None, "{url:?}");
    }
    assert_eq!(
        remote_web_url("https://github.com/org/..repo", &SshConfig::EMPTY).as_deref(),
        Some("https://github.com/org/..repo"),
        "a name that only starts with dots is a name"
    );
}

#[test]
fn ssh_aliases_link_to_the_host_their_config_names() {
    let ssh = SshConfig::from_text(
        "Host github-work gh\n\
         \x20   HostName github.com\n\
         Host gl.work\n\
         \x20   HostName altssh.gitlab.com\n\
         Host forgejo\n\
         \x20   HostName %h.corp.example.org\n",
    );
    for (url, page) in [
        (
            "git@github-work:org/repo.git",
            "https://github.com/org/repo",
        ),
        ("gh:org/repo", "https://github.com/org/repo"),
        (
            "ssh://git@github-work/org/repo.git",
            "https://github.com/org/repo",
        ),
        (
            "git+ssh://git@GH:22/org/repo.git",
            "https://github.com/org/repo",
        ),
        (
            "git@gl.work:group/repo.git",
            "https://gitlab.com/group/repo",
        ),
        (
            "git@forgejo:org/repo.git",
            "https://forgejo.corp.example.org/org/repo",
        ),
    ] {
        assert_eq!(remote_web_url(url, &ssh).as_deref(), Some(page), "{url}");
        assert_ne!(
            remote_web_url(url, &SshConfig::EMPTY).as_deref(),
            Some(page),
            "{url} needs its alias"
        );
    }
    let remotes = [remote("origin", "git@github-work:org/repo.git")];
    assert_eq!(
        commit_permalink(&remotes, &ssh, "abc123").as_deref(),
        Some("https://github.com/org/repo/commit/abc123")
    );
    assert_eq!(
        file_permalink(&remotes, &ssh, "main", "a.txt").as_deref(),
        Some("https://github.com/org/repo/blob/main/a.txt")
    );
    assert_eq!(remote_web_pages(&remotes, &ssh).len(), 1);
}

/// A host with a dot may serve the web pages itself while its SSH service
/// lives elsewhere, so only a known forge replaces it; an alias set to an IP
/// address has no web host to link to.
#[test]
fn ssh_aliases_keep_a_real_host_and_never_link_to_an_address() {
    let ssh = SshConfig::from_text(
        "Host git.example.org\n\
         \x20   HostName ssh.git.example.org\n\
         Host lab\n\
         \x20   HostName 10.0.0.5\n\
         Host short\n\
         \x20   HostName 10.0.5\n\
         Host hex\n\
         \x20   HostName 0x7f.1\n\
         Host numbered\n\
         \x20   HostName git1.example.org\n\
         Host github.com\n\
         \x20   HostName ssh.github.com\n\
         Host gitlab.com\n\
         \x20   HostName git.example.org\n",
    );
    for (url, page) in [
        (
            "git@git.example.org:org/repo.git",
            Some("https://git.example.org/org/repo"),
        ),
        ("git@lab:org/repo.git", None),
        ("git@short:org/repo.git", None),
        ("git@hex:org/repo.git", None),
        (
            "git@numbered:org/repo.git",
            Some("https://git1.example.org/org/repo"),
        ),
        (
            "git@github.com:org/repo.git",
            Some("https://github.com/org/repo"),
        ),
        (
            "git@gitlab.com:org/repo.git",
            Some("https://gitlab.com/org/repo"),
        ),
    ] {
        assert_eq!(remote_web_url(url, &ssh).as_deref(), page, "{url}");
    }
}

#[test]
fn only_ssh_remotes_consult_the_ssh_config() {
    let ssh = SshConfig::from_text(
        "Host git.example.org intranet\n\
         \x20   HostName github.com\n",
    );
    for (url, page) in [
        (
            "https://git.example.org/org/repo.git",
            Some("https://git.example.org/org/repo"),
        ),
        (
            "git://git.example.org/org/repo.git",
            Some("https://git.example.org/org/repo"),
        ),
        ("https://intranet/org/repo.git", None),
        (
            "ssh://intranet/org/repo.git",
            Some("https://github.com/org/repo"),
        ),
    ] {
        assert_eq!(remote_web_url(url, &ssh).as_deref(), page, "{url}");
    }
}

/// Every reference in `text` with its address.
fn references(remotes: &[(&str, &str)], ssh: &SshConfig, text: &str) -> Vec<(String, String)> {
    let remotes: Vec<_> = remotes
        .iter()
        .map(|(name, url)| remote(name, url))
        .collect();
    crate::issue_links::IssueLinker::new(issue_links(&remotes, ssh))
        .find(text)
        .into_iter()
        .map(|(range, address)| (text[range].to_string(), address))
        .collect()
}

#[test]
fn a_forges_own_merge_messages_link_to_the_request() {
    for (url, message, reference, address) in [
        (
            "git@github.com:org/repo.git",
            "Merge pull request #12 from org/topic\n\nAdd a table",
            "#12",
            "https://github.com/org/repo/issues/12",
        ),
        (
            "https://codeberg.org/org/repo.git",
            "Merge pull request 'Add a table' (#12) from topic into main\n\nReviewed-on: org/repo",
            "#12",
            "https://codeberg.org/org/repo/issues/12",
        ),
        (
            "git@gitlab.com:group/sub/repo.git",
            "Merge branch 'topic' into 'main'\n\nAdd a table\n\nSee merge request group/sub/repo!12",
            "group/sub/repo!12",
            "https://gitlab.com/group/sub/repo/-/merge_requests/12",
        ),
        (
            "git@bitbucket.org:team/repo.git",
            "Merged in topic (pull request #12)\n\nAdd a table",
            "pull request #12",
            "https://bitbucket.org/team/repo/pull-requests/12",
        ),
        (
            "https://dev.azure.com/org/project/_git/repo",
            "Merged PR 12: Add a table\n\nRelated work items: #34",
            "Merged PR 12",
            "https://dev.azure.com/org/project/_git/repo/pullrequest/12",
        ),
    ] {
        let found = references(&[("origin", url)], &SshConfig::default(), message);
        assert_eq!(
            found.first(),
            Some(&(reference.to_string(), address.to_string())),
            "{url}"
        );
    }
}

#[test]
fn numbers_open_the_issues_of_each_forge() {
    let ssh = SshConfig::default();
    for (url, reference, address) in [
        (
            "git@github.com:o/r.git",
            "o/r#1",
            "https://github.com/o/r/issues/1",
        ),
        (
            "https://codeberg.org/o/r",
            "o/r#1",
            "https://codeberg.org/o/r/issues/1",
        ),
        (
            "git@gitlab.com:g/r.git",
            "#1",
            "https://gitlab.com/g/r/-/issues/1",
        ),
        (
            "git@gitlab.com:g/r.git",
            "g/r#1",
            "https://gitlab.com/g/r/-/issues/1",
        ),
        (
            "git@gitlab.com:g/r.git",
            "!1",
            "https://gitlab.com/g/r/-/merge_requests/1",
        ),
        (
            "git@ssh.dev.azure.com:v3/o/p/r",
            "#1",
            "https://dev.azure.com/o/p/_workitems/edit/1",
        ),
        (
            "https://o.visualstudio.com/p/_git/r",
            "#1",
            "https://o.visualstudio.com/p/_workitems/edit/1",
        ),
        (
            "https://git.example.com:8443/o/r",
            "#1",
            "https://git.example.com:8443/o/r/issues/1",
        ),
        (
            "https://git.example.com:8443/o/r",
            "o/r#1",
            "https://git.example.com:8443/o/r/issues/1",
        ),
        (
            "https://git.example.com/g/r",
            "See merge request g/r!1",
            "https://git.example.com/g/r/-/merge_requests/1",
        ),
    ] {
        assert_eq!(
            references(&[("origin", url)], &ssh, reference),
            [(reference.to_string(), address.to_string())],
            "{url}"
        );
    }
}

#[test]
fn numbers_stay_plain_text_where_no_address_is_known() {
    let ssh = SshConfig::default();
    for (url, text) in [
        ("git@bitbucket.org:t/r.git", "#1 and t/r#1"),
        ("git@github.com:o/r.git", "other/r#1 and !1"),
        ("git@github.com:o/r.git", "See merge request o/r!1"),
        ("https://git.example.com/scm/p/r.git", "#1 and scm/p/r#1"),
        ("https://git.example.com/c/p/_git/r", "#1 and c/p/_git/r#1"),
        (
            "https://git-codecommit.eu-west-1.amazonaws.com/v1/repos/r",
            "#1",
        ),
        ("/srv/git/r.git", "#1"),
    ] {
        assert_eq!(references(&[("origin", url)], &ssh, text), [], "{url}");
    }
    assert_eq!(references(&[], &ssh, "#1"), []);
}

#[test]
fn a_bare_number_belongs_to_the_parent_project() {
    let ssh = SshConfig::default();
    let origin = ("origin", "git@github.com:me/r.git");
    let text = "#1 me/r#2 o/r#3";
    let found = |remotes: &[(&str, &str)]| -> Vec<String> {
        references(remotes, &ssh, text)
            .into_iter()
            .map(|(_, address)| address.replace("https://github.com/", ""))
            .collect()
    };
    let upstream = ("upstream", "https://github.com/o/r");
    let both = ["o/r/issues/1", "me/r/issues/2", "o/r/issues/3"];
    assert_eq!(found(&[origin, upstream]), both);
    assert_eq!(found(&[upstream, origin]), both);
    // A parent on disk has no page, and another name says nothing.
    let mine = ["me/r/issues/1", "me/r/issues/2"];
    assert_eq!(found(&[origin, ("upstream", "/srv/git/r.git")]), mine);
    let other = ["me/r/issues/1", "me/r/issues/2", "o/r/issues/3"];
    assert_eq!(found(&[origin, ("fork", "https://github.com/o/r")]), other);
}
