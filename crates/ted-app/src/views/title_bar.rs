//! The title bar: the app icon, "ted" and the switcher with what is open (the folder or the file),
//! whose popover (also `Ctrl+P`) starts with a filter, then its path (Copy path, Show in file
//! manager), then lists the recent folders and files, each with an X that takes it off the list,
//! and the two Open actions. Typing in the filter keeps the recents that match (#139). With a
//! folder or a file open, the search box of the
//! global search sits in the middle of the window. At the right, a pending update
//! (#213) and the settings gear, then the window controls
//! drawn by gpui-kit's `TitleBar`.

use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_ui::components::workspace_switcher::shown_path;
use telaio_ui::components::{
    SwitcherAction, SwitcherEvent, SwitcherGroup, SwitcherLocation, WorkspaceSwitcher,
};

use crate::actions::{OpenSettings, OpenSwitcher};
use crate::state::keymap;
use crate::state::launch::{Target, display_name};
use crate::state::recents;
use crate::theme::metrics::{
    LOGO_SIZE, RADIUS_MD, SEARCH_TRIGGER_HEIGHT, SEARCH_TRIGGER_WIDTH, SETTINGS_GEAR_SIZE,
    TITLE_BAR_HEIGHT,
};
use crate::theme::{Palette, PaletteExt};

use super::location;
use super::logo::logo;
use super::root::AppView;

/// Height of the switcher button.
const SWITCHER_HEIGHT: f32 = 26.0;

impl AppView {
    /// Renders the whole title bar.
    pub(crate) fn render_title_bar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = cx.palette();
        let bar = telaio_app::window::title_bar(window, cx)
            .h(px(TITLE_BAR_HEIGHT))
            // Its own close button, on Linux: alone it closes the window without asking anything.
            .on_close_window(cx.listener(|this, _, window, cx| {
                if this.should_close(window, cx) {
                    window.remove_window();
                }
            }))
            .child(
                h_flex()
                    .size_full()
                    .items_center()
                    .gap_2()
                    .child(logo(LOGO_SIZE))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("ted"))
                    .child(div().w(px(1.0)).h(px(16.0)).mx(px(4.0)).bg(palette.border))
                    .child(no_drag(self.render_switcher(&palette, cx)))
                    .child(div().flex_1())
                    .children(self.render_update_button(cx).map(no_drag))
                    .child(no_drag(render_settings_gear(&palette, cx))),
            );
        // Not in the empty state, which lists the recents itself.
        if self.target.is_none() && self.documents.active().is_none() {
            return bar.into_any_element();
        }
        // Centered on the whole window, as in Postino: the bar lays the window controls out
        // beside its content, so centering inside it would be off by half their width. The
        // overlay has no handlers, so it takes no mouse input from the bar around the box.
        let mono_font = cx.theme().mono_font_family.clone();
        div()
            .relative()
            .w_full()
            .flex_none()
            .child(bar)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(no_drag(render_search_trigger(&palette, mono_font, cx))),
            )
            .into_any_element()
    }

    /// The switcher: an icon and the name of what is open (or "Open recent"), and telaio's
    /// popover with the recents. Its data follows the view's on every render, so a recent taken
    /// off with its X disappears while it stays open; telaio repaints it only when it changed.
    fn render_switcher(&self, palette: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_switcher(cx);
        let (icon, label, path) = match &self.target {
            Some(Target::Folder(path)) => (IconName::Folder, display_name(path), Some(path)),
            Some(Target::File(path)) => (IconName::FileText, display_name(path), Some(path)),
            // A new document, not saved yet.
            None => match self.documents.active() {
                Some(document) => (IconName::FileText, document.name(), None),
                None => (IconName::FolderClock, t!("open.recent").into_owned(), None),
            },
        };
        // The name and the whole path (with `~` for the home folder), and the shortcut.
        let tooltip = match path {
            Some(path) => {
                let home = std::env::home_dir();
                format!("{label}\n{}", shown_path(path, true, home.as_deref()))
            }
            None => label.clone(),
        };
        let trigger = Button::new("switcher")
            .ghost()
            .h(px(SWITCHER_HEIGHT))
            .px_2()
            .rounded(px(RADIUS_MD - 2.0))
            .text_color(palette.fg_muted)
            .icon(Icon::new(icon).small())
            .label(label)
            .dropdown_caret(true)
            .tooltip_with_action(tooltip, &OpenSwitcher, None);
        WorkspaceSwitcher::new("switcher-popover", &self.switcher).trigger(trigger)
    }

    /// Where what is open lives, for the top of the switcher: the folder in folder mode, the file
    /// shown otherwise, and whether it is a folder.
    fn switcher_location(&self) -> Option<(PathBuf, bool)> {
        match &self.target {
            Some(target) => Some((
                target.path().to_path_buf(),
                matches!(target, Target::Folder(_)),
            )),
            None => self
                .documents
                .active()
                .and_then(|document| document.path.clone())
                .map(|path| (path, false)),
        }
    }

    /// Gives the switcher what is open, the recents and the labels in the current language.
    fn sync_switcher(&self, cx: &mut App) {
        let current = self
            .target
            .as_ref()
            .map(|target| target.path().to_path_buf());
        let location = self
            .switcher_location()
            .map(|(path, folder)| SwitcherLocation {
                heading: match folder {
                    true => t!("open.location_folder"),
                    false => t!("open.location_file"),
                }
                .into_owned()
                .into(),
                path,
                actions: vec![
                    SwitcherAction::new(
                        COPY_PATH,
                        IconName::Copy,
                        t!("open.copy_path").into_owned(),
                        keymap::hint("copy_path"),
                    ),
                    SwitcherAction::new(
                        REVEAL,
                        IconName::FolderSearch,
                        t!("open.reveal").into_owned(),
                        keymap::hint("reveal"),
                    ),
                ],
            });
        let groups = vec![
            SwitcherGroup::folders(
                t!("welcome.recent_folders").into_owned(),
                self.recents.folders.clone(),
            ),
            SwitcherGroup::files(
                t!("welcome.recent_files").into_owned(),
                self.recents.files.clone(),
            ),
        ];
        let footer = vec![
            SwitcherAction::new(
                OPEN_FILE,
                IconName::File,
                t!("welcome.open_file").into_owned(),
                keymap::hint("open_file"),
            ),
            SwitcherAction::new(
                OPEN_FOLDER,
                IconName::FolderOpen,
                t!("welcome.open_folder").into_owned(),
                keymap::hint("open_folder"),
            ),
        ];
        self.switcher.update(cx, |switcher, cx| {
            switcher.set_placeholder(t!("open.filter_placeholder").into_owned());
            switcher.set_current(current, cx);
            switcher.set_location(location, cx);
            switcher.set_groups(groups, cx);
            switcher.set_footer(footer, cx);
        });
    }

    /// What the switcher asks for: open a recent, forget one, or one of its actions.
    pub(crate) fn switcher_event(
        &mut self,
        event: &SwitcherEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SwitcherEvent::Open(path) => self.open_path(path, window, cx),
            SwitcherEvent::Forget(path) => {
                // Off the recents, never off the disk.
                self.recents.remove(path);
                recents::save(&self.recents);
                log::debug!("removed an entry from the recents");
                cx.notify();
            }
            SwitcherEvent::Action(id) => match id.as_ref() {
                OPEN_FILE => self.prompt_open(false, window, cx),
                OPEN_FOLDER => self.prompt_open(true, window, cx),
                COPY_PATH | REVEAL => {
                    let Some((path, folder)) = self.switcher_location() else {
                        return;
                    };
                    if id.as_ref() == COPY_PATH {
                        location::copy_path(path.display().to_string(), window, cx);
                    } else {
                        location::reveal(&path, folder, cx);
                    }
                }
                _ => {}
            },
        }
    }
}

/// The ids of the switcher's actions.
const COPY_PATH: &str = "copy-path";
const REVEAL: &str = "reveal";
const OPEN_FILE: &str = "open-file";
const OPEN_FOLDER: &str = "open-folder";

/// The settings gear: opens the Settings modal, as `Ctrl+,`.
fn render_settings_gear(palette: &Palette, cx: &mut Context<AppView>) -> impl IntoElement {
    let (hover, pressed) = (palette.hover, palette.pressed);
    div()
        .id("title-bar-settings")
        .size(px(SETTINGS_GEAR_SIZE))
        .mr(px(4.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .rounded(px(RADIUS_MD - 2.0))
        .text_color(palette.fg_muted)
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .tooltip(|window, cx| {
            Tooltip::new(SharedString::from(t!("settings.open")))
                .action(&OpenSettings, None)
                .build(window, cx)
        })
        .child(Icon::new(IconName::Settings).with_size(px(16.0)))
        .on_click(cx.listener(|view, _, window, cx| view.open_settings(window, cx)))
}

/// Wraps an interactive title bar control so the mouse reaches it: `TitleBar` marks the whole bar
/// as a window drag area, and on Windows the system would eat the control's clicks (see Postino's
/// `views/title_bar.rs`).
/// The `group` of the search box, so its key hint follows the box's hover.
const SEARCH_TRIGGER_GROUP: &str = "title-bar-search";

/// The search box: opens the global search (`views/search.rs`), as `Ctrl+K` does.
fn render_search_trigger(
    palette: &Palette,
    mono_font: SharedString,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let shortcut = keymap::hint("search");
    let fg_muted = palette.fg_muted;
    // As Postino's (#210): hovered, an `accent` border with a soft glow around it, both from the
    // color theme, and a lighter text; pressed, the ring of a focused field.
    let accent = palette.accent;
    let accent_subtle = palette.accent_subtle;
    h_flex()
        .id("title-bar-search")
        .group(SEARCH_TRIGGER_GROUP)
        .w(px(SEARCH_TRIGGER_WIDTH))
        .h(px(SEARCH_TRIGGER_HEIGHT))
        .items_center()
        .gap_2()
        .px(px(10.0))
        .cursor_pointer()
        .rounded(px(RADIUS_MD - 1.0))
        .bg(palette.raised)
        .border_1()
        .border_color(palette.border_strong)
        .text_color(palette.fg_subtle)
        .hover(move |style| {
            style
                .border_color(accent)
                .text_color(fg_muted)
                .shadow(search_glow(accent))
        })
        .active(move |style| {
            style.border_color(accent).shadow(vec![
                BoxShadow::new(px(0.0), px(0.0), accent_subtle).spread_radius(px(3.0)),
            ])
        })
        // An `svg`, not an `Icon`: an `Icon` takes its color when built, so a hover never reaches it.
        .child(
            svg()
                .path(IconName::Search.path())
                .flex_none()
                .size_3p5()
                .text_color(palette.fg_subtle)
                .group_hover(SEARCH_TRIGGER_GROUP, move |style| {
                    style.text_color(fg_muted)
                }),
        )
        .child(div().flex_1().truncate().child(t!("search.hint")))
        .children((!shortcut.is_empty()).then(|| {
            div()
                .font_family(mono_font)
                .text_size(px(11.0))
                .border_1()
                .border_color(palette.border_strong)
                .rounded(px(4.0))
                .px(px(4.0))
                .child(shortcut)
        }))
        .on_click(cx.listener(|view, _, window, cx| view.open_search(window, cx)))
}

/// The hover glow of the search box: a close and a wider layer of `accent`, centered on the
/// border, so the light fades out softly around it.
fn search_glow(accent: Hsla) -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.0), px(0.0), accent.opacity(0.55)).blur_radius(px(5.0)),
        BoxShadow::new(px(0.0), px(0.0), accent.opacity(0.35)).blur_radius(px(15.0)),
    ]
}

fn no_drag(control: impl IntoElement) -> impl IntoElement {
    div().occlude().child(control)
}
