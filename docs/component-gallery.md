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
  and a possible simplification. Paths in the app start at the UI host crate.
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
cargo run --quiet --locked -p gitcomet-ui-gpui --features component-gallery --example component-gallery -- --usage Button::new list_layout_button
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
complete trailing names, including `QuickSearchBar::<Self>::new`.
The report replaces long arguments and closures that take parameters
with `…` and keeps their neighbors. For example,
`.on_pointer_click(MouseButton::Right, …)` still tells you which gesture
the caller handles. Short closures like `|| "save".to_string()` stay visible
so you can compare a test selector with the control ID.

These are source occurrences. One call can render many rows. A wrapped
control can produce several matches. The scanner does not resolve types,
expand macros, evaluate every `cfg`, follow aliases such as `Self::new` or
join later mutations to a constructor. Inspect the surrounding
code before deleting a setting. In particular, a builder can return a new
wrapper with its own interaction area.

## What callers change

The baseline is `12283bbd6`, before the cleanup. The report found 1,123
matching calls and struct literals in a scan of 1,132 source files. Counts
include the example extension's source and kit internals. The gallery
itself lives under `examples` and is excluded.

### Buttons

The baseline contains **293** direct `Button::new` calls across the host
(270), example extension (16), kit (6) and media crate (1). Of those, 250
chain `style` immediately or later in the same expression.

| Style choice | Calls | What to compare in the gallery |
| --- | ---: | --- |
| Outlined | 76 | Resting border, hover border and press |
| Subtle | 56 | Default styling, spacing and icon color |
| Filled | 49 | Accent color on labels, icons and keycaps |
| Transparent | 29 | Toolbar buttons and icon-only controls |
| Danger | 29 | Destructive actions in both light and dark themes |
| Solid | 2 | Raised fill and outline |
| Computed style | 9 | State-dependent actions, such as forced deletion |
| No chained `style` | 43 | Starts with Subtle. A wrapper or subsequent statement can restyle it. |

[Button](../crates/gitcomet-ui-kit/src/components/button.rs) applies geometry,
colors, focus and activation. [InteractionStyle](../crates/gitcomet-ui-kit/src/interaction.rs)
resolves persistent fill before hover and focus feedback. The following
counts overlap.

| Setting | Calls | Override and consequence |
| --- | ---: | --- |
| `disabled` | 101 | Dims slots and colors, removes the tab stop and gates activation. |
| `debug_selector` | 75 | Names the rendered element for tests. The button already uses its ID. Eleven of these calls label a bounds wrapper. |
| `borderless` | 45 | Removes the border and already suppresses hover and press border changes. |
| `selected_bg` | 25 | Replaces the default fill for selection **and** for open or busy states. Thirteen callers repeated the default. |
| `open` / `selected` / `busy` | 20 / 17 / 4 | Open or busy takes precedence and uses `control_open_background`. Selection alone uses `pressed_background`. Busy actions can still accept cancellation. |
| `focus_handle` / `no_focus` | 18 / 2 | Explicit focus ownership or opting out of a tab stop. The [rebase arrows](../crates/gitcomet-ui-gpui/src/view/panes/main/interactive_rebase.rs) keep focus with the surrounding workflow. |
| `unscaled` | 2 | The [app menu](../crates/gitcomet-ui-gpui/src/view/chrome.rs) and [repository tab strip](../crates/gitcomet-ui-gpui/src/view/panels/repo_tabs_bar.rs) keep the operating system's chrome size. |
| `on_click_with_bounds` | 16 | Adds a wrapper that measures the button for menu placement. A selector attached after this call refers to the wrapper. |

**32 ordinary buttons repeat their literal ID as a test selector.**
For example, the [file conflict dialog](../crates/gitcomet-ui-gpui/src/view/panels/popover/filesystem_conflict_prompt.rs)
repeats all four action IDs. The button already sets each selector on
the same element. Eight more literal matches occur after
`on_click_with_bounds`, including the worktree badge. Removing those
could change the bounds a test measures.

Find the first group in the report with this filter. It leaves out computed
IDs, renamed selectors such as `app_menu_btn` becoming `app_menu`, and
the bounds wrappers.

```bash
awk -F '\t' '$3 == "Button::new" && $4 ~ /^\("/ && $5 ~ /\.on_click\(/ {
  split($4, parts, "\"")
  if (index($5, ".debug_selector(|| \"" parts[2] "\".")) print $1, parts[2]
}' target/component-usage.tsv
```

### Changes made here

- The [shortcut renderer](../crates/gitcomet-ui-kit/src/components/shortcut_keys.rs)
  draws 16-pixel keycaps at 100% zoom in every density. Find **Shortcut keys**
  under **Actions and bars**. The command palette, shortcut reference, picker
  and home screen use `shortcut_keys_compact`. Menu entries use `.shortcut(...)`
  and tooltips use `.gitcomet_tooltip_keyed(...)`. They share the separator
  between alternative bindings. Row counts and the current commit marker
  remain plain text. `ButtonSlot::keys(label, foreground, None)` inherits
  zoom and disabled styling from the button. The last argument can name
  the hint for a UI test. All 20 calls to `hotkey_hint` now use that slot.
- The [conflict toolbar](../crates/gitcomet-ui-gpui/src/view/panels/main/conflict_resolver_view.rs)
  builds six navigation buttons with one shared constructor. Each action
  still supplies its own shortcuts, icon, availability and click handler.
  This brings the current scan to 288 direct `Button::new` calls and 137
  `svg_icon` calls.
- Removed ten repeated open-state fills in the [action bar](../crates/gitcomet-ui-gpui/src/view/panels/action_bar.rs),
  [zoom control](../crates/gitcomet-ui-gpui/src/view/panels/bottom_status_bar.rs)
  and [commit form](../crates/gitcomet-ui-gpui/src/view/panels/layout/commit_form.rs).
  Removed three repeated selected-state fills in the [conflict resolver](../crates/gitcomet-ui-gpui/src/view/panels/main/conflict_resolver_view.rs)
  and [ignore prompt](../crates/gitcomet-ui-gpui/src/view/panels/popover/add_to_gitignore_prompt.rs).
  Twelve direct constructor chains still override the fill. A separate
  `.selected_bg` search finds one more on the [sidebar search overflow button](../crates/gitcomet-ui-kit/src/components/quick_search_bar.rs).
  It uses a local variable and a sidebar-only style.
  The terminal selects with the open color.
  The history badge has a purple tint. Two [diff menus](../crates/gitcomet-ui-gpui/src/view/panels/main/diff_view.rs)
  use the pressed color while open.
- Removed both `no_hover_border` calls from borderless buttons. The gallery
  shows its distinct effect on a bordered button.
- Removed a repeated enabled check and debug selector from
  [ActionButton](../crates/gitcomet-ui-kit/src/components/action_button.rs).
  The underlying button gates activation. The outer frame still needs its own
  disabled appearance and selector.
- Shared the [surface styling](../crates/gitcomet-ui-kit/src/components/modal.rs)
  used by dialogs and popovers. Both entry points remain available.
- Shared [commit-message styling](../crates/gitcomet-ui-gpui/src/view/commit_message_text.rs)
  between the hover card and interactive text. The [link control](../crates/gitcomet-ui-gpui/src/view/components/commit_link_menu.rs)
  accepts a menu callback so the gallery can inspect the same link ranges
  without dispatching repository actions.

### Other controls and their callers

The links go to representative callers. Each row has a corresponding
gallery page.

| Page | Usage and behavior to preserve |
| --- | --- |
| [Actions and bars](../crates/gitcomet-ui-gpui/src/view/panels/main/diff_bar.rs) | Four `ActionButton` calls supply a command, optional availability, shortcut and tooltip. The sole direct `BarButton` constructor is inside `ActionButton`. Framed actions use primary icon colors with a Subtle inner button and a separate frame. Both `SplitButton::action_menu` callers, Pull and Push, use Borderless. The commit form uses `filled_action_frame`. |
| [Text inputs](../crates/gitcomet-ui-gpui/src/view/panes/details.rs) | Among 64 `TextInputOptions` literals, 17 set `chromeless`, 16 set `multiline`, ten set `soft_wrap` and eight set `tab`. Read-only message text still supports selection and links. Rewording uses an editor. The owner chooses when to submit or cancel. |
| [Quick search](../crates/gitcomet-ui-gpui/src/view/panels/main/diff_view.rs) | Four bars attach options, stepping and close handlers. Diff search floats with two inputs and newline insertion. [History](../crates/gitcomet-ui-gpui/src/view/panes/history/find.rs) adds a key context. [Review](../crates/gitcomet-ui-gpui/src/view/panes/details/review_search.rs) is docked. The [sidebar](../crates/gitcomet-ui-gpui/src/view/panes/sidebar/search.rs) tracks input focus and resets folds or navigation on option changes. Each bar needs a persistent `QuickSearchState` for its measured width and overflow menu. |
| [Pickers](../crates/gitcomet-ui-gpui/src/view/panels/popover/repo_picker.rs) | All 12 `PickerPrompt` chains pass prebuilt items. Eleven set a selected index, six a marked index and five a context menu. Selection indexes visible results. Marks and removal use the original item. The repository picker supplies geometry for section headers and scrolling. |
| [Menus and dialogs](../crates/gitcomet-ui-gpui/src/view/panels/popover/context_menu.rs) | Thirteen of 14 `ContextMenuEntry` chains use `on_select`, which handles disabled state and completed clicks. The host adds keyboard navigation, command-specific icons and tones. Four modal and seven popover surface calls share visuals. Their placement, focus and dismissal differ. |
| [Settings](../crates/gitcomet-ui-gpui/src/view/settings_window/rows.rs) | Most row types have a single direct constructor behind a host helper. The host supplies preferences and persistence. Option details may be inline, on a second line or a wrapping description. A summary prefix can hold a theme swatch. |
| [Tabs and navigation](../crates/gitcomet-ui-gpui/src/view/panels/repo_tabs_bar.rs) | One `TabBar` loops over repository tabs. Two `PanelHeader` and six `SegmentedControl` calls cover folded and adaptive labels. Three `panel_tab` callers use nested controls. Closing a tab must consume its own click. |
| [Lists and scrolling](../crates/gitcomet-ui-gpui/src/view/panels/main/diff_text.rs) | 45 vertical and 14 horizontal scrollbar constructors use several drivers. All three flow lists leave vertical movement to the containing stream. Two variable-height lists use measured heights. The [resolver](../crates/gitcomet-ui-gpui/src/view/panels/main/conflict_resolver_view.rs) binds a minimap to its scroll position. |
| [Text and layout](../crates/gitcomet-ui-gpui/src/view/rows/file_list/changed_rows.rs) | Of 20 `TruncatedText::new` calls, ten set a profile and six supply highlights. Four more use `path` and two use `aligned_path` to align ellipses. `FadingText` fades only clipped text. `trailing_fade` masks a tab label under an overlay. Twelve grip callers supply their own drag math. |
| [Badges and links](../crates/gitcomet-ui-gpui/src/view/panels/layout/commit_metadata.rs) | Author avatars can specify size. Repository badges may show initials or a behind count. Two file-row callers choose a large-file chip by storage type. Message details layer search hits onto links. The [hover card](../crates/gitcomet-ui-gpui/src/view/commit_message_hover.rs) uses static styling. |
| [Feedback and states](../crates/gitcomet-ui-gpui/src/view/toast_host.rs) | Two toast and two progress-bar calls separate presentation from timing, dismissal and retry. Five `empty_state_message` calls omit a heading where the surrounding view supplies context. The kit gates `panel` and `pill` behind test support. |
| [Icons](../crates/gitcomet-ui-gpui/src/view/chrome.rs) | The baseline has 142 `svg_icon` and ten `svg_spinner` calls that supply size and color. The gallery reads all 197 bundled icon paths and applies the kit's theme-specific file colors. |
| [Terminal](../crates/gitcomet-ui-gpui/src/view/terminal_panel.rs) | The panel creates the backend, handles shortcuts and owns the process. The viewport accepts an injected buffer and paints selection and ANSI colors. |
| [Media previews](../crates/gitcomet-ui-gpui/src/view/panes/diff/media.rs) | The diff and Documents hosts share the image toolbar and preview controls. They supply menu placement and actions. The image group maintains linked or independent zoom. Three `DiagramPreview` literals use pane or inline placement. |

### Changes after construction

Thirty `.set_read_only` calls illustrate why checking only a constructor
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

### Next simplifications, in order

1. **Consolidate layout-button gestures.** The [workspace](../crates/gitcomet-ui-gpui/src/view/panels/layout/file_lists.rs),
   [hosted list](../crates/gitcomet-ui-gpui/src/view/hosted/file_list.rs) and
   [stash picker](../crates/gitcomet-ui-gpui/src/view/panels/popover/stash_prompt/menus.rs)
   all check for a standard click, cycle the layout, consume right-click and
   attach the same tooltip. A shared control can take callbacks for cycling
   and opening a menu. Keep the workspace's disabled guard on both paths,
   its open-state highlight and each host's distinct state update. Verify
   left-click, keyboard activation, right-click and disabled behavior.
2. **Share [diff-stat columns](../crates/gitcomet-ui-kit/src/components/diff_stat.rs).**
   Three callers supply counts and one supplies optional counts. Both
   implementations repeat two right-aligned 30-unit columns, colors and
   spacing. Extract that layout. Keep blank columns for unknown values,
   visible zeroes and the current text metrics until compared at every density.
3. **Review explicit defaults and selectors.** Start with the 32 repeated
   selectors above and run the affected views' interaction tests. Subtle
   is already the default on 56 explicitly styled buttons. Review ordinary
   buttons before split controls, where another builder may restyle them.
4. **Unify [text input construction](../crates/gitcomet-ui-kit/src/text_input/configuration.rs).**
   All 56 `new` and 13 `new_inert` sites reach `from_options`. The former
   accepts an unused window. Migrate toward a single window-free constructor
   with a compatibility plan for extensions. Likewise, `selectable_field`
   and `settings_summary_row` have no direct calls in this baseline. Check
   public consumers before retiring either convenience function.
5. **Keep host decisions explicit.** Share option conversion and repeated
   navigation wiring where the quick-search callbacks agree. Retain the
   per-host matching engine and keyboard handling. Keep distinct scroll
   models, index spaces and terminal lifecycle rules. A low constructor
   count alone says little about how widely a wrapper is used.

## Verify or extend a preview

The example is opt-in. Run its tests explicitly alongside the regular
[UI checks](../CONTRIBUTING.md#testing).

```bash
cargo test --locked -p gitcomet-ui-gpui --features component-gallery --example component-gallery
cargo clippy --locked -p gitcomet-ui-gpui --features component-gallery --example component-gallery -- -D warnings
```

Add a page to the [catalog](../crates/gitcomet-ui-gpui/examples/component-gallery/catalog.rs)
with the real factories in `calls` and additional search terms in `aliases`.
Render the kit or host control and keep sample state local. Extend the
[sidebar traversal](../crates/gitcomet-ui-gpui/examples/component-gallery/tests.rs)
with a selector inside the preview. Exercise the interaction that distinguishes
it from its closest neighbor, then check a narrow window and a contrasting theme.
