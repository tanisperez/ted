//! The in-app updater's glue (#99): telaio-app's `Updater` runs the checks (one delayed at
//! startup, then periodically while the setting is on), the downloads, the restart confirmation
//! and the installation; ted follows it and gives it the setting and the unsaved tabs.

use gpui_kit::prelude::*;
use gpui_kit::*;
use telaio_app::update::Updater;

use crate::state::update::SETUP;
use crate::theme::Palette;

use super::root::AppView;

impl AppView {
    /// The updater of this window, following the `check_updates` setting. The window repaints
    /// when it changes, for the status bar item.
    pub(crate) fn new_updater(check_updates: bool, cx: &mut Context<Self>) -> Entity<Updater> {
        let updater = cx.new(|cx| Updater::new(&SETUP, check_updates, cx));
        cx.observe(&updater, |_, _, cx| cx.notify()).detach();
        updater
    }

    /// Whether this copy has the in-app updater. Cheap.
    pub(crate) fn updater_enabled(&self, cx: &App) -> bool {
        self.updater.read(cx).enabled()
    }

    /// "Check for updates", from the global search or Settings: runs the check whatever the
    /// setting says and reports the result in a notification.
    pub(crate) fn check_for_updates_manually(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.updater
            .update(cx, |updater, cx| updater.check_manually(window, cx));
    }

    /// The status bar's update item, `None` while no update was found.
    pub(crate) fn render_update_item(&self, palette: &Palette, cx: &App) -> Option<AnyElement> {
        let unsaved = self.dirty_flags(cx).iter().any(|dirty| *dirty);
        telaio_app::update::status_item(&self.updater, unsaved, palette, cx)
    }
}
