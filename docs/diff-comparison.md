# Diff Comparison

The diff viewer's comparison options decide which differences count as changes: whitespace, letter case and layout. They change only what the viewer shows as changed. The rows, the text on screen and the patches that stage, unstage or discard stay exact.

## The options

Each option is in the diff viewer's cog menu and in **Settings → Diff**. A choice applies to the window's diffs and is saved with the session.

| Option | Default | When chosen |
| --- | --- | --- |
| Show whitespace changes | On | Whitespace differences count as changes |
| Ignore case | Off | `Status` and `status` read as equal |
| Ignore layout changes | Off | Text that was only laid out again reads as unchanged |

The options combine. With Ignore case and Ignore layout changes both on, a statement rewrapped in another letter case reads as unchanged.

## Ignore layout changes

A rewrapped statement shows only its real edit. Comparing `SELECT Id, Status FROM Messages;` with `SELECT Id, State` and `FROM Messages;` marks only **Status** and **State**.

The mode compares each change block token by token. Words, brackets and other runs of punctuation are tokens; the whitespace between them is not. These count as layout, not as changes:

- A line split or joined between two tokens.
- Added or removed blank lines.
- A comment marker that continues a comment at the start of a line, such as `//`, `#` or a block comment's `*`.

Tokens never merge: `foo bar` against `foobar` is a change. While **Show whitespace changes** is on, whitespace still counts where both sides keep the same layout. That covers indentation and trailing spaces on lines that break on both sides, and the spacing between tokens on one line.

Rows that differ only by layout show as context, without a fill. Inline still shows the old lines, then the new ones.

### Where it applies

The mode reads languages where a line break between tokens is only whitespace: C, C++, C#, Objective-C, Java, Rust, Zig, SQL, CSS, JSON, XML, Protocol Buffers, Solidity and Apex. Other files keep the ordinary comparison.

The ordinary comparison also stays where a break could change meaning or the match would cost too much:

- A string broken across lines, or a block that starts inside a string.
- Text moved into or out of a comment.
- A C preprocessor directive split without a `\` continuation.
- A block with too many edits to match.
- A file larger than 4 MiB on either side.

The cog says why when the option is unavailable:

- **Layout comparison needs the whole file**: a view with only Git's hunks, such as a directory's diff.
- **Layout comparison is syntax-based**: under Difftastic; see [Difftastic](difftastic.md).

### Staging a rewrapped block

A stage, unstage or discard that touches a block the mode compared takes the whole block, so a rewrap is never written halfway. This holds for the S and U keys, discard, the right-click menu, row and text selections, and the gutter button, whose tooltip reads **Stage block**. To stage single lines of such a block, turn the mode off.
