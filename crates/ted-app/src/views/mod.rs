//! The gpui views. Kept thin: state and logic live in `crate::state`.

mod choice;
mod definition;
mod document;
mod document_icons;
mod explorer;
mod explorer_move;
mod features;
mod find_files;
mod find_files_app;
mod find_results;
mod folder_icon;
mod git;
mod keyboard_menu;
mod language_menu;
mod location;
mod logo;
mod markdown;
pub(crate) mod markdown_preview;
mod root;
pub(crate) mod scrollbars;
mod search;
mod settings;
mod settings_git;
mod status_bar;
mod tabs;
mod title_bar;
mod update;
mod welcome;
mod whats_new;

pub use explorer::bind_keys as bind_explorer_keys;
pub use find_files::bind_keys as bind_find_files_keys;
pub use root::AppView;
pub use settings::apply_editor_settings;
pub use telaio_editor::views::editor::bind_keys;
pub use telaio_editor::views::find::bind_keys as bind_find_keys;
pub use telaio_editor::views::goto::bind_keys as bind_goto_keys;
