# External plugins

How `ted-plugins` packages, installs and runs a plugin. The API is **experimental** in ted 2.0: it
may change in any release.

## Write a plugin

It takes ted, Rust and its WebAssembly target (`rustup target add wasm32-unknown-unknown`):

1. `ted --new-plugin orders` makes a plugin that works, in the folder `orders`. The name of the folder
   is its id. It has a panel with the headings of the README of the open folder.
2. `ted --dev-plugin orders ~/shop` opens ted on a folder to try it on, with the plugin of `orders`.
3. `ted --build-plugin orders` builds it, and the ted that is open loads it again in a second, now and
   after each change of the code, `plugin.toml` or `assets`.
4. If it fails, its panel says the message of the panic and its line. So does the log of ted, with what
   is wrong in the manifest. A plugin that is installed never gives that message, which could have a
   text of the user.
5. `orders/target/orders-0.1.0.tedplugin` is the package, the same for every platform. It is installed
   from Settings, Plugins, **Install from file…**, or published in [the catalog](#the-catalog).

`cargo test` runs the tests of the plugin without ted: `Ted::new` and `File::new` make what ted would
give it.

A plugin opened with `--dev-plugin` is not installed and does not ask for its permissions, but it has
the ones of its manifest and no others. If it is installed too, that version stays as it was.

`plugins/template` is what `--new-plugin` copies. The plugin depends on `ted-plugin-api` at the tag of
the ted that made it, so a newer API means changing that tag.

Another language than Rust works too, with a module as the one of [Module](#module): it goes in
`plugin.wasm`, next to `plugin.toml`, and the same options pack it and load it.

## Plugins of this repository

The official plugins live in `plugins/external`, a Cargo workspace apart from ted's, with their own
versions. `plugins/api` is `ted-plugin-api`, the Rust crate they are written with: a plugin
implements its `Plugin` trait, and the crate reads the messages and writes the answers described
below. `npm` and `makefile` are examples of a panel with buttons in the gutter, `maven` of one with a
bar, checks and a tree, and `jsp` of a language.

`make plugins` leaves each package in `plugins/external/target/packages`, and `make plugins-check`
also tests them, on their own and loaded by ted. They need Rust's `wasm32-unknown-unknown` target:
`rustup target add wasm32-unknown-unknown`, or the `rust-wasm` package in Arch Linux.

A plugin has the same id in the name of its folder, `plugin.toml` and `Cargo.toml`, and the same
version in both files. The files of its `assets` folder, if it has one, go in the package too.

## Package

A `.tedplugin` file is a zip, the same one for every platform. Its files are at the root, with no
folder around them:

| File | |
| --- | --- |
| `plugin.toml` | The manifest. Required |
| `plugin.wasm` | The WebAssembly module. Required |
| Anything else | Icons, grammars, queries, translations |

ted rejects the whole package if any path leaves its folder or is not valid on Linux, Windows and
macOS, if it has links or the same file twice (ignoring case), or if it goes over 32 MB, 128 MB
unpacked or 1000 entries.

## Manifest

```toml
id = "npm"                # Also the name of its folder: a-z, 0-9 and dashes
name = "npm"
version = "1.0.0"
api = 1                   # The version of the plugin API
ted = "2.0"               # The first ted it works with. Optional
description = "Run the scripts of every package.json."
author = "The ted project"
homepage = "https://ted.tanis.codes/plugins/npm"   # Optional

[permissions]
run = ["npm"]             # The programs it may run, by name
run_in_folder = ["mvnw"]  # The ones that come with the open folder. See "Programs"
read = ["package.json"]   # The files of the open folder it is given, by name
http = ["https://example.com"]   # The servers it may ask
editor = "read"           # Or "write". The open file, when one of its commands is used
```

The texts for the user can be in other languages of ted too, by the text. What is not there stays as
it is. The names are the same in every language:

```toml
[translations.es]
"Run the scripts of every package.json." = "Ejecuta los scripts de cada package.json."
```

A key ted does not know is an error: it could be a permission the user would not be told about.
`api` and `ted` are checked first, so a plugin for a later ted says which one it needs.

A plugin never runs a program, reads a file nor opens a connection by itself. It says which program a
row of its panel runs, and ted runs it. ted gives it the files, makes its requests and writes in the
open file.

A server is `http://` or `https://`, its name and its port if it is not the usual one, with nothing
after it. There are no wildcards. A plugin that reads files and has servers can send them what it
reads, so both are shown together before installing.

## Languages

A plugin can add languages, each one in a `[[languages]]` table:

```toml
[[languages]]
id = "velocity"             # What the messages call it
name = "Velocity"           # In the status bar. Its key in settings.toml is `velocity`
extensions = ["vm", "vtl"]
file_names = []             # Whole names, as `Dockerfile`. Optional
comment = "##"              # Or two for a block: ["<!--", "-->"]. Optional
grammar = "html"            # The language of ted whose grammar colors it. Optional
icon = "web"                # `code` (the default), `data`, `script`, `text` or `web`
analyze = true              # The plugin reads its files. Off by default
complete = true             # It says how to go on writing. Off by default
triggers = ["#", "$"]       # What it is asked after, besides the words. Optional
hover = true                # It says what is under the pointer. Off by default
```

At least one extension or file name is needed. `grammar` is the name of the language in lowercase,
with `_` for spaces, the same key as in the `[languages]` tables of `settings.toml`. A file that ted
itself recognizes stays with ted's language, and the name of a language of ted cannot be used.

Without `analyze`, `complete` and `hover` no code of the plugin runs. With `analyze`, the plugin gets the whole text when a
file is opened and after each edit, in the background. Its answer is used until the next one:
painting and Ctrl+click never wait for a plugin, and what it said moves with the edits meanwhile. The
plugin starts with the first file of its languages.

The message is one line of JSON and then the text, as it is:

```
{"type":"analyze","language":"velocity","locale":"en"}
#parse("head.vm") ...
```

`locale` is the language of ted, for the texts the user reads. The answer is one line of JSON with the
links and the problems, and then the colors in binary:

```
{"links":[[8,15,"file","head.vm"]],"problems":[[17,20,"error","This directive has no end."]]}
<start><end><class><start><end><class>...
```

Every position is in bytes from the start of the text (without the line of JSON), and the end is not
included. Links and colors go in order and without overlaps. The ones that are not, or that cut a
character in two, are left out.

A link is `[start, end, kind, target]`. ted finds the place, with the index of the open folder:

| Kind | Target |
| --- | --- |
| `file` | A path from the folder of the file. With `/` at the start, from the nearest folder above that has it |
| `type` | The name of a class or another type |
| `name` | The name of anything declared in the folder |

A problem is `[start, end, kind, text]`, in any order. `error` is underlined in red and `warning` in
amber, and the text, of one line, shows when the pointer is over it. An empty one takes the character
after it. Of two in the same place only the first one is kept, and no more than 10 000 in all.

A color is three unsigned 32 bit numbers, little endian: start, end and class. Colors go over the
ones of the grammar. The classes:

| | | | | |
| --- | --- | --- | --- | --- |
| 0 plain text | 1 comment | 2 keyword | 3 control | 4 function |
| 5 property | 6 attribute | 7 string | 8 number | 9 type |
| 10 boolean | 11 constant | 12 tag | 13 variable | 14 `this`, `self` |

A plugin that is stopped, or that answers something else, leaves the file with the colors of the
grammar.

### Grammars

A language ted has no grammar for can bring a tree-sitter one. It goes inside the module of the
plugin, as any other code of it, so ted loads nothing else and the grammar has the same limits as the
plugin. The feature `tree-sitter` of `ted-plugin-api` has what it needs:

```toml
[dependencies]
ted-plugin-api = { version = "0.1", features = ["tree-sitter"] }
tree-sitter-go = "0.25"
```

```rust
#[derive(Default)]
struct Go(Option<Grammar>);

impl Plugin for Go {
    fn analyze(&mut self, document: &Document, _ted: &Ted) -> Analysis {
        let grammar = self.0.get_or_insert_with(|| {
            Grammar::new(tree_sitter_go::LANGUAGE, tree_sitter_go::HIGHLIGHTS_QUERY)
                .expect("the grammar and its query go together")
        });
        grammar.highlight(document.text)
    }
}
```

`highlight` only parses what has changed since the last text, and `parse` gives the tree, to find links
and problems in it. In the query, the pattern that says more about a node wins, and then the later one.

A grammar is written in C, so building the plugin needs `clang`. The crates of some grammars do not
find the C headers for WebAssembly. They are in the crate `tree-sitter-language`:

```
CFLAGS_wasm32_unknown_unknown="-I<tree-sitter-language>/wasm/include" cargo build ...
```

The plugin of the example takes 1.7 MB. On an Intel i5-1235U, a file of 200 KB takes 90 ms when it
opens and 30 ms after each edit, in the background.

### Completion

With `complete`, ted asks how to go on when the user starts a word, writes one of `triggers` or
presses Ctrl+Space. `offset` is the cursor:

```
{"type":"complete","language":"velocity","locale":"en","offset":17}
#parse("head.vm") ...
```

```json
{"start":16,"items":[{"label":"#foreach","detail":"directive","documentation":"Goes over a list.","insert":"#foreach( $item in $list )\n#end"}]}
```

`start` is where what they replace starts, in the line of the cursor. Without it, the word before the
cursor: letters, digits and `_`. Only `label` is needed. `detail` is a few words at the right,
`documentation` shows under the menu while its row is selected, and `insert` is what is written, if it
is not the label.

The answer has everything that can go there, up to 5000 rows and in its order, not only what starts
as the word. ted shows the rows that go with it, in any case, and does not ask again until the next
word.

### Hover

With `hover`, ted asks what there is under the pointer when it rests on a word:

```
{"type":"hover","language":"velocity","locale":"en","offset":3}
#parse("head.vm") ...
```

```json
{"hover":{"title":"#parse(file)","text":"Writes another template here."}}
```

`title` is in the font of the code, and any of the two can be missing. `null` shows nothing.

Typing never waits for the plugin. What it answers once the text, the cursor or the pointer are
somewhere else is dropped.

## Panels

A plugin can add side panels, each one in a `[[panels]]` table:

```toml
[[panels]]
id = "scripts"              # What the messages call it
title = "npm"
icon = "package"            # One of the icons below
keys = { default = "Alt+3", mac = "Ctrl+3" }   # Optional
gutter = true               # Optional
```

Each panel has a button in the status bar and a command in Settings, Keyboard, in a group with the
name of the plugin. The keys are a suggestion, written as in `settings.toml`: if another action has
them, the command starts with none. The user can change them, and `settings.toml` keeps the change
while the plugin is not there.

With `gutter`, the rows of the panel that run something have a button in the editor too, on the line
they say with `place` (see "Rows"). It needs `permissions.read`. For example, with the npm plugin:

1. The user opens `web/package.json`, with the panel hidden. A file with a name of `permissions.read`
   is open, so ted sends `folder`, with the id of the panel in `panels`.
2. The row `dev` runs `npm run dev`, and its `place` is line 4 of `web/package.json`. That line has a
   play button in the gutter, which does as the row. While `dev` runs, it is a stop button.
3. The user writes a line above. The button goes down with its line.
4. The user saves. The plugin gets the new text, and ted puts the buttons of its answer.

The icons: `book`, `bug`, `calendar`, `check`, `chevrons-down-up`, `clock`, `cloud`, `cloud-off`,
`code`, `cog`, `copy`, `database`, `download`, `edit`, `external`, `file`, `flask-conical-off`,
`folder`, `folder-cog`, `globe`, `info`, `key`, `library`, `list`, `lock`, `mail`, `maven`, `minus`,
`package`, `play`, `plug`, `plus`, `refresh`, `search`, `send`, `server`, `settings`,
`square-terminal`, `star`, `stop`, `tag`, `terminal`, `trash`, `upload`, `user` and `warning`. In the
rows, `warning` has the color of the warnings and `maven` the accent.

## Commands

A command is something a plugin does when the user asks for it, each one in a `[[commands]]` table:

```toml
[[commands]]
id = "insert"               # What the messages call it. No panel has the same one
title = "Insert the number of an order"
icon = "server"             # Optional
keys = { default = "Ctrl+Alt+O", mac = "Cmd+Alt+O" }   # Optional
menu = true                 # Optional
```

It is in the global search, with the name of the plugin, and in Settings, Keyboard, as the panels. It
works with the panels hidden, and with a file open and no folder.

`menu` is for the commands about the open file: they are also in the menu of the editor, and they
only show with a file open. It needs `permissions.editor`.

## Settings

What the user can choose, each one in a `[[settings]]` table. ted draws them in Settings, Plugins, and
keeps them in `settings.toml`, under `[plugins.<id>.settings]`:

```toml
[[settings]]
id = "page"                 # What the plugin calls it
type = "number"
label = "Orders in a page"
detail = "The server gives 200 at most."   # Under the label. Optional
default = 50                # Optional
min = 10
max = 200
step = 10
```

| `type` | `default` | Besides |
| --- | --- | --- |
| `text` | A text. Empty without one | |
| `number` | A whole number. `min` without one | `min`, 0 without one, `max`, a million at most, and `step`, 1 without one |
| `switch` | `true` or `false`. Off without one | |
| `choice` | The value of one of them. The first without one | `options`, as in `[["new", "Newest first"], ["old", "Oldest first"]]`: the value and its text |
| `secret` | It has none | |

A `secret` is a password or a token. It goes to the keyring of the system, never to a file nor to the
log. Without a keyring ted only remembers it until it closes. It is empty until the user writes it, so
the plugin has to be ready for that.

The plugin has every value from the start, as a text, and a `settings` message when one changes. For
example, with `ted-plugin-api`:

1. The panel shows. `ted.setting("team")` is `"north"`, and the plugin asks the server for its orders.
2. The user changes the team in Settings. ted sends the `settings` message, which is
   `Plugin::settings_changed`.
3. The plugin asks for the orders of the other team, and its panel changes.

## Data

A plugin can keep texts by a key, for itself or for the open folder: `ted.store("last", "A-1042")` and
`ted.store_for_folder(...)`. They are there the next time ted opens.

- They are in the disk of the user, in `plugins/.data/<id>/`, and anybody with the disk can read them.
  A password goes in a `secret` setting.
- Each of the two takes 1 MB at most. What does not fit is not stored, nor the rest of its answer, and
  the log says so.
- An update keeps them. Removing the plugin takes them away, with its settings and its secrets.

## Messages

A plugin with panels or commands is told what happens, and what it answers is always the same: the content of
the panels that show now, and what it asks its servers. A message is one line of JSON. `type` says
which one it is, and `panels` has the ids of the panels that show now, none if they are hidden. One
with `gutter` is there too while a file of the plugin is open.

| `type` | When | Fields |
| --- | --- | --- |
| `start` | Before any other, if it has settings or something kept | `settings`, the values by their id, and `data`, what it keeps for itself. Its answer does not count |
| `settings` | The user changed a setting | `values`, all of them |
| `folder` | The first one after `start`, when something of the folder changes, and when the user looks again | The ones below |
| `show` | A panel shows that was hidden | |
| `event` | The user clicked on something with an `event` action, pressed a button or changed a control | `panel`, `id`, `value` and `values`, what every control of the panel has |
| `command` | The user used a command | `id`, `value` and `file`. See "The open file" |
| `tick` | The time a panel asked for has passed | `panel` |
| `rows` | Rows of a long list are about to be seen | `panel`, `start` and `end`, which is not included |
| `response` | A server answered, or it did not | See "Requests" |

The texts of the files follow the line of `folder`, one after another, with nothing between them:

```
{"type":"folder","panels":["scripts"],"name":"shop","language":"en","programs":["npm"],"files":[["package.json",42],["web/package.json",31]],"refresh":true}
```

| Field | |
| --- | --- |
| `name` | The name of the open folder. Empty with a file alone |
| `language` | The language of ted, `en` or `es`. The plugin writes its texts in it |
| `programs` | The programs of `permissions.run` that are installed |
| `folder_programs` | The programs of `permissions.run_in_folder` there are, if any: the name and the folder of each one, as in `[["mvnw", ""], ["mvnw", "web/api"]]` |
| `files` | The files with a name of `permissions.read`: the path from the folder, with `/`, and the bytes of its text. Without `node_modules` nor what the explorer hides. 500 at most, of 1 MB each and 16 MB together |
| `data` | What the plugin keeps for this folder, if there is something |
| `refresh` | Whether what came from a server is old: the folder has just opened, or the user pressed the button to look again |

The answer, in JSON:

```json
{
  "panels": {
    "scripts": {
      "rows": [
        {"type": "heading", "icon": "package", "text": "shop", "detail": "package.json"},
        {"type": "item", "text": "dev", "detail": "vite",
         "action": {"type": "run", "program": "npm", "args": ["run", "dev"], "dir": ""}}
      ],
      "empty": {"icon": "package", "title": "No package.json", "text": "", "retry": false}
    }
  },
  "requests": []
}
```

`empty` shows when there is nothing else under the controls, and with `retry` it has a button that
looks at the folder and the programs again. A panel that is not in the answer stays as it was. A plugin answers `{}` to a
message it does not know.

`action` is what a click on the row does:

| `type` | | Fields |
| --- | --- | --- |
| `run` | Runs a program of the permissions, or stops it. See "Programs" | `program`, `args` and `dir`, from the open folder and with `/` |
| `open` | Opens a file of the folder | `path`, from the open folder and with `/`, and `line`, from 1 |
| `link` | Opens the browser | `url`, with `http://` or `https://` |
| `copy` | Copies a text | `text` |
| `event` | Tells the plugin | `id` and `value` |
| `command` | Runs a command of the plugin | `id` and `value` |

A program without permission, or a path out of the open folder, makes the whole answer invalid.

The answer of any message can also have:

| Field | |
| --- | --- |
| `notice` | A line for the status bar: `text` and `kind`, which is `info`, `success` or `error`. There is one at a time. It goes after 5 seconds, or with a click. An error stays until the click or the next one |
| `show` | The id of a panel of the plugin to show, with its first field ready to write |
| `run` | A program to run, with the fields of a `run` action. See "Programs" |
| `edits` | Changes of the open file. See below |
| `store`, `store_folder` | What to keep, by its key, for the plugin and for the folder. `null` forgets one |

A panel with `"every": 30` gets a `tick` every 30 seconds, 5 at least, to ask its server again. Only
while it shows and the user is in the window of ted: when they come back late, it gets one at once.

### The open file

With `permissions.editor`, a `command` has the open file, and its text follows the line:

```
{"type":"command","panels":[],"id":"insert","value":"","file":{"path":"src/a.ts","language":"TypeScript","cursor":12,"selections":[[8,12]]}}
```

- `path` is from the open folder. Out of it, it is only the name of the file, and it is empty for one
  that has not been saved yet.
- `cursor` and `selections` are in bytes of the text. There is always one selection at least: an
  empty one is a cursor.
- `file` is `null` with no file open or without the permission.
- A file over 16 MB is not sent: the user is told, and the command does not run.

With `editor = "write"`, the answer can change the file:

```json
{"edits": [{"start": 8, "end": 12, "text": "A-1042"}]}
```

1. The places are the ones of the text the plugin got, in order and without overlaps.
2. They are one step to undo. The text uses `\n`, and ted writes the line ending of the file.
3. The answer can come later. For example, the command asks a server, and the answer to its response
   has the `edits`.
4. If the user has written in the file meanwhile, nothing changes, and the status bar says so. An
   edit never goes to another place. After one answer with `edits`, the next one needs another
   command.

### Rows

An `item` can have more than its `text`, its `detail` and its `action`:

| Field | |
| --- | --- |
| `icon` | One of the icons of ted |
| `check` | `true` or `false`: a box before it, on or off. A click does the `action`, usually an `event`, and the plugin gives the box as it is then |
| `crossed` | Whether its text is crossed out: it does not count now |
| `badge` | `text` and `tone`: `neutral`, `info`, `success`, `warning` or `danger` |
| `buttons` | More things to do with it, each with `icon`, `text` and `action`. They show with the pointer over the row, three at most, and the others in a menu |
| `children` | The rows under it, which are items too |
| `open` | Whether they show at first. Then the user says |
| `on_open` | The id of the event for when it opens, with the `id` of the row as its value. For rows the plugin does not have yet |
| `id` | What tells it from the rows beside it. Without one it is its text |
| `place` | The line it comes from: `path`, from the open folder and with `/`, and `line`, from 1. In a panel with `gutter`, that line has a button for its `run` |

A row that runs something has its whole command as a tooltip. The arrows move through the rows, open
them and close them, and Enter or the space bar does what a click does.

With `"select": true` in the panel, a click on a row that runs something only selects it. A double
click, Enter or its play button run it, and the button only shows in the row that is selected, under
the pointer or running. It is for a panel with many of them, as the goals of Maven.

### The bar

`bar` is a line of icon buttons under the title of the panel:

```json
"bar": [
  {"type": "refresh", "text": "Read the pom.xml files again"},
  {"type": "separator"},
  {"type": "run"},
  {"type": "button", "icon": "flask-conical-off", "text": "Skip the tests",
   "action": {"type": "event", "id": "skip", "value": ""}, "pressed": true},
  {"type": "space"},
  {"type": "fold"}
]
```

| `type` | |
| --- | --- |
| `button` | `icon`, `text` for its tooltip and `action`, any of the ones of a row. `pressed` says that what it stands for is on, and it can be `disabled` |
| `refresh` | Looks at the folder and the programs again. The button of the title goes |
| `run` | Runs the selected row, or stops it. It is disabled with no row that runs something |
| `fold` | Closes every row |
| `separator` | A line between two buttons |
| `space` | What follows goes to the right |

`refresh`, `run` and `fold` are ted's: without a `text`, ted says what they do. For example, to skip the
tests:

1. The user presses the button, and the plugin gets the event `skip`.
2. Its answer has the panel again, with that button `pressed`, the row `test` with `crossed` and
   `-DskipTests` in the arguments of the others.

### Controls

`controls` has the lines of controls of a panel, each one a list. They stay over the rows.

```json
"controls": [
  [{"type": "text", "id": "filter", "placeholder": "Number or client", "value": ""}],
  [{"type": "choice", "id": "state", "options": [["", "All"], ["sent", "Sent"]], "value": ""},
   {"type": "button", "id": "new", "text": "New", "icon": "plus", "primary": true}],
  [{"type": "check", "id": "mine", "label": "Only mine", "value": false}]
]
```

- `text` can have a `label`, an `error` that shows under it, and `lines` to show more than one. With a
  `prefix`, as `mvn`, it is a field of code with that before what is written.
- `choice` can have a `label`.
- `button` can be `disabled`. Enter in a field presses the `primary` one.

A change is an `event` with the id of the control and what it has now. A field tells a moment after
the last key. ted keeps what the user writes: `value` is what the control has at first, and giving
another one later replaces it. So the plugin keeps there the last value it got, and changes it only
to write in the field itself, for example to empty it.

### Tables

`table` shows instead of the rows:

```json
"table": {
  "columns": [{"title": "Client"}, {"title": "Total", "right": true, "width": 80, "sort": "by-total", "sorted": "ascending"}],
  "rows": [{"cells": [{"text": "Ana"}, {"text": "12.50", "tone": "danger"}], "action": {"type": "event", "id": "open", "value": "7"}}]
}
```

A click on the title of a column with `sort` is that event, and the plugin sends the rows sorted.

### Long lists

A list with thousands of rows is not sent whole. The panel has `total` and no rows, and ted asks
for the ones it shows:

1. The panel is `{"total": 12480}`.
2. ted sends `{"type":"rows","panels":["log"],"panel":"log","start":300,"end":400}`.
3. The answer is `{"rows": [...]}`, with items. Those the plugin does not have yet are
   `{"loading": true}`, and it asks its server for them.
4. When the panel is in an answer again, after that response, ted asks again for the rows it shows.

### Drawings

`canvas` is a drawing, for what rows cannot show. `width` and `height` say how its shapes are
measured, and it takes the width of the panel.

```json
"canvas": {
  "width": 300, "height": 200, "input": "pointer",
  "shapes": [
    {"type": "rect", "x": 10, "y": 10, "width": 80, "height": 40, "radius": 6, "fill": "raised", "stroke": "border",
     "action": {"type": "event", "id": "shelf", "value": "1"}},
    {"type": "circle", "x": 150, "y": 30, "radius": 10, "fill": "accent"},
    {"type": "line", "points": [[50, 50], [150, 30]], "width": 2, "color": "accent", "dashed": true},
    {"type": "text", "x": 50, "y": 30, "text": "Paper", "size": 12, "color": "text", "align": "center"},
    {"type": "icon", "x": 200, "y": 30, "icon": "check", "size": 14, "color": "success"}
  ]
}
```

The colors are the ones of the theme: `text`, `muted`, `background`, `raised`, `border`, `accent`,
`soft`, `info`, `success`, `warning` and `danger`. With `input`, the pointer and the keys over the
drawing are that event. Its value is `down 10.0 24.5`, `move`, `up` or `key enter`.

There can be 20 000 rows, or 10 million in a long list, and 2000 shapes.

### An example

A plugin keeps what it knows in its memory. For example, a click on an order of a list:

1. The row has `{"type": "event", "id": "detail", "value": "A-1"}`.
2. The user clicks, and the plugin gets
   `{"type":"event","panels":["orders"],"panel":"orders","id":"detail","value":"A-1","values":{}}`.
3. Its answer has the panel again, now with a text that says it is loading, and the request.
4. The response is another message, and its answer has the panel with the detail.

## Requests

Any answer can ask the servers of `permissions.http` for something. For example, a panel with the
orders of a server:

1. The panel opens. The plugin has no orders yet, so its answer says that they are loading, with the
   request:

   ```json
   {
     "panels": {"orders": {"empty": {"icon": "server", "title": "Loading"}}},
     "requests": [
       {"id": "list", "method": "GET", "url": "https://example.com/orders",
        "headers": [["accept", "application/json"]], "body": ""}
     ]
   }
   ```

2. ted shows it, makes the request in the background, and sends the plugin the response. It is one
   line of JSON and then the body:

   ```
   {"type":"response","panels":["orders"],"id":"list","status":200,"headers":[["content-type","application/json"]]}
   ["A-1","A-2"]
   ```

3. The plugin answers as always: the panel, now with the orders, and more requests if it needs them.

`id` is any name. `method` is `GET` if it is left out, or `HEAD`, `POST`, `PUT`, `PATCH` or `DELETE`,
and only `POST`, `PUT` and `PATCH` have a body. An address out of the permission makes the whole
answer invalid.

Any status is a response, also `404` or `500`. When there is none, the message has `error` instead of
`status` and `headers`:

| `error` | |
| --- | --- |
| `unreachable` | The server was not found or did not accept the connection, or it was cut |
| `timeout` | More than 30 seconds |
| `tls` | No safe connection, as with a certificate the system does not trust |
| `redirect` | It sends to a server without permission, or through more than 5 addresses |
| `too_large` | A response over 16 MB |
| `failed` | Anything else |

- The body is text. ted changes it to UTF-8 from the charset of the response.
- The same request again is left out while it has no response, so a plugin may ask for it in every
  answer until it has what it needs. Up to 6 are made at once, and the others wait.
- They go on while the panels are hidden, and end with the folder.
- After 200 requests with no change in the files nor anything done by the user, the plugin is asking
  forever and its panels show an error.
- The certificates are those of the system, so the ones of a company's own authority work. The proxy
  is the one of `HTTPS_PROXY`, `HTTP_PROXY` and `NO_PROXY`.
- `GET` and `HEAD` follow the redirects to servers of the permission. The other methods get the
  redirect as their response.
- There are no cookies. The headers of the connection, as `Host`, are ted's.
- ted's log has the method, the server, the status and the time of each one, never the path, the
  headers nor a body.

The answers about the text of a language have no requests.

## Programs

A click on a row with a `run` action runs its program, and another click stops it. ted does all of it, without
asking the plugin:

1. The first time in a folder it asks the user whether the folder is trusted, with the command in the
   question. The answer is kept in `trusted-folders.toml`, in ted's config folder.
2. It looks for the program in the `PATH`. When ted was not started from a terminal, it is the `PATH`
   of the user's shell, so what `.zshrc` adds is there.
3. The output goes to the console under the document, with its colors and with links to addresses and
   files. It keeps the last 10 000 lines. There is no input.
4. Stopping it stops everything it started. What is left after 3 seconds is killed. Changing folders
   and closing ted stop it too, after asking.

An answer can have a `run` too, for a program whose arguments the user writes. For example, with a field
and a button:

1. The user writes `clean install` and presses Enter. The plugin gets the event of the `primary` button,
   with what the field has.
2. Its answer is `{"run": {"program": "mvn", "args": ["clean", "install"], "dir": ""}}`, and ted runs it as
   a click on a row would. If the same one runs already, ted shows its output.

It is only for an `event` or a `command`, which come from the user. In any other answer it is an error,
and the plugin stops.

A program of `permissions.run_in_folder` comes with the project, as the `mvnw` of Maven, and is not
looked for in the `PATH`. For example, with `{"type": "run", "program": "mvnw", "args": ["test"],
"dir": "web/api"}`:

1. ted looks for `web/api/mvnw`, `web/mvnw` and `mvnw`, from the open folder, and runs the first one, in
   `web/api`. On Windows it is `mvnw.cmd`.
2. It never looks out of the open folder. A link that goes out of it is not taken, nor a file without
   the execution bit.
3. The message `folder` has said where there is one, in `folder_programs`, among the folders with a file
   of the plugin and the ones above them. So the plugin knows whether to run `mvn` instead. With
   `ted-plugin-api` it is `folder.has_program_in("mvnw", "web/api")`.

The name cannot be in `run` too. When installing, it is said apart from the programs of the computer,
and so is the question about the folder.

## Module

A core WebAssembly module with **no imports**, so WASI is not available, and three exports:

| Export | |
| --- | --- |
| `memory` | Its memory |
| `ted_alloc(len: i32) -> i32` | Where ted writes a message of `len` bytes |
| `ted_handle(at: i32, len: i32) -> i64` | Handles that message. The answer is `address << 32 \| length` |

`ted_panic() -> i64` is optional: why the plugin has failed, in the same way as an answer. ted only asks
for it with `--dev-plugin`.

Messages are handled in order, one at a time. For example:

1. ted calls `ted_alloc(5)` and the plugin returns `1024`.
2. ted writes the 5 bytes at `1024` and calls `ted_handle(1024, 5)`.
3. The plugin leaves 9 bytes at `2048` and returns `2048 << 32 | 9`.
4. ted copies the 9 bytes. The plugin can use that memory again with the next message.

A plugin runs on its own thread, never on the main one. It is stopped if it crashes, takes more
than 2 seconds with a message, and one more for each MB of it, or wants more than 256 MB. From then on every message gets the reason
as its answer, until the plugin is started again.

## Installed plugins

Settings, Plugins has **Install from file…**, for a `.tedplugin` file and with no network. ted checks
the whole package and shows what the plugin may do before anything is written: its permissions, and
the files of its languages if it reads them. A file with the id of an installed plugin takes its
place, with any version, and keeps its settings, its secrets and its data. The one in use ends and
the new one starts with its next use.

One folder per plugin, named by its id. Installing compiles the module, unpacks to a temporary
folder beside it and renames it, so a failure leaves the previous version as it was. The compiled
modules are kept in a cache: after an update of ted they are compiled again on first use.

Settings, Plugins has them all. One that is off adds nothing to ted, not even its languages, and its
settings and its data stay for when it is on again.

Settings, Plugins says when the catalog has a newer version of one. An update that may do something
the user has not accepted asks first, showing only what is new, and the version there was goes on
until then.

## The catalog

`ted.tanis.codes/plugins` lists the plugins, with a page for each one, and Settings, Plugins, Catalog
installs them. ted reads `catalog.json` when the user opens that page, never at startup, and before
that only to look for updates of what is installed, if the setting `check_updates` is on. It has the
address, the SHA-256 and the `plugin.toml` of each version. ted offers the newest one that its version
can load, shows what that manifest asks for, and installs nothing if the download has another hash or
another manifest.

`plugins/catalog` has a file per plugin, which `plugins/catalog.py add` writes from its package:

```
plugins/catalog.py add orders-1.0.0.tedplugin --info catalog.toml \
    --url https://example.com/orders-1.0.0.tedplugin
plugins/catalog.py check --download
```

`catalog.toml` has what the manifest does not say:

```toml
about = "What the plugin does, in a paragraph, for its page."
keywords = "more words to find it by"

[notes]
"1.0.0" = "First version."
```

A plugin of others enters with a pull request that adds that file. The review looks at what the
plugin asks for, and the package must be at an `https` address that does not change. A version is
never replaced: a fix is another version. The plugins of this repository are published with a tag
(`docs/releasing.md`).

To try a catalog before it is published, serve the assembled site from the same machine and start ted
with `TED_CATALOG_URL=http://127.0.0.1:8000/plugins/catalog.json`.
