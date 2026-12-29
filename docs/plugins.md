# External plugins

How `ted-plugins` packages, installs and runs a plugin. The API is **experimental** in ted 2.0: it
may change in any release. The guide for plugin authors goes in the website (#235).

## Plugins of this repository

The official plugins live in `plugins/external`, a Cargo workspace apart from ted's, with their own
versions. `plugins/api` is `ted-plugin-api`, the Rust crate they are written with: a plugin
implements its `Plugin` trait, and the crate reads the messages and writes the answers described
below. `jsp` is the smallest example.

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
```

A key ted does not know is an error: it could be a permission the user would not be told about.
`api` and `ted` are checked first, so a plugin for a later ted says which one it needs.

Permissions are only declared for now. Running programs comes with #227, and panels and commands
with #226.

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
