# ted design system

Reference for anyone (human or agent) touching the UI. It is written from the Claude Design
prototype, now a claude.ai Artifact (https://claude.ai/artifact/SVu8wEYoZsz3RLP9AxPUkr, page `Ted Design`), as the shared rules
ask (1.3). Once the UI is implemented the code is the source of truth and this file its readable
summary: if they disagree, the code wins; fix this file.

The shared part (tokens, `Palette`, theme JSON, metrics, fonts and the standard components) lives
in [telaio](https://github.com/tanisperez/telaio). ted uses telaio's default tokens unchanged and
adds only the syntax colors and the metrics of its own layout.

## Rules

- Colors only through `cx.palette()`, never from `cx.theme()` and never as a literal.
- Sizes only from telaio's `metrics` or from ted's own `theme/metrics.rs`, never as a literal.
- Both themes ("ted Light", "ted Dark") are built from telaio's `Tokens::DEFAULT_LIGHT` and
  `DEFAULT_DARK`. Do not copy the hex values into ted; add a token in telaio, not here.
- Panels are flat (border only). Inputs and cards use `raised` plus a border. Menus, popovers and
  modals use `overlay` plus the shadow token. The explorer never has a shadow.
- The app icon is the indigo square with braces and a cursor of the 0.5.0 design
  (`packaging/icons/ted.svg` from the design's `ted icono app` page, copied without its metadata to `crates/ted-app/assets/ted.svg`). It is painted as an image
  (`views/logo.rs`), not a gpui `svg`, which would draw it in one color.
- Icons are Lucide, through `gpui_kit::assets::IconName`. The app must keep
  `.with_assets(gpui_kit::assets::AllAssets)` or icons render empty.
- Hover is the translucent `hover` token and pressed is `hover` at 2.2x alpha (telaio derives it),
  so both read on `bg`, `surface`, `raised` and `overlay`.
- The editor text is painted by ted's own element (see `docs/architecture.md`), but it reads the
  same palette and metrics as any other view. No colors or sizes of its own outside this file.
- Nothing in a render path costs in proportion to the document size (`docs/performance.md`).

## Palette

### Tokens ted uses from telaio, unchanged

Every color token of the prototype has exactly the value of telaio's `Tokens::DEFAULT_LIGHT` and
`DEFAULT_DARK` (compared one by one against `telaio-ui/src/palette.rs`). ted overrides none.

| CSS variable | telaio token | Light | Dark | Use in ted |
| --- | --- | --- | --- | --- |
| `--bg` | `bg` | `#fcfcfd` | `#15161a` | Editor, active tab, line number gutter |
| `--surface` | `surface` | `#f4f5f7` | `#1b1c21` | Title bar, tab bar, explorer, status bar |
| `--raised` | `raised` | `#ffffff` | `#23252c` | Inputs, search trigger, code blocks in the preview |
| `--overlay` | `overlay` | `#ffffff` | `#262830` | Menus, settings modal, markdown toolbar |
| `--border` | `border` | `#e3e5ea` | `#2c2e36` | Separators, panel borders |
| `--border-strong` | `border_strong` | `#cdd0d8` | `#3b3e48` | Control borders, switch off track |
| `--fg` | `fg` | `#1b1c22` | `#e9eaee` | Text |
| `--fg-muted` | `fg_muted` | `#5c606e` | `#a0a3ae` | Inactive tabs, current line number |
| `--fg-subtle` | `fg_subtle` | `#8b8e9a` | `#6f7280` | Icons, line numbers, status bar |
| `--accent` | `accent` | `#4f57d8` | `#5b63e6` | Active tab bar line, switches, primary button |
| `--accent-fg` | `accent_fg` | `#ffffff` | `#ffffff` | Text on `accent` |
| `--accent-text` | `accent_text` | `#3f47c4` | `#a3a9ff` | Links, selected row text, branch |
| `--accent-subtle` | `accent_subtle` | `#e8e9fd` | `#272b4d` | Selected rows and categories |
| `--hover` | `hover` | `#1b1c2213` | `#ffffff0d` | Hover background |
| `--pressed` | `pressed` (derived) | `#1b1c222a` | `#ffffff1c` | Pressed background |
| `--success` | `success` | `#1d8657` | `#4fc88f` | Added or untracked files |
| `--warning` | `warning` | `#9a6500` | `#e8b75a` | Modified files, numbers and types in code |
| `--danger` | `danger` | `#cf3535` | `#f27171` | Deleted files, close button hover, tags |
| `--info` | `info` | `#1c6fb0` | `#62b3f0` | Renamed files, functions in code |
| `--scrim` | `scrim` | `#0a0b1073` | `#0a0b1073` | Backdrop behind the settings modal |
| `--shadow` | `shadow` | see below | see below | Menus and modals |

`pressed` is not a literal in telaio: it is `hover` with its alpha times 2.2 (`0x13 * 2.2 = 0x2a`
in light, `0x0d * 2.2 = 0x1c` in dark), which is what the prototype shows.

The `success_subtle`, `warning_subtle`, `danger_subtle` and `info_subtle` tokens of telaio are not
in the prototype. ted uses telaio's values if a badge ever needs them.

Shadow, two layers with a horizontal offset of 0 (the prototype's `--shadow` equals telaio's):

| Layer | Light | Dark |
| --- | --- | --- |
| 1 | y 12, blur 32, spread 0, `rgba(20,22,40,.14)` | y 12, blur 32, spread 0, `rgba(0,0,0,.45)` |
| 2 | y 0, blur 0, spread 1, `rgba(20,22,40,.06)` | y 0, blur 0, spread 1, `rgba(255,255,255,.04)` |

### What ted adds: the syntax colors

telaio ships no syntax colors, so ted passes a `SyntaxTheme` per mode through
`ThemeFamily::syntax`. Three new tokens exist in the prototype (`--s-keyword`, `--s-string`,
`--s-constant`); the rest of the highlighting reuses palette tokens. The three have exactly the
values of Postino's syntax theme, so ted and Postino look alike.

| Token | Light | Dark | Role |
| --- | --- | --- | --- |
| `--s-keyword` | `#7a4fd6` | `#b597f7` | Keywords, `=>`, markdown headings and emphasis |
| `--s-string` | `#1d7a4f` | `#86d7a5` | Strings, inline code, fenced code in markdown |
| `--s-constant` | `#b03a78` | `#f3a2c6` | `true`, `null`, `None`, `Some`, XML entities, bold |

Colors per token class (`COLORS` in `ted-lang.js`):

| Class | Color | Light | Dark | Examples |
| --- | --- | --- | --- | --- |
| `comment` | `fg_muted` | `#5c606e` | `#a0a3ae` | `// ...`, `/* */`, `<!-- -->`, log dates, `#` in TOML, quotes in markdown |
| `keyword` | `--s-keyword` | `#7a4fd6` | `#b597f7` | `fn`, `let`, `const`, `=>`, TOML tables, `<!DOCTYPE` |
| `function` | `info` | `#1c6fb0` | `#62b3f0` | `name(`, Rust macros `name!`, log `INFO` |
| `property` | `accent_text` | `#3f47c4` | `#a3a9ff` | JSON keys, TOML keys, log `[context]`, markdown links |
| `attribute` | `accent_text` | `#3f47c4` | `#a3a9ff` | `#[derive(..)]`, XML attributes |
| `string` | `--s-string` | `#1d7a4f` | `#86d7a5` | `"text"`, `'text'`, template literals |
| `number` | `warning` | `#9a6500` | `#e8b75a` | `200`, `1.5e3`, `10ms`, log `WARN`, list markers |
| `type` | `warning` | `#9a6500` | `#e8b75a` | Capitalized identifiers outside logs |
| `constant` | `--s-constant` | `#b03a78` | `#f3a2c6` | `true`, `false`, `null`, `None`, `Ok`, `Err` |
| `tag` | `danger` | `#cf3535` | `#f27171` | XML and HTML tags, log `ERROR` and `FATAL` |

Anything not listed (identifiers, operators, punctuation) is `fg`. In tree-sitter terms: `comment`,
`keyword`, `function`, `property`, `attribute`, `string`, `number`, `type`, `constant`/`boolean`,
`tag`. A dotted capture with no entry of its own takes its first part's color.

Notes:

- The prototype draws comments upright. Geist Mono has no italic face, so ted does the same and
  does not set `.italic()`.
- Markdown headings are `keyword` at weight 600; other tokens are weight 400. ted paints headings
  in `keyword` at the normal weight for now, and inline markdown (code spans, emphasis, links) is
  plain: the bundled grammar covers only the blocks.
- The log highlighter is not tree-sitter: dates are `comment`, `ERROR`/`FATAL` `tag`, `WARN`
  `number`, `INFO` `function`, `DEBUG`/`TRACE` `comment`, `[context]` `property`. ted does not
  color `[context]` yet.
- The status bar shows the language at its right: `Rust`, `JavaScript`, `JSON`, `TOML`,
  `Markdown`, `XML`, `HTML`, `Makefile`, `Log` or "Plain text".
- A click on it opens the language menu (page `ted lenguajes` of the design,
  `views/language_menu.rs`): a 288 px popover 8 px above the button, aligned to its right edge
  (`overlay`, `border`, radius 10, the shadow token), while the button keeps the `hover`
  background. A 32 px search field (`raised`, radius 7, `accent` border while focused), a 232 px
  list of 28 px rows in the UI font (a 14 px check in `accent_text` on the current language, the
  name with the matched part in `accent_text` weight 600, the extensions at the right in 11.5 px
  `fg_muted`, the highlighted row in `accent_subtle`), and a 30 px footer with key chips (↑ ↓
  move, ↵ choose, Esc close). Names that start with the query come first, then names that contain
  it, then the languages whose extensions contain it.
- Makefiles (`Makefile`, `makefile`, `GNUmakefile`, `*.mk`, `*.mak`) are not in the prototype.
  ted colors directives (`ifdef`, `include`, `define`) as `keyword`, rule targets and make
  functions (`wildcard`, `shell`) as `function`, variables as `property`, automatic variables
  (`$@`) and special targets (`.PHONY`) as `constant`, and leaves the recipes plain.

### Syntax themes

The setting `syntax_theme` picks the colors above (`ted`, the default) or those of Visual Studio
Code (`vscode`: Dark+ in dark mode, Light+ in light mode). Only the code changes: the window keeps
ted's tokens, its background included. A theme has a light and a dark table in
`theme/syntax.rs` and an entry in `SyntaxThemeChoice`.

| Class | Dark+ | Light+ | Examples |
| --- | --- | --- | --- |
| `comment` | `#6a9955` | `#008000` | |
| `keyword`, `boolean`, `self` | `#569cd6` | `#0000ff` | `fn`, `let`, `true`, `this` |
| control keyword | `#c586c0` | `#af00db` | `if`, `for`, `return`, `import` |
| `function` | `#dcdcaa` | `#795e26` | |
| `property`, variable | `#9cdcfe` | `#001080` | identifiers, JSON keys |
| `attribute` | `#9cdcfe` | `#e50000` | |
| `string` | `#ce9178` | `#a31515` | |
| `number` | `#b5cea8` | `#098658` | |
| `type` | `#4ec9b0` | `#267f99` | |
| `constant` | `#4fc1ff` | `#0070c1` | `None`, `null` |
| `tag` | `#569cd6` | `#800000` | HTML and XML tags |

Control keywords and variables are classes of their own only for these colors: ted's theme paints
them as `keyword` and `fg`. An identifier never paints over a class that encloses it. Log classes
take `danger`, `warning`, `info` and `fg_muted` in every theme, since they mean a severity.

### Semantic mappings

- Git status letters (explorer and Git panel): `A` and `U` `success`, `D` `danger`, `R` `info`,
  anything else (`M`) `warning`. The file name takes the same color in the explorer.
- Entries Git ignores (explorer): name and icon in IntelliJ's orange (`#d29a5c` dark, `#9a5510` light, `theme::ignored_color`), with no Git letter. Everything inside an ignored folder takes it too.
- Explorer rows: telaio's compact `TreeRow`, 22 px high, 14 px per level, with a 13 px bold chevron in `fg_muted`.
- Selected explorer row: `accent_subtle` background, `accent_text` text. Selected tab: `bg`
  background, `fg` text and a 2 px `accent` line on its top edge. Inactive tab: `fg_muted`.
- Current editor line: `hover` background, its number in `fg_muted` (others `fg_subtle`).
- Occurrences of the selected word (#132): a fill of the occurrences color (35 % alpha dark, 24 %
  light) with a 1 px border in the color, over the selection's `accent_subtle`; the selection gets
  the border only. Bands across the minimap and 3 px scrollbar marks in the color. Presets
  (light / dark): indigo `#4f46e5` / `#818cf8` (default), amber `#b45309` / `#f59e0b`, teal
  `#0f766e` / `#2dd4bf`, pink `#be185d` / `#f472b6`, or the user's `#rrggbb` in both modes.
- Dirty tab: an 8 px circle in `fg_subtle` in place of the close cross.

## Typography

- UI font **Geist**, 13 px (user setting 11 to 16). Editor font **Geist Mono**, 12.5 px (user
  setting 10 to 18, 0.5 steps). Both are bundled by telaio (OFL) as `UI_FAMILY` and `MONO_FAMILY`.
- The prototype loads Regular 400, Medium 500, SemiBold 600 (also 700) of Geist and Regular 400,
  Medium 500 (also 600) of Geist Mono.

| Use | Font | Size / weight |
| --- | --- | --- |
| Body, tabs, tree rows, menu rows | Geist | 13 / 400 |
| Window title "ted", dialog category title | Geist | 13 / 600, 15 / 600 |
| Settings section titles, active category | Geist | 13 / 500 |
| Secondary text, hints, menu paths | Geist | 12 / 400 |
| Tab detail ("Vista previa" label) | Geist | 12 / 400 |
| Status bar, tree row detail | Geist | 11.5 / 400 |
| Section labels (`EXPLORER`, `COMMIT`, `RECENT FOLDERS`) | Geist | 11 / 600, uppercase, 0.06em tracking, `fg_subtle` |
| Git change count in its status bar toggle | Geist Mono | 11 / 500 |
| Editor text and line numbers | Geist Mono | 12.5 / 400 (setting) |
| Git letters in tree rows | Geist Mono | 11.5 / 500 |
| Shortcut hints, counts | Geist Mono | 11 / 400 |
| Path in the settings footer | Geist Mono | 11.5 / 400 |
| Markdown preview body | Geist | 14 / 400, line height 1.65 |
| Markdown preview h1, h2, h3 | Geist | 26, 19, 15 / 600, line height 1.3 |
| Markdown preview code | Geist Mono | 12.5 / 400, line height 1.6 |

The UI line height is 1.25 (the prototype's root).

## Metrics

Shared sizes come from telaio's `metrics.rs`. ted's own layout sizes go in ted's
`theme/metrics.rs` (planned) with the values below, all taken from the prototype CSS.

### Heights (px)

| Element | Value | Source |
| --- | --- | --- |
| Title bar | 40 | ted |
| Document tab bar | 36 | telaio `DOCUMENT_TABS_HEIGHT` |
| Status bar | 30 | ted |
| Tree row | 26 | telaio `TREE_ROW_HEIGHT` |
| Explorer header | 36 | ted (padding 10 10 6 14) |
| Menu row (recents) | 30 | ted |
| Settings category row | 28 | ted |
| Settings header, footer | 52 | telaio `MODAL_HEADER_HEIGHT` |
| Control (input, button, select) | 30 | telaio `CONTROL_HEIGHT` |
| Search trigger | 26 | ted |
| Workspace switcher button | 26 | ted |
| Status bar panel toggle | 24 (min width 28) | ted |
| Title bar settings gear | 26 x 26 | ted (as Postino) |
| Theme card preview | 92 | telaio `THEME_PREVIEW_HEIGHT` |
| Commit message box | 76 | ted (later milestone) |
| Switch | 20 (track 34) | ted |

### Widths (px)

| Element | Value |
| --- | --- |
| Explorer / Git panel | 320 default, resizable 320 to 520, 4 px drag handle on its right edge |
| Search trigger | 360 |
| Window control (minimize, maximize, close) | 40 |
| Switcher popover | 400 |
| Settings modal | 800 x 720 (shrinks to the window with 16 px margin) |
| Settings category column | 188 |
| Select in settings | 220 |
| Switch | 34 x 20, thumb 16, 2 px inset |
| Markdown preview column | max 720, padding 36 40 80 |

### Editor

| Metric | Value |
| --- | --- |
| Font size | 12.5 px (10 to 18, step 0.5) |
| Line height | `round(font size * 1.6)`, 20 px at 12.5 |
| Padding above the first line | 2 |
| Scroll past the end | 40% of the viewport height below the last line |
| Gutter width | `digits * ceil(font size * 0.62) + 28`; 7.5 -> 8 px per digit at 12.5 |
| Gutter | right aligned, 16 px right padding, `bg` background, sticky on horizontal scroll |
| Text left padding | 4 after the gutter |
| Text right padding | 24 |
| Wrap | off by default (`white-space: pre`), a setting turns it on |
| Scrollbar | 10 px, thumb `border_strong`, radius 5, transparent track; the editor adds a horizontal one over the bottom of the text while lines are wider than it |

The gutter formula is the prototype's; in ted it is computed from the digit count of the line
count and the measured advance of Geist Mono, not from the 0.62 constant.

### Other

- Tab: padding 0 8 0 12, gap 6, icon 14, close button 14 with a 13 px cross, left of it 4 extra.
  Right border `border` between tabs. "New file" button 24 at the end of the strip.
- Tree row: padding left `8 + 16 * depth`, right 6, gap 4, chevron column 13, icon 14, radius 6,
  1 px gap between rows, list padding 0 6 8.
- Title bar: 12 px left padding, app icon 18 (`assets/ted.svg`), "ted" 600, 1x16
  separator. Settings gear at the right, before the window controls: 26 x 26, 4 px right margin,
  radius 6, icon 16 `fg_muted`, `hover` and `pressed` backgrounds.
- Status bar: padding 0 12 0 4, gap 16, 11.5 px, `fg_subtle`. Panel toggles first (gap 2 between
  them, -4 margin after the group): 24 high, min 28 wide, padding 0 7, gap 5, radius 6, icon 15;
  `fg_muted` when off, `accent_subtle` background and `accent_text` when their panel shows,
  `hover` tint and `fg` on hover. A 1 x 14 `border` separator follows. Branch button 22 high,
  radius 6, in `accent_text`.
- Icon buttons: 22 in panel headers, 24 in the tab strip, 26 x 24 in the markdown toolbar, 20 for
  the shortcuts button in the status bar.
- Radii: 4 chips and checkboxes, 5 logo and toolbar items, 6 rows and icon buttons, 7 search
  trigger and categories, 8 inputs, buttons, code blocks, 10 menus and theme cards, 14 modal.

## Layout, top to bottom

```
+--------------------------------------------------------------+
| title bar 40: logo, switcher, search, settings, window ctrls |
+-------------+------------------------------------------------+
| explorer    | tab bar 36                                     |
| or Git      +------------------------------------------------+
| panel 260   | gutter | text                                  |
|             |        |                                       |
+-------------+------------------------------------------------+
| status bar 30: Files, Git | branch ...                Ln, Col  |
+--------------------------------------------------------------+
```

1. **Title bar** (`surface`, bottom border): logo, "ted", separator, workspace switcher (folder
   icon, folder name, chevron; opens the recents menu), a centered 360 px search trigger
   ("Search files and actions", `Ctrl+K` hint; folder and file mode, not the empty state), the settings gear (`Ctrl+,`)
   and the three window controls at the right (close turns `danger` on hover). The window uses client decorations on Linux.
2. **Side panel** (`surface`, right border): Explorer or Git, one at a time, resizable.
3. **Tab bar** (folder mode only).
4. **Editor** (and, for markdown, the preview beside it or instead of it).
5. **Status bar** (`surface`, top border): left, the Files and Git panel toggles (folder mode;
   Git shows its change count), a separator and the branch with the ahead count; right, word count (markdown), `Ln n, Col n`, the Wrap toggle (wrap-text icon 14 and "Wrap", 22 high, radius 6, `accent_subtle` background and `accent_text` while lines wrap, Alt+Z), indentation, `UTF-8`, line ending,
   language, shortcuts button.

## Screens

### Empty state, with recents

No argument on the command line, or nothing opened yet (`views/welcome.rs`). No tabs, no editor,
no explorer. A column up to 760 px wide (`WELCOME_WIDTH`), centered horizontally, 56 px from the
top with 32 px at the sides, that scrolls when the recents do not fit. Its sections are 32 px
apart:

1. **Header**: the app icon at 44 px, 14 px gap, "ted" 20/600 and the tagline in `fg_muted`.
2. **Actions**: three buttons in a wrapping row, 8 px apart: Open folder, Open file and New file.
   Each is 34 px high, 12 px side padding, radius 8, `raised` with a `border` (`border_strong`
   and `overlay` on hover), the icon (folder-open, file-input, file-plus) in `accent_text`, the
   label 500, and the shortcut in Geist Mono 11 `fg_subtle`.
3. **Recent folders** and **Recent files** (10 each at most, hidden when empty), side by side in
   two columns at least 280 px wide (`WELCOME_COLUMN_MIN_WIDTH`), 32 px apart; they stack, 28 px
   apart, when the window is too narrow. The columns reach 8 px past the column's sides, so the
   rows' text lines up with the buttons. Rows have the icon (folder or file-text, 14,
   `fg_subtle`), the name (truncated at 180 px) and, in 12 px `fg_subtle` and truncated, the
   folder's path or the file's parent folder, with the home folder as `~`.

Sections start with a `SectionLabel` (11/600 uppercase `fg_subtle`). Rows are 30 px high, 8 px
side padding, gap 10, radius 6, `hover` background on hover, pointer cursor; a click opens. The
recents live in `<config dir>/ted/recents.toml`. A recent that no longer exists shows the error
state and leaves the list.

**Error state**: telaio's `EmptyState` with the triangle-alert icon, "This file or folder does not
exist" (or "cannot be opened"), the path as its description, and the Open file and Open folder
secondary buttons.

### Title bar switcher

telaio's `WorkspaceSwitcher` (telaio-ui), fed by `views/title_bar.rs`.

Right of the logo and the separator: a ghost button 26 px high (radius 6, `fg_muted`) with an
icon and the name of what is open: folder icon and the folder name, file-text icon and the file
name, or folder-clock and "Open recent" with nothing open. Its popover (400 px, padding 6, scrolled
when taller than the viewport less 104 px) starts with the location of what is open: a heading
(Folder or File, 11/600 `fg_subtle`) over the full path in Geist Mono 11.5 `fg_muted`, truncated,
then Copy path (`Ctrl+Alt+C`) and Show in file manager (`Ctrl+Alt+R`) and a separator. Then the
recent folders and the recent files, each group with its label and only when it has rows. A row is
44 px: an icon, the name over the shortened path (Geist Mono 11 `fg_subtle`) and a 28 px X that takes
it off the list, never off the disk. The open one has a check in `accent_text`, the `list_active`
background and "Open" in place of the X. Then a separator and the 30 px rows of Open file and Open
folder. The window title is `name · ted`, or `ted` alone.

### File mode

`ted some/file.txt`, a recent file or Open file with nothing open. The switcher shows the file;
no explorer, no tab bar: the editor fills the window. The status bar has no panel toggles.
`Ctrl+N` and Open file add documents next to it; several files (`ted a.txt b.txt`) open in tabs: the tab bar shows while more than
one is open, and the switcher names the file shown. With a folder (`ted . notes.md`), the files
open in the folder's tabs; only the first folder given is opened.

### Folder mode

`ted some/folder`, a recent folder or Open folder. The full layout above; the Git panel comes later.
Until a file is opened, and after the last tab closes, the content area shows "Pick a file in the
explorer" with the `Ctrl+O` hint.

- **Files toggle**: first in the status bar (files icon 15). A click, or `Alt+1` (`Ctrl+1` on
  macOS), shows or hides the explorer; it takes the active look while the explorer shows.
- **Tabs**: telaio's `DocumentTabs`, one tab per open file (file icon, name, the shortened path as
  tooltip). Opening a file from the explorer or a dialog focuses its tab when it is already open,
  otherwise adds one right after the active tab. Each tab keeps its own editor, so its scroll and
  cursor survive switching. The cross, a middle click or `Ctrl+W` closes a tab (asking first when
  it has unsaved changes) and the neighbour to its right, or else to its left, becomes active.
  `Ctrl+Tab` and `Ctrl+Shift+Tab` cycle through the tabs on every platform. Dragging reorders.
  The "New file" button of the design joins the strip with new untitled documents.
- **Explorer**: `surface`, right border, 320 px by default, resized by dragging its right edge (a
  4 px strip with the `col-resize` cursor) between 320 and 520 px (320 keeps the two commit
  buttons of the Git panel in one row). Header 36 px: the folder name (13 / 600, `fg_muted`), then
  Select opened file, Reload and Collapse all (telaio `IconButton`, 16 px icons in 26 px boxes).
  The list is telaio's `TreeRow` (26 px, 16 px per level) with a folder, open folder or file icon
  (18 px, in the color of its kind) as its leading element, inside 6 px of side padding. A folder still
  being listed shows "…" after its name. The selected row is telaio's selected row (`list_active`,
  `accent_text` label).
- **Keyboard** while the explorer has the focus: Up and Down move, Left collapses or goes to the
  parent, Right expands or goes to the first child, Enter opens or toggles.
- The file opened in the editor is revealed and selected. The status bar starts with the folder
  path (hard drive icon, `~` for the home folder); a click opens it in the file manager.

### Folding

A 12 px chevron centered in the gutter's 16 px right padding, `fg_muted`, `fg` over a `hover`
background under the pointer: down on the lines where a block starts, only while the pointer is over
the gutter; right on a folded block, always. The line numbers skip the hidden lines. A folded line
ends, 6 px after its text, in a marker with the row's height, radius 4 and 5 px of side padding:
`⋯` in the editor font, `fg_muted`, on `hover`, followed by the closing line when the block hides
one (`⋯ }`); `accent_subtle` under the pointer. A click on the chevron or the marker acts on the
mouse down. The minimap and the scrollbar leave the hidden lines out.

### Minimap

Not in the prototype; built in the style of VS Code and Zed (#16, `state/minimap.rs` and the
editor element).

- A 100 px column between the text and the scrollbar, on the editor's `bg`, shown when the editor
  is wider than 480 px and the `minimap` setting is on (Settings, Editor, Text).
- Every line is 2 px high and every character 1 px wide, from 6 px of left padding: runs of
  characters of the same class are 1.5 px high blocks in their syntax color (or the text color)
  at 60% alpha; spaces are left out; tabs follow the tab size; at most 120 columns.
- The slider covers the visible part of the document in `hover`, `pressed` while dragged. When
  the document is taller than the minimap, the minimap scrolls with the editor, so the slider
  travels through it from the top to the bottom.
- Dragging the slider scrolls; a click elsewhere centers that line; the wheel over it scrolls the
  editor. The pointer is an arrow over it.
- Only the lines the minimap shows are drawn, with one highlight query for all of them.

### Find in file

Not in the prototype; ted builds it from the design's floating toolbar (`views/find.rs`).

- `Ctrl+F` opens a bar at the top right of the editor (top 10, right 22, `overlay`, `border`,
  radius 8, the shadow token, padding 4, gap 4), with the selected text when it is on one line:
  a 240 px field, the counter in 12 px `fg_muted` (`3 of 120`, `No results`, `120…` while
  counting), the case toggle (24 px, `accent_subtle` and `accent_text` when on), previous and
  next (`ChevronUp`, `ChevronDown`) and close.
- Typing selects the first match after the cursor. Enter and `F3` go to the next match,
  Shift+Enter and `Shift+F3` to the previous one, wrapping around. Escape closes the bar and gives
  the focus back to the text.
- Matches are tinted with `warning` at 22% alpha; the selected match at 50%, over the selection.
- The whole text is counted in the background in 8 MB steps. Only the first 100 000 matches are
  kept; past them next and previous search the text near the cursor.

### Global search

The design shows only its trigger in the title bar; the palette follows Postino's command palette
(`views/search.rs`).

- `Ctrl+K` (`Cmd+K` on macOS), or a click on the title bar's search box, opens a
  560 px card a seventh of the window down (telaio's `framed_dialog`, `ModalPlacement::Top`): a
  36 px search row with the search icon and a borderless field, then the list, up to 440 px.
- Two groups, each with its heading. **Files**: every file of the folder (the
  `.gitignore` files and the exclude patterns apply, `.git` never shows), as the file icon, the
  name and the folder in 12 px `fg_subtle`. With an empty query the group is **Recent files**.
  Without a folder (file mode) the files searched are the recent ones.
  **Actions**: the app actions that do something right now, an icon (14, `fg_muted`), the label
  and the shortcut in Geist Mono 11 `fg_subtle`, read from the key bindings.
- Matched characters are `accent_text`. The group with the best match goes first, so `go line`
  lists Go to line before `command-line.html`. Up and Down move, Enter opens the file in a tab or
  runs the action, Escape closes.
- The folder is listed again in the background each time the search opens (the previous listing
  shows meanwhile), up to 200 000 files; a 12 px note under the list says when it is cut. Each
  query is ranked in the background and only the best 50 files are shown.

### Saving and unsaved changes

- `Ctrl+S` saves. A document with unsaved changes shows `●` before its name in the window title
  (`● main.rs · ted`); its tab shows the dot in place of the cross. Undoing back to the saved text makes
  it clean again.
- Questions use telaio's modal frame (`views/choice.rs`), never the platform's plain prompt: the
  title in the header, the explanation in `fg_muted`, the answers in the footer, the suggested one
  a `PrimaryButton` (also Enter), one that loses work a `DangerButton`, the rest
  `SecondaryButton`. Escape or the close button cancels.
- Closing a tab, closing the window, or opening another folder (or another file in file mode),
  with unsaved changes asks "Save the changes to name?": Don't save (danger), Cancel, Save
  (primary), once per document with changes. Cancel stops there and nothing closes.
- Opening a path that no longer exists while documents are open shows a warning notification and
  keeps them open.
- When the window gets the focus back, a file changed by another program reloads at once if it has
  no unsaved changes; otherwise it asks: Keep my changes, Reload (primary). Saving over a file
  changed on disk asks first: Cancel, Overwrite (primary).
- Saving trims trailing whitespace and ends the file with a line break (`trim_trailing_whitespace`
  and `insert_final_newline` in `settings.toml`, both on), as one undo step.

### Settings

Modal over the window (`Ctrl+,`): 800 x 720, `overlay`, radius 14, shadow, `scrim` behind it. Left
column of 188 px with six categories: Appearance, Editor, Files, Git, Languages, About. Right side:
52 px header with the category title and a close button, scrollable content (padding 20, gap 22,
sections separated by a 1 px `border` line, each section a 500 title then rows of label at the
left and control at the right with a 14 px gap), and a 52 px footer with "Changes apply at
once." and a Reset values button. The footer of the left column says where the file lives:
`~/.config/ted/settings.toml`.

| Category | Settings |
| --- | --- |
| Appearance | Language (Auto, English, Spanish), theme cards (System, Light, Dark), syntax colors (ted, VS Code), UI font and size |
| Editor | Editor font and size, line numbers, highlight current line, word wrap, tab size, insert spaces, markdown view on open and synchronized scroll |
| Files | Autosave on tab or window change, trim trailing whitespace, final newline, encoding and line ending of new files, explorer exclude patterns (default `.git, target, node_modules`; what `.gitignore` lists shows in `fg_muted`) |
| Git | Auto fetch, confirm before discarding |
| Languages | List of the eight supported languages and their extensions |
| About | Version and project information (not detailed in the prototype) |

Defaults of the prototype: UI size 13, editor size 12.5, tab 4, insert spaces on, wrap off, line
numbers on, current line on, autosave on, trim on, final newline on, Git fetch on, Git confirm on,
markdown sync on.

What 0.1.0 has (`views/settings.rs`, telaio's `settings_dialog` and `SettingsLayout`, as
Postino's):

- Opened with the title bar gear or `Ctrl+,`; closed with the cross, Escape, a click outside, or
  Enter. Every change applies at once and writes `settings.toml`; Reset values restores the
  defaults (except the log level and `highlight_max_size_mb`, which only the file sets).
- **Appearance**: Language as a segmented control (Automatic with the language it resolves to,
  English, Español), the three theme cards, the UI font size stepper (11 to 16).
- **Editor**: Text (editor font size stepper, 10 to 18 in 0.5 steps; line numbers; highlight
  current line; minimap), Indentation (tab size 2, 4 or 8; insert spaces, used where the file's own
  indentation is not detected). Without line numbers the gutter keeps only its 16 px padding.
- **Files**: Saving (trim trailing whitespace, final newline), Explorer (the exclude patterns, one
  comma separated field, applied on Enter or when the field is left).
- **About**: telaio's About header (version, platform, telaio, release notes and GitHub), drawn
  by ted with the app icon at 48 px in place of telaio's initial square. ted has
  no updater: the footer says new versions are published on GitHub.
- Font families, word wrap, autosave, encoding and line ending of new files, Git and Languages
  are not in 0.1.0; the families can still be set in `settings.toml`.
- `TED_OPEN=settings` or `settings-about` opens the modal at startup.

### Git panel

Header `COMMIT` with Refresh, Discard all, List/tree toggle, History and More
buttons (22 px). Groups (Changes, Unversioned) of 26 px rows with a 16 px checkbox, file icon,
name, directory detail in 11.5 px, count and status letter. At the bottom, a 10 px padded block
with a 76 px message box (`raised`, radius 8, `accent` border on focus), an Amend checkbox, the
staged count with `+n` in `success` and `-n` in `danger`, and the Commit (`accent`, git-commit icon)
and "Commit and push…" (arrow-up icon) buttons (30 px), which take two lines in a narrow panel. The
lists scroll with a scrollbar that is always shown, and the text of a diff scrolls sideways under its
line numbers and block buttons. Its toggle sits next to Files in the status bar, with the change count
in Geist Mono 11/500 beside the icon (`Alt+2`, `Ctrl+2` on macOS, as Postino).

### Markdown preview

`views/markdown.rs` and `views/markdown_preview.rs`, the blocks from
`telaio_syntax::parse_markdown`. A Markdown file gets a floating toolbar (top 10, right 22,
`overlay`, a `border` border, radius 8, padding 3, a soft shadow) with three 26x24 buttons, Editor
only (`Code`), Editor and preview (`Columns2`) and Preview only (`Eye`), the selected one in
`accent_subtle` with `accent_text`, a 1x16 separator and "Open the preview in a tab"
(`SquareArrowOutUpRight`). `Ctrl+Shift+V` cycles the views; a file opens with the `markdown_view`
setting (Split by default). In the split view the editor and the preview share the width, the
preview with a `border` line at its left, and the preview follows the editor's top line
(`markdown_sync_scroll`).

The preview is a column of at most 720 px, centered, padded 36 above, 40 at the sides and 80
below, on `bg`:

- H1 26 px semibold with a `border` line under it (10 below the text, 14 margin), H2 19 px (28
  above, 10 below), H3 and deeper 15 px (22 above, 8 below), line height 1.3.
- Paragraphs, lists and quotes 14 px, line height 1.65, 14 below. Lists indent 22 px with `•` or
  the number in `fg_muted`; a task shows a 14 px `Square` or `SquareCheck` (`accent_text`).
  Quotes have a 3 px `border_strong` bar, 14 px padding and `fg_muted` text.
- Inline code in the mono font on `raised`; links in `accent_text`, web links open in the
  browser; strikethrough; images show their alternative text in `fg_muted`; raw HTML shows
  nothing. Geist has no italic, so emphasis shows only where the font synthesizes it.
- Code blocks: `raised`, a `border` border, radius 8, padding 12/14, mono 12.5, line height 1.6,
  no wrapping (they scroll sideways), highlighted with the editor's syntax colors by the fence
  language.
- Tables: a `border` border, radius 8, header on `surface` in 12.5 `fg_muted` medium, cells 13 px
  with 7/12 padding and a `border` line between rows, columns of equal width.
- Rules: a 1 px `border` line with 24 above and below.

A preview tab shows the `Eye` icon and the "Preview" detail, follows the edits and closes with
its file. The status bar shows the words of a Markdown file before the cursor position, and hides
the position while only the preview shows.

## Usage rules

- Anything that is a color is a palette token or a syntax token of the tables above.
- Line numbers and the gutter never scroll horizontally with the text; the text does.
- The current line highlight and the selection are painted under the text by the editor element,
  with `hover` and `accent_subtle`.
- A tab always shows its close cross; a modified document shows the dot in its place.
- Pointer cursor on clickable rows, text cursor on the editor, `col-resize` on the panel handle.
- Text in the editor and the preview is selectable; everything else in the window is not.
- Never animate while idle (see `docs/performance.md`). The prototype has no animation beyond
  hover, and ted keeps it that way.

## Prototype versus the decisions of `AGENTS.md`

Differences to settle, with the choice to follow in the meantime:

- The prototype strings are Spanish; ted's source language is English. Strings in this file are
  the English equivalents.
- The prototype pins telaio `v0.9.0` and `ropey = "1.6"`; ted pins telaio `v0.10.0` and uses the
  `ropey` of `gpui-component` (2.0.0-beta.1).
- The prototype's selected tree row and category use a solid `accent_subtle`; telaio's `TreeRow`
  uses `list_active` (`accent_subtle` at 20% alpha). Use telaio's component and its look.
