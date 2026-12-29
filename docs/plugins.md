# External plugins

How `ted-plugins` packages, installs and runs a plugin. The API is **experimental** in ted 2.0: it
may change in any release. The guide for plugin authors goes in the website (#235).

## Plugins of this repository

The official plugins live in `plugins/external`, a Cargo workspace apart from ted's, with their own
versions. `plugins/api` is `ted-plugin-api`, the Rust crate they are written with: a plugin
implements its `Plugin` trait, and the crate reads the messages and writes the answers described
below. `npm` is an example of a panel, and `jsp` of a language.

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
read = ["package.json"]   # The files of the open folder it is given, by name
http = ["https://example.com"]   # The servers its panels may ask
```

A key ted does not know is an error: it could be a permission the user would not be told about.
`api` and `ted` are checked first, so a plugin for a later ted says which one it needs.

A plugin never runs a program, reads a file nor opens a connection by itself. It says which program a
row of its panel runs, and ted runs it. ted gives it the files, and makes its requests.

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
```

At least one extension or file name is needed. `grammar` is the name of the language in lowercase,
with `_` for spaces, the same key as in the `[languages]` tables of `settings.toml`. A file that ted
itself recognizes stays with ted's language, and the name of a language of ted cannot be used.

With `analyze` off no code of the plugin runs. With it on, the plugin gets the whole text when a
file is opened and after each edit, in the background. Its answer is used until the next one:
painting and Ctrl+click never wait for a plugin, and what it said moves with the edits meanwhile. The
plugin starts with the first file of its languages.

The message is one line of JSON and then the text, as it is:

```
{"type":"analyze","language":"velocity"}
#parse("head.vm") ...
```

The answer is one line of JSON with the links, and then the colors in binary:

```
{"links":[[8,15,"file","head.vm"]]}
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

A color is three unsigned 32 bit numbers, little endian: start, end and class. Colors go over the
ones of the grammar. The classes:

| | | | | |
| --- | --- | --- | --- | --- |
| 0 plain text | 1 comment | 2 keyword | 3 control | 4 function |
| 5 property | 6 attribute | 7 string | 8 number | 9 type |
| 10 boolean | 11 constant | 12 tag | 13 variable | 14 `this`, `self` |

A plugin that is stopped, or that answers something else, leaves the file with the colors of the
grammar.

## Panels

A plugin can add side panels, each one in a `[[panels]]` table:

```toml
[[panels]]
id = "scripts"              # What the messages call it
title = "npm"
icon = "package"            # One of the icons below
keys = { default = "Alt+3", mac = "Ctrl+3" }   # Optional
```

Each panel has a button in the status bar and a command in Settings, Keyboard, in a group with the
name of the plugin. The keys are a suggestion, written as in `settings.toml`: if another action has
them, the command starts with none. The user can change them, and `settings.toml` keeps the change
while the plugin is not there.

The icons: `book`, `bug`, `code`, `database`, `file`, `folder`, `globe`, `list`, `package`, `server`,
`terminal` and `warning`, which has the color of the warnings.

ted asks for the content of a panel when it opens and when its files change. The message is one line
of JSON, and then the texts of the files one after another, with nothing between them:

```
{"type":"panel","panel":"scripts","name":"shop","language":"en","programs":["npm"],"files":[["package.json",42],["web/package.json",31]],"refresh":true}
```

| Field | |
| --- | --- |
| `name` | The name of the open folder |
| `language` | The language of ted, `en` or `es`. The plugin writes its texts in it |
| `programs` | The programs of `permissions.run` that are installed |
| `files` | The files with a name of `permissions.read`: the path from the folder, with `/`, and the bytes of its text. Without `node_modules` nor what the explorer hides. 500 at most, of 1 MB each and 16 MB together |
| `refresh` | Whether what came from a server is old: the panel opens for the first time in the folder, or the user pressed the button to look again |

The answer is what the panel shows, in JSON:

```json
{
  "rows": [
    {"type": "heading", "icon": "package", "text": "shop", "detail": "package.json"},
    {"type": "item", "text": "dev", "detail": "vite",
     "run": {"program": "npm", "args": ["run", "dev"], "dir": ""}}
  ],
  "empty": {"icon": "package", "title": "No package.json", "text": "", "retry": false}
}
```

`empty` shows when there are no rows, and with `retry` it has a button that looks at the folder and
the programs again. `dir` is from the open folder, with `/`. A program without permission, or a
folder out of the open one, makes the whole answer invalid.

## Requests

A panel can ask the servers of `permissions.http` for something. For example, a panel with the orders
of a server:

1. The panel opens. The plugin has no orders yet, so its answer says that they are loading, with the
   request:

   ```json
   {
     "empty": {"icon": "server", "title": "Loading"},
     "requests": [
       {"id": "list", "method": "GET", "url": "https://example.com/orders",
        "headers": [["accept", "application/json"]], "body": ""}
     ]
   }
   ```

2. ted shows it, makes the request in the background, and sends the plugin the response. It is one
   line of JSON and then the body:

   ```
   {"type":"response","panel":"orders","id":"list","status":200,"headers":[["content-type","application/json"]]}
   ["A-1","A-2"]
   ```

3. The plugin answers with the whole panel again, now with the orders, and more requests if it needs
   them.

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
- They go on while the panel is hidden, and end with the folder.
- After 200 requests with no change in the files nor the user looking again, the plugin is asking
  forever and its panel shows an error.
- The certificates are those of the system, so the ones of a company's own authority work. The proxy
  is the one of `HTTPS_PROXY`, `HTTP_PROXY` and `NO_PROXY`.
- `GET` and `HEAD` follow the redirects to servers of the permission. The other methods get the
  redirect as their response.
- There are no cookies. The headers of the connection, as `Host`, are ted's.
- ted's log has the method, the server, the status and the time of each one, never the path, the
  headers nor a body.

Only panels make requests: a plugin that reads a language has none.

## Programs

A click on a row with `run` runs its program, and another click stops it. ted does all of it, without
asking the plugin:

1. The first time in a folder it asks the user whether the folder is trusted, with the command in the
   question. The answer is kept in `trusted-folders.toml`, in ted's config folder.
2. It looks for the program in the `PATH`. When ted was not started from a terminal, it is the `PATH`
   of the user's shell, so what `.zshrc` adds is there.
3. The output goes to the console under the document, with its colors and with links to addresses and
   files. It keeps the last 10 000 lines. There is no input.
4. Stopping it stops everything it started. What is left after 3 seconds is killed. Changing folders
   and closing ted stop it too, after asking.

## Module

A core WebAssembly module with **no imports**, so WASI is not available, and three exports:

| Export | |
| --- | --- |
| `memory` | Its memory |
| `ted_alloc(len: i32) -> i32` | Where ted writes a message of `len` bytes |
| `ted_handle(at: i32, len: i32) -> i64` | Handles that message. The answer is `address << 32 \| length` |

Messages are handled in order, one at a time. For example:

1. ted calls `ted_alloc(5)` and the plugin returns `1024`.
2. ted writes the 5 bytes at `1024` and calls `ted_handle(1024, 5)`.
3. The plugin leaves 9 bytes at `2048` and returns `2048 << 32 | 9`.
4. ted copies the 9 bytes. The plugin can use that memory again with the next message.

A plugin runs on its own thread, never on the main one. It is stopped if it crashes, takes more
than 2 seconds with a message or wants more than 256 MB. From then on every message gets the reason
as its answer, until the plugin is started again.

## Installed plugins

One folder per plugin, named by its id. Installing compiles the module, unpacks to a temporary
folder beside it and renames it, so a failure leaves the previous version as it was. The compiled
modules are kept in a cache: after an update of ted they are compiled again on first use.
