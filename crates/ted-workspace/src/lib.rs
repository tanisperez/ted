//! Filesystem access: reads files in the background, lists one folder at a time honoring
//! `.gitignore` (or a whole folder for the global search), watches for changes, saves atomically
//! and keeps ted's document icons for the file types it opens by default (freedesktop systems).
//! No `gpui`: every function here blocks, the app calls them on its background executor.

mod editorconfig;
mod entries;
mod find_files;
mod index;
mod list;
mod mime_icons;
mod moving;
mod named;
mod paths;
mod save;
mod watch;

pub use editorconfig::{
    EDITORCONFIG, EditorConfig, EndOfLine, IndentSize, IndentStyle, create_editorconfig,
    editorconfig_for, find_editorconfig,
};
pub use entries::{EntryError, check_name, create_entry, move_to_trash, rename_entry};
pub use find_files::{
    CONTEXT_LINES, FileMask, LineMatch, MAX_LINE_BYTES, MAX_SEARCHED_FILE, find_lines,
    lines_around, read_text, replace_in_file,
};
pub use index::{FileIndex, index_files};
pub use list::{DirEntry, EntryKind, ExplorerFilter, ListError, list_dir, natural_cmp};
pub use mime_icons::{MimeIconsSync, XdgDirs, sync_mime_icons};
pub use moving::{MoveError, move_into, move_target, pointless_move};
pub use named::NamedFiles;
pub use paths::plain_path;
pub use save::{SaveError, modified_time, save_file};
pub use telaio_text::{FileContent, LoadError, LoadedFile, load_file, load_head};
pub use watch::{FolderWatcher, WatchError};
