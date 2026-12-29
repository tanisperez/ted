# My plugin

A plugin of [ted](https://ted.tanis.codes). It needs Rust and its WebAssembly target:

```
rustup target add wasm32-unknown-unknown
```

## Try it

Open ted with the plugin of this folder, and a folder to use it on:

```
ted --dev-plugin . .
```

Then build it, now and after each change. ted loads it again by itself:

```
ted --build-plugin .
```

If it fails, the terminal of ted says where. `cargo test` runs its tests, with no ted.

## Share it

`ted --build-plugin .` leaves `target/my-plugin-0.1.0.tedplugin`, the same file for Linux, Windows
and macOS. It is installed from Settings, Plugins, Install from file.

What a plugin can do is in https://github.com/tanisperez/ted/blob/main/docs/plugins.md.
