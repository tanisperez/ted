//! The app wide actions and their key bindings. The editor's own actions live in
//! `views/editor.rs`.
//!
//! `gpui`'s `actions!` macro turns each name into a unit struct that implements `gpui::Action`,
//! bound to keys with `KeyBinding::new` and handled with `on_action`.

use gpui_kit::{App, KeyBinding, actions};

actions!(
    ted,
    [
        /// Creates a new untitled document (`Ctrl+N`).
        NewFile,
        /// Opens another window, empty, as running `ted` again (`Ctrl+Shift+N`).
        NewWindow,
        /// Opens a file with the native dialog (`Ctrl+O`).
        OpenFile,
        /// Opens a folder with the native dialog (`Ctrl+Shift+O`).
        OpenFolder,
        /// Shows or hides the explorer in folder mode, like its status bar toggle (`Alt 1`, `Ctrl 1`
        /// on macOS, as Postino's first panel).
        ToggleExplorer,
        /// Shows or hides the Git panel in folder mode, like its status bar toggle (`Alt 2`, `Ctrl 2`
        /// on macOS, as Postino's second panel).
        ToggleGit,
        /// Commits from the Git panel's message (`Ctrl+Enter`), or commits and pushes, as the
        /// setting says.
        CommitFromMessage,
        /// Saves the open document (`Ctrl+S`).
        Save,
        /// Opens the Settings modal (`Ctrl+,`).
        OpenSettings,
        /// Opens the What's new tab.
        ShowWhatsNew,
        /// Looks for a new version now, whatever the setting says (#99).
        CheckForUpdates,
        /// Opens the global search, files and actions (`Ctrl+K`).
        OpenSearch,
        /// Formats the file with the formatter of its language (`Ctrl+Alt+L`, #120).
        FormatFile,
        /// The uses of the definition of the name at the cursor, in a tab (`Alt+F7`, `Shift+F12`,
        /// #175).
        FindUsages,
        /// Opens the global search with `@`: the symbols of the open file (`Ctrl+F12`, #174).
        GoToFileSymbol,
        /// Opens the global search with `#`: the symbols of the open folder (`Ctrl+T`, #174).
        GoToFolderSymbol,
        /// Opens the workspace switcher of the title bar, with the focus in its filter (`Ctrl+P`,
        /// #139).
        OpenSwitcher,
        /// Opens the keyboard shortcuts cheat sheet (`F1`, `Cmd+Shift+/` on macOS).
        OpenShortcuts,
        /// Closes the active tab (`Ctrl+W`).
        CloseTab,
        /// Copies the path of the file shown, or of the open folder (`Ctrl+Alt+C`).
        CopyPath,
        /// Shows the file shown, or the open folder, in the system file manager (`Ctrl+Alt+R`).
        RevealInFileManager,
        /// Selects the file shown in the explorer, once, with the focus there (`Alt+F1`, #181).
        RevealInExplorer,
        /// Makes the editor font one point bigger (`Ctrl+=`).
        ZoomIn,
        /// Makes the editor font one point smaller (`Ctrl+-`).
        ZoomOut,
        /// Puts the editor font back to its default size (`Ctrl+0`).
        ZoomReset,
        /// Opens the language menu of the status bar (`Alt+L`), with a document in an editor.
        ChangeLanguage,
        /// Shows the next view of a Markdown document: editor, split, preview (`Ctrl+Shift+V`).
        CycleMarkdownView,
        /// Opens the preview of a Markdown document in a tab of its own.
        OpenMarkdownPreview,
        /// Goes to the next block of changes of the diff tab (`F7`), or past the last one, pressed
        /// twice, to the next changed file.
        NextDiffChange,
        /// Goes to the previous block of changes of the diff tab (`Shift+F7`).
        PreviousDiffChange,
        /// Opens the file of the diff tab at its current change (`F4`).
        OpenDiffFile,
        /// Checks or unchecks the current block of the diff tab for the next commit (`Space`).
        ToggleDiffCheck,
        /// Opens the context menu of the active tab from the keyboard (`Shift+F10`, the menu key),
        /// as a right click would (Postino #232).
        OpenContextMenu,
        /// Pulls the current branch, as the branch menu's Pull (`Ctrl+Alt+P`, #159).
        GitPull,
        /// Pushes the current branch, as the branch menu's Push (`Ctrl+Shift+K`, #159).
        GitPush,
        /// Asks for the name of a new branch from the current one (`Ctrl+Alt+N`, #159).
        NewBranch,
        /// Shows the next tab, wrapping around (`Ctrl+Tab`).
        NextTab,
        /// Shows the previous tab, wrapping around (`Ctrl+Shift+Tab`).
        PreviousTab,
        /// Opens the definition of the identifier at the cursor (`F12`, #168). Ctrl+click does
        /// the same on the identifier under the pointer.
        GoToDefinition,
        /// Goes back to where the last jump to a definition left from (`Alt+Left`, `Ctrl+-` on
        /// macOS).
        NavigateBack,
        /// Goes forward again after Back (`Alt+Right`, `Ctrl+Shift+-` on macOS).
        NavigateForward,
    ]
);

/// The shortcut labels shown next to the actions, as typed on this platform.
#[cfg(target_os = "macos")]
pub mod hints {
    pub const NEW_FILE: &str = "\u{2318}N";
    pub const OPEN_FILE: &str = "\u{2318}O";
    pub const OPEN_FOLDER: &str = "\u{21e7}\u{2318}O";
    pub const COPY_PATH: &str = "\u{2325}\u{2318}C";
    pub const REVEAL: &str = "\u{2325}\u{2318}R";
    pub const SEARCH: &str = "\u{2318}K";
    pub const PULL: &str = "\u{2325}\u{2318}P";
    pub const PUSH: &str = "\u{21e7}\u{2318}K";
    pub const NEW_BRANCH: &str = "\u{2325}\u{2318}N";
}

/// The shortcut labels shown next to the actions, as typed on this platform.
#[cfg(not(target_os = "macos"))]
pub mod hints {
    pub const NEW_FILE: &str = "Ctrl+N";
    pub const OPEN_FILE: &str = "Ctrl+O";
    pub const OPEN_FOLDER: &str = "Ctrl+Shift+O";
    pub const COPY_PATH: &str = "Ctrl+Alt+C";
    pub const REVEAL: &str = "Ctrl+Alt+R";
    pub const SEARCH: &str = "Ctrl+K";
    pub const PULL: &str = "Ctrl+Alt+P";
    pub const PUSH: &str = "Ctrl+Shift+K";
    pub const NEW_BRANCH: &str = "Ctrl+Alt+N";
}

/// Registers the app wide key bindings. `None` as the context: anywhere in the window.
pub fn bind_keys(cx: &mut App) {
    // The diff tab's keys, only while it has the focus (Postino #224).
    cx.bind_keys([
        KeyBinding::new("f7", NextDiffChange, Some("GitDiff")),
        KeyBinding::new("shift-f7", PreviousDiffChange, Some("GitDiff")),
        KeyBinding::new("f4", OpenDiffFile, Some("GitDiff")),
        KeyBinding::new("space", ToggleDiffCheck, Some("GitDiff && !Editor")),
        // gpui names the menu key `menu` on Linux and Windows; Macs have none.
        KeyBinding::new("shift-f10", OpenContextMenu, None),
        KeyBinding::new("menu", OpenContextMenu, None),
        KeyBinding::new("f12", GoToDefinition, None),
        // The last binding of an action is the one shown as its shortcut: IntelliJ's.
        KeyBinding::new("shift-f12", FindUsages, None),
        KeyBinding::new("alt-f7", FindUsages, None),
        // IntelliJ's Select In. Alt+F1 on macOS too: Option+F1 types nothing there.
        KeyBinding::new("alt-f1", RevealInExplorer, None),
    ]);
    // Alt+Left and Alt+Right move by words on macOS and Cmd+[ is Outdent, so Back and Forward
    // are Ctrl+- and Ctrl+Shift+- there, as in Xcode and VS Code.
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("ctrl--", NavigateBack, None),
        KeyBinding::new("ctrl-shift--", NavigateForward, None),
    ]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("alt-left", NavigateBack, None),
        KeyBinding::new("alt-right", NavigateForward, None),
    ]);
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-n", NewFile, None),
        KeyBinding::new("cmd-shift-n", NewWindow, None),
        KeyBinding::new("cmd-o", OpenFile, None),
        KeyBinding::new("cmd-shift-o", OpenFolder, None),
        KeyBinding::new("ctrl-1", ToggleExplorer, None),
        KeyBinding::new("ctrl-2", ToggleGit, None),
        KeyBinding::new("cmd-s", Save, None),
        KeyBinding::new("cmd-w", CloseTab, None),
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-k", OpenSearch, None),
        KeyBinding::new("cmd-f12", GoToFileSymbol, None),
        KeyBinding::new("cmd-t", GoToFolderSymbol, None),
        KeyBinding::new("cmd-p", OpenSwitcher, None),
        KeyBinding::new("cmd-alt-c", CopyPath, None),
        KeyBinding::new("cmd-alt-r", RevealInFileManager, None),
        KeyBinding::new("cmd-alt-l", FormatFile, None),
        // The last binding of an action is the one shown as its shortcut.
        KeyBinding::new("cmd-+", ZoomIn, None),
        KeyBinding::new("cmd-=", ZoomIn, None),
        KeyBinding::new("cmd--", ZoomOut, None),
        KeyBinding::new("cmd-0", ZoomReset, None),
        KeyBinding::new("alt-l", ChangeLanguage, None),
        KeyBinding::new("cmd-shift-v", CycleMarkdownView, None),
        KeyBinding::new("cmd-alt-p", GitPull, None),
        KeyBinding::new("cmd-shift-k", GitPush, None),
        KeyBinding::new("cmd-alt-n", NewBranch, None),
    ]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("ctrl-n", NewFile, None),
        KeyBinding::new("ctrl-shift-n", NewWindow, None),
        KeyBinding::new("ctrl-o", OpenFile, None),
        KeyBinding::new("ctrl-shift-o", OpenFolder, None),
        KeyBinding::new("alt-1", ToggleExplorer, None),
        KeyBinding::new("alt-2", ToggleGit, None),
        KeyBinding::new("ctrl-s", Save, None),
        KeyBinding::new("ctrl-w", CloseTab, None),
        KeyBinding::new("ctrl-,", OpenSettings, None),
        KeyBinding::new("ctrl-k", OpenSearch, None),
        KeyBinding::new("ctrl-f12", GoToFileSymbol, None),
        KeyBinding::new("ctrl-t", GoToFolderSymbol, None),
        KeyBinding::new("ctrl-p", OpenSwitcher, None),
        KeyBinding::new("ctrl-alt-c", CopyPath, None),
        KeyBinding::new("ctrl-alt-r", RevealInFileManager, None),
        KeyBinding::new("ctrl-alt-l", FormatFile, None),
        // The last binding of an action is the one shown as its shortcut.
        KeyBinding::new("ctrl-+", ZoomIn, None),
        KeyBinding::new("ctrl-=", ZoomIn, None),
        KeyBinding::new("ctrl--", ZoomOut, None),
        KeyBinding::new("ctrl-0", ZoomReset, None),
        KeyBinding::new("alt-l", ChangeLanguage, None),
        KeyBinding::new("ctrl-shift-v", CycleMarkdownView, None),
        KeyBinding::new("ctrl-alt-p", GitPull, None),
        KeyBinding::new("ctrl-shift-k", GitPush, None),
        KeyBinding::new("ctrl-alt-n", NewBranch, None),
    ]);
    // Ctrl+Tab switches tabs on every platform, macOS included, as in Postino. The editor binds
    // only plain `tab` and `shift-tab`, so this still fires while it has the focus.
    // The commit message's Ctrl+Enter / Cmd+Enter, bound after the input's own one (a new line)
    // so it runs first, and only inside the Git panel's message. `KeyBinding::new` no longer
    // accepts the `secondary-` alias (gpui-pre 0.3.12).
    let commit_keys = if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    };
    cx.bind_keys([KeyBinding::new(
        commit_keys,
        CommitFromMessage,
        Some("CommitMessage > Input"),
    )]);
    cx.bind_keys([
        KeyBinding::new(
            telaio_ui::components::OPEN_SHORTCUTS_KEYSTROKE,
            OpenShortcuts,
            None,
        ),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, None),
    ]);
}
