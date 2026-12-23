# Ignore and Attributes Templates

Keep the `.gitignore` and `.gitattributes` files you use often as templates, and add them to any repository. GitComet comes with no templates of its own.

## Add a template

Open **Add Ignore or Attributes Template** from the command palette, or right-click the empty space below the files in the **Files** tab. Check what you want and press **Add**. The change is not staged or committed.

After **Initialize Repository**, a message offers the same once the new repository is open and you have at least one template that can be used.

- **Where the lines go:** at the end of the file in the repository's root, under a comment with the template's name. The file is created when it is missing.
- **Which lines win:** Git uses the last line that matches, so a template's lines win where they disagree with the ones above them.
- **Adding it twice:** a template is left out when the file already holds its comment and all its lines together.
- **Unsaved edits:** the dialog warns when the file is open in the editor with unsaved edits, since saving them would remove the added lines.

## Make a template

**Open templates folder** in the dialog opens the folder and creates it if needed. Put your files there:

| Platform | Templates directory |
| --- | --- |
| Linux | `$XDG_DATA_HOME/gitcomet/templates` or `~/.local/share/gitcomet/templates` |
| macOS | `~/Library/Application Support/gitcomet/templates` |
| Windows | `%LOCALAPPDATA%\gitcomet\templates` or `%APPDATA%\gitcomet\templates` |

The ending says which file a template is for, and the rest is its name: `Rust.gitignore`, `Unity.gitattributes`. A file called only `.gitignore` or `.gitattributes` works too. The list is read again when you return to GitComet.

A file that cannot be used stays in the list with the reason:

- It is larger than 256 KiB, empty or cannot be read.
- It is not text that Git can read, such as UTF-16.
- Its name has a control character or is not valid Unicode.
