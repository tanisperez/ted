//! What a plugin of ted is written with (`docs/plugins.md`). The API is experimental: it may
//! change in any release of ted.
//!
//! ```
//! use ted_plugin_api::{Analysis, Color, Plugin};
//!
//! #[derive(Default)]
//! struct Shout;
//!
//! impl Plugin for Shout {
//!     fn analyze(&mut self, _language: &str, text: &str) -> Analysis {
//!         let mut analysis = Analysis::default();
//!         for (at, _) in text.match_indices('!') {
//!             analysis.color(at..at + 1, Color::Keyword);
//!         }
//!         analysis
//!     }
//! }
//!
//! ted_plugin_api::export!(Shout);
//! ```
//!
//! A panel with the orders of a server, which has to be in `permissions.http` of the manifest:
//!
//! ```
//! use ted_plugin_api::{Empty, Folder, Icon, Item, Panel, Plugin, Request, RequestError, Response};
//!
//! #[derive(Default)]
//! struct Orders {
//!     /// What the server said, once it has.
//!     list: Option<Result<Response, RequestError>>,
//! }
//!
//! impl Plugin for Orders {
//!     fn panel(&mut self, _panel: &str, folder: &Folder) -> Panel {
//!         if folder.refresh {
//!             self.list = None;
//!         }
//!         let message = |icon, title: &str| {
//!             Panel::empty(Empty { icon, title: title.into(), text: String::new(), retry: false })
//!         };
//!         match &self.list {
//!             None => {
//!                 let mut panel = message(Icon::Server, "Loading");
//!                 panel.request(Request::get("list", "https://orders.example.com/list.txt"));
//!                 panel
//!             }
//!             Some(Ok(response)) if response.is_ok() => {
//!                 let mut panel = Panel::default();
//!                 for order in response.body.lines() {
//!                     panel.item(Item::new(order));
//!                 }
//!                 panel
//!             }
//!             Some(_) => message(Icon::Warning, "The orders cannot be read"),
//!         }
//!     }
//!
//!     fn response(&mut self, _panel: &str, _id: &str, response: Result<Response, RequestError>) {
//!         self.list = Some(response);
//!     }
//! }
//!
//! ted_plugin_api::export!(Orders);
//! ```

mod analysis;
#[doc(hidden)]
pub mod guest;
mod http;
mod panel;

pub use analysis::{Analysis, Color, Link};
pub use http::{Method, Request, RequestError, Response};
pub use panel::{Empty, File, Folder, Icon, Item, Panel, Row, Run};

/// A plugin. ted makes one when it first needs it and keeps it until it closes.
pub trait Plugin: Default {
    /// The colors and links of `text`, a file of the language with the id `language` of the
    /// manifest. Called for the languages with `analyze = true`, with the whole text, when a file
    /// is opened and after each edit.
    fn analyze(&mut self, language: &str, text: &str) -> Analysis {
        let _ = (language, text);
        Analysis::default()
    }

    /// What the panel with the id `panel` of the manifest shows. Called when it opens and when the
    /// files of `folder` change. ted keeps nothing of the last one but which rows are running.
    fn panel(&mut self, panel: &str, folder: &Folder) -> Panel {
        let _ = (panel, folder);
        Panel::default()
    }

    /// The response of a request of the panel with the id `panel`, or why there is none. The
    /// plugin only has to keep what it needs: `panel` is called after it.
    fn response(&mut self, panel: &str, id: &str, response: Result<Response, RequestError>) {
        let _ = (panel, id, response);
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
                GUEST.with_borrow_mut(|guest| guest.message(len).as_mut_ptr())
            }

            #[unsafe(no_mangle)]
            extern "C" fn ted_handle(_at: usize, _len: usize) -> u64 {
                GUEST.with_borrow_mut(|guest| {
                    let answer = guest.handle();
                    ((answer.as_ptr() as u64) << 32) | answer.len() as u64
                })
            }
        };
    };
}
