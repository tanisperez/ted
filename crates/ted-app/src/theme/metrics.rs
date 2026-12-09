//! Named layout constants (heights, widths, listed in `docs/design-system.md`). Views read sizes
//! only from here, never as a literal, so every size in the app traces back to one place.
//!
//! Some constants are kept for sizes the design defines even when no view reads them yet, so
//! this file allows dead code for itself.
#![allow(dead_code)]

// The sizes of the standard components and the radius scale, shared with the other apps.
#[allow(unused_imports)]
pub use telaio_ui::metrics::*;

/// Height of the title bar.
pub const TITLE_BAR_HEIGHT: f32 = 40.0;
/// Height of the status bar.
pub const STATUS_BAR_HEIGHT: f32 = 30.0;
/// Height of a panel toggle (Files, Git) at the left of the status bar.
pub const STATUS_TOGGLE_HEIGHT: f32 = 24.0;
/// Narrowest a panel toggle can be (the icon alone, without a count).
pub const STATUS_TOGGLE_MIN_WIDTH: f32 = 28.0;
/// Width of the Find in files window.
pub const FIND_FILES_WIDTH: f32 = 860.0;
/// Distance from the top of the window to the Find in files window.
pub const FIND_FILES_TOP: f32 = 64.0;
/// Height of a row of the Find in files results, in the window and in the results tab.
pub const FIND_FILES_ROW_HEIGHT: f32 = 26.0;
/// Radius of the editor's floating dialogs (Go to line, Find in files).
pub const RADIUS_DIALOG: f32 = 12.0;
/// Size of the search box in the title bar (folder mode).
pub const SEARCH_TRIGGER_WIDTH: f32 = 360.0;
pub const SEARCH_TRIGGER_HEIGHT: f32 = 26.0;
/// Side of the settings gear button in the title bar.
pub const SETTINGS_GEAR_SIZE: f32 = 26.0;
/// Side of the app icon in the title bar.
pub const LOGO_SIZE: f32 = 18.0;
/// Largest width of the empty state's column.
pub const WELCOME_WIDTH: f32 = 760.0;
/// Side of the app icon in the empty state.
pub const WELCOME_LOGO_SIZE: f32 = 44.0;
/// Height of the empty state's action buttons.
pub const WELCOME_BUTTON_HEIGHT: f32 = 34.0;
/// Narrowest column of recents: below two of them (and their gap) they stack.
pub const WELCOME_COLUMN_MIN_WIDTH: f32 = 280.0;
/// Space between the two columns of recents, and between them when stacked.
pub const WELCOME_COLUMN_GAP: f32 = 32.0;
pub const WELCOME_COLUMN_ROW_GAP: f32 = 28.0;
/// Height of a row of the empty state (actions and recents), as the design's menu rows.
pub const WELCOME_ROW_HEIGHT: f32 = 30.0;
/// Space between the sections of the empty state.
pub const WELCOME_SECTION_GAP: f32 = 32.0;
/// Default width of the explorer panel, also its narrowest (1.0.0 design, #136): the two commit
/// buttons of the Git panel (2 x 140 px, a 6 px gap and 10 px of padding on each side) always
/// share a row.
pub const EXPLORER_WIDTH: f32 = 320.0;
/// Narrowest the explorer panel can be dragged to.
pub const EXPLORER_WIDTH_MIN: f32 = 320.0;
/// Widest the explorer panel can be dragged to.
pub const EXPLORER_WIDTH_MAX: f32 = 520.0;
/// Width of the invisible strip on the explorer's edge that resizes it.
pub const EXPLORER_RESIZE_HANDLE: f32 = 4.0;
/// Height of the explorer's header (the folder name and its buttons).
pub const EXPLORER_HEADER_HEIGHT: f32 = 36.0;
/// Side padding of the explorer's list.
pub const EXPLORER_LIST_PADDING: f32 = 6.0;
