//! The app wide actions. Their keys are in `state/keymap.rs`, those named here are ted's own map.
//! The editor's actions live in telaio-editor.
//!
//! `gpui`'s `actions!` macro turns each name into a unit struct that implements `gpui::Action`,
//! bound to keys with `KeyBinding::new` and handled with `on_action`.

use gpui_kit::{Action, App, KeyBinding, SharedString, actions};

/// Shows or hides the panel of a plugin, like its status bar toggle.
#[derive(Debug, Clone, PartialEq, Action)]
#[action(namespace = ted, no_json)]
pub struct ShowPluginPanel {
    /// The plugin and the panel, as in `npm/scripts`.
    pub panel: SharedString,
}

/// Runs a command of a plugin, with the open file if it may see it.
#[derive(Debug, Clone, PartialEq, Action)]
#[action(namespace = ted, no_json)]
pub struct RunPluginCommand {
    /// The plugin and the command, as in `orders/find`.
    pub command: SharedString,
    /// Empty, or what the row of the plugin that runs it says.
    pub value: SharedString,
}

impl RunPluginCommand {
    pub fn new(command: impl Into<SharedString>) -> Self {
        Self {
            command: command.into(),
            value: SharedString::default(),
        }
    }
}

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
        /// Opens the context menu of the active tab from the keyboard (`Shift+F10`, the menu key),
        /// as a right click would (Postino #232).
        OpenContextMenu,
        /// Pulls the current branch, as the branch menu's Pull (`Ctrl+Alt+P`, #159).
        GitPull,
        /// Pushes the current branch, as the branch menu's Push (`Ctrl+Shift+K`, #159).
        GitPush,
        /// Fetches from the remote, as the branch menu's Fetch (#211).
        GitFetch,
        /// Shows the Git panel with the focus in the commit message (#211).
        GitCommit,
        /// Opens the branch menu of the status bar (#211).
        GitSwitchBranch,
        /// Shows the history tab, as the branch menu's History (#211).
        GitHistory,
        /// Asks for the name of a new branch from the current one (`Ctrl+Alt+N`, #159).
        NewBranch,
        /// Shows the next tab, wrapping around (`Ctrl+Tab`).
        NextTab,
        /// Shows the previous tab, wrapping around (`Ctrl+Shift+Tab`).
        PreviousTab,
        /// Opens the definition of the identifier at the cursor (`F12`, #168). Ctrl+click does
        /// the same on the identifier under the pointer.
        GoToDefinition,
        /// Goes to what implements the type or the method at the cursor (`Ctrl+Alt+B`, #217).
        GoToImplementations,
        /// Goes back to where the last jump to a definition left from (`Alt+Left`, `Ctrl+-` on
        /// macOS).
        NavigateBack,
        /// Goes forward again after Back (`Alt+Right`, `Ctrl+Shift+-` on macOS).
        NavigateForward,
    ]
);

/// Registers the app wide key bindings that no map changes. The rest are in `state/keymap.rs`
/// (#219). `None` as the context: anywhere in the window.
pub fn bind_keys(cx: &mut App) {
    // The commit message's Ctrl+Enter / Cmd+Enter, bound after the input's own one (a new line)
    // so it runs first, and only inside the Git panel's message.
    telaio_git_ui::bind_keys(cx);
    cx.bind_keys([
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-s"
            } else {
                "ctrl-s"
            },
            Save,
            None,
        ),
        KeyBinding::new(
            telaio_ui::components::OPEN_SHORTCUTS_KEYSTROKE,
            OpenShortcuts,
            None,
        ),
    ]);
}
