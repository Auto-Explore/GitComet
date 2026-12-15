use super::{DifftoolCommand, MergetoolCommand};
use std::path::Path;

#[test]
fn merge_command_accepts_a_base_two_sides_and_a_separate_output() {
    let tool = MergetoolCommand::parse(r#""/my tools/resolve" "$2" $1 $3 --output=$4"#);
    let command = tool
        .unwrap()
        .command(["base", "our $4", "their & file", "out $2"].map(Path::new));
    assert_eq!(command.get_program(), "/my tools/resolve");
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        ["our $4", "base", "their & file", "--output=out $2"]
    );
    for text in [
        "kdiff3 $1 $2 $3",
        "kdiff3 $1 $2 $3 -o $4\0",
        "kdiff3 $1 $2 -o $4",
        "kdiff3 $1 $3 -o $4",
        "kdiff3 $1 $2 $3 -o $40",
        "kdiff3 $1 $2 $3 -o $4 $5",
        "kdiff3 $1 $2 '$3 -o $4",
        "$1 $2 $3 $4",
    ] {
        assert!(MergetoolCommand::parse(text).is_err(), "{text}");
    }
}

#[test]
fn expands_arguments_once_after_parsing_quotes() {
    let tool = DifftoolCommand::parse(
        r#""/my tools/compare" --label "two words" --prefix "" --right=$2 "$1" $2"#,
    )
    .unwrap();
    let command = tool.command([Path::new("one $2; 'a'"), Path::new("two $1 & b")]);
    assert_eq!(command.get_program(), "/my tools/compare");
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        [
            "--label",
            "two words",
            "--prefix",
            "",
            "--right=two $1 & b",
            "one $2; 'a'",
            "two $1 & b"
        ]
    );
}

/// A POSIX splitter drops these backslashes and launches `C:Toolsmeld.exe`.
#[test]
fn keeps_backslashes_in_unquoted_windows_paths() {
    let tool = DifftoolCommand::parse(r"C:\Tools\meld.exe --output=D:\out $1 $2").unwrap();
    let command = tool.command([Path::new("old"), Path::new("new")]);
    assert_eq!(command.get_program(), r"C:\Tools\meld.exe");
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        [r"--output=D:\out", "old", "new"]
    );
}

#[test]
fn keeps_unc_paths_in_quoted_and_unquoted_commands() {
    let tool =
        DifftoolCommand::parse(r#""\\server\tools share\diff.exe" \\server\logs $1 $2"#).unwrap();
    let command = tool.command([Path::new("old"), Path::new("new")]);
    assert_eq!(command.get_program(), r"\\server\tools share\diff.exe");
    assert_eq!(command.get_args().next().unwrap(), r"\\server\logs");
}

#[test]
fn rejects_invalid_commands_before_launch() {
    for command in [
        "",
        "'' $1 $2",
        "'' meld $1 $2",
        "$1 $2",
        "meld $1",
        "meld $2",
        "meld $10 $2",
        "meld '$1 $2",
    ] {
        assert!(DifftoolCommand::parse(command).is_err(), "{command}");
    }
}
