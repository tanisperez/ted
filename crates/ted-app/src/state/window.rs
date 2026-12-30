//! The size of the main window, remembered between sessions in `<config dir>/ted/window.toml`,
//! next to the settings, with the width of the left panel and the height of the console. Only the
//! size and whether it was maximized: the position is left to the
//! window manager (Wayland does not allow choosing it). Reading or writing it never interrupts
//! the user: errors are only logged.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::config::config_dir;

/// The file, relative to the config directory.
const WINDOW_FILE: &str = "window.toml";

/// The window as it was left, in logical pixels. A maximized window keeps the size it goes back to.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowState {
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub maximized: bool,
    /// The width of the left panel (explorer, Git), `None` until it is first saved (#110).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explorer_width: Option<f32>,
    /// The height of the console (#251), `None` until it is first saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub console_height: Option<f32>,
    /// Where Find in files was dragged and resized to (#186), `None` until it is first moved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub find_files: Option<FindFilesGeometry>,
    /// How the history tab's panes and columns were left (#197), `None` until first changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<HistoryLayout>,
}

/// The history tab as it was left (#197), kept with the window.
pub use telaio_git_ui::HistoryLayout;

/// The Find in files window as it was left (#186), in logical pixels inside the app's window.
/// `None` in a field is its own place or size, as after a double click on its header or edge.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct FindFilesGeometry {
    /// Its top left corner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<[f32; 2]>,
    /// Its width and height.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[f32; 2]>,
    /// The height of its preview.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_height: Option<f32>,
}

/// Whether `width` x `height` is a size a window can have. A minimized window on Windows reports
/// a negative one (its empty client area minus the frame), which reopened as the minimum
/// (Postino #290).
pub fn usable_size(width: f32, height: f32) -> bool {
    width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0
}

impl WindowState {
    /// The size to open with: as saved, but inside the visible area of the display (the display
    /// may be another one now, `None` when the OS does not report it yet) and never under the
    /// window's minimum size.
    pub fn fitted(&self, visible: Option<(f32, f32)>, min: (f32, f32)) -> (f32, f32) {
        let (max_width, max_height) = visible.unwrap_or((f32::MAX, f32::MAX));
        (
            self.width.min(max_width).max(min.0),
            self.height.min(max_height).max(min.1),
        )
    }
}

/// Loads the saved window, `None` the first time or when the file is unreadable.
pub fn load() -> Option<WindowState> {
    read(&config_dir()?)
}

/// Saves the window. Runs once, when it closes.
pub fn save(state: &WindowState) {
    if let Some(base) = config_dir() {
        write(&base, &closing(&base, state));
    }
}

/// Saves the width of the left panel, when a drag of its edge ends (#162). Several windows of ted
/// are several processes: saving the width only on close made the last window closed win, even
/// one whose panel was never touched. Blocking I/O: call it off the main thread.
pub fn save_explorer_width(width: f32) {
    if let Some(base) = config_dir() {
        write_explorer_width(&base, width);
    }
}

fn write_explorer_width(base: &Path, width: f32) {
    // With no saved window yet, the width is saved with the size when the window closes.
    if let Some(mut state) = read(base) {
        state.explorer_width = Some(width);
        write(base, &state);
    }
}

/// Saves the height of the console (#251), when a drag of its edge ends, as
/// [`save_explorer_width`] does. Blocking I/O: call it off the main thread.
pub fn save_console_height(height: f32) {
    if let Some(base) = config_dir() {
        write_console_height(&base, height);
    }
}

fn write_console_height(base: &Path, height: f32) {
    // With no saved window yet, it is saved with the size when the window closes.
    if let Some(mut state) = read(base) {
        state.console_height = Some(height);
        write(base, &state);
    }
}

/// Saves where Find in files was left (#186), when a drag of it ends, as
/// [`save_explorer_width`] does. Blocking I/O: call it off the main thread.
pub fn save_find_files(geometry: FindFilesGeometry) {
    if let Some(base) = config_dir() {
        write_find_files(&base, geometry);
    }
}

/// Saves how the history tab was left (#197), when a drag of a pane or a column ends, as
/// [`save_explorer_width`] does. Blocking I/O: call it off the main thread.
pub fn save_history(layout: HistoryLayout) {
    if let Some(base) = config_dir() {
        write_history(&base, layout);
    }
}

fn write_history(base: &Path, layout: HistoryLayout) {
    // With no saved window yet, it is saved with the size when the window closes.
    if let Some(mut state) = read(base) {
        state.history = Some(layout);
        write(base, &state);
    }
}

fn write_find_files(base: &Path, geometry: FindFilesGeometry) {
    // With no saved window yet, it is saved with the size when the window closes.
    if let Some(mut state) = read(base) {
        state.find_files = Some(geometry);
        write(base, &state);
    }
}

/// What a closing window saves: its own size, and the panel width, the console height and the Find
/// in files window saved last by any window ([`save_explorer_width`], [`save_find_files`]), its own
/// only when none was saved yet.
fn closing(base: &Path, state: &WindowState) -> WindowState {
    let saved = read(base);
    let saved_width = saved.and_then(|saved| saved.explorer_width);
    let saved_console = saved.and_then(|saved| saved.console_height);
    let saved_find = saved.and_then(|saved| saved.find_files);
    let saved_history = saved.and_then(|saved| saved.history);
    WindowState {
        explorer_width: saved_width.or(state.explorer_width),
        console_height: saved_console.or(state.console_height),
        find_files: saved_find.or(state.find_files),
        history: saved_history.or(state.history),
        ..*state
    }
}

fn read(base: &Path) -> Option<WindowState> {
    let content = fs::read_to_string(base.join(WINDOW_FILE)).ok()?;
    match toml::from_str::<WindowState>(&content) {
        Ok(state) if usable_size(state.width, state.height) => Some(state),
        Ok(_) => {
            log::warn!("ignoring {WINDOW_FILE}: the size is not a positive number");
            None
        }
        Err(error) => {
            log::warn!("ignoring {WINDOW_FILE}: {error}");
            None
        }
    }
}

fn write(base: &Path, state: &WindowState) {
    let result = toml::to_string(state)
        .map_err(|error| error.to_string())
        .and_then(|text| {
            fs::create_dir_all(base).map_err(|error| error.to_string())?;
            fs::write(base.join(WINDOW_FILE), text).map_err(|error| error.to_string())
        });
    if let Err(error) = result {
        log::warn!("cannot save {WINDOW_FILE}: {error}");
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    const MIN: (f32, f32) = (760.0, 480.0);

    fn state(width: f32, height: f32) -> WindowState {
        WindowState {
            width,
            height,
            maximized: false,
            explorer_width: None,
            console_height: None,
            find_files: None,
            history: None,
        }
    }

    #[test]
    fn round_trip_through_the_file() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path()), None);
        let saved = WindowState {
            width: 1100.5,
            height: 700.0,
            maximized: true,
            explorer_width: Some(312.0),
            console_height: Some(180.0),
            find_files: Some(FindFilesGeometry {
                origin: Some([40.0, 60.5]),
                size: Some([900.0, 520.0]),
                preview_height: None,
            }),
            history: Some(HistoryLayout {
                author_width: 200.0,
                ..HistoryLayout::default()
            }),
        };
        write(dir.path(), &saved);
        assert_eq!(read(dir.path()), Some(saved));
    }

    #[test]
    fn a_window_closing_keeps_the_panel_width_saved_by_a_drag() {
        let dir = tempfile::tempdir().unwrap();
        // Nothing saved yet: the drag waits for the close, which saves its own width.
        write_explorer_width(dir.path(), 450.0);
        assert_eq!(read(dir.path()), None);
        let first = WindowState {
            explorer_width: Some(320.0),
            ..state(1100.0, 700.0)
        };
        write(dir.path(), &closing(dir.path(), &first));
        assert_eq!(read(dir.path()).unwrap().explorer_width, Some(320.0));
        // A window drags its panel to 450; another one, never touched, closes after it.
        write_explorer_width(dir.path(), 450.0);
        let other = WindowState {
            explorer_width: Some(320.0),
            ..state(1300.0, 800.0)
        };
        write(dir.path(), &closing(dir.path(), &other));
        let saved = read(dir.path()).unwrap();
        assert_eq!(saved.explorer_width, Some(450.0));
        assert_eq!((saved.width, saved.height), (1300.0, 800.0));
    }

    #[test]
    fn a_window_closing_keeps_the_console_height_saved_by_a_drag() {
        let dir = tempfile::tempdir().unwrap();
        let own = WindowState {
            console_height: Some(210.0),
            ..state(1100.0, 700.0)
        };
        write(dir.path(), &closing(dir.path(), &own));
        assert_eq!(read(dir.path()).unwrap().console_height, Some(210.0));
        write_console_height(dir.path(), 300.0);
        write(dir.path(), &closing(dir.path(), &own));
        assert_eq!(read(dir.path()).unwrap().console_height, Some(300.0));
    }

    #[test]
    fn a_window_closing_keeps_the_find_in_files_window_saved_by_a_drag() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &state(1100.0, 700.0));
        let moved = FindFilesGeometry {
            origin: Some([10.0, 20.0]),
            size: None,
            preview_height: Some(180.0),
        };
        write_find_files(dir.path(), moved);
        write(dir.path(), &closing(dir.path(), &state(1200.0, 800.0)));
        assert_eq!(read(dir.path()).unwrap().find_files, Some(moved));
    }

    #[test]
    fn a_window_closing_keeps_the_history_layout_saved_by_a_drag() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &state(1100.0, 700.0));
        let layout = HistoryLayout {
            files_width: 410.0,
            ..HistoryLayout::default()
        };
        write_history(dir.path(), layout);
        write(dir.path(), &closing(dir.path(), &state(1200.0, 800.0)));
        assert_eq!(read(dir.path()).unwrap().history, Some(layout));
        // A field missing from the file takes its default.
        fs::write(
            dir.path().join(WINDOW_FILE),
            "width = 900.0\nheight = 600.0\n[history]\nfiles_width = 280.0\n",
        )
        .unwrap();
        let history = read(dir.path()).unwrap().history.unwrap();
        assert_eq!(history.files_width, 280.0);
        assert_eq!(history.log_share, HistoryLayout::default().log_share);
    }

    #[test]
    fn a_broken_file_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(WINDOW_FILE), "width = \"big\"").unwrap();
        assert_eq!(read(dir.path()), None);
        fs::write(dir.path().join(WINDOW_FILE), "width = nan\nheight = 700.0").unwrap();
        assert_eq!(read(dir.path()), None);
    }

    #[test]
    fn a_minimized_size_is_not_usable_and_not_loaded() {
        // What a window minimized on Windows saved (Postino #290).
        assert!(!usable_size(-16.0, -8.0));
        assert!(!usable_size(0.0, 700.0));
        assert!(!usable_size(f32::INFINITY, 700.0));
        assert!(usable_size(1100.0, 700.0));
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(WINDOW_FILE), "width = -16.0\nheight = -8.0").unwrap();
        assert_eq!(read(dir.path()), None);
    }

    #[test]
    fn the_size_is_kept_when_it_fits() {
        let fitted = state(1100.0, 700.0).fitted(Some((1920.0, 1080.0)), MIN);
        assert_eq!(fitted, (1100.0, 700.0));
        assert_eq!(state(1100.0, 700.0).fitted(None, MIN), (1100.0, 700.0));
    }

    #[test]
    fn the_size_fits_a_smaller_display_and_respects_the_minimum() {
        let fitted = state(2500.0, 1400.0).fitted(Some((1920.0, 1080.0)), MIN);
        assert_eq!(fitted, (1920.0, 1080.0));
        assert_eq!(state(100.0, 100.0).fitted(None, MIN), MIN);
        // A display under the minimum: the minimum wins, as the window could not be smaller.
        assert_eq!(state(1000.0, 800.0).fitted(Some((640.0, 400.0)), MIN), MIN);
    }
}
