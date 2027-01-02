use super::*;

fn location(distro: &str, linux_path: &str) -> Option<WslLocation> {
    Some(WslLocation {
        distro: distro.into(),
        linux_path: linux_path.into(),
    })
}

#[test]
fn every_share_spelling_names_its_distribution_and_linux_path() {
    for (path, expected) in [
        (
            r"\\wsl.localhost\Ubuntu\home\me\repo",
            location("Ubuntu", "/home/me/repo"),
        ),
        (
            r"\\wsl$\Ubuntu\home\me\repo",
            location("Ubuntu", "/home/me/repo"),
        ),
        (r"\\WSL.LocalHost\Debian\srv\", location("Debian", "/srv")),
        (r"\\WsL$\Debian", location("Debian", "/")),
        (
            r"\\?\UNC\wsl.localhost\Ubuntu-24.04\home\x",
            location("Ubuntu-24.04", "/home/x"),
        ),
        (r"\\?\unc\wsl$\Ubuntu\home\x", location("Ubuntu", "/home/x")),
        (
            "//wsl.localhost/Ubuntu/home/me",
            location("Ubuntu", "/home/me"),
        ),
        ("//wsl$/Ubuntu/home//me/", location("Ubuntu", "/home/me")),
        (
            r"\\wsl.localhost\Ubuntu\home\with space",
            location("Ubuntu", "/home/with space"),
        ),
        (r"\\wsl.localhost\", None),
        (r"\\wsl.localhost", None),
        (r"\\nas\wsl$\repo", None),
        (r"\\wsl.localhost.example\Ubuntu\repo", None),
        (r"\\?\UNC\nas\share\repo", None),
        (r"C:\wsl.localhost\repo", None),
        ("/home/me/repo", None),
        ("relative/path", None),
    ] {
        assert_eq!(parse_wsl_path(path), expected, "{path}");
    }
}

#[test]
fn drive_paths_map_to_the_default_mount() {
    for (path, expected) in [
        (r"C:\Users\me\file.txt", Some("/mnt/c/Users/me/file.txt")),
        ("d:/work/x", Some("/mnt/d/work/x")),
        (r"\\?\E:\Temp\x", Some("/mnt/e/Temp/x")),
        (r"C:\", Some("/mnt/c")),
        (
            r"C:\Program Files\GitComet\gitcomet.exe",
            Some("/mnt/c/Program Files/GitComet/gitcomet.exe"),
        ),
        ("C:", None),
        ("C:relative", None),
        ("1:\\x", None),
        ("src/main.rs", None),
    ] {
        assert_eq!(windows_drive_to_mnt(path).as_deref(), expected, "{path}");
    }
}

#[test]
fn only_absolute_paths_are_translated_for_git() {
    assert_eq!(
        to_wsl_arg(
            Some("-c"),
            r"core.hooksPath=\\wsl.localhost\Ubuntu\hooks",
            "Ubuntu"
        )
        .unwrap()
        .as_deref(),
        Some("core.hooksPath=/hooks")
    );
    let cases = [
        (
            r"\\wsl.localhost\Ubuntu\home\me\repo",
            Some("/home/me/repo"),
        ),
        (r"\\wsl$\ubuntu\home\me\repo", Some("/home/me/repo")),
        (r"C:\Temp\patch.diff", Some("/mnt/c/Temp/patch.diff")),
        (
            r"--pathspec-from-file=C:\Temp\paths",
            Some("--pathspec-from-file=/mnt/c/Temp/paths"),
        ),
        (r"--prefix=C:\Temp\old/", Some("--prefix=/mnt/c/Temp/old/")),
        ("--path=C:/notes.txt", None),
        ("--grep=C:/notes.txt", None),
        ("key=C:/notes.txt", None),
        ("src/lib.rs", None),
        ("refs/heads/main:refs/heads/main", None),
        ("https://example.com/repo.git", None),
        ("git@example.com:org/repo.git", None),
        ("--depth=1", None),
        ("HEAD~1", None),
        ("name with = sign C:\\x", None),
    ];
    for (arg, expected) in cases {
        assert_eq!(
            to_wsl_arg(None, arg, "Ubuntu").unwrap().as_deref(),
            expected,
            "{arg}"
        );
    }
}

#[test]
fn a_path_in_another_distribution_is_refused() {
    let error = to_wsl_arg(None, r"\\wsl.localhost\Debian\home\x", "Ubuntu").unwrap_err();
    assert_eq!(error.expected, "Ubuntu");
    assert!(error.to_string().contains("another WSL distribution"));
    assert!(to_wsl_arg(None, r"--git-dir=\\wsl$\Debian\x", "Ubuntu").is_err());
}

#[test]
fn quoted_editor_commands_keep_their_quotes() {
    assert_eq!(
        to_wsl_env_value(
            r"'C:\Users\me\AppData\Local\Temp\x\gitcomet-seq-editor.sh'",
            "Ubuntu"
        )
        .unwrap()
        .as_deref(),
        Some("'/mnt/c/Users/me/AppData/Local/Temp/x/gitcomet-seq-editor.sh'")
    );
    assert_eq!(to_wsl_env_value("true", "Ubuntu").unwrap(), None);
    assert_eq!(to_wsl_env_value("'it'\"'\"'s'", "Ubuntu").unwrap(), None);
    let quote = crate::text_utils::shell_single_quote;
    for prefix in ["", "sh "] {
        let editor = format!(
            "{prefix}{}",
            quote(r"\\wsl$\Ubuntu\home\Pat's repo\edit me")
        );
        let expected = format!("{prefix}{}", quote("/home/Pat's repo/edit me"));
        assert_eq!(to_wsl_env_value(&editor, "Ubuntu").unwrap(), Some(expected));
    }
    assert_eq!(
        to_wsl_env_value(r"sh 'C:\edit' 'extra'", "Ubuntu").unwrap(),
        None
    );
}

#[test]
fn absolute_output_maps_back_and_round_trips() {
    for (linux, windows) in [
        ("/home/me/repo", r"\\wsl.localhost\Ubuntu\home\me\repo"),
        ("/", r"\\wsl.localhost\Ubuntu"),
        ("/mnt/c/Users/me", r"C:\Users\me"),
        ("/mnt/d", r"D:\"),
        ("/mnt/wsl/shared", r"\\wsl.localhost\Ubuntu\mnt\wsl\shared"),
    ] {
        assert_eq!(
            from_wsl_output(linux, "Ubuntu").as_deref(),
            Some(windows),
            "{linux}"
        );
        assert_eq!(
            to_linux_path(windows, "Ubuntu").unwrap().as_deref(),
            Some(linux.trim_end_matches('/'))
                .filter(|p| !p.is_empty())
                .or(Some("/")),
            "{windows}"
        );
    }
    assert_eq!(from_wsl_output("relative/x", "Ubuntu"), None);
}

#[test]
fn wslenv_forwards_what_the_command_sets_and_drops_inherited_git_variables() {
    let value = wslenv(
        ["GIT_TERMINAL_PROMPT", "GIT_ASKPASS", "PATH", "LANGUAGE"],
        &["GIT_DIR", "HOME"],
        Some("USERPROFILE/p:GIT_DIR/u:GIT_WORK_TREE:PATH/l:LC_ALL:HOME/u:LANGUAGE/w:TERM"),
    );
    assert_eq!(
        value,
        "USERPROFILE/p:TERM:GIT_TERMINAL_PROMPT/u:GIT_ASKPASS/u:LANGUAGE/u"
    );
    assert_eq!(
        wslenv(["GIT_CONFIG_KEY_0"], &[], None),
        "GIT_CONFIG_KEY_0/u"
    );
}

#[test]
fn utf16_messages_from_wsl_are_decoded_and_named() {
    let message = "There is no distribution with the supplied name.\r\nError code: Wsl/Service/WSL_E_DISTRO_NOT_FOUND\r\n";
    let bytes: Vec<u8> = message.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let decoded = decode_wsl_message(&bytes).unwrap();
    assert!(decoded.starts_with("There is no distribution"));
    assert_eq!(classify_wsl_message(&decoded), WslFailure::DistroNotFound);
    assert!(describe_wsl_failure("Ubuntu", "git", &decoded).contains("Ubuntu is not installed"));
    assert_eq!(decode_wsl_message(b"fatal: not a git repository\n"), None);
    assert_eq!(
        classify_wsl_message(
            "<3>WSL (12) ERROR: CreateProcessEntryCommon:577: execvpe(git) failed: No such file or directory"
        ),
        WslFailure::ProgramNotFound
    );
}

#[test]
fn a_chosen_linux_git_applies_to_its_repository_and_below() {
    // The chosen programs are process-wide.
    if !crate::test_support::child_test::in_child(
        "GITCOMET_TEST_WSL_GIT_PROGRAMS",
        module_path!(),
        "a_chosen_linux_git_applies_to_its_repository_and_below",
        |_| {},
    ) {
        return;
    }
    install_git_programs(BTreeMap::from([
        (
            r"\\wsl.localhost\Ubuntu\home\me\repo".into(),
            "/opt/git/bin/git".into(),
        ),
        (r"\\wsl$\Ubuntu\home\me\blank".into(), "  ".into()),
    ]));
    let at = |path: &str| git_program(&parse_wsl_path(path).unwrap());
    assert_eq!(
        at(r"\\wsl.localhost\ubuntu\home\me\repo"),
        "/opt/git/bin/git"
    );
    assert_eq!(at(r"\\wsl$\Ubuntu\home\me\repo\sub"), "/opt/git/bin/git");
    assert_eq!(at(r"\\wsl$\Ubuntu\home\me\repo2"), "git");
    assert_eq!(at(r"\\wsl$\Ubuntu\home\me\blank"), "git");
    assert_eq!(at(r"\\wsl$\Debian\home\me\repo"), "git");
    set_git_program(Path::new(r"\\wsl$\Ubuntu\home\me\repo"), None);
    assert_eq!(at(r"\\wsl.localhost\Ubuntu\home\me\repo"), "git");
}

#[test]
fn a_routed_command_translates_its_paths_and_forwards_its_variables() {
    let mut cmd = wsl_command("Ubuntu", "git");
    cmd.arg("-C")
        .arg(r"\\wsl.localhost\Ubuntu\home\me\repo")
        .args(["commit", "-m", r"C:\not\a\path", "-F"])
        .arg(r"C:\Temp\msg.txt")
        .env(
            "GIT_INDEX_FILE",
            r"\\wsl$\Ubuntu\home\me\repo\.git\tmp\index",
        )
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("PATH", r"C:\Windows")
        .env_remove("GIT_DIR")
        .current_dir(r"C:\");
    let routed = prepare_routed_command(cmd).unwrap();
    assert_eq!(routed.get_program(), WSL_EXE);
    let args: Vec<_> = routed.get_args().map(|a| a.to_str().unwrap()).collect();
    assert_eq!(
        args,
        [
            "-d",
            "Ubuntu",
            "--cd",
            "/",
            "--exec",
            "git",
            "-C",
            "/home/me/repo",
            "commit",
            "-m",
            r"C:\not\a\path",
            "-F",
            "/mnt/c/Temp/msg.txt",
        ]
    );
    let env = |name: &str| {
        routed
            .get_envs()
            .find(|(key, _)| *key == name)
            .and_then(|(_, value)| value)
            .map(|value| value.to_str().unwrap().to_owned())
    };
    assert_eq!(
        env("GIT_INDEX_FILE").as_deref(),
        Some("/home/me/repo/.git/tmp/index")
    );
    let wslenv = env("WSLENV").unwrap();
    for name in ["GIT_INDEX_FILE/u", "GIT_TERMINAL_PROMPT/u"] {
        assert!(wslenv.split(':').any(|entry| entry == name), "{wslenv}");
    }
    assert!(!wslenv.contains("PATH"), "{wslenv}");
    assert!(!wslenv.contains("GIT_DIR"), "{wslenv}");
    assert_eq!(routed.get_current_dir(), Some(Path::new(r"C:\")));
}

/// `args` as Git in the distribution receives them, after `-C <repository>`.
fn routed_args(args: &[&str]) -> Vec<String> {
    let mut cmd = wsl_command("Ubuntu", "git");
    cmd.args(["-C", r"C:\work\repo"]).args(args);
    let routed = prepare_routed_command(cmd).unwrap();
    let mut args = git_args(&routed).map(|arg| arg.to_str().unwrap().to_owned());
    assert_eq!(args.next().as_deref(), Some("-C"));
    assert_eq!(args.next().as_deref(), Some("/mnt/c/work/repo"));
    args.collect()
}

/// `key=C:/doc.txt` and `key=/mnt/c/doc.txt` can be two files of one Linux
/// repository.
#[test]
fn names_in_the_repository_reach_git_unchanged() {
    let names = ["key=C:/doc.txt", "key=/mnt/c/doc.txt", "C:/doc.txt"];
    for command in [
        &["add", "-A", "--"][..],
        &["-c", "core.quotePath=false", "blame", "--"],
        &["diff", "--cached", "--"],
        &["lfs", "track", "--"],
        &["submodule", "update", "--"],
    ] {
        let args = [command, &names].concat();
        assert_eq!(routed_args(&args), args);
    }
    // A message is no separator.
    assert_eq!(
        routed_args(&["stash", "push", "-m", "--", "-F", r"C:\Temp\x"]),
        ["stash", "push", "-m", "--", "-F", "/mnt/c/Temp/x"]
    );
}

#[test]
fn files_on_the_computer_are_translated_after_the_separator_too() {
    for command in [
        &["am", "--3way", "--"][..],
        &["-c", "a.b=c", "clone", "--"],
        &["diff", "--no-index", "--", "/dev/null"],
        &["remote", "add", "--", "origin"],
        &["submodule", "add", "--"],
        &["worktree", "add", "--"],
    ] {
        assert_eq!(
            routed_args(&[command, &[r"D:\some file"]].concat()),
            [command, &["/mnt/d/some file"]].concat()
        );
    }
}

#[test]
fn code_reading_a_git_command_line_sees_past_the_wsl_prefix() {
    let location = parse_wsl_path(r"\\wsl.localhost\Ubuntu\home\me\repo").unwrap();
    let mut routed = wsl_command(&location.distro, "/opt/git/bin/git");
    routed.args(["-C", "/home/me/repo", "fetch"]);
    let args: Vec<_> = git_args(&routed).collect();
    assert_eq!(args, ["-C", "/home/me/repo", "fetch"]);
    let invocation = crate::process::git_invocation(&routed, true).unwrap();
    assert_eq!(invocation.directory, Some(Path::new("/home/me/repo")));
    assert_eq!(invocation.subcommand, "fetch");
    assert_eq!(git_program_of(&routed), "/opt/git/bin/git");
    let mut plain = Command::new("git");
    plain.arg("status");
    assert_eq!(git_args(&plain).collect::<Vec<_>>(), ["status"]);
    assert_eq!(git_program_of(&plain), "git");
}

#[cfg(windows)]
#[test]
fn git_in_a_share_folder_runs_in_its_distribution() {
    let command = git_command_in(
        Path::new(r"\\wsl.localhost\Ubuntu\home\me\repo"),
        ["cat-file", "--filters"],
    )
    .unwrap();
    assert_eq!(command.get_program(), WSL_EXE);
    let args: Vec<_> = git_args(&command).collect();
    assert!(
        args.windows(2).any(|pair| pair == ["-C", "/home/me/repo"]),
        "{args:?}"
    );
    assert_eq!(args[args.len() - 2..], ["cat-file", "--filters"]);
    let local = git_command_in(Path::new(r"C:\work"), ["status"]).unwrap();
    assert_ne!(local.get_program(), WSL_EXE);
    assert_eq!(local.get_current_dir(), Some(Path::new(r"C:\work")));
}

#[test]
fn windows_opens_linux_names_through_the_shares_substitute_characters() {
    let workdir = Path::new(r"\\wsl.localhost\Ubuntu\home\me\repo");
    let open = |relative: &str| share_file_path(workdir, Path::new(relative));
    assert!(
        open(r"foo\bar")
            .unwrap()
            .to_str()
            .unwrap()
            .ends_with("repo\\foo\u{F05C}bar")
    );
    assert!(
        open("foo/bar")
            .unwrap()
            .to_str()
            .unwrap()
            .ends_with(r"repo\foo\bar")
    );
    assert_eq!(
        open("docs/a:b?.txt"),
        Some(PathBuf::from(
            "\\\\?\\UNC\\wsl.localhost\\Ubuntu\\home\\me\\repo\\docs\\a\u{F03A}b\u{F03F}.txt"
        ))
    );
    assert_eq!(
        open(r#"x*"<>|.txt"#).unwrap().to_str().unwrap(),
        "\\\\?\\UNC\\wsl.localhost\\Ubuntu\\home\\me\\repo\\x\u{F02A}\u{F022}\u{F03C}\u{F03E}\u{F07C}.txt"
    );
    // Verbatim, so Windows keeps a trailing dot or space.
    assert!(
        open("notes.")
            .unwrap()
            .to_str()
            .unwrap()
            .ends_with(r"repo\notes.")
    );
    assert_eq!(
        share_file_path(
            Path::new(r"\\?\UNC\wsl$\Ubuntu\home\me\repo\"),
            Path::new("f")
        ),
        Some(PathBuf::from(r"\\?\UNC\wsl$\Ubuntu\home\me\repo\f"))
    );
    assert_eq!(open("../escape"), None);
    assert_eq!(
        share_file_path(Path::new(r"C:\work"), Path::new("a.txt")),
        None
    );
}

#[test]
fn ordinary_commands_are_left_alone() {
    let mut cmd = Command::new("git");
    cmd.arg(r"C:\Temp\x").env("GIT_DIR", "x");
    let same = prepare_routed_command(cmd).unwrap();
    assert_eq!(same.get_program(), "git");
    assert_eq!(same.get_args().next().unwrap(), r"C:\Temp\x");
    assert!(same.get_envs().all(|(name, _)| name != "WSLENV"));
}

#[test]
fn a_routed_command_refuses_a_path_from_another_distribution() {
    let mut cmd = wsl_command("Ubuntu", "git");
    cmd.arg("-C").arg(r"\\wsl.localhost\Debian\home\repo");
    assert!(prepare_routed_command(cmd).is_err());
}

#[test]
fn only_wsl_itself_failing_counts_as_a_wsl_failure() {
    let utf16 =
        |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    // A notice beside a Git command that failed on its own is not a failure
    // of wsl.exe, in either encoding.
    let notice = "wsl: A localhost proxy configuration was detected but not mirrored into WSL.";
    for stderr in [utf16(notice), notice.as_bytes().to_vec()] {
        assert_eq!(
            wsl_own_failure(Some(1), b"CONFLICT (content)\n", &stderr),
            None
        );
    }
    assert_eq!(
        wsl_own_failure(
            Some(128),
            b"",
            b"fatal: cannot open 'x': No such file or directory\n"
        ),
        None
    );
    // Its own exit code, or an error it names, is.
    assert_eq!(
        wsl_own_failure(Some(WSL_FAILED), b"", b""),
        Some((String::new(), false))
    );
    let named = "Error code: Wsl/Service/WSL_E_DISTRO_NOT_FOUND";
    let git = "fatal: path 'execvpe.txt' does not exist in 'HEAD'";
    let conflict = b"CONFLICT (content): Merge conflict in WSL_E_test";
    assert_eq!(wsl_own_failure(Some(128), conflict, git.as_bytes()), None);
    assert_eq!(wsl_own_failure(Some(1), conflict, &utf16(git)), None);
    assert_eq!(
        wsl_own_failure(Some(WSL_FAILED), named.as_bytes(), notice.as_bytes()),
        Some((named.to_owned(), true))
    );
    let missing = "<3>WSL (3502 - Relay) ERROR: CreateProcessCommon:881: execvpe(git) failed: No such file or directory";
    assert_eq!(
        wsl_own_failure(Some(1), b"", missing.as_bytes()),
        Some((missing.to_owned(), false))
    );
    assert_eq!(
        wsl_own_failure(Some(1), named.as_bytes(), b""),
        Some((named.to_owned(), true))
    );
    assert_eq!(
        wsl_own_failure(Some(1), b"", &utf16(named)),
        Some((named.to_owned(), false))
    );
}

#[test]
fn a_folder_with_a_name_windows_forbids_keeps_its_linux_name() {
    let name = "/tmp/repo\\with\ttab\nand\u{1f}control";
    let share = from_wsl_output(name, "Ubuntu").unwrap();
    assert_eq!(
        share,
        "\\\\wsl.localhost\\Ubuntu\\tmp\\repo\u{f05c}with\u{f009}tab\u{f00a}and\u{f01f}control"
    );
    assert_eq!(parse_wsl_path(&share).unwrap().linux_path, name);
    let location = parse_wsl_path("\\\\wsl.localhost\\Ubuntu\\home\\me\\proj\u{F03A}v2").unwrap();
    assert_eq!(location.linux_path, "/home/me/proj:v2");
    assert_eq!(
        from_wsl_output("/home/me/wt:1", "Ubuntu").as_deref(),
        Some("\\\\wsl.localhost\\Ubuntu\\home\\me\\wt\u{F03A}1")
    );
    // A script without an executable bit is read by sh.
    assert_eq!(
        to_wsl_env_value(r"sh '\\wsl$\Ubuntu\home\me\repo\.git\editor'", "Ubuntu").unwrap(),
        Some("sh '/home/me/repo/.git/editor'".to_owned())
    );
}
