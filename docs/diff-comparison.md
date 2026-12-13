# Diff Comparison

The diff viewer's comparison options decide which differences count as changes: whitespace, letter case and layout. They change only what the viewer shows as changed. The rows, the text on screen and the patches that stage, unstage or discard stay exact.

## The options

Each option is in the diff viewer's cog menu and in **Settings → Diff**. A choice applies to the window's diffs and is saved with the session.

| Option | Default | When chosen |
| --- | --- | --- |
| Show whitespace changes | On | Whitespace differences count as changes |
| Ignore case | Off | `Status` and `status` read as equal |
| Ignore layout changes | Off | Text that was only laid out again reads as unchanged; text a line break moved is marked moved |

The options combine. With Ignore case and Ignore layout changes both on, a statement rewrapped in another letter case reads as unchanged.

## Ignore layout changes

A rewrapped statement shows only its real edit. Comparing `SELECT Id, Status FROM Messages;` with `SELECT Id, State` and `FROM Messages;` marks only **Status** and **State**.

The mode compares each change block token by token. Words, brackets and other runs of punctuation are tokens; the whitespace between them is not. These count as layout, not as changes:

- A line split or joined between two tokens.
- Added or removed blank lines.
- A comment marker that continues a comment at the start of a line, such as `//`, `#` or a block comment's `*`.

Tokens never merge: `foo bar` against `foobar` is a change. While **Show whitespace changes** is on, whitespace still counts where both sides keep the same layout. That covers indentation and trailing spaces on lines that break on both sides, and the spacing between tokens on one line.

Rows that differ only by layout show as context, without a fill. In Inline, each change block the mode compares shows all its old lines, then all its new lines, so each side reads whole.

### Moved text

A line break added or removed where it may change meaning is not hidden. The text it moved, from the break to the end of that line, is marked on both sides in the diff's modified colour, apart from changed words. Splitting Python's `return x` into `return` and `x` marks `x` as moved: the function now returns nothing.

Rows with moved text count as changed: navigation stops at them, and the Diff Lens shows them.

### How each language reads a line break

| Language | A break on one side only is layout when |
| --- | --- |
| C, C++, C#, Objective-C, Java, Rust, Zig, SQL, CSS, JSON, XML, Protocol Buffers, Solidity, Apex | Always, outside a string or a C preprocessor directive |
| Python | It is inside `()`, `[]` or `{}`, or follows a `\` |
| JavaScript, TypeScript, Go, Kotlin, Swift, Scala, Groovy, R, Julia, HTML, Razor, Vue, Svelte | It is inside `()` or `[]`; a `{}` body's statements end at a break |
| CMake | It is inside a command's `()` |
| Shell, Ruby, Makefile, Dockerfile, PowerShell, Visual Basic | It follows the continuation marker: `\`, or `` ` `` in PowerShell, or `_` in Visual Basic |
| Every other language | Never: every such break marks moved text |

In every language, a comment's words rewrap freely, and a line comment may move to a line of its own. Text a break moves into or out of a comment is moved text.

Brackets are counted from the start of the change block, so a bracket misread above the changed lines can never hide a break. A break inside brackets opened above the changed lines reads as moved. A `{}` body starts a count of its own where braces do not join lines, so a statement in a function nested in a call still ends at a break.

Blank lines are layout in code. A blank line added inside text the mode does not read as a string, such as a heredoc or a YAML block scalar, reads as layout too.

### Prose

Markdown, LaTeX, Git commit messages and files with no language read as prose. A break inside a paragraph is layout. These mark the text they moved:

- Adding or removing a blank line between paragraphs.
- A break before a line that starts a heading, a list item, a quote, a table row, a heading underline or a code fence.
- A break after a `#` heading or a table row, which end at their line's end.
- A break after a hard line break: two trailing spaces, or a trailing `\`.

LaTeX's `%` comments read as comments.

### When it keeps the ordinary comparison

The ordinary comparison stays for a change block the mode cannot judge:

- A string broken across lines, or a block that starts inside a string.
- A block inside, or touching, fenced code in prose.
- A paragraph break added or removed at the edge of a change block, where the paragraph it joins is unchanged.
- A block with too many edits to match.
- A file larger than 4 MiB on either side.

The cog says why when the option is unavailable:

- **Layout comparison needs full text**: a view with only Git's hunks, such as a directory's diff.
- **Layout comparison is syntax-based**: under Difftastic; see [Difftastic](difftastic.md).

### Staging a rewrapped block

A stage, unstage or discard that touches a block the mode compared takes the whole block, so a rewrap is never written halfway. This holds for the S and U keys, discard, the right-click menu, row and text selections, and the gutter button, whose tooltip reads **Stage block**. To stage single lines of such a block, turn the mode off.
