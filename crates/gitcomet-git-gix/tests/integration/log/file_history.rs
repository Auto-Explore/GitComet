//! File history is read in process, and Git's own `git log --follow` says what
//! it has to be.

use super::*;
use gitcomet_core::domain::Commit;
use gitcomet_core::history_perf::{Work, capture, count};
use gitcomet_core::services::GitRepository;
use std::fmt::{Display, Write as _};
use std::io::Write as _;

/// Every row of a file's history, in a page of `limit` and one with the rest.
pub(super) fn whole_history(repo: &dyn GitRepository, path: &str, limit: usize) -> Vec<Commit> {
    let path = Path::new(path);
    let first = repo.log_file_page(path, limit, None).unwrap();
    assert!(first.commits.len() <= limit);
    let mut commits = first.commits.clone();
    if let Some(cursor) = &first.next_cursor {
        let rest = repo.log_file_page(path, usize::MAX, Some(cursor)).unwrap();
        assert!(rest.next_cursor.is_none());
        commits.extend(rest.commits.iter().cloned());
    }
    commits
}

fn rows(commits: &[Commit]) -> Vec<String> {
    commits
        .iter()
        .map(|commit| {
            let parents: Vec<_> = commit.parent_ids.iter().map(|id| id.as_ref()).collect();
            let time = commit.time.duration_since(std::time::UNIX_EPOCH).unwrap();
            format!(
                "{}|{}|{}|{}|{}",
                commit.id.as_ref(),
                parents.join(" "),
                commit.author,
                time.as_secs(),
                commit.summary
            )
        })
        .collect()
}

const ROW: &str = "%H|%P|%an|%ct|%s";

/// The rows as `git log --follow` prints them.
fn git_rows(repo: &Path, path: &str) -> Vec<String> {
    let format = format!("--format={ROW}");
    let args = ["--literal-pathspecs", "log", "--follow", &format];
    git_stdout(repo, &[&args[..], &["HEAD", "--", path]].concat())
        .lines()
        .map(str::to_owned)
        .collect()
}

/// The rows as they have to be: the commits that change the file, newest first,
/// under one name at a time. `git log --follow` prints the same, except in Git
/// 2.56, which follows a name into each parent of a merge.
struct Oracle<'a> {
    repo: &'a Path,
    /// Every commit's row and what it did to which file.
    log: String,
}

impl<'a> Oracle<'a> {
    fn new(repo: &'a Path) -> Self {
        let format = format!("--format=%x1e{ROW}%x1f");
        let args = ["-c", "core.quotePath=false", "log", "--no-renames"];
        let args = [&args[..], &["--name-status", &format, "HEAD"]].concat();
        let log = git_stdout(repo, &args);
        Self { repo, log }
    }

    fn rows(&self, path: &str) -> Vec<String> {
        let mut name = path.to_owned();
        let mut rows = Vec::new();
        for record in self.log.split('\x1e').skip(1) {
            let (row, changes) = record.split_once('\x1f').unwrap();
            let change = changes.lines().find_map(|line| {
                let (status, changed) = line.split_once('\t')?;
                (changed == name).then_some(status)
            });
            if change == Some("A") {
                let commit = row.split('|').next().unwrap();
                name = self.older_name(commit, &name).unwrap_or(name);
            }
            rows.extend(change.map(|_| row.to_owned()));
        }
        rows
    }

    fn older_name(&self, commit: &str, name: &str) -> Option<String> {
        let args = ["-c", "core.quotePath=false", "--literal-pathspecs"];
        let show = ["log", "--follow", "-n1", "--name-status", "--format="];
        let args = [&args[..], &show, &[commit, "--", name]].concat();
        let change = git_stdout(self.repo, &args);
        let mut fields = change.split('\t');
        let renamed = fields.next()?.starts_with(['R', 'C']);
        fields.next().filter(|_| renamed).map(str::to_owned)
    }
}

/// For a history that is left to Git.
fn assert_history_is_gits(repo: &Path, path: &str) -> Vec<Commit> {
    let commits = whole_history(&*GixBackend.open(repo).unwrap(), path, 200);
    assert_eq!(rows(&commits), git_rows(repo, path), "{path}");
    commits
}

/// For one where the walk has to give the answer, not Git in its place.
fn assert_walk_is_right(repo: &Path, path: &str) -> Vec<Commit> {
    let opened = GixBackend.open(repo).unwrap();
    let _work = capture();
    let page = opened.log_file_page(Path::new(path), usize::MAX, None);
    let commits = page.unwrap().commits.clone();
    assert_eq!(count(Work::FileHistoryWalk), 1, "{path} was left to Git");
    assert_eq!(rows(&commits), Oracle::new(repo).rows(path), "{path}");
    commits
}

fn init(repo: &Path) {
    run_git(repo, &["init", "-q", "-b", "main"]);
    append_config(repo, &[("user.name", "A"), ("user.email", "a@example.com")]);
}

fn git_with_input(repo: &Path, args: &[&str], input: &[u8]) -> String {
    let _timer = FixtureTimer::new("subprocess", args[0]);
    let mut child = git_cmd(repo)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "git {args:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn import(repo: &Path, stream: impl AsRef<[u8]>) {
    git_with_input(repo, &["fast-import", "--quiet"], stream.as_ref());
}

/// A `fast-import` commit up to its parents and files.
fn commit_header(branch: &str, mark: usize, time: impl Display, message: &str) -> String {
    format!(
        "commit refs/heads/{branch}\nmark :{mark}\ncommitter C <c@example.com> {time} +0000\n\
         data {}\n{message}\n",
        message.len()
    )
}

fn file_change(path: &str, text: &str) -> String {
    format!("M 100644 inline {path}\ndata {}\n{text}\n", text.len())
}

/// A branch's newest commit, by its mark, and its files with their lines.
type Branch = (usize, Vec<(String, Vec<usize>)>);

/// Branches that edit, rename, copy, delete and restore files, and merge.
/// Sixteen commits in a row share each committer time. The paths come as
/// `fast-import` quotes them.
fn mixed_history(commits: usize) -> (String, Vec<String>) {
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut random = move |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    let mut names = 0;
    let mut new_name = move |random: &mut dyn FnMut(usize) -> usize| {
        names += 1;
        let directory = ["", "src/", "src/deep/er/", "döcs/", "[a] b/"][random(5)];
        format!("{directory}file {names}")
    };
    let mut stream = String::new();
    // A merge takes the first parent's files.
    let mut branches: Vec<Branch> = Vec::new();
    for mark in 1..=commits {
        let merge = branches.len() > 1 && random(8) == 0;
        let branch = if branches.is_empty() {
            branches.push((0, Vec::new()));
            0
        } else if branches.len() < 4 && random(6) == 0 {
            let from = branches[random(branches.len())].clone();
            branches.push(from);
            branches.len() - 1
        } else {
            random(branches.len())
        };
        let message = format!("subject {mark}\n\nbody\n");
        let time = 1_600_000_000 + mark / 16;
        stream += &commit_header(&format!("b{branch}"), mark, time, &message);
        if branches[branch].0 != 0 {
            writeln!(stream, "from :{}", branches[branch].0).unwrap();
        }
        if merge {
            let other = (branch + 1 + random(branches.len() - 1)) % branches.len();
            if branches[other].0 != 0 && branches[other].0 != branches[branch].0 {
                writeln!(stream, "merge :{}", branches[other].0).unwrap();
            }
        }
        let text = |lines: &[usize]| -> String {
            lines.iter().map(|line| format!("line {line}\n")).collect()
        };
        let files = &mut branches[branch].1;
        for _ in 0..1 + random(3) {
            let change = random(10);
            if files.len() < 4 || change == 0 {
                let name = new_name(&mut random);
                let lines: Vec<_> = (0..12).map(|_| random(1_000_000)).collect();
                stream += &file_change(&name, &text(&lines));
                files.push((name, lines));
                continue;
            }
            let at = random(files.len());
            match change {
                1 | 2 => {
                    let name = new_name(&mut random);
                    writeln!(stream, "R \"{}\" \"{name}\"", files[at].0).unwrap();
                    files[at].0 = name;
                }
                3 => {
                    let name = new_name(&mut random);
                    writeln!(stream, "C \"{}\" \"{name}\"", files[at].0).unwrap();
                    let lines = files[at].1.clone();
                    files.push((name, lines));
                }
                4 => {
                    let (name, _) = files.swap_remove(at);
                    writeln!(stream, "D {name}").unwrap();
                }
                _ => {
                    let line = random(12);
                    files[at].1[line] = random(1_000_000);
                    stream += &file_change(&files[at].0, &text(&files[at].1));
                }
            }
        }
        branches[branch].0 = mark;
        stream.push('\n');
    }
    // One tip that reaches the branches.
    stream += &commit_header("main", commits + 1, 1_700_000_000, "all\n");
    writeln!(stream, "from :{}", branches[0].0).unwrap();
    for (tip, _) in &branches[1..] {
        writeln!(stream, "merge :{tip}").unwrap();
    }
    let files = branches.iter().flat_map(|(_, files)| files);
    let mut paths: Vec<_> = files.map(|(name, _)| name.clone()).collect();
    paths.sort();
    paths.dedup();
    (stream, paths)
}

/// With no graph, one that is no use, one without filters, both filter versions
/// and layers that leave the newest commits out.
#[test]
fn file_history_is_what_git_log_follow_prints() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init(repo);
    let (stream, paths) = mixed_history(200);
    import(repo, stream);
    let oracle = Oracle::new(repo);
    let files = paths.iter().map(|path| (path, oracle.rows(path)));
    let mut files: Vec<_> = files.collect();
    // The longest histories, of which a first page of five has to end both
    // above and below the newest rename.
    files.sort_by_key(|(_, rows)| std::cmp::Reverse(rows.len()));
    files.truncate(6);
    let below_a_rename = files.iter().filter(|(path, rows)| {
        let changed = format!("\t{path}");
        let own = oracle.log.lines().filter(|line| line.ends_with(&changed));
        assert!(rows.len() > 6);
        own.count() < 5
    });
    assert!((1..6).contains(&below_a_rename.count()));
    if !git_stdout(repo, &["--version"]).contains(" 2.56.") {
        for (path, expected) in &files {
            assert_eq!(&git_rows(repo, path), expected, "{path}, by Git");
        }
    }

    let filters = ["commit-graph", "write", "--split", "--changed-paths"];
    let write_filters = |version: &str| {
        run_git(
            repo,
            &["config", "commitGraph.changedPathsVersion", version],
        );
        run_git(repo, &[&filters[..], &["--reachable"]].concat());
    };
    let write_layers = || {
        let ids = git_stdout(repo, &["rev-list", "--date-order", "HEAD"]);
        let ids: Vec<_> = ids.lines().collect();
        for skipped in [150, 50] {
            let layer = ["--stdin-commits", "--split=no-merge"];
            let args = [&filters[..], &layer].concat();
            git_with_input(repo, &args, format!("{}\n", ids[skipped]).as_bytes());
        }
    };
    let info = repo.join(".git/objects/info");
    let replace = |file: &str, change: &dyn Fn(String) -> String| {
        let file = info.join(file);
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        // Git writes these files read-only.
        let _ = std::fs::remove_file(&file);
        std::fs::write(file, change(text)).unwrap();
    };
    let graphs: [(&str, &dyn Fn()); 7] = [
        ("no graph", &|| {}),
        ("no graph in its file", &|| {
            replace("commit-graph", &|_| "CGPH".into())
        }),
        ("no filters", &|| {
            run_git(repo, &["commit-graph", "write", "--reachable"]);
        }),
        ("version 1", &|| write_filters("1")),
        ("version 2", &|| write_filters("2")),
        ("part of the history", &write_layers),
        ("a layer without the one below", &|| {
            write_layers();
            let upper = |chain: String| chain.lines().skip(1).collect();
            replace("commit-graphs/commit-graph-chain", &upper);
        }),
    ];
    for (graph, write) in graphs {
        let _ = std::fs::remove_file(info.join("commit-graph"));
        let _ = std::fs::remove_dir_all(info.join("commit-graphs"));
        write();
        let opened = GixBackend.open(repo).unwrap();
        for (path, expected) in &files {
            // The rest after five rows must not pass for the rest after two.
            for limit in [5, 2, 200] {
                assert_eq!(
                    &rows(&whole_history(&*opened, path, limit)),
                    expected,
                    "{path}, {graph}, first page of {limit}"
                );
            }
        }
    }
}

/// A subtree merge makes one project's root a directory of another's, so one
/// tree has the file under two paths. Old trees also have modes that Git no
/// longer writes and takes for the ones it does.
#[test]
fn file_history_compares_trees_as_git_does() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init(repo);
    let mut stream = String::new();
    for (mark, text) in [(1, "one\n"), (2, "two\n"), (3, "three\n")] {
        stream += &commit_header("library", mark, 1_600_000_000 + mark, "library\n");
        stream += &file_change("file", text);
        stream.push('\n');
    }
    stream += &commit_header("main", 4, 1_500_000_000, "application\n");
    stream += &file_change("other", "other\n");
    import(repo, stream);
    run_git(repo, &["reset", "-q", "--hard"]);
    run_git(
        repo,
        &[
            "merge",
            "-qs",
            "ours",
            "--no-commit",
            "--allow-unrelated-histories",
            "library",
        ],
    );
    run_git(repo, &["read-tree", "--prefix=sub/", "-u", "library"]);
    run_git(repo, &["commit", "-qm", "merge"]);
    std::fs::write(repo.join("sub/file"), "four\n").unwrap();
    run_git(repo, &["commit", "-qam", "edit"]);
    assert_eq!(assert_walk_is_right(repo, "sub/file").len(), 1);
    assert_eq!(assert_walk_is_right(repo, "file").len(), 3);

    let blob = git_stdout(repo, &["rev-parse", "HEAD:other"]);
    let mut parent = git_stdout(repo, &["rev-parse", "HEAD"]);
    for mode in ["100664", "100644", "100755"] {
        let tree = format!("{mode} blob {blob}\tother\n");
        let tree = git_with_input(repo, &["mktree"], tree.as_bytes());
        parent = git_stdout(repo, &["commit-tree", &tree, "-p", &parent, "-m", mode]);
    }
    run_git(repo, &["update-ref", "HEAD", &parent]);
    let commits = assert_walk_is_right(repo, "other");
    let summaries: Vec<_> = commits.iter().map(|commit| &*commit.summary).collect();
    assert_eq!(summaries, ["100755", "application"]);
}

/// Git takes a date before 1970 for one in the far future. The walk then meets
/// the parent long before the child, and has to compare the two all the same.
#[test]
fn file_history_compares_a_commit_with_a_parent_from_the_future() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init(repo);
    let mut stream = commit_header("main", 1, "-1", "future\n");
    stream += &file_change("file", "one\n");
    stream.push('\n');
    for mark in 2..1_000 {
        stream += &commit_header("main", mark, 1_600_000_000 + mark, "later\n");
        let file = if mark == 2 { "file" } else { "other" };
        stream += &file_change(file, &format!("{mark}\n"));
        stream.push('\n');
    }
    stream += &commit_header("main", 1_000, 1_700_000_000, "merge\n");
    stream += "merge :1\n";
    import(repo, stream);
    let opened = GixBackend.open(repo).unwrap();
    let _work = capture();
    let commits = whole_history(&*opened, "file", 200);
    assert_eq!(count(Work::FileHistoryWalk), 1);
    let summaries: Vec<_> = commits.iter().map(|commit| &*commit.summary).collect();
    assert_eq!(summaries, ["future", "later"]);
    let git = git_stdout(repo, &["log", "--follow", "--format=%s", "--", "file"]);
    assert_eq!(summaries, git.lines().collect::<Vec<_>>());
}

/// Names and messages read as Git prints them in UTF-8, which the output
/// encoding of the user's own `git log` does not change.
#[test]
fn file_history_reads_names_and_messages_like_git() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init(repo);
    let messages: [(&str, &[u8], &str); 6] = [
        ("", b"plain\n", "plain"),
        ("", b"\n \t\n one \r\ntwo\t\n\nbody\n", " one two"),
        ("", b"caf\xe9\n", "caf\\xe9"),
        ("encoding ISO-8859-1\n", b"caf\xe9\n", "café"),
        ("", b"before\0after\n", "before"),
        ("", b"", ""),
    ];
    let mut stream = Vec::new();
    for (at, (encoding, message, _)) in messages.iter().enumerate() {
        stream.extend_from_slice(b"commit refs/heads/main\ncommitter J\xf6rg <c@example.com> ");
        write!(stream, "{} +0000\n{encoding}", 1_600_000_000 + at).unwrap();
        writeln!(stream, "data {}", message.len()).unwrap();
        stream.extend_from_slice(message);
        write!(stream, "\nM 100644 inline file\ndata 2\n{at}\n\n").unwrap();
    }
    import(repo, stream);
    append_config(repo, &[("i18n.logOutputEncoding", "ISO-8859-1")]);
    let opened = GixBackend.open(repo).unwrap();
    let _work = capture();
    let commits = whole_history(&*opened, "file", 200);
    assert_eq!(count(Work::FileHistoryWalk), 1);
    for (commit, (encoding, _, summary)) in commits.iter().rev().zip(messages) {
        assert_eq!(&*commit.summary, summary);
        let author = if encoding.is_empty() {
            "J\\xf6rg"
        } else {
            "Jörg"
        };
        assert_eq!(&*commit.author, author, "{summary}");
    }
    assert_eq!(commits.len(), messages.len());
}

/// Git may see other parents than a commit records, whatever the commit-graph
/// has and whether or not it could read the recorded ones.
#[test]
fn file_history_is_left_to_git_where_parents_are_not_as_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init(repo);
    for text in ["one\n", "two\n", "three\n", "four\n"] {
        std::fs::write(repo.join("file"), text).unwrap();
        run_git(repo, &["add", "."]);
        run_git(repo, &["commit", "-qm", text.trim()]);
    }
    run_git(repo, &["commit-graph", "write", "--reachable"]);
    let ids = git_stdout(repo, &["rev-list", "HEAD"]);
    let ids: Vec<_> = ids.lines().collect();
    std::fs::create_dir_all(repo.join(".git/info")).unwrap();
    for (file, text, rows) in [
        (".git/shallow", format!("{}\n", ids[1]), 2),
        (".git/info/grafts", format!("{} {}\n", ids[1], ids[3]), 3),
    ] {
        std::fs::write(repo.join(file), text).unwrap();
        assert_eq!(assert_history_is_gits(repo, "file").len(), rows, "{file}");
        std::fs::remove_file(repo.join(file)).unwrap();
    }
    assert_eq!(assert_walk_is_right(repo, "file").len(), 4);
    run_git(repo, &["replace", "--graft", ids[1], ids[3]]);
    assert_eq!(assert_history_is_gits(repo, "file").len(), 3);
}

/// Git fetches the trees that such a clone lacks.
#[test]
fn file_history_is_left_to_git_in_a_clone_without_trees() {
    let dir = tempfile::tempdir().unwrap();
    let repo = &dir.path().join("source");
    std::fs::create_dir_all(repo.join("dir")).unwrap();
    init(repo);
    append_config(repo, &[("uploadpack.allowFilter", "true")]);
    for text in ["one\n", "two\n", "three\n"] {
        std::fs::write(repo.join("dir/file"), text).unwrap();
        run_git(repo, &["add", "."]);
        run_git(repo, &["commit", "-qm", text.trim()]);
    }
    let url = git_force_file_transport_url(repo);
    run_git(
        dir.path(),
        &["clone", "-q", "--filter=tree:0", &url, "clone"],
    );
    let opened = GixBackend.open(&dir.path().join("clone")).unwrap();
    let commits = whole_history(&*opened, "dir/file", 200);
    assert_eq!(rows(&commits), git_rows(repo, "dir/file"));
    assert_eq!(commits.len(), 3);
}

/// `submodule.<name>.ignore` hides a submodule's changes from `git log`.
#[test]
fn file_history_of_a_submodule_and_of_a_directory_is_gits() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init(repo);
    let mut stream = String::new();
    for mark in 1..4 {
        stream += &commit_header("main", mark, 1_600_000_000 + mark, "bump\n");
        writeln!(stream, "M 160000 {mark:040} module").unwrap();
        stream += &file_change("dir/file", &format!("{mark}\n"));
        stream += &file_change(
            ".gitmodules",
            "[submodule \"m\"]\n\tpath = module\n\turl = ./m\n",
        );
        stream.push('\n');
    }
    import(repo, stream);
    run_git(repo, &["reset", "-q", "--hard"]);
    assert_eq!(assert_history_is_gits(repo, "module").len(), 3);
    assert_eq!(assert_history_is_gits(repo, "dir").len(), 3);
    run_git(repo, &["config", "submodule.m.ignore", "all"]);
    assert_eq!(assert_history_is_gits(repo, "module").len(), 0);
}

/// `log.showRoot` is about the diff of the first commit. `git log --follow`
/// also dropped the commit that added the file from its history.
#[test]
fn file_history_has_the_first_commit_whatever_git_shows_of_it() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init(repo);
    append_config(repo, &[("log.showRoot", "false")]);
    std::fs::write(repo.join("file"), "one\n").unwrap();
    run_git(repo, &["add", "file"]);
    run_git(repo, &["commit", "-qm", "add"]);
    let count = || whole_history(&*GixBackend.open(repo).unwrap(), "file", 200).len();
    assert_eq!(count(), 1);
    std::fs::create_dir_all(repo.join(".git/info")).unwrap();
    std::fs::write(repo.join(".git/info/grafts"), "").unwrap();
    assert_eq!(count(), 1, "read by Git");
}

/// With filters a walk compares the trees of the commits that changed the
/// file, not those of every commit.
#[test]
fn changed_path_filters_spare_the_other_commits_trees() {
    const COMMITS: usize = 1_000;
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init(repo);
    let mut stream = String::new();
    for at in 0..COMMITS {
        let file = if at % 100 == 0 { "file" } else { "other" };
        stream += &commit_header("main", at + 1, 1_600_000_000 + at, ".");
        stream += &file_change(&format!("dir/{file}"), &format!("{at}\n"));
        stream.push('\n');
    }
    import(repo, stream);
    let compared = || {
        let opened = GixBackend.open(repo).unwrap();
        let _work = capture();
        assert_eq!(whole_history(&*opened, "dir/file", 200).len(), 10);
        count(Work::FileHistoryCompare)
    };
    const ALL: u64 = COMMITS as u64;
    // The filters allow about one false positive in a hundred.
    const FEW: std::ops::Range<u64> = 10..60;
    run_git(repo, &["commit-graph", "write", "--reachable"]);
    assert_eq!(compared(), ALL);
    let write = ["commit-graph", "write", "--reachable", "--changed-paths"];
    run_git(repo, &write);
    assert!(FEW.contains(&compared()));
    // Git may be told to read none, and the newer setting has the last word.
    run_git(repo, &["config", "commitGraph.readChangedPaths", "false"]);
    assert_eq!(compared(), ALL);
    run_git(repo, &["config", "commitGraph.changedPathsVersion", "-1"]);
    assert!(FEW.contains(&compared()));
    run_git(repo, &["config", "commitGraph.changedPathsVersion", "0"]);
    assert_eq!(compared(), ALL);
}

/// Git composes the paths it is given if the repository says so.
#[cfg(target_os = "macos")]
#[test]
fn file_history_finds_a_name_that_is_spelled_decomposed() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init(repo);
    append_config(repo, &[("core.precomposeUnicode", "true")]);
    let mut stream = commit_header("main", 1, 1_600_000_000, "add\n");
    stream += &file_change("caf\u{e9}", "one\n");
    import(repo, stream);
    let opened = GixBackend.open(repo).unwrap();
    let commits = whole_history(&*opened, "cafe\u{301}", 200);
    assert_eq!(rows(&commits), Oracle::new(repo).rows("caf\u{e9}"));
    assert_eq!(commits.len(), 1);
}
