//! What a plugin of ted is written with (`docs/plugins.md`). The API is experimental: it may
//! change in any release of ted.
//!
//! ```
//! use ted_plugin_api::{Analysis, Color, Document, Plugin, Ted};
//!
//! #[derive(Default)]
//! struct Shout;
//!
//! impl Plugin for Shout {
//!     fn analyze(&mut self, document: &Document, _ted: &Ted) -> Analysis {
//!         let mut analysis = Analysis::default();
//!         for (at, _) in document.text.match_indices('!') {
//!             analysis.color(at..at + 1, Color::Keyword);
//!         }
//!         analysis
//!     }
//! }
//!
//! ted_plugin_api::export!(Shout);
//! ```
//!
//! A panel with the orders of a server, which has to be in `permissions.http` of the manifest. A
//! click on an order asks the server for its detail:
//!
//! ```
//! use ted_plugin_api::{
//!     Action, Empty, Event, Icon, Item, Panel, Plugin, Request, RequestError, Response, Ted,
//! };
//!
//! const SERVER: &str = "https://orders.example.com";
//!
//! #[derive(Default)]
//! struct Orders {
//!     /// What the server said, once it has.
//!     list: Option<Result<Response, RequestError>>,
//!     detail: String,
//! }
//!
//! impl Plugin for Orders {
//!     fn refresh(&mut self, ted: &mut Ted) {
//!         self.list = None;
//!         ted.request(Request::get("list", format!("{SERVER}/list.txt")));
//!     }
//!
//!     fn event(&mut self, event: &Event, ted: &mut Ted) {
//!         if event.id == "detail" {
//!             ted.request(Request::get("detail", format!("{SERVER}/{}.txt", event.value)));
//!         }
//!     }
//!
//!     fn response(&mut self, id: &str, response: Result<Response, RequestError>, _: &mut Ted) {
//!         match id {
//!             "list" => self.list = Some(response),
//!             _ => self.detail = response.map(|response| response.body).unwrap_or_default(),
//!         }
//!     }
//!
//!     fn panel(&mut self, _panel: &str, _ted: &mut Ted) -> Panel {
//!         match &self.list {
//!             None => Panel::empty(Empty::new(Icon::Server, "Loading")),
//!             Some(Ok(response)) if response.is_ok() => {
//!                 let mut panel = Panel::default();
//!                 panel.heading(Icon::Server, "Orders", &self.detail);
//!                 for order in response.body.lines() {
//!                     panel.item(Item::new(order).action(Action::event("detail", order)));
//!                 }
//!                 panel
//!             }
//!             Some(_) => Panel::empty(Empty::new(Icon::Warning, "Cannot be read").retry()),
//!         }
//!     }
//! }
//!
//! ted_plugin_api::export!(Orders);
//! ```

mod analysis;
mod canvas;
mod context;
mod control;
mod editor;
#[cfg(feature = "tree-sitter")]
mod grammar;
#[doc(hidden)]
pub mod guest;
mod http;
mod panel;
mod table;

pub use analysis::{
    Analysis, Color, Completion, Completions, Document, Hover, Link, Problem, Severity,
};
pub use canvas::{Align, Canvas, Circle, Line, Paint, Rect, Shape};
pub use context::Ted;
pub use control::{Button, Check, Choice, Control, Text};
pub use editor::{Notice, NoticeKind, OpenFile};
#[cfg(feature = "tree-sitter")]
pub use grammar::{Grammar, GrammarError};
pub use http::{Method, Request, RequestError, Response};
pub use panel::{
    Action, Badge, BarItem, Empty, Event, File, Folder, FolderProgram, Icon, Item, Panel, Place,
    Row, RowButton, Run, Tone,
};
pub use table::{Cell, Column, Order, Table, TableRow};
/// The one of [`Grammar`], to look into its trees.
#[cfg(feature = "tree-sitter")]
pub use tree_sitter;

use std::ops::Range;

/// A plugin. ted makes one when it first needs it and keeps it until it closes, so what it knows
/// goes in its fields. ted calls it for one thing at a time.
pub trait Plugin: Default {
    /// The colors, links and problems of a file. Called for the languages with `analyze = true`,
    /// when a file is opened and after each edit.
    fn analyze(&mut self, document: &Document, ted: &Ted) -> Analysis {
        let _ = (document, ted);
        Analysis::default()
    }

    /// What can be written at the byte `offset`. Called for the languages with `complete = true`,
    /// when the user starts a word, writes one of `triggers` or presses Ctrl+Space.
    fn complete(&mut self, document: &Document, offset: usize, ted: &Ted) -> Completions {
        let _ = (document, offset, ted);
        Completions::default()
    }

    /// What there is at the byte `offset`. Called for the languages with `hover = true`, when the
    /// pointer rests on a word.
    fn hover(&mut self, document: &Document, offset: usize, ted: &Ted) -> Option<Hover> {
        let _ = (document, offset, ted);
        None
    }

    /// A folder opened, or the user wants to look again: what came from a server is old. The
    /// panels shown are made after it.
    fn refresh(&mut self, ted: &mut Ted) {
        let _ = ted;
    }

    /// What the panel with the id `panel` of the manifest shows. Called when it opens, when the
    /// files of the folder change, and after each event and response while it is shown.
    fn panel(&mut self, panel: &str, ted: &mut Ted) -> Panel {
        let _ = (panel, ted);
        Panel::default()
    }

    /// The rows `range` of a panel with a [long list](Panel::long), when they are about to be seen.
    /// Those it does not have yet are [`Item::loading`]: ted asks for them again when the panel is
    /// made again.
    fn rows(&mut self, panel: &str, range: Range<usize>, ted: &mut Ted) -> Vec<Item> {
        let _ = (panel, range, ted);
        Vec::new()
    }

    /// The user clicked on something with [`Action::Event`], pressed a button or changed a control.
    fn event(&mut self, event: &Event, ted: &mut Ted) {
        let _ = (event, ted);
    }

    /// The user used the command with the id `id` of the manifest. `value` is empty, or the one of
    /// the [`Action::Command`] that has run it. [`Ted::file`] has the open file from now on.
    fn command(&mut self, id: &str, value: &str, ted: &mut Ted) {
        let _ = (id, value, ted);
    }

    /// The user changed a setting of the plugin. [`Ted::setting`] already has them all.
    fn settings_changed(&mut self, ted: &mut Ted) {
        let _ = ted;
    }

    /// The time that `panel` asked for with [`Panel::every`] has passed.
    fn tick(&mut self, panel: &str, ted: &mut Ted) {
        let _ = (panel, ted);
    }

    /// The response of the request `id`, or why there is none.
    fn response(&mut self, id: &str, response: Result<Response, RequestError>, ted: &mut Ted) {
        let _ = (id, response, ted);
    }
}

/// Makes a type that implements [`Plugin`] the plugin of the module. Once in each plugin.
#[macro_export]
macro_rules! export {
    ($plugin:ty) => {
        #[cfg(target_arch = "wasm32")]
        const _: () = {
            thread_local! {
                static GUEST: ::std::cell::RefCell<$crate::guest::Guest<$plugin>> =
                    ::std::cell::RefCell::default();
            }

            #[unsafe(no_mangle)]
            extern "C" fn ted_alloc(len: usize) -> *mut u8 {
                $crate::guest::keep_panics();
                GUEST.with_borrow_mut(|guest| guest.message(len).as_mut_ptr())
            }

            #[unsafe(no_mangle)]
            extern "C" fn ted_handle(_at: usize, _len: usize) -> u64 {
                GUEST.with_borrow_mut(|guest| {
                    let answer = guest.handle();
                    ((answer.as_ptr() as u64) << 32) | answer.len() as u64
                })
            }

            /// Why it stopped, for its author.
            #[unsafe(no_mangle)]
            extern "C" fn ted_panic() -> u64 {
                let said = $crate::guest::last_panic();
                ((said.as_ptr() as u64) << 32) | said.len() as u64
            }
        };
    };
}
