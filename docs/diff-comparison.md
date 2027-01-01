# Diff Comparison

The **Line by line** engine automatically recognizes rewrapped text in file diffs. The viewer highlights edits and flags line breaks that could change the meaning. The text on screen and the patches Git uses keep the original spelling, spacing and line breaks.

## How changes are marked

A changed line has tinted line numbers and a tinted background. Removed lines are red and added lines are green.

- **Edited lines**: where a removed line pairs with an added line, the words that differ are filled in a stronger shade. Inline shows the old line directly above its new line.
- **Rewrapped blocks**: in Inline, a [rewrapped block](#automatic-layout-comparison) lists its old lines, then its new lines. Its edited words are filled, on unpaired lines too.
- **Removed or added lines**: outside a rewrapped block, a line with no partner is tinted whole, with no word fill.
- **Missing side**: in Split, the side with no matching line is hatched.

A wholly added or removed file shows only a bar on its left edge.

**Settings → Diff → Diff colors** swaps red and green for [orange and blue](appearance-and-push.md#diff-colors). [Difftastic](difftastic.md) marks changed tokens and leaves the line background plain.

## The options

Each option is in the diff viewer's cog menu and in **Settings → Diff**. A choice applies to the window's diffs and is saved with the session.

| Option | Default | When chosen |
| --- | --- | --- |
| Show whitespace changes | On | Whitespace differences count as changes |
| Ignore case | Off | `Status` and `status` read as equal |

Both options work with automatic layout comparison. With **Ignore case** on, a statement that was only rewrapped and capitalized differently reads as unchanged.

## Automatic layout comparison

If `SELECT Id, Status FROM Messages;` becomes `SELECT Id, State` followed by `FROM Messages;` on the next line, the viewer highlights only **Status** and **State**.

GitComet compares words, brackets and punctuation across lines. It treats the following as layout when the language allows it.

- A line split or joined between two tokens.
- Added or removed blank lines.
- A comment marker that continues a comment at the start of a line, such as `//`, `#` or a block comment's `*`.

Joining two words, such as changing `foo bar` to `foobar`, still counts as a change. While **Show whitespace changes** is on, whitespace still counts where both sides keep the same layout. That covers indentation and trailing spaces on lines that break on both sides, and the spacing between tokens on one line.

Rows that differ only by layout show as context, without a fill. In Inline, a rewrapped block shows all its old lines, then all its new lines, so each side reads whole.

### Moved text

When a line break may change the meaning, the viewer marks the text it moved on both sides in the diff's modified colour. Edited words keep their own highlights. Splitting Python's `return x` into `return` and `x` marks `x` as moved because the function now returns `None`.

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

Blank lines are layout in code. A blank line added inside text the viewer does not recognize as a string, such as a heredoc or a YAML block scalar, reads as layout too.

### Prose

Markdown, LaTeX, Git commit messages and files with no language read as prose. A break inside a paragraph is layout. The following changes mark the text they moved.

- Adding or removing a blank line between paragraphs.
- A break before a line that starts a heading, a list item, a quote, a table row, a heading underline or a code fence.
- A break after a `#` heading or a table row, which end at their line's end.
- A break after a hard line break: two trailing spaces, or a trailing `\`.

LaTeX's `%` comments read as comments.

### When it keeps the ordinary comparison

The viewer keeps the ordinary line comparison in the following cases.

- A string broken across lines, or a block that starts inside a string.
- A block inside, or touching, fenced code in prose.
- A paragraph break added or removed at the edge of a change block, where the paragraph it joins is unchanged.
- A block that adds or removes the newline at the end of the file.
- A block with too many edits to match, or one where the number of lines and tokens on either side adds up to 131,072 or more.
- A file larger than 4 MiB on either side.
- A view with only Git's hunks, such as a directory diff.

[Difftastic](difftastic.md) uses its own syntax-based comparison.

### Staging a rewrapped block

Staging, unstaging or discarding part of a rewrapped block includes the whole block, so a statement is never written halfway. This applies to the **S** and **U** keys, the right-click menu, row and text selections, and the button beside the line number. Hover over the button to see **Stage block** or **Unstage block**. Ordinary line edits still support individual line actions.
