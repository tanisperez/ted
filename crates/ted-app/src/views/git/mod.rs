//! The Git integration (milestone 0.3.0, ported from Postino). The model and the commit panel are
//! telaio's (`telaio_git_ui::GitModel`, `GitPanel`): `AppView` holds one model, gives it the
//! folder and the settings and follows its events (`host.rs`). So are the comparer and the history.
//! The branch menu and the gutter marks are still ted's.

mod branch_menu;
mod gutter;
mod host;
mod write;

pub(crate) use branch_menu::{MenuContext, new_branch_menu};
pub(crate) use host::git_config;
pub(crate) use telaio_git_ui::{
    DiffView, GitConfig, GitEvent, GitHost, GitModel, GitPanel, HistoryView, letter_color,
};
