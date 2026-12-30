//! The programs ted runs for its plugins (#227), without gpui: starting one, stopping it with
//! everything it started ([`Task`]), its output as lines with colors ([`Console`]) and the files
//! and addresses in them ([`links`]).

mod console;
mod links;
mod program;
#[cfg(unix)]
mod signals;
mod task;

pub use console::{Color, Console, Line, Span, Style};
pub use links::{Link, Target, links};
pub use program::{find_in_folder, find_program, forget_search_path, search_path};
pub use task::{Command, Task, TaskState};
