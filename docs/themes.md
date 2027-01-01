# GitComet Themes

GitComet supports built-in themes and user-provided custom themes.

Built-in themes are embedded in the GitComet binary.

GitComet loads custom themes from JSON bundle files in your per-user themes directory.

## Built-in Themes

Pick a theme in **Global Settings → Appearance**. Each workspace can also override it
in **Global Settings → Workspaces**, so windows of different workspaces are easy to
tell apart. **Automatic** follows the system appearance with GitComet Light and
GitComet Dark.

| Dark | Light | Source |
| --- | --- | --- |
| GitComet Dark, Amber Dark | GitComet Light, Sunset Veil | GitComet |
| Grove Dark, Ocean Dark, Ember Dark, Iris Dark, Rose Dark | Grove Light, Ocean Light, Ember Light, Iris Light, Rose Light | GitComet, palettes adapted from [t3code](https://github.com/pingdotgg/t3code) |
| Tokyo Night, Tokyo Night Storm | Tokyo Night Light | [Tokyo Night](https://github.com/tokyo-night/tokyo-night-vscode-theme) |
| GitHub Dark | GitHub Light | [GitHub VS Code Theme](https://github.com/primer/github-vscode-theme) |
| One Dark Pro | | [One Dark Pro](https://github.com/Binaryify/OneDark-Pro) |
| Solarized Dark | Solarized Light | [Solarized](https://ethanschoonover.com/solarized/) |
| Gruvbox Dark | Gruvbox Light | [Gruvbox Theme](https://github.com/jdinhify/vscode-theme-gruvbox) |
| Nord | | [Nord](https://github.com/nordtheme/visual-studio-code) |
| Monokai | | Visual Studio Code's built-in Monokai |
| Catppuccin Frappé, Catppuccin Mocha | Catppuccin Latte | [Catppuccin](https://github.com/catppuccin/vscode) |
| Night Owl | Night Owl Light | [Night Owl](https://github.com/sdras/night-owl-vscode-theme) |
| Eldritch Cthulhu, Eldritch Abyss | Eldritch Dusk | [Eldritch](https://github.com/eldritch-theme/eldritch) |

Ported themes keep their upstream backgrounds and hues. Every bundled theme
meets WCAG AA: 4.5:1 for text (including placeholders, line numbers and text
on selected or hovered rows; changed words are covered below), and 3:1 for the focus ring, the selection
indicator and syntax on changed rows, selections and search highlights. Where
a colour falls short, GitComet shifts its lightness, or fades a highlight,
until it reaches that ratio.

A changed line's fills step up in strength: the row, the focused row, the
line-number cells, then the changed words. Each changed-word fill stands out
from the row it is painted over, plain or focused. `diff.modified.word_background`
also marks [text moved by a line break](diff-comparison.md#moved-text) and
stands out over added and removed rows.

Plain code keeps 4.5:1 on a changed-word fill. One Dark Pro, Solarized Dark and
Solarized Light have fainter text of their own, and keep 3:1 there. Syntax
colours on a changed-word fill are not held to a ratio. The orange and blue
diff colours meet the same rules as the red and green ones.

## Theme File Location

GitComet creates the user themes directory on startup and only loads custom `.json` files from that location:

| Platform | Themes directory |
| --- | --- |
| Linux | `$XDG_DATA_HOME/gitcomet/themes` or `~/.local/share/gitcomet/themes` |
| macOS | `~/Library/Application Support/gitcomet/themes` |
| Windows | `%LOCALAPPDATA%\\gitcomet\\themes` or `%APPDATA%\\gitcomet\\themes` |

## JSON Schema

Disclaimer: The theme JSON format may change as GitComet's UI is still actively being developed.

Each theme file is a bundle with a bundle name and one or more themes. The example below includes every currently supported field:

```javascript
{
  "schema_version": 2,
  "name": "My Theme Pack",
  "author": "Example Author",                           // Optional
  "themes": [
    {
      "key": "my_theme_dark",
      "name": "My Theme Dark",
      "appearance": "dark",
      "graph_fade_opacity": 0.10,                         // Optional
      "colors": {
        "surface": {
          "canvas": "#10131aff",
          "chrome": "#171b24ff",
          "panel": "#171b24ff",
          "raised": "#1d2230ff",
          "input": "#202633ff"
        },
        "foreground": {
          "primary": "#edf1f7ff",
          "secondary": "#9ea7b8ff",
          "disabled": { "hex": "#9ea7b8ff", "alpha": 0.62 },
          "placeholder": "#ffffff59",
          "emphasis": "#ffffffff"
        },
        "stroke": {
          "subtle": "#ffffff14",
          "default": "#2c3445ff",
          "control": "#556176ff"
        },
        "interaction": {
          "hover_overlay": { "hex": "#edf1f7ff", "alpha": 0.07 },
          "pressed_overlay": { "hex": "#edf1f7ff", "alpha": 0.11 },
          "hover_background": "#222839ff",
          "pressed_background": "#3a4560d9",
          "selected_background": "#262c3bff",
          "selected_foreground": "#edf1f7ff",
          "selected_indicator": "#59b7ffff",
          "focus_ring": "#59b7ffff",
          "focus_background": { "hex": "#59b7ffff", "alpha": 0.16 }
        },
        "accent": {
          "foreground": "#59b7ffff",
          "solid": "#59b7ffff",
          "on_solid": "#08111cff",
          "subtle_background": "#183246ff"
        },
        "status": {
          "info": { "foreground": "#59b7ffff", "background": "#183246ff", "border": "#387ba7ff" },
          "success": { "foreground": "#9edb63ff", "background": "#20351fff", "border": "#59823fff" },
          "warning": { "foreground": "#ffc06aff", "background": "#3b2d1bff", "border": "#98713eff" },
          "danger": { "foreground": "#f16b73ff", "background": "#3b1d24ff", "border": "#95434aff" }
        },
        "editor": {
          "background": "#10131aff",
          "foreground": "#edf1f7ff",
          "gutter_background": "#10131aff",
          "line_number": "#9ea7b8ff",
          "cursor": "#edf1f7c7",
          "selection_background": "#59b7ff47",
          "search_match_background": "#3b2d1bff",
          "search_match_foreground": "#ffc06aff",
          "bracket_match_background": "#ffffff26",
          "indent_guide": "#ffffff14",
          "diff_filler_background": "#171a21ff",
          "diff_filler_hatch": "#2f3239ff"
        },
        "diff": {
          "added": {
            "foreground": "#b9f2c0ff",
            "background": "#1e2527ff",
            "focused_background": "#263030ff",
            "gutter_background": "#2e3b38ff",
            "word_background": "#384842ff"
          },
          "removed": {
            "foreground": "#ffc4ccff",
            "background": "#232128ff",
            "focused_background": "#2f2a31ff",
            "gutter_background": "#3b333aff",
            "word_background": "#4a3e44ff"
          },
          "modified": {
            "foreground": "#ffc06aff",
            "background": "#232120ff",
            "focused_background": "#2f2924ff",
            "gutter_background": "#3b3228ff",
            "word_background": "#4a3c2dff"
          }
        },
        "diff_orange_blue": {
          "added": {
            "foreground": "#8cb8ffff",
            "background": "#162031ff",
            "focused_background": "#182843ff",
            "gutter_background": "#1a3054ff",
            "word_background": "#1b396aff"
          },
          "removed": {
            "foreground": "#ffb667ff",
            "background": "#291f14ff",
            "focused_background": "#352717ff",
            "gutter_background": "#412f1aff",
            "word_background": "#54360eff"
          },
          "modified": {
            "foreground": "#f199c3ff",
            "background": "#261d21ff",
            "focused_background": "#31242aff",
            "gutter_background": "#3b2b33ff",
            "word_background": "#48333eff"
          }
        },
        "tooltip": { "background": "#0b0e14ff", "foreground": "#f5f7fbff" },
        "scrollbar": {
          "thumb": { "hex": "#9ea7b8ff", "alpha": 0.30 },
          "thumb_hover": { "hex": "#9ea7b8ff", "alpha": 0.42 },
          "thumb_pressed": { "hex": "#9ea7b8ff", "alpha": 0.52 }
        },
        "notice": {
          "background": { "hex": "#ffc06aff", "alpha": 0.13 },
          "border": { "hex": "#ffc06aff", "alpha": 0.30 },
          "foreground": "#edf1f7ff",
          "secondary": "#9ea7b8ff"
        },
        "interstitial": {
          "text": "#f6f7fbff",
          "muted": "#a8b1c6ff",
          "primary": {
            "text": "#04172bff",
            "background": "#5ac1feff",
            "background_hover": "#72c7ffff",
            "background_active": "#48b6eeff",
            "border": "#5ac1feff",
            "border_hover": "#72c7ffff",
            "border_active": "#48b6eeff"
          },
          "secondary": {
            "text": "#f6f7fbff",
            "background": "#ffffff26",
            "background_hover": "#ffffff33",
            "background_active": "#ffffff40",
            "border": "#ffffff47",
            "border_hover": "#ffffff66",
            "border_active": "#ffffff80"
          }
        },
        "shadow": "#000000ff",
        "graph_lane_palette": [                         // Optional
          "#ff6b6bff",
          "#ffd166ff",
          "#06d6a0ff",
          "#4dabf7ff"
        ],
        "graph_lane_hues": [                            // Optional
          0.00,
          0.18,
          0.42,
          0.63
        ]
      },
      "syntax": {                                       // Optional
        "comment": "#7f8aa1ff",                         // Optional
        "comment_doc": "#91a0b8ff",                     // Optional
        "string": "#ffd27aff",                          // Optional
        "string_escape": "#8ce3b4ff",                   // Optional
        "string_regex": "#ff9b8dff",                    // Optional
        "string_special": "#ffc776ff",                  // Optional
        "keyword": "#7ec5ffff",                         // Optional
        "keyword_control": "#8fd8ffff",                 // Optional
        "preproc": "#71d8ffff",                         // Optional
        "number": "#9edb63ff",                          // Optional
        "boolean": "#b4e07aff",                         // Optional
        "function": "#78c4ffff",                        // Optional
        "function_method": "#87d0ffff",                 // Optional
        "function_special": "#96dbffff",                // Optional
        "constructor": "#5cd7c7ff",                     // Optional
        "type": "#ffc06aff",                            // Optional
        "type_builtin": "#ffce87ff",                    // Optional
        "type_interface": "#ffd9a3ff",                  // Optional
        "namespace": "#9cc1ffff",                       // Optional
        "variable": "#f3f6fbff",                        // Optional
        "variable_parameter": "#c7d0deff",              // Optional
        "variable_special": "#70c5ffff",                // Optional
        "variable_builtin": "#78d8cbff",                // Optional
        "property": "#66c2ffff",                        // Optional
        "label": "#c1b4ffff",                           // Optional
        "constant": "#9edb63ff",                        // Optional
        "constant_builtin": "#bfe68bff",                // Optional
        "operator": "#c5ceddff",                        // Optional
        "punctuation": "#b4beceff",                     // Optional
        "punctuation_bracket": "#c2cadaff",             // Optional
        "punctuation_delimiter": "#a9b4c7ff",           // Optional
        "punctuation_special": "#8fd8ffff",             // Optional
        "punctuation_list_marker": "#ff9b8dff",         // Optional
        "tag": "#ffc06aff",                             // Optional
        "attribute": "#74caffff",                       // Optional
        "markup_heading": "#8fd8ffff",                  // Optional
        "markup_link": "#7ec5ffff",                     // Optional
        "text_literal": "#ffd27aff",                    // Optional
        "diff_plus": "#9edb63ff",                       // Optional
        "diff_minus": "#ff9b8dff",                      // Optional
        "diff_delta": "#7ec5ffff",                      // Optional
        "lifetime": "#80d2ffff"                         // Optional
      },
      "radii": {
        "panel": 12.0,
        "pill": 999.0,
        "row": 8.0,
        "control": 8.0,                                 // Optional
        "popover": 10.0,                                // Optional
        "window": 12.0                                  // Optional
      }
    }
  ]
}
```

In normal use, provide either `graph_lane_palette` or `graph_lane_hues`. The example shows both only so every supported field is visible in one place.

One file can define multiple themes. Theme keys must be unique within the file.

## Required Theme Fields

Each entry in `themes` must include:

| Field | Type | Notes |
| --- | --- | --- |
| `key` | string | Stable internal identifier used in settings and persistence |
| `name` | string | User-facing label shown in the UI |
| `appearance` | string | Must be `light` or `dark` |
| `colors` | object | Theme color definitions |
| `radii` | object | Radius values for UI surfaces |

The bundle root supports:

| Field | Type | Notes |
| --- | --- | --- |
| `schema_version` | number | Required. Must be `2` |
| `name` | string | Required. Bundle name |
| `author` | string | Optional |
| `themes` | array | Required. One or more theme entries |

## Graph gradient

Each theme entry accepts an optional `graph_fade_opacity` number from `0` to `1`.
Omitting it preserves the default opacity of `0.10`. Set it to `0` for a flat
graph background while keeping graph lines, commit dots, lane colors, and commit
color borders. Invalid values reject the theme with a diagnostic in Global Settings.

**Global Settings → Git Log → Show graph gradient** must be on for the theme's opacity
to apply. Turning it off disables the gradient for every theme, including
workspace theme overrides. This token is independent of `colors.shadow`.

## Colors Schema

Theme schema v2 uses semantic groups. Missing colors generally fall back to
the bundled theme matching your `appearance` (`gitcomet_dark` or
`gitcomet_light`). The sidebar and graph have their own defaults.
GitComet rejects files with misspelled tokens.

- `surface`: `canvas`, `chrome`, `panel`, `raised`, `input`
- `sidebar` (optional) supports `background`, `tab_track`, `foreground`,
  `secondary`, `muted`, `heading`, `icon`, `count_background`, `count_foreground`,
  `selected_background`, `selected_foreground`, `option_background`,
  `option_foreground`, `accent`, `warning`, `success`, and `danger`
- `foreground`: `primary`, `secondary`, `disabled`, `placeholder`, `emphasis`
- `stroke`: `subtle`, `default`, `control`
- `interaction`: `hover_overlay`, `pressed_overlay`, `hover_background`,
  `pressed_background`, `selected_background`, `selected_foreground`,
  `selected_indicator`, `focus_ring`, `focus_background`
- `accent`: `foreground`, `solid`, `on_solid`, `subtle_background`
- `status`: `info`, `success`, `warning`, `danger`; each contains
  `foreground`, `background`, and `border`
- `editor`: `background`, `foreground`, `gutter_background`, `line_number`,
  `cursor`, `selection_background`, `search_match_background`,
  `search_match_foreground`, `bracket_match_background`,
  `occurrence_highlight_background`, `indent_guide`, `diff_filler_background`,
  `diff_filler_hatch`
- Each `diff` group (`added`, `removed`, `modified`) contains `foreground`,
  `background`, `focused_background`, `gutter_background`, and `word_background`
- `diff_orange_blue` has the same groups and tokens as `diff`
- `tooltip`: `background`, `foreground`
- `scrollbar`: `thumb`, `thumb_hover`, `thumb_pressed` (accepted for compatibility;
  dragged thumbs use `accent.foreground`)
- `notice`: `background`, `border`, `foreground`, `secondary` — inline notices
  that ask for a decision, such as "File changed on disk". `foreground` colors
  the title and `secondary` the explanation beside it
- `interstitial`: `text`, `muted`, and the `primary` and `secondary`
  call-to-action buttons (`text`, `background`, `background_hover`,
  `background_active`, `border`, `border_hover`, `border_active`) drawn over
  the loading, Home, and Git-unavailable backdrops
- `shadow`
- `graph_lane_palette` and `graph_lane_hues` are optional

`surface.canvas` fills the central content area. `surface.chrome` fills
the title, action and status bars. In all bundled themes the sidebar
heading and body match this frame color. Custom themes can override both
with `sidebar.background`. The Files heading keeps its historical tint
while browsing a commit. `sidebar.tab_track` fills the strip behind the
tabs in both side panels and the background of each worktree group in the
title bar.

The Git log and sidebar share `sidebar.selected_background`. GitComet
blends translucent colors over `surface.canvas` once so the selection looks
the same in both panes. If the setting is absent, GitComet uses
`accent.subtle_background` over the same canvas.

You can override individual sidebar colors. GitComet derives any omitted
values from your theme, starting with `surface.chrome` for the background
and the theme’s foreground, accent and status colors for text and icons.
Use `stroke.control` for necessary input and button outlines and
`stroke.subtle` for decorative separators.

`stroke.default` draws the content area's border and the dividers between its
panels: History, the open diff, the details pane and the embedded terminal. The
diff's own rules, under its header and above its bottom bar, use `stroke.subtle`,
so the diff's edge stays clearer than they are.

### Diff colors

A changed row is filled with its group's `background`, or `focused_background`
under the keyboard focus. `gutter_background` fills its line-number cells and
`word_background` its changed words. Added and removed lines use the group's
`foreground` for line numbers, and a wholly added or removed file for the bar at
its left edge. Code keeps its
syntax colors and uses `editor.foreground` for plain text, including changed words.

GitComet draws the diff with `diff_orange_blue` instead of `diff` when
[Diff colors](appearance-and-push.md#diff-colors) is **Orange and blue**. Its
`modified` group marks moved text on added and removed rows. The bundled themes
use a pink there, which readers who cannot tell red from green can tell from
both orange and blue.

In a split diff, `editor.diff_filler_background` fills the side of a row that
has no line, and `editor.diff_filler_hatch` draws diagonal lines over it.

A theme that omits `gutter_background`, `diff_orange_blue` or the filler tokens
gets washes over its own editor instead of the bundled values.
`gutter_background` is the group's `foreground` at 18%, and the filler and its
hatch are `editor.foreground` at 3% and 14%. Without `diff_orange_blue`,
GitComet uses its own orange, blue and pink at 8%, 13%, 18% and 24% for the
row, focused row, line-number cells and changed words.

### Color value format

Most color fields accept either:

- a hex RGBA string such as `#0d1016ff`
- an object with `hex` plus `alpha`, for example `{ "hex": "#5ac1feff", "alpha": 0.60 }`

Use `graph_lane_palette` for an explicit list of colors, or `graph_lane_hues` for a list of hue values that GitComet turns into graph lane colors automatically.

GitComet reserves gray for inactive icons. If a lane color is gray or nearly
gray, GitComet uses the generated color at that position, keeping the other
palette entries in place. The gap between the largest and smallest RGB
channels, multiplied by alpha, must be at least 0.125 on a scale of 0 to 1.

Sidebar colors, syntax colors, graph lanes and the documented radius extensions
have their own defaults. If you omit both `graph_lane_palette` and
`graph_lane_hues`, GitComet generates lane colors for your `appearance`.
Apart from the [derived diff tokens](#diff-colors), GitComet uses the matching
bundled theme’s values for other semantic UI colors. Set those colors explicitly to keep the palette consistent.

## Syntax Schema

The `syntax` object is optional. Supported keys are:

`comment`, `comment_doc`, `string`, `string_escape`, `string_regex`, `string_special`, `keyword`, `keyword_control`, `preproc`, `number`, `boolean`, `function`, `function_method`, `function_special`, `constructor`, `type`, `type_builtin`, `type_interface`, `namespace`, `variable`, `variable_parameter`, `variable_special`, `variable_builtin`, `property`, `label`, `constant`, `constant_builtin`, `operator`, `punctuation`, `punctuation_bracket`, `punctuation_delimiter`, `punctuation_special`, `punctuation_list_marker`, `tag`, `attribute`, `markup_heading`, `markup_link`, `text_literal`, `diff_plus`, `diff_minus`, `diff_delta`, `lifetime`

Use `type` in JSON for the main type-name color.

## Radii Schema

The `radii` object is required and must include:

- `panel` — cards and panels
- `pill` — round badges and chips
- `row` — list rows

It may also include (falling back to built-in defaults when omitted):

- `control` — buttons, inputs, and tabs (default `8.0`)
- `popover` — menus, popovers, and dialogs (default `10.0`)
- `window` — the window frame under client-side decorations (default `12.0`)

These values are numeric and control the corner radius used by major UI elements.

## Overrides And Validation Behavior

- Built-in system themes stay embedded in the GitComet binary and are not loaded from the custom themes directory.
- GitComet loads custom `.json` files from the themes directory, but ignores files whose basename matches a bundled system theme file such as `gitcomet.json`. Every bundled file name is reserved this way, including `github.json`, `nord.json` and `catppuccin.json`.
- Custom themes can add new theme keys, but they cannot override built-in system theme keys. Any runtime theme entry that reuses a built-in key is ignored.
- A file that cannot be read or parsed is ignored and reported with its path and reason. So are files skipped for a reserved file name and themes skipped for a built-in key: **Global Settings → Appearance** lists each one under the theme tiles.
- GitComet validates the structure and types of custom themes, but does not
  measure, warn about, reject, or alter their colors based on contrast.
- GitComet does not expose a separate machine-readable JSON Schema file today; the implementation in [`crates/gitcomet-ui-kit/src/theme.rs`](../crates/gitcomet-ui-kit/src/theme.rs) is the source of truth.
