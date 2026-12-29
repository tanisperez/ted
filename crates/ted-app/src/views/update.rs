//! The in-app updater's glue (#99): telaio-app's `Updater` runs the checks (one delayed at
//! startup, then periodically while the setting is on), the downloads, the restart confirmation
//! and the installation; ted follows it and gives it the setting and the unsaved tabs.

use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_app::update::Updater;
use telaio_ui::components::NoticeButton;

use crate::state::launch::Target;
use crate::state::update::SETUP;

use super::root::AppView;

impl AppView {
    /// The updater of this window, following the `check_updates` setting. The window repaints
    /// when it changes, for the button of the title bar.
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

    /// The pending update, at the right of the title bar (#213), `None` while none was found.
    pub(crate) fn render_update_button(&self, cx: &App) -> Option<NoticeButton> {
        let unsaved = self.dirty_flags(cx).iter().any(|dirty| *dirty);
        let tasks = self.tasks.read(cx);
        let reopens = matches!(self.target, Some(Target::Folder(_)))
            .then(|| t!("update.reopens_folder").into_owned());
        let stops = (tasks.any_running())
            .then(|| t!("tasks.close.text", command = tasks.running_titles()).into_owned());
        let after: Vec<String> = reopens.into_iter().chain(stops).collect();
        let after = (!after.is_empty()).then(|| after.join(" ").into());
        telaio_app::update::title_bar_button(&self.updater, unsaved, after, cx)
    }
}
