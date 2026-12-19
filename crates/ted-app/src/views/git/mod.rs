//! The Git integration (milestone 0.3.0, ported from Postino). The model and the views are
//! telaio-git-ui's (`GitModel`, `GitPanel`, `DiffView`, `HistoryView`, `BranchMenu`): `AppView`
//! holds one model, gives it the folder and the settings and follows its events (`host.rs`). The
//! gutter marks are still ted's.

mod gutter;
mod host;
mod write;

pub(crate) use host::git_config;
pub(crate) use telaio_git_ui::{
    DiffView, GitConfig, GitEvent, GitHost, GitModel, GitPanel, HistoryView, letter_color,
};
