# AGENTS.md

Guidance for AI agents working on ted (Tanis editor).

The rules shared by every Rust desktop app (design first, stack, telaio, performance,
translations, logging, CLI, docs, releases, packaging, CI, testing) are imported below. This file
only adds what is specific to ted, and wins where the two differ.

@~/.claude/rust/RULES.md

## Project

ted is a native, lightweight text editor for Linux, Windows and macOS, written in Rust with
`gpui` (through `gpui-kit`) and telaio. Postino (`~/dev/vesper/postino`) is the reference
implementation: copy its skeleton, conventions and patterns, and rename.

**Speed is the product.** Opening a file, scrolling, typing and browsing a folder must feel
instant, with big files too. Every decision trades features for speed when the two collide.

Two modes, from the design:

- **File mode**: `ted some/file.txt` opens that file alone, with no explorer and no tabs.
- **Folder mode**: `ted some/folder` (or Open folder) shows the explorer, the document tabs and
  the Git panel.
- With no argument, the empty state lists recent folders and recent files.

It is a desktop project, unrelated to the Expo mobile apps in `~/dev`. Do not reuse the
Expo/React Native conventions here.

## Decisions taken

- Name: **ted** (Tanis editor). Binary `ted`, app id `codes.tanis.ted`, env prefix `TED_`,
  repository `tanisperez/ted`.
- License: Apache-2.0, as Postino.
- Stack: Rust (edition 2024, stable toolchain) + `gpui-kit` 1.0.0 + telaio (`telaio-ui`,
  `telaio-app` and the editor and Git crates, see "Architecture") pinned to one tag in
  `[workspace.dependencies]`.
  `cargo tree -d --depth 0 | grep gpui` must stay empty.
- **Text engine: our own.** No `gpui-kit` `InputState` for the document editor: it costs about
  460 MB of RSS for a 15 MB file in Postino and we do not control its render cost. ted has its
  own rope buffer and its own gpui element that lays out and paints only the visible lines.
  `gpui-kit` inputs are still fine for small fields (find box, settings).
- Rope: `ropey` at the version `gpui-component` already builds (2.0.0-beta.1 with gpui-kit
  1.0.0), so it is not compiled twice. Same for `tree-sitter` and its grammars: reuse the
  versions and, where it fits, the highlighter of `gpui-component` (`src/highlighter/`, Apache
  licensed) before adding new crates.
- **Zed is an inspiration, not a source.** Its editor crates (`editor`, `text`, `rope`,
  `sum_tree`, `language`, ...) are GPL-3.0 or AGPL-3.0, so their code must not be copied into
  ted. Reading them for ideas (display maps, how they virtualize lines, how they batch glyph
  runs) is fine; write our own code. Only `gpui` itself is Apache-2.0.
- Languages of the UI: **English** (source and fallback) and **Spanish**. Not Galician nor
  Italian.
- Website (decided on 2026-10-30, extended on 2026-11-19 for 0.7.0): `ted.tanis.codes`, a
  smaller copy of Postino's `site/` with screenshots only (no videos), deployed by `website.yml`,
  which also points the download buttons at the latest release (`release_links.py`). The user
  docs live in `site/docs-src/pages/` as in Postino (rule 13), built with `make docs`; every
  user-visible change updates them in the same commit.
- Distribution (decided on 2026-11-19, the user asked for 0.7.0, as Postino): the install script
  `site/install.sh` (#100), the in-app updater with `latest.json` (#99), and signed APT and DNF
  repositories built by `website.yml` with `packaging/linux/repo.sh` (#101), which need the
  `GPG_PRIVATE_KEY` and `GPG_PASSPHRASE` secrets. The package is `ted-editor`; the AUR package
  `ted-editor-bin` is a template (`packaging/aur`), not published, as Postino's.
- Releases (decided on 2026-10-30): the `release.yml` workflow and `packaging/` of Postino, with
  the same packages (deb, rpm, Arch, AppImage, tarball with the install script, macOS dmg and app
  tarball, Windows installer and portable zip, `SHA256SUMS`, `latest.json`). The installers put
  `ted` on the `PATH` where the platform allows it. See `docs/releasing.md`.
- Settings: `settings.toml` under the config dir (`~/.config/ted/settings.toml` on Linux), plain
  text, applied at once, as in the design.
- Folding (decided on 2026-11-08): blocks come from the indentation, read only around the line,
  plus heading sections and fenced code in Markdown (`state/fold.rs`), not from tree-sitter. Folds
  are not saved.
- Diff side by side (decided on 2026-12-13, #144): an IntelliJ style comparer, two telaio editors
  (the left read only, the file on disk editable and saved with Ctrl+S from the diff tab) and a
  strip with `»` (revert) per block. A `«` to stage was tried and dropped. Since 1.2.0 (#151) the
  left side is `HEAD`, the strip holds the line numbers of both sides and a check per block. Its
  blocks are computed in memory with `similar` (the version gpui-component builds), not with git, so
  they follow every keystroke. The comparer and the one column diff (`UnifiedView`, #167) are telaio's
  `telaio-diff`, and the workspace switcher (#139) its `WorkspaceSwitcher`: ted keeps only the glue
  (`views/git/diff_view.rs`, `views/title_bar.rs`).
- Commits follow IntelliJ's model (decided on 2026-12-14, #151): the panel's checks and the
  comparer's per block checks are the selection of the next commit (`telaio_git_ui::selection`),
  never the git index. Committing builds a temporary index from `HEAD` with what is checked
  (`telaio_git::Repo::commit_selection`, `GIT_INDEX_FILE`), then resets the committed paths in
  the real index. The panel has no Stage or Unstage.
- Go to definition (decided on 2026-12-15, #168): tree-sitter only, no language server and no
  Eclipse. telaio-syntax extracts declarations and references, `ted-symbols` indexes the open
  folder in memory and resolves by name with the imports and the package, nothing outside the
  folder. Ctrl+click and F12 go, Alt+Left and Alt+Right (Ctrl+- and Ctrl+Shift+- on macOS) go
  back and forward. Java first, then a name fallback for every grammar, then resolvers for
  TS/JS, Python, Kotlin and Rust. Since #170 each language of its table resolves in full, by name
  (telaio-syntax's `file_tags`, from the grammars' `tags.scm` or our own queries) or both; by
  default Java in full, Python and TypeScript with both. The full resolution of TS/JS, Python,
  Kotlin and Rust (step 3) is telaio-syntax's `references.rs` (imports, receivers, locals) and
  ted-symbols' `languages.rs` (modules as each language writes them).
- Go to implementations (decided on 2026-12-21, #216 to #218): telaio-syntax's `Supertype` says what
  each type extends or implements, `ted-symbols` (`implementations.rs`) resolves it both ways and
  ted-definition's `implementations.rs` has the action and the gutter's arrows (telaio-editor's
  `set_gutter_icons`). Java, TypeScript, JavaScript and Rust. No lambdas nor anonymous classes.
  Ctrl+click on a declaration opens the usages window, never a list of the same name.
- Keymaps (decided on 2026-12-21, #219): ted's keys, VS Code's and Eclipse's, checked against each
  editor's own files, plus single keys of the user's. `state/keymap.rs` has the table (`COMMANDS`)
  with the keys of each map per system, and `views/keymap.rs` binds them and draws Settings,
  Keyboard. A new action with a shortcut goes in that table, never in a `bind_keys`, and no text
  has its keys written: `keymap::hint`, `mention` and `with_keys` give the ones in use. Copy, cut,
  paste, undo, save, F1 and the cursor keys are fixed.
- Features that can be turned off (decided on 2026-12-16, #170): built-in plugins, never loaded at
  run time. Each one implements `FeatureHooks` (`views/features.rs`: enable, disable, reconfigure,
  folder opened, file saved); `state/features.rs` holds the switches and the `[features.*]`
  tables of `settings.toml`. They are in Settings, Plugins, with the external ones, and their options open
  from their card (#246, `views/plugins_page.rs`). Off, a feature builds nothing and shows nothing: Markdown preview, minimap, Git (ted
  never runs `git`), go to definition, Format and Vim. Since 2.0.0 (#236) a new install has Git, the
  minimap and the preview on and the rest off. A default that changes never changes who already used
  ted: `state/features.rs` (`defaults_before`, `say_defaults`) writes in `settings.toml` what was on.
  Who had JSP on is offered its plugin over the first JSP (`views/jsp_offer.rs`).
- Color themes (decided on 2026-12-18, #200): every color comes from telaio's color themes
  (`ColorTheme`: Blue Moon, Indigo, Graphite), each with the UI tokens and the syntax colors of
  both modes. The `color_theme` setting picks one with telaio's `ThemePicker` in Settings,
  Appearance; Blue Moon is ted's default. ted keeps no syntax theme of its own. Each telaio app
  picks its theme separately.
- What's new (decided on 2026-11-08): as Postino, from `release-notes/X.Y.Z.md`, embedded by
  `crates/ted-app/build.rs`.
- Since 1.7.0 (#204) the What's new tab, the in-app updater (`Updater`, telaio-app's `update`
  feature), the global search's palette and fuzzy matching (`CommandPalette`) and the features'
  hooks and Settings cards (`telaio_app::features`) are telaio's; ted keeps its glue, its rows
  and its settings.
- Window (decided on 2026-12-21): rounded corners on Linux are a setting, on by default (#209).
  Transparency is experimental and off by default (#212): the frame and the editor have an opacity
  each, and the blur is on or off, since gpui gives no radius. Colors: `palette.chrome` for the
  frame, `palette.ground` once under the document (`views/root.rs`), `palette.sheet` in the views
  over it, never `surface` or `bg` for those (telaio's `translucency`).
- A pending update is an accent button in the title bar that pulses three times (#213,
  telaio's `title_bar_button`), not an item of the status bar.
- Tabs come back per folder and Git branch (#214): `state/session.rs` holds the lists, one file per
  folder under `sessions/`, and `views/session.rs` the glue. After an update ted opens again what it
  had (`last-open.toml`, #215).
- Plugins (decided on 2026-12-29, 2.0.0): external plugins are WebAssembly
  (`wasmtime`), one `.tedplugin` file for every platform, with declared permissions. They never use
  gpui: they describe panels and ted paints them. Git, Vim, the minimap, the Markdown preview, go to
  definition and format stay inside ted, the last two and Vim off in new installs. JSP (moved out
  in #230) and npm are external. Official plugins live in `plugins/internal/` and `plugins/external/`,
  the catalog in `ted.tanis.codes/plugins`. Startup must not pay for them: only manifests are read,
  in the background. Maven is external too
  (decided on 2026-12-30, 2.1.0, #255), a panel as IntelliJ's, only with what each `pom.xml` declares:
  `pom.rs` reads them and puts them together, `goals.rs` has the goals of the known plugins.
  Makefile is external too (decided on 2026-12-31, 2.1.0, #257): play buttons in the gutter and a
  panel as npm's. `parse.rs` reads the targets from the text and expands no variable.
  No Java language server for now. `plugins/external` is a workspace of
  its own, with its lock file, and `plugins/api` (`ted-plugin-api`) is the crate the plugins are
  written with. `make plugins` builds their packages and `make plugins-check` tests them, also
  loaded by ted-plugins. Both need the `wasm32-unknown-unknown` target.
- Design: the prototype lives in a claude.ai Artifact, https://claude.ai/artifact/SVu8wEYoZsz3RLP9AxPUkr (pages `Ted Design`, `ted búsqueda`,
  `ted selector y plegado`, `ted icono app`, `ted document icon`, `ted 0.7.0`, `ted 1.0.0`, `ted 1.1.0`, `ted 1.2.0`, `ted 1.3.0`, `ted 1.4.0`, `ted 1.5.0`, `ted 1.6.0`, `ted colores`, `ted temas`, `ted 1.8.0`, `ted 1.9.0`, `ted 1.9.0 implementaciones`, `ted 1.9.0 teclado`, `ted 2.0.0 plugins`, `ted 2.0.0 npm`, `ted 2.0.0 catalogo`, `ted 2.0.0 controles`, `ted 2.1.0`). UI changes are designed there first; read its pages with
  the Artifact tool, never a local copy.
- Soft wrap (#43): Alt+Z, the status bar toggle and the `word_wrap` setting for code. Markdown and
  plain text always wrap.
- Multiple cursors (#20) work as in IntelliJ: Alt+click, and column selection with the middle button,
  which never pastes the primary selection.

## Pending decisions (ask before choosing)

- Other channels (Flathub, Homebrew, winget) and publishing to the AUR: not before the user asks.
- Language of the user docs (English for now, as everything in the repository).
- Split views: not planned; ask before designing them.
- The per-language table of Settings in design v3: not built.
- Files bigger than the 100 MB target (memory mapping, lazy loading): only if the user asks.
- Encodings other than UTF-8 (UTF-16, Latin-1): 0.1.0 opens UTF-8 and shows anything else as
  lossy or read only; ask before adding real support.

## Architecture

A Cargo workspace of small crates, UI kept thin (update this diagram when a crate is added).
Dependency direction, no cycles, no crate depends on `ted-app`:

```
ted-app ──> ted-workspace ──> telaio-text
   ├──────> ted-symbols ──> ted-workspace, telaio-syntax
   ├──────> ted-plugins ──> telaio-syntax
   ├──────> ted-tasks (standalone)
   ├──────> plugins/internal/*: ted-definition, ted-format, ted-markdown ──> telaio-editor, telaio-syntax
   ├──────> ted-ui ──> telaio-editor, telaio-syntax
   ├──────> telaio-editor, telaio-syntax, telaio-text, telaio-diff, telaio-git-ui (from telaio)
   └──────> ted-cli (standalone, depends on no other ted crate)
```

- The editor is telaio's (moved there from ted for Postino #258): `telaio-text` (the rope
  buffer, positions, selections, edits, undo history, line endings, indentation detection),
  `telaio-syntax` (language detection, tree-sitter highlighting off the main thread, the log
  highlighter and the Markdown preview blocks, with `all-languages` and `markdown-preview`) and
  `telaio-editor` (`EditorView` and its element, folding, wrap, minimap, gutter marks, find and
  Go to line). ted gives every editor its menu (`views/root.rs`, `new_editor`), its display
  settings (`EditorDisplay` global) and the git gutter marks. A change to the editor goes to
  telaio, never to a local copy.
- `ted-workspace`: filesystem access. Reads files in the background (with telaio-text's
  `load_file`, re-exported), lists one folder at a time
  (lazily, honoring `.gitignore` and the exclude patterns), watches for changes, saves
  atomically (write a temporary file, then rename), and the disk side of Find in files (file
  masks, reading files as text, replacing on disk). No gpui.
- `ted-symbols`: the index of declarations of the open folder for go to definition (#168),
  built in the background from telaio-syntax's tree-sitter queries (`file_symbols`, `file_tags`)
  for the languages of the settings, the resolution of a reference (`reference_at`, or the
  name alone) to its targets, the outline of a file and the names for go to symbol (#174), and
  the uses of a definition (`usages.rs`, #175). No gpui.
- `ted-plugins`: external plugins (#224, `docs/plugins.md`): the `.tedplugin` package and its
  manifest, the installed ones and the runtime. Each plugin has a thread and an engine of its own.
  A package is untrusted input: it is checked whole in memory before anything is written. Their
  languages (#225) are telaio-syntax's added ones (`Language::add`), and the plugin reads the whole
  text in the background. The errors, the completion and the hover (#248) are answers of the same
  `Analyzer`: telaio-editor asks for them (`views/language.rs`) and drops the ones that come late.
  A grammar of a plugin (#238) goes inside its module, with the `Grammar` of `ted-plugin-api`: never
  through tree-sitter's `wasm` feature, whose tables are read by C code that does not check them.
  wasmtime stays private to the crate. No gpui. Their panels (#226) are rows the plugin describes and ted paints
  (`views/plugin_panel.rs`), from the files its permissions name. A panel with `gutter` puts play buttons
  in the editor (`views/plugin_gutter.rs`, #252), over the arrows of ted-definition's in telaio-editor. A row has an action (run, open,
  link, copy, event) and ted does it (#243). The bar of a panel is `views/plugin_bar.rs` (#256): its
  buttons to look again, run the selected row and close every one are ted's. With `select` a click on a
  row that runs something only selects it. An answer to an event or a command can run a program. Every message has the same answer (`client.rs`), and
  `views/plugin_session.rs` sends them in order, one session for each plugin and folder. What a
  panel can have (#240) is painted by `views/plugin_controls.rs`, `plugin_rows.rs` and
  `plugin_drawing.rs`. The commands (#244) are entries of the keymap, as the panels, and any answer can
  have a notice, a panel to show or edits of the file of the last command, which are dropped if its
  text has changed (`state/plugin_edits.rs`, #245). Their settings (#246) are declared in the manifest,
  drawn by ted and kept in `[plugins.*]` of `settings.toml` (`state/plugin_settings.rs`), the secret ones
  in the keyring through gpui's credentials (`views/plugins.rs`), and what they store in `data.rs`. The HTTP
  requests (#242) are ted's too (`http.rs`), each on a thread of its own and only to the servers of
  the manifest. Installing from a file (#233) is `views/plugin_install.rs`: what a plugin may do is said there
  in words, so a new permission needs its line in `permission_details`.
  The catalog (#232) is `catalog.rs` and `views/plugin_catalog.rs`. `plugins/catalog.py` writes it
  and its pages of the website, with the permissions in the same words, and `plugin.yml` publishes a
  plugin when its tag (`plugin-npm-1.0.0`) is pushed, always as a pre-release.
  For their authors (#235), `dev.rs` has `--new-plugin` (a copy of `plugins/template`), `--build-plugin`
  and `--dev-plugin`, which `views/dev_plugin.rs` loads again each time it is built.
- `ted-tasks`: the programs ted runs for the plugins (#227): process groups on Unix and job objects
  on Windows, so stopping one stops what it started, also when a signal ends ted. The console's
  buffer, the links of its lines, the `PATH` of the user's shell and the programs that come with the
  folder, as `mvnw`, never out of it (`find_in_folder`, #253). No gpui, and nothing of
  plugins: `views/tasks.rs` has the list and the trust of a folder, `views/console.rs` the console.
- `plugins/internal/*` (#229): the features compiled with ted, a crate each, with its settings, its
  view and its own `locales`. Each one is an entity: `AppView` gives it the folder and the settings,
  and follows its events, as with `GitModel`. No common trait for them, and none depends on
  `ted-app`. Their switch, their shortcut and their action stay in ted. `ted-format` is Format the file, and
  `ted-markdown` the Markdown preview with its Mermaid diagrams. `ted-definition` is go to
  definition, go to implementations and Find usages, over ted-symbols: it says which file to show
  and which menu or tab to open, and `views/definition.rs` does it.
- `ted-ui`: what ted's views and the internal plugins paint alike: the line of a match and the icons
  of the files.
- `ted-locales`: the checks of the translations, for the tests of ted and of each internal plugin.
- `ted-cli`: `-h/--help`, `-V/--version` and the path argument, `IDENTITY` (the
  `telaio_app::AppIdentity` of ted), `build.rs` with the commit, as `postino-cli`.
- `ted-app`: the gpui binary (`ted`). Views and glue. Git goes through
  telaio's `telaio-git` (it runs the `git` executable, never a library), always on the background
  executor, through telaio-git-ui's `GitModel`, an entity with the state and every git command,
  which `AppView` gives the folder and the settings and follows by its `GitEvent`s
  (`views/git/host.rs`, with `TedGitHost`, ted's answers to the Git views). The commit panel,
  the comparer, the history, the branch menu and the Git settings page are telaio-git-ui's too (`GitPanel`,
  `DiffView`, `HistoryView`, `BranchMenu`, `GitSettings`, telaio #78 to #80). The gutter marks live in
  `views/git/` and their plain state in telaio's `telaio-git-ui`
  (the panel's rows, the selection, sync, branches and gutter marks, moved there for Postino,
  telaio #77). UI state that can be
  tested without a window lives in plain Rust under `ted-app/src/state`, as in Postino.

Everything except `ted-app` is testable with `cargo test`, with no window and no GPU.

`ted-app` must call `.with_assets(gpui_kit::assets::AllAssets)` and open the window with
`WindowDecorations::Client` on Linux, as Postino (see its `AGENTS.md` and `docs/gpui-notes.md`).

## Performance

The shared rules (section 8) and Postino's "Performance" section apply in full: an idle window
does no work, `render` never costs in proportion to the data size, big texts are shared as
`Arc`/`SharedString`, derived data is cached under a cheap key. On top of that, for ted:

- **Targets** (release build, measured on Linux and noted in `docs/performance.md` with the
  machine and the numbers):
  - a 100 MB log file shows its first screen in under 100 ms after the window has opened, and the
    rest loads in the background without blocking the UI;
  - scrolling (wheel, page down, dragging the scrollbar, jumping to the end) stays at the display
    refresh rate with that file open;
  - a keystroke is painted in the next frame, also in that file;
  - a folder with 100 000 files opens its explorer at once (only the expanded folders are read)
    and scrolls without stutter;
  - an idle window, with any file open, does no work (no cursor blink notifies while unfocused).
- **Never on the main thread:** reading or writing a file, listing a folder, parsing or
  highlighting more than the visible range, searching a whole file. Use gpui's background
  executor and send results back with a generation counter, dropping stale ones.
- **Per frame, only the visible lines:** layout, shaping and highlighting are done for the
  viewport plus a small margin, never for the whole document. Shaped lines are cached by
  (line, buffer version, font settings) and evicted.
- **No per-line allocations at load.** Building the rope and the line index of a 100 MB file must
  not allocate one object per line. Line lengths for the horizontal scroll width are estimated
  and refined lazily.
- `make bench-files` generates the big fixtures (100 MB log, deep and wide folder trees) under
  `target/bench-files/`, never committed. Every change to the buffer, the editor element, the
  loader or the explorer is checked against them before it is done.

## Translations

As in Postino (`docs/i18n.md`), with two languages: `en` and `es`. Files in
`crates/ted-app/locales/*.yml`, `_version: 2`, one file per area, keys `area.key`. The tests of
`state/locale.rs` check that every key exists in both languages with the same placeholders and no
em dash.

## Logging

`telaio_app::logging` with `IDENTITY`, as Postino. Never log file contents or text the user
typed. Paths are fine at Debug. One Info line per file or folder opened, with its size and the
load time.

## Testing and debug hooks

- Unit tests in every library crate, with fixtures under `tests/fixtures/`. Buffer edits and undo
  get property style tests against a plain `String` model.
- Visual checks in the headless sway of the shared rules (section 17), with isolated
  `XDG_CONFIG_HOME` and `XDG_STATE_HOME`, killing only our own PID.
- Debug hooks, read once at startup: `TED_LOG=<level>`, `TED_OPEN=<state>` (`settings`,
  `settings-about`, `components`).

## Working rules

- Git remote `origin` is `tanisperez/ted`. Commits are fine; never `git push` unless the user says
  so explicitly. Commit messages, issues and pull requests in English.
- Work is tracked in the GitHub milestone of each version (`gh issue list --milestone X.Y.Z`).
  Complex issues go on a branch.
- Keep changes small and traceable to the request. Do not refactor unrelated code.
- Run `make format`, `make lint` and `make test` before considering a task done.
- GPUI evolves quickly. Read the pinned `gpui-kit` source in `~/.cargo/registry/src/` instead of
  relying on memory of its API.
- Writing style: never use the em dash in code, comments or docs. Use a comma or a period.

## Commands

See `make help`. Main targets: `run`, `build`, `release`, `check`, `lint`, `format`, `test`,
`bench-files`, `docs`, `plugins`, `plugins-check`.
