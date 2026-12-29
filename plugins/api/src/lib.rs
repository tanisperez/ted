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

mod analysis;
#[doc(hidden)]
pub mod guest;

pub use analysis::{Analysis, Color, Link};

/// A plugin. ted makes one when it first needs it and keeps it until it closes.
pub trait Plugin: Default {
    /// The colors and links of `text`, a file of the language with the id `language` of the
    /// manifest. Called for the languages with `analyze = true`, with the whole text, when a file
    /// is opened and after each edit.
    fn analyze(&mut self, language: &str, text: &str) -> Analysis {
        let _ = (language, text);
        Analysis::default()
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
