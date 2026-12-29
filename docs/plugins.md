# External plugins

How `ted-plugins` packages, installs and runs a plugin. The API is **experimental** in ted 2.0: it
may change in any release. The guide for plugin authors goes in the website (#235).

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

Permissions are only declared for now. Running programs comes with #227, and what a plugin adds
(languages, panels, commands) with #225 and #226.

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
