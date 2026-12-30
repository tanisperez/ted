//! What a plugin knows of ted, and what it may ask of it.

use std::rc::Rc;

use std::collections::BTreeMap;
use std::ops::Range;

use crate::{Folder, Notice, OpenFile, Request, Run};

/// ted, as the plugin sees it while it handles a message.
#[derive(Debug, Default)]
pub struct Ted {
    folder: Rc<Folder>,
    file: Option<Rc<OpenFile>>,
    settings: Values,
    data: Values,
    folder_data: Values,
    asked: Asked,
}

type Values = BTreeMap<String, String>;

/// What the plugin asks of ted with a message.
#[derive(Debug, Default)]
pub(crate) struct Asked {
    pub requests: Vec<Request>,
    pub edits: Vec<(Range<usize>, String)>,
    pub notice: Option<Notice>,
    pub show: Option<String>,
    pub run: Option<Run>,
    pub store: BTreeMap<String, Option<String>>,
    pub store_folder: BTreeMap<String, Option<String>>,
}

impl Ted {
    /// One with `folder` open. For the tests of a plugin: ted gives it its own.
    pub fn new(folder: Folder) -> Self {
        Self {
            folder: Rc::new(folder),
            ..Self::default()
        }
    }

    /// The same with `file` open. Also for the tests.
    pub fn with_file(mut self, file: OpenFile) -> Self {
        self.file = Some(Rc::new(file));
        self
    }

    /// The open folder. Cheap: it is shared.
    pub fn folder(&self) -> Rc<Folder> {
        self.folder.clone()
    }

    /// Asks a server for something. [`Plugin::response`](crate::Plugin::response) gets the
    /// response. The same request again does nothing while it has no response, so a panel can ask
    /// for it until it has what it needs.
    pub fn request(&mut self, request: Request) {
        self.asked.requests.push(request);
    }

    /// What has been requested with this message.
    pub fn requests(&self) -> &[Request] {
        &self.asked.requests
    }

    /// One with the value of a setting. Also for the tests.
    pub fn with_setting(mut self, id: impl Into<String>, value: impl Into<String>) -> Self {
        self.settings.insert(id.into(), value.into());
        self
    }

    /// The value of the setting with the id `id` of the manifest: a text, a number, `true` or
    /// `false`, or the value of a choice. A secret is empty until the user writes it.
    pub fn setting(&self, id: &str) -> &str {
        self.settings.get(id).map_or("", String::as_str)
    }

    /// Whether the setting `id`, a switch, is on.
    pub fn is_on(&self, id: &str) -> bool {
        self.setting(id) == "true"
    }

    /// The setting `id`, a number.
    pub fn number(&self, id: &str) -> i64 {
        self.setting(id).parse().unwrap_or_default()
    }

    /// What the plugin stored with `key`, now or the last time ted was open.
    pub fn stored(&self, key: &str) -> Option<&str> {
        self.data.get(key).map(String::as_str)
    }

    /// Stores `value` in the disk of the user, as it is: a password goes in a secret setting. 1 MB
    /// at most in all, or nothing of the message is stored. It goes when the user removes the
    /// plugin.
    pub fn store(&mut self, key: impl Into<String>, value: impl Into<String>) {
        let (key, value) = (key.into(), value.into());
        self.data.insert(key.clone(), value.clone());
        self.asked.store.insert(key, Some(value));
    }

    /// Forgets what was stored with `key`.
    pub fn forget(&mut self, key: &str) {
        self.data.remove(key);
        self.asked.store.insert(key.to_string(), None);
    }

    /// As [`Ted::stored`], of the open folder.
    pub fn stored_for_folder(&self, key: &str) -> Option<&str> {
        self.folder_data.get(key).map(String::as_str)
    }

    /// As [`Ted::store`], for the open folder. Without a folder it is not stored.
    pub fn store_for_folder(&mut self, key: impl Into<String>, value: impl Into<String>) {
        let (key, value) = (key.into(), value.into());
        self.folder_data.insert(key.clone(), value.clone());
        self.asked.store_folder.insert(key, Some(value));
    }

    /// Forgets what was stored with `key` for the open folder.
    pub fn forget_for_folder(&mut self, key: &str) {
        self.folder_data.remove(key);
        self.asked.store_folder.insert(key.to_string(), None);
    }

    /// The file the user had open when the last command was used. It needs `permissions.editor`.
    pub fn file(&self) -> Option<Rc<OpenFile>> {
        self.file.clone()
    }

    /// Writes `text` in the open file, in place of what is selected or at the cursor. Like every
    /// change, it needs `permissions.editor = "write"`, it can be undone at once with the others of
    /// this message, and nothing is written if the text has changed since the command was used.
    pub fn insert(&mut self, text: impl Into<String>) {
        let text = text.into();
        let Some(file) = self.file.clone() else {
            return;
        };
        for range in &file.selections {
            self.replace(range.clone(), text.clone());
        }
    }

    /// Writes `text` in place of a range of the open file, in bytes. The ranges of a message are of
    /// the text as it was, and cannot overlap.
    pub fn replace(&mut self, range: Range<usize>, text: impl Into<String>) {
        self.asked.edits.push((range, text.into()));
    }

    /// The changes of the file made with this message.
    pub fn edits(&self) -> &[(Range<usize>, String)] {
        &self.asked.edits
    }

    /// Tells the user something in the status bar, instead of the notice before.
    pub fn notice(&mut self, notice: Notice) {
        self.asked.notice = Some(notice);
    }

    /// Shows the panel with the id `panel` of the manifest, with its first field ready to write.
    pub fn show_panel(&mut self, panel: impl Into<String>) {
        self.asked.show = Some(panel.into());
    }

    /// Runs a program of the permissions, as a click on a row does. Only in
    /// [`Plugin::event`](crate::Plugin::event) and [`Plugin::command`](crate::Plugin::command): ted
    /// stops a plugin that runs something when the user has not done anything.
    pub fn run(&mut self, run: Run) {
        self.asked.run = Some(run);
    }

    /// What this message runs. For the tests of a plugin.
    pub fn running(&self) -> Option<&Run> {
        self.asked.run.as_ref()
    }

    /// The panel this message shows. For the tests of a plugin.
    pub fn shown_panel(&self) -> Option<&str> {
        self.asked.show.as_deref()
    }

    pub(crate) fn take_asked(&mut self) -> Asked {
        let mut asked = std::mem::take(&mut self.asked);
        asked
            .edits
            .sort_by_key(|(range, _)| (range.start, range.end));
        asked
    }

    pub(crate) fn set_file(&mut self, file: Option<OpenFile>) {
        self.file = file.map(Rc::new);
    }

    pub(crate) fn set_settings(&mut self, settings: Values) {
        self.settings = settings;
    }

    pub(crate) fn set_data(&mut self, data: Values) {
        self.data = data;
    }

    pub(crate) fn set_folder(&mut self, folder: Folder, data: Values) {
        self.folder = Rc::new(folder);
        self.folder_data = data;
    }
}
