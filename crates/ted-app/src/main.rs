//! ted, the text editor. Binary entry point: initializes `gpui`, the theme and the main window.

// On Windows `ted.exe` is a console subsystem binary, as Postino (#282): shells wait for
// `ted --help` and read its exit code, and pipes work. The manifest merged at release
// (`packaging/windows/console.manifest`) keeps Windows 11 24H2 from opening a console for a double
// click, and `detach_from_console` below frees the terminal when the window opens.

mod actions;
mod plugin_tool;
mod state;
mod theme;
mod views;

rust_i18n::i18n!("locales", fallback = "en");

use std::cell::Cell;
use std::path::Path;
use std::process::ExitCode;
use std::rc::Rc;

use gpui_kit::component::Root;
use gpui_kit::*;
use ted_cli::IDENTITY;
use telaio_app::{logging, window};
use telaio_ui::Translucency;

use state::settings::{LogLevel, ThemeChoice};
use state::window::WindowState;

/// The smallest window, in logical pixels, see `main`.
const MIN_WINDOW_SIZE: (f32, f32) = (1024.0, 640.0);
use views::AppView;

fn main() -> ExitCode {
    // `--help`, `--version` and a wrong option print and exit before anything else: no
    // settings, no log. Everything else is a path to open.
    let ted_cli::Open {
        mut paths,
        dev_plugin,
    } = match ted_cli::start(std::env::args_os().skip(1)) {
        Ok(ted_cli::Start::Open(open)) => open,
        Ok(ted_cli::Start::Plugin(tool)) => return plugin_tool::run(tool),
        Err(code) => return code,
    };
    // The window never holds the terminal it was started from: on Windows, a detached copy of
    // this process opens it and this one exits.
    if telaio_app::cli::detach_from_console() == telaio_app::cli::GuiLaunch::Relaunched {
        return ExitCode::SUCCESS;
    }

    // Settings first, for the log level: the logger is installed before anything else runs, so
    // every later message (gpui's own included) reaches the log file.
    let last_seen = state::config::last_seen_version();
    let settings = state::settings::load_settings(&last_seen);
    let log_env_var = logging::env_var(&IDENTITY);
    let env_level = std::env::var(&log_env_var).ok();
    let log_level = logging::startup_level(settings.log_level, env_level.as_deref());
    let log_path = logging::init(&IDENTITY, log_level.to_filter());
    let from_env = env_level.as_deref().and_then(LogLevel::parse).is_some();
    log_startup(
        log_level,
        from_env.then_some(log_env_var.as_str()),
        log_path.as_deref(),
    );
    if let Some(value) = env_level.filter(|_| !from_env) {
        log::warn!("ignoring {log_env_var}={value:?}: not a log level");
    }

    // Before the window opens, so its first frame is already in the right language.
    let language = state::locale::resolve(settings.language);
    state::locale::apply(language);
    log::info!(
        "language: {} ({}, system locales: {})",
        language.code(),
        match settings.language.language() {
            Some(_) => "fixed",
            None => "auto",
        },
        state::locale::system_locales().join(", "),
    );

    // The What's new tab, once after an update. The version that ran is recorded here, before the
    // window opens, so a crash or a second window never shows it twice.
    let show_whats_new = state::whats_new::opens_at_startup(
        state::whats_new::VERSION,
        &last_seen,
        settings.show_whats_new,
        state::whats_new::NOTES.is_some(),
    );
    // The first start after an update opens what was open before it (#215).
    let updated = matches!(
        &last_seen,
        state::whats_new::LastSeen::Version(last) if last != state::whats_new::VERSION
    );
    if state::whats_new::records(state::whats_new::VERSION) {
        if updated && paths.is_empty() {
            paths = state::session::last_open();
            log::info!("updated, opening again {} paths", paths.len());
        }
        state::config::record_version(state::whats_new::VERSION);
    }
    if show_whats_new {
        log::info!("updated since {last_seen:?}, opening what's new");
    }

    let theme_choice = settings.theme;

    // Files the OS hands over while running (Finder's Open with, a drop on the Dock icon: macOS
    // Apple Events). They can arrive before the window exists, so they wait in this queue until
    // the window's task drains it.
    let open_queue = state::open_queue::OpenQueue::default();
    let app = window::application();
    let url_queue = open_queue.clone();
    app.on_open_urls(move |urls| url_queue.push(state::launch::paths_from_urls(&urls)));
    app.run(move |cx| {
        window::init(cx, &IDENTITY);
        actions::bind_keys(cx);
        views::bind_keys(cx);
        views::bind_explorer_keys(cx);
        views::bind_find_keys(cx);
        views::bind_goto_keys(cx);
        views::bind_find_files_keys(cx);
        views::keep_fixed_bindings(cx);
        views::apply_keymap(&settings.keymap, cx);
        theme::install(cx, &settings);
        views::apply_editor_settings(&settings, cx);

        // 1440x900 logical, capped to 90% of the display (see `window::options`), the first time;
        // then the size it was closed with. Never under 1024x640, as Postino (#291): below it the
        // title bar loses the settings button and the Git panel its commit buttons, and it still
        // fits a 1920x1080 laptop at 150% (1280x720 logical) with its taskbar.
        let sizes = window::WindowSizes {
            min: MIN_WINDOW_SIZE,
            ..window::WindowSizes::default()
        };
        let mut window_options = window::options(cx, &IDENTITY, sizes);
        window_options.window_background = Translucency::window_background(settings.translucency());
        let saved_window = state::window::load();
        if let Some(saved) = saved_window {
            window_options.window_bounds = Some(saved_window_bounds(&saved, sizes, cx));
        }

        cx.spawn(async move |cx| {
            let opened = cx.open_window(window_options, move |window, cx| {
                // "System" keeps matching the OS light/dark setting, including if the user
                // changes it while ted is running; an explicit choice sets the mode once.
                telaio_ui::ThemeChoice::from(theme_choice).apply(Some(window), cx);

                let view = cx.new(|cx| AppView::new(settings, paths, show_whats_new, window, cx));
                remember_window_size(saved_window, &view, window, cx);
                if let Some(dir) = dev_plugin {
                    view.update(cx, |view, cx| view.follow_dev_plugin(dir, cx));
                }

                // Opens the files the OS delivers. Sleeps on the queue, so an idle window does no
                // work; files queued before this point are delivered right away.
                let queue = open_queue.clone();
                let weak_view = view.downgrade();
                window
                    .spawn(cx, async move |cx| {
                        loop {
                            let paths = queue.next().await;
                            let result = weak_view.update_in(cx, |view, window, cx| {
                                view.open_paths(&paths, window, cx)
                            });
                            if result.is_err() {
                                break;
                            }
                        }
                    })
                    .detach();

                // Always listening, whatever the theme choice at startup: Settings can switch to
                // "System" at any time (see `window::follow_system_appearance`).
                let weak = view.downgrade();
                window::follow_system_appearance(window, move |cx| {
                    weak.upgrade()
                        .is_some_and(|view| view.read(cx).settings.theme == ThemeChoice::System)
                });

                // Unsaved changes are asked about before the window closes.
                let closing = view.downgrade();
                window.on_window_should_close(cx, move |window, cx| {
                    closing
                        .update(cx, |view, cx| view.should_close(window, cx))
                        .unwrap_or(true)
                });

                cx.new(|cx| Root::new(view, window, cx))
            });
            let opened = opened.await;
            // Opening the very first window failing is not recoverable: there is nothing left
            // for the app to do.
            #[allow(clippy::expect_used)]
            opened.expect("failed to open the main window");
        })
        .detach();
    });
    ExitCode::SUCCESS
}

/// Where a window with a saved size opens: centered, as the first time.
fn saved_window_bounds(saved: &WindowState, sizes: window::WindowSizes, cx: &App) -> WindowBounds {
    let visible = cx.primary_display().map(|display| display.visible_bounds());
    let (width, height) = saved.fitted(
        visible.map(|area| (f32::from(area.size.width), f32::from(area.size.height))),
        sizes.min,
    );
    let size = size(px(width), px(height));
    let bounds = match visible {
        Some(area) => Bounds::centered_at(area.center(), size),
        None => Bounds::new(point(px(0.0), px(0.0)), size),
    };
    if saved.maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    }
}

/// Keeps the window's last size in memory while it changes and saves it when the window closes,
/// however it closes. Nothing runs while the window is not being resized.
fn remember_window_size(
    saved: Option<WindowState>,
    view: &Entity<AppView>,
    window: &mut Window,
    cx: &mut App,
) {
    // On X11 gpui asks to maximize before the window is mapped, and the request is lost.
    if saved.is_some_and(|saved| saved.maximized) && cx.compositor_name() == "X11" {
        window.on_next_frame(|window, _| {
            if !window.is_maximized() {
                window.zoom_window();
            }
        });
    }

    let wayland = cx.compositor_name() == "Wayland";
    let opened = reopening_size(wayland, window);
    let last = Rc::new(Cell::new(saved.unwrap_or(WindowState {
        width: opened.width.into(),
        height: opened.height.into(),
        maximized: false,
        explorer_width: None,
        console_height: None,
        find_files: None,
        history: None,
    })));
    if let Some(width) = saved.and_then(|saved| saved.explorer_width) {
        view.update(cx, |view, cx| view.set_explorer_width(width, cx));
    }
    if let Some(height) = saved.and_then(|saved| saved.console_height) {
        view.update(cx, |view, cx| view.set_console_height(height, cx));
    }
    if let Some(geometry) = saved.and_then(|saved| saved.find_files) {
        view.update(cx, |view, _| view.find_files_geometry = Some(geometry));
    }
    if let Some(layout) = saved.and_then(|saved| saved.history) {
        view.update(cx, |view, _| view.history_layout = layout);
    }

    let resized = last.clone();
    view.update(cx, |_, cx| {
        cx.observe_window_bounds(window, move |_, window, _| {
            // A minimized window has no usable size: keep the state it had before (Postino #290).
            let size = reopening_size(wayland, window);
            if !state::window::usable_size(size.width.into(), size.height.into()) {
                return;
            }
            let mut state = resized.get();
            state.maximized = window.is_maximized();
            // A maximized or fullscreen window keeps the size it goes back to.
            if !state.maximized && !window.is_fullscreen() {
                state.width = size.width.into();
                state.height = size.height.into();
            }
            resized.set(state);
        })
        .detach();
    });
    let closing = view.downgrade();
    cx.on_window_closed(move |cx, _| {
        let mut state = last.get();
        if let Some(view) = closing.upgrade() {
            view.update(cx, |view, _| view.save_on_exit());
            state.explorer_width = Some(view.read(cx).explorer_width().round());
            state.console_height = Some(view.read(cx).console_height().round());
        }
        state::window::save(&state)
    })
    .detach();
}

/// The size that opens the window as it is now, so it neither grows nor shrinks on every run. The
/// shadow of the client side decorations counts differently: gpui adds it around the size a window
/// opens with on X11, and takes it out of that size on Wayland. Elsewhere there is no shadow.
fn reopening_size(wayland: bool, window: &Window) -> Size<Pixels> {
    if wayland {
        window.bounds().size
    } else {
        window.inner_window_bounds().get_bounds().size
    }
}

/// Logs where and how ted runs: the first lines of every session, and the ones a bug report
/// needs first.
fn log_startup(level: LogLevel, from_env: Option<&str>, log_path: Option<&Path>) {
    log::info!(
        "ted {} starting ({} build) on {} {}",
        ted_cli::version_label(),
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        std::env::consts::OS,
        std::env::consts::ARCH,
    );
    log::info!(
        "log level {level:?}{}, log file {}",
        from_env.map_or_else(String::new, |variable| format!(" (from {variable})")),
        log_path.map_or_else(|| "none".to_string(), |path| path.display().to_string()),
    );
    log::info!(
        "settings file {}",
        state::settings::settings_path()
            .map_or_else(|| "unknown".to_string(), |path| path.display().to_string()),
    );
}
