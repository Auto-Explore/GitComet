# Component gallery and usage audit

Run the native gallery from the workspace root with a desktop display.

```bash
cargo run --locked -p gitcomet-ui-gpui --features component-gallery --example component-gallery
```

The gallery uses the real GPUI controls, bundled assets, fonts, key bindings
and theme metrics. Sample actions update local state. They leave repositories
and saved preferences alone. The terminal reads a fixed buffer without
launching a shell. Commit links show their targets inside the gallery.

- Find a page by component name, control state or caller path. Try
  `SplitButton`, `TextInputOptions`, `selected_bg` or `repo_picker`.
  Enter opens the first match. Clear the field to see all 15 pages.
- Open **Usage and overrides** for a real caller, the behavior it supplies
  and the defaults it shares with other callers.
  Paths start at the UI host crate.
- Switch between the 34 [bundled themes](themes.md), change density or zoom
  from 80% to 200%. Compare the same live controls across appearances.
  At narrow widths the menu button opens the page list and zoom controls.
  The palette button also exposes density.
- Use the reset button to recreate the current preview. Selecting a different
  page also starts that example fresh. Appearance and the sidebar filter stay
  in place.

The [catalog](../crates/gitcomet-ui-gpui/examples/component-gallery/catalog.rs)
covers the [kit components](../crates/gitcomet-ui-kit/src/components/mod.rs),
[host components](../crates/gitcomet-ui-gpui/src/view/components/mod.rs),
scrolling, icons, tooltips, the terminal and reusable media previews.
Layout helpers, such as a fade behind a tab close button, appear inside
their parent controls. The gallery leaves application screens, extension
workflows and infrastructure such as focus management in their owning code.

## Trace a call site

The same example can print a tab-separated report without opening a window.
Run from the root of a Git checkout. Omit the names to include all the
constructors and functions listed in the catalog.

```bash
mkdir -p target
cargo run --quiet --locked -p gitcomet-ui-gpui --features component-gallery --example component-gallery -- --usage > target/component-usage.tsv
cargo run --quiet --locked -p gitcomet-ui-gpui --features component-gallery --example component-gallery -- --usage Button::new ListLayoutButton::new
```

Each row gives the source location, enclosing function, matching name,
arguments or struct fields, and directly chained methods. To review
overrides in chains starting at the button constructor, run

```bash
awk -F '\t' '$3 == "Button::new" && $5 ~ /\.selected_bg\(/' target/component-usage.tsv
```

Prefix a method with a dot to find it anywhere, including on an existing
variable. The location points to the method itself. Check the receiver
since unrelated types can have a method with the same name.

```bash
cargo run --quiet --locked -p gitcomet-ui-gpui --features component-gallery --example component-gallery -- --usage .selected_bg .set_read_only .set_tab
```

[The scanner](../crates/gitcomet-ui-gpui/examples/component-gallery/usage.rs)
parses tracked `crates/*/src/*.rs` files from the working tree with the
workspace's Rust grammar. It skips common test and benchmark paths and
test-only modules, implementations and functions. Qualified paths match on
complete trailing names, including `QuickSearchBar::<Self>::new`. Inside
an `impl` for a named type, the scanner also matches `Self::` calls against
that type. For example, `SplitButton::action_menu` calls `Self::from_buttons`,
which calls `Self::new`. All three appear in the report.
The report replaces long arguments and closures that take parameters
with `…` and keeps their neighbors. For example,
`.on_pointer_click(MouseButton::Right, …)` still tells you which gesture
the caller handles. Short closures like `|| "save".to_string()` stay visible
so you can compare a test selector with the control ID.

These are source occurrences. One call can render many rows. A wrapped
control can produce several matches. The scanner does not infer types,
expand macros, evaluate every `cfg`, follow import aliases or
join later mutations to a constructor. Inspect the surrounding
code before deleting a setting. In particular, a builder can return a new
wrapper with its own interaction area.

## What callers change

The latest scan found 1,173 matches for 130 catalog names, counting direct
calls, struct literals and calls through `Self`. The breakdown below uses
direct sites to distinguish a wrapper from its implementation. For example, a
horizontal scrollbar uses `Self::new` to inherit the defaults. Counting that
as a separate vertical control would inflate the totals.

The scan includes kit internals and the example extension. It excludes the
gallery itself. The button, action, text input, menu, scrollbar,
`TruncatedText` and `.set_read_only` counts were taken after `dev` merged at
`21c647b36`. The other counts in the table under
[Shared behavior](#shared-behavior-and-caller-decisions) date from the audit
at `12283bbd6`.

### Buttons

The 315 direct `Button::new` calls include 290 in the UI host, 16 in the
example extension, eight in the kit and one in the media crate. The
[button](../crates/gitcomet-ui-kit/src/components/button.rs) defaults to
Subtle, so no call requests that style by name. That leaves these choices.

| Style on the constructor chain | Calls | What to compare in the gallery |
| --- | ---: | --- |
| Inherited | 105 | Starts with Subtle. Wrappers and later calls can change it. |
| Outlined | 77 | Resting border, hover border and press |
| Filled | 58 | Accent color on labels, icons and keycaps |
| Transparent | 31 | Toolbar buttons and icon-only controls |
| Danger | 34 | Destructive actions in both light and dark themes |
| Computed | 8 | State-dependent actions, such as forced deletion |
| Solid | 2 | Raised fill and outline |

[InteractionStyle](../crates/gitcomet-ui-kit/src/interaction.rs) resolves
persistent fill before hover and focus feedback. The counts below overlap.
They count methods on the button's own chain. Check the receiver of a
method inside arguments, such as an icon's `debug_selector`.

| Setting | Calls | Effect |
| --- | ---: | --- |
| `disabled_reason` / `disabled_when` | 62 / 46 | A reason disables the button: it dims slots and colors, removes the tab stop, gates activation and shows the reason on hover. |
| `tooltip` / `tooltip_keyed` | 27 / 6 | The button owns its tooltip, so a disabled reason can replace it. Attach `.gitcomet_tooltip(...)` only to a button that sets neither. |
| `borderless` | 40 | Suppresses the border, including hover and press changes. |
| `debug_selector` | 32 | Some supply a different test name. Twelve name the wrapper returned by `on_click_with_bounds`. |
| `open` / `selected` / `busy` | 22 / 15 / 4 | Open or busy uses `control_open_background` and takes precedence over selection. Selection alone uses `pressed_background`. A busy action can still accept cancellation. |
| `focus_handle` / `no_focus` | 22 / 1 | Set focus ownership or opt out of a tab stop. The [rebase arrows](../crates/gitcomet-ui-gpui/src/view/panes/main/interactive_rebase.rs) keep focus with the surrounding workflow. |
| `on_click_with_bounds` | 17 | Adds a wrapper that measures the button for menu placement. |
| `selected_bg` | 11 | Overrides the fill for selection, open and busy states. The [history button](../crates/gitcomet-ui-gpui/src/view/panels/action_bar.rs) has a purple tint. Two [diff menus](../crates/gitcomet-ui-gpui/src/view/panels/main/diff_view.rs) use the pressed color while open. |
| `unscaled` | 2 | The [app menu](../crates/gitcomet-ui-gpui/src/view/chrome.rs) and [repository tabs](../crates/gitcomet-ui-gpui/src/view/panels/repo_tabs_bar.rs) keep the window chrome size. |

The button already names its root after its ID. The cleanup removed 32
repeated literal selectors and 14 computed ones from direct chains. The
[file conflict dialog](../crates/gitcomet-ui-gpui/src/view/panels/popover/filesystem_conflict_prompt.rs)
still exposes all four action IDs. A wrapper can have the same ID as its
child while measuring a different area. Keep that distinction in tests.

A method search finds one additional `.selected_bg` call on the
[sidebar search overflow button](../crates/gitcomet-ui-kit/src/components/quick_search_bar.rs).
It applies a sidebar-specific style to a local variable.

Named [scrollbars](../crates/gitcomet-ui-kit/src/scrollbar.rs) also use
their ID as the test selector. The review list overrides the name. Markdown
assigns an indexed ID to each track and uses a shared name for tests.

### Shortcut keys

The [shortcut renderer](../crates/gitcomet-ui-kit/src/components/shortcut_keys.rs)
uses 16-pixel keycaps at 100% zoom in every density. Find **Shortcut keys**
under **Actions and bars**. The command palette, shortcut reference, picker
and home screen use `shortcut_keys_compact`. Menu entries use `.shortcut(...)`
and tooltips use a button's `.tooltip_keyed(...)` or, on other elements,
`.gitcomet_tooltip_keyed(...)`. They share the separator
between alternative bindings. Row counts and the current commit marker
remain plain text.

`ButtonSlot::keys(label, foreground, None)` inherits zoom and disabled
styling from its button. The last argument can name the hint for a UI test.
The [conflict toolbar](../crates/gitcomet-ui-gpui/src/view/panels/main/conflict_resolver_view.rs)
builds six navigation buttons with one constructor. Each action supplies
its own shortcut, icon, availability and click handler.

### Interactive rows

A disabled [interactive row](../crates/gitcomet-ui-kit/src/components/interactive_row.rs)
dims its label and selection. In [Workspaces](../crates/gitcomet-ui-gpui/src/view/settings_window/workspaces.rs),
the name of an unavailable repository dims while its warning stays visible.
The gallery’s **Without hover** row remains clickable and keeps its normal label.

### Shared behavior and caller decisions

The [UI kit migration notes](architecture.md#reusable-ui-components) cover
the text input, quick search and scrollbar API changes for extensions.

| Gallery page | Shared behavior | What callers choose |
| --- | --- | --- |
| [Actions and bars](../crates/gitcomet-ui-gpui/src/view/panels/main/diff_bar.rs) | `Button` gates activation for each half of a split action. A disabled framed action dims both the border and the fill. `ActionButton` disables through `disabled_reason` or `enabled_when(available, reason)`. | Six `ActionButton` sites supply a command, availability and hints. Pull and Push use the borderless split style. The commit form uses `filled_action_frame`. |
| [Text inputs](../crates/gitcomet-ui-gpui/src/view/panes/details.rs) | Of 76 construction sites, 44 call `TextInput::new(options, cx)` and 32 call `TextInput::single_line(placeholder, cx)`. Focus listeners attach on first render. `TextInputOptions::selectable()` supports copying a read-only value. | Of 39 options literals, 17 set `chrome`, 17 set `multiline`, ten set `soft_wrap` and eight set `tab`. Message text supports selection and links. Rewording uses an editor. |
| [Quick search](../crates/gitcomet-ui-gpui/src/view/panels/main/diff_view.rs) | Four bars share `TextSearchOptions` and one navigation callback per bar for buttons, overflow actions and the sidebar count. | Diff search handles newlines. [History](../crates/gitcomet-ui-gpui/src/view/panes/history/find.rs) adds a key context. [Review](../crates/gitcomet-ui-gpui/src/view/panes/details/review_search.rs) is docked. The [sidebar](../crates/gitcomet-ui-gpui/src/view/panes/sidebar/search.rs) tracks focus and resets folds or navigation on option changes. Each bar owns its measured width and menu state. |
| [Pickers](../crates/gitcomet-ui-gpui/src/view/panels/popover/repo_picker.rs) | `PickerPromptLayout` maps filtered positions to original items and back. Keyboard selection follows visible order. Removal and marks refer to the original item. | All 12 prompts pass prebuilt items. Eleven set a selected index, six a marked index and five a context menu. Repository sections supply their own geometry. |
| [Menus and dialogs](../crates/gitcomet-ui-gpui/src/view/panels/popover/context_menu.rs) | Dialogs and popovers share a [surface](../crates/gitcomet-ui-kit/src/components/modal.rs). Menus add their own shadow with `context_menu_surface`. Fifteen of 17 entry chains use `on_select` for completed clicks. A disabled entry carries its reason and a submenu entry shows a chevron. Single-line labels can reveal clipped text on hover. | The host supplies placement, focus, dismissal and keyboard navigation. Git commands have their own icons and tones. |
| [Settings](../crates/gitcomet-ui-gpui/src/view/settings_window/rows.rs) | Standard summaries use `settings_summary_row`. The prefix variant accepts the workspace theme swatch. Options support inline, second-line and wrapping details. [SettingsTable](../crates/gitcomet-ui-kit/src/components/settings_table.rs) lays out editable entries in columns and stacks them when narrow. | The window supplies preference values, validation, actions and persistence through callbacks. |
| [Tabs and navigation](../crates/gitcomet-ui-gpui/src/view/panels/repo_tabs_bar.rs) | `ListLayoutButton` handles click and keyboard cycling, right-click, its disabled reason and the tooltip. Prompts and panel headers share `SegmentedControl`. Nested tab controls consume their own clicks. | The [workspace](../crates/gitcomet-ui-gpui/src/view/panels/layout/file_lists.rs), [hosted lists](../crates/gitcomet-ui-gpui/src/view/hosted/file_list.rs) and [stash picker](../crates/gitcomet-ui-gpui/src/view/panels/popover/stash_prompt/menus.rs) update their own layout and place their own menu. The workspace tracks the open state. |
| [Lists and scrolling](../crates/gitcomet-ui-gpui/src/view/panels/main/diff_text.rs) | The [editors](../crates/gitcomet-ui-gpui/src/view/documents/editor.rs) share line numbers, wrapping and scrollbar geometry. The [resolver](../crates/gitcomet-ui-gpui/src/view/panels/main/conflict_resolver_view.rs) shares column layout and keeps horizontal scrolling independent. | Of 41 vertical and eight horizontal scrollbar calls, three opt into auto-hide. Flow lists delegate vertical movement to the containing stream. Variable-height lists use measurements. Each minimap uses its own scroll coordinates. |
| [Text and layout](../crates/gitcomet-ui-gpui/src/view/rows/file_list/changed_rows.rs) | Changed-file rows share path colors, alignment and full-path tooltips. Status labels only show a tooltip when clipped. | Of 19 `TruncatedText::new` calls, nine set a profile and six supply highlights. Branch labels may keep only the leaf. The file browser chooses leaf colors by state. Grip callers own drag handling. |
| [Badges and links](../crates/gitcomet-ui-gpui/src/view/panels/layout/commit_metadata.rs) | Three count callers and one optional-count caller share [aligned columns](../crates/gitcomet-ui-kit/src/components/diff_stat.rs). Missing values reserve space, zeroes stay visible and large counts can grow. The details pane and [hover card](../crates/gitcomet-ui-gpui/src/view/commit_message_hover.rs) share [link styling](../crates/gitcomet-ui-gpui/src/view/commit_message_text.rs). | The details pane adds search highlights and repository menus. Avatars can specify size. Repository badges show initials or a behind count. Storage type determines the large-file chip. |
| [Feedback and states](../crates/gitcomet-ui-gpui/src/view/toast_host.rs) | Notifications use the same status card. Progress cards share the border and background. The kit exposes `panel` and `pill` for tests. | The host manages lifetime, history, dismissal and retry. The hook notification has a compact layout. Five `empty_state_message` calls omit a heading where the surrounding view supplies context. |
| [Icons](../crates/gitcomet-ui-gpui/src/view/chrome.rs) | Plain monochrome icons use `svg_icon` with pixel or font-relative sizes. The gallery reads all 197 bundled icon paths. | Callers supply size, color and hover state. Spinners honor the animation setting. Branding retains its original colors. |
| [Terminal](../crates/gitcomet-ui-gpui/src/view/terminal_panel.rs) | The viewport paints selection and ANSI colors. Tests share a terminal session helper. The gallery injects a fixed buffer. | The panel owns the live process, repository actions and shortcut handling. |
| [Media previews](../crates/gitcomet-ui-gpui/src/view/panes/diff/media.rs) | The toolbar and viewports share a menu callback. Pixels disables smooth filters. Opening Sampling clears the previous zoom target. Unlinked zoom applies only to the image that opened the menu. Side by side, Swipe and Transparency show the same two images, and the transparency grid works in both. | Diff and Documents place menus and save preferences. Only the diff host lays out a swipe. The gallery resets preferences with the preview and shows every compare mode with a transparent icon and a larger logo. Diagram hosts choose pane or inline placement. |

### Changes after construction

Twenty `.set_read_only` calls illustrate why checking only a constructor
can be misleading. [Documents](../crates/gitcomet-ui-gpui/src/view/documents.rs)
locks the editor during loading and discard.
[Commit rewording](../crates/gitcomet-ui-gpui/src/view/panels/layout/commit_reword.rs)
changes editability during submission, recovery and dismissal. Treat these
as state transitions when testing a shared text input.

The [picker search field](../crates/gitcomet-ui-gpui/src/view/panels/popover/search_inputs.rs)
uses `.set_tab` to switch between reporting Tab to the list and moving
focus in a form. The editor preview demonstrates a third policy, inserting
indentation. The [authentication prompt](../crates/gitcomet-ui-gpui/src/view/gitcomet_view_render.rs)
changes masking depending on whether the user is verifying a host.
These settings describe the current task and need to stay with its owner.

## Verify or extend a preview

The example is opt-in. Run its tests explicitly alongside the regular
[UI checks](../CONTRIBUTING.md#testing).

```bash
cargo test --locked -p gitcomet-ui-gpui --features component-gallery --example component-gallery
cargo clippy --locked -p gitcomet-ui-gpui --features component-gallery --example component-gallery -- -D warnings
```

Add a page to the [catalog](../crates/gitcomet-ui-gpui/examples/component-gallery/catalog.rs)
with the real factories in `calls` and additional search terms in `aliases`.
Describe the caller in `behavior` and the reusable behavior in `shared`.
Render the kit or host control and keep sample state local. Extend the
[sidebar traversal](../crates/gitcomet-ui-gpui/examples/component-gallery/tests.rs)
with a selector inside the preview. Exercise the interaction that distinguishes
it from its closest neighbor, then check a narrow window and a contrasting theme.
